//! Manage imported roots through the same commands on desktop and CLI.
use super::{is_initialised, require_catalogue};
use crate::{
    Command, Context, EngineError, Outcome, ParamSpec, Params, Result, ScanPhase, ScanProgress,
};
use icatalog_catalog::{Asset, CatalogueRow, Source};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Component, Path, PathBuf};

pub(crate) struct ManageSource;

impl Command for ManageSource {
    fn id(&self) -> &'static str {
        "source"
    }
    fn label(&self) -> &'static str {
        "Inspect, rename, relink or forget imported sources"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "action",
                required: true,
                positional: true,
                doc: "list, show, rename, relink or forget",
            },
            ParamSpec {
                name: "id",
                required: false,
                positional: false,
                doc: "source ID (required except for list)",
            },
            ParamSpec {
                name: "name",
                required: false,
                positional: false,
                doc: "new source name for rename",
            },
            ParamSpec {
                name: "path",
                required: false,
                positional: false,
                doc: "replacement root directory for relink",
            },
            ParamSpec {
                name: "assets",
                required: false,
                positional: false,
                doc: "forget disposition: keep or remove",
            },
            ParamSpec {
                name: "confirm",
                required: false,
                positional: false,
                doc: "token printed by a relink or forget preview",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }

    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        let catalogue = require_catalogue(ctx)?;
        if ctx.catalog().schema_version()? < 5 {
            return Err(EngineError::Unsupported(
                "source management requires catalogue schema 5 or later; open the catalogue normally to migrate it".into(),
            ));
        }
        let action = params.require("action")?;
        let allowed: &[&str] = match action {
            "list" => &[],
            "show" => &["id"],
            "rename" => &["id", "name"],
            "relink" => &["id", "path", "confirm"],
            "forget" => &["id", "assets", "confirm"],
            _ => {
                return Err(bad(
                    "source action must be list, show, rename, relink or forget",
                ))
            }
        };
        for spec in self.params().iter().filter(|spec| !spec.positional) {
            if params.get(spec.name).is_some() && !allowed.contains(&spec.name) {
                return Err(bad(format!(
                    "--{} is not accepted by source {action}",
                    spec.name
                )));
            }
        }
        if action == "list" {
            let rows = ctx
                .catalog()
                .all_sources()?
                .iter()
                .map(source_row)
                .collect();
            return Ok(Outcome::table(
                ["id", "name", "kind", "root", "device", "last_seen"]
                    .map(str::to_owned)
                    .to_vec(),
                rows,
            ));
        }
        let id = params
            .get_i64("id")?
            .filter(|&id| id > 0)
            .ok_or_else(|| bad("id must be a positive source ID"))?;
        let source = ctx
            .catalog()
            .source(id)?
            .ok_or_else(|| bad(format!("source {id} does not exist")))?;
        let confirm = params.get("confirm");
        if !matches!(action, "show") {
            if ctx.catalog().is_replica()? {
                return Err(EngineError::Unsupported(
                    "this catalogue is a replica; manage this source in the server catalogue"
                        .into(),
                ));
            }
            if ctx.is_read_only() && (action == "rename" || confirm.is_some()) {
                return Err(EngineError::Unsupported(
                    "open an editable catalogue to change sources".into(),
                ));
            }
        }
        let (folders, assets) = ctx.catalog().source_counts(id)?;
        match action {
            "show" => {
                let mut rows: Vec<_> = ["id", "name", "kind", "root", "device", "last_seen"]
                    .into_iter()
                    .zip(source_row(&source))
                    .collect();
                rows.extend([
                    ("folders", folders.to_string()),
                    ("assets", assets.to_string()),
                ]);
                Ok(fields(rows))
            }
            "rename" => {
                let name = params.require("name")?.trim();
                if name.is_empty() || name.len() > 1024 || name.chars().any(char::is_control) {
                    return Err(bad(
                        "source name must contain 1 to 1024 bytes and no control characters",
                    ));
                }
                ctx.catalog().rename_source(id, name)?;
                Ok(Outcome::text(format!("Renamed source to {name}")))
            }
            "relink" => relink(
                ctx,
                &catalogue,
                &source,
                assets,
                params.require("path")?,
                confirm,
            ),
            "forget" => {
                let mode = params.require("assets")?;
                if !matches!(mode, "keep" | "remove") {
                    return Err(bad("--assets must be keep or remove"));
                }
                let token = format!("{:x}", confirmation(ctx, &catalogue, id, mode).finalize());
                if let Some(confirm) = confirm {
                    check_token(confirm, &token)?;
                    ctx.catalog().forget_source(id, mode == "remove")?;
                    return Ok(Outcome::text(format!("Forgot source {}", source.label)));
                }
                Ok(fields([
                    ("name", source.label),
                    ("old_root", source.last_mount_path.unwrap_or_default()),
                    ("assets", assets.to_string()),
                    ("mode", mode.to_owned()),
                    ("confirm", token),
                ]))
            }
            _ => Err(bad("invalid source action")),
        }
    }
}

fn bad(message: impl Into<String>) -> EngineError {
    EngineError::BadParam(message.into())
}

fn source_row(source: &Source) -> Vec<String> {
    vec![
        source.id.to_string(),
        source.label.clone(),
        source.kind.clone(),
        source.last_mount_path.clone().unwrap_or_default(),
        source.device().1,
        source.last_seen_utc.clone().unwrap_or_default(),
    ]
}

fn fields(rows: impl IntoIterator<Item = (&'static str, String)>) -> Outcome {
    Outcome::table(
        vec!["field".into(), "value".into()],
        rows.into_iter()
            .map(|(key, value)| vec![key.into(), value])
            .collect(),
    )
}

fn add_field(digest: &mut Sha256, value: &[u8]) {
    digest.update(value.len().to_le_bytes());
    digest.update(value);
}

fn confirmation(ctx: &Context, catalogue: &CatalogueRow, id: i64, action: &str) -> Sha256 {
    let mut digest = Sha256::new();
    add_field(&mut digest, b"icatalog-source-v1");
    let path = fs::canonicalize(ctx.path()).unwrap_or_else(|_| ctx.path().to_path_buf());
    add_field(&mut digest, path.as_os_str().as_encoded_bytes());
    add_field(&mut digest, catalogue.id.as_bytes());
    digest.update(catalogue.generation.to_le_bytes());
    digest.update(id.to_le_bytes());
    add_field(&mut digest, action.as_bytes());
    digest
}

fn check_token(given: &str, expected: &str) -> Result<()> {
    if given != expected {
        return Err(bad(
            "confirmation is stale or does not match this operation; preview it again",
        ));
    }
    Ok(())
}

fn relink(
    ctx: &Context,
    catalogue: &CatalogueRow,
    source: &Source,
    assets: u64,
    target: &str,
    confirm: Option<&str>,
) -> Result<Outcome> {
    let old = source
        .last_mount_path
        .as_deref()
        .ok_or_else(|| bad("source has no recorded root"))?;
    let old_path = Path::new(old);
    let new_path = super::folders::absolute_root(target)?;
    ctx.check_cancelled()?;
    ctx.report_scan_progress(ScanProgress {
        phase: ScanPhase::Discovering,
        completed: 0,
        total: None,
    });
    let target = new_path
        .to_str()
        .ok_or_else(|| bad("replacement root must be valid UTF-8"))?;
    if !old_path.is_absolute() || !safe_absolute(&new_path) {
        return Err(bad(
            "source roots must be absolute and the replacement cannot contain parent components",
        ));
    }
    let resolved = fs::canonicalize(&new_path)
        .map_err(|e| bad(format!("cannot access replacement root {target}: {e}")))?;
    if !fs::metadata(&resolved)?.is_dir() {
        return Err(bad("replacement root must be a directory"));
    }
    if same_root(old_path, &new_path, &resolved) {
        return Err(bad("replacement root is the current root"));
    }
    for other in ctx
        .catalog()
        .all_sources()?
        .into_iter()
        .filter(|s| s.id != source.id)
    {
        ctx.check_cancelled()?;
        let conflict = [
            Some(other.identity.as_str()),
            other.last_mount_path.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|path| same_root(Path::new(path), &new_path, &resolved));
        if conflict {
            return Err(bad(format!(
                "replacement root is already registered as source {} ({})",
                other.id, other.label
            )));
        }
    }
    let root = RelinkRoot::open(resolved)?;
    let mut digest = confirmation(ctx, catalogue, source.id, "relink");
    add_field(&mut digest, target.as_bytes());
    add_field(&mut digest, root.path.as_os_str().as_encoded_bytes());
    let mut last = None;
    let (mut verified, mut absent, mut problems) = (0u64, 0u64, 0u64);
    let mut first_problem = None;
    loop {
        ctx.check_cancelled()?;
        let batch = ctx.catalog().source_assets_after(source.id, last)?;
        if batch.is_empty() {
            break;
        }
        for asset in batch {
            ctx.check_cancelled()?;
            last = Some(asset.id);
            match verify_asset(ctx, &root, old_path, &new_path, &asset) {
                Ok((destination, present)) => {
                    if present {
                        verified += 1;
                    } else {
                        absent += 1;
                    }
                    digest.update(asset.id.to_le_bytes());
                    add_field(&mut digest, destination.as_bytes());
                    digest.update([u8::from(present)]);
                    if confirm.is_some() {
                        ctx.catalog().relink_source_asset(
                            source.id,
                            asset.id,
                            &destination,
                            !present,
                        )?;
                    }
                }
                Err(error) => {
                    ctx.check_cancelled()?;
                    if confirm.is_some() {
                        return Err(error);
                    }
                    problems += 1;
                    first_problem.get_or_insert_with(|| error.to_string());
                }
            }
            ctx.report_scan_progress(ScanProgress {
                phase: ScanPhase::Processing,
                completed: verified + absent + problems,
                total: Some(assets),
            });
        }
    }
    ctx.check_cancelled()?;
    if !root.still_at(&new_path)? {
        return Err(bad(
            "replacement root changed during verification; select it again",
        ));
    }
    let mut rows = vec![
        ("name", source.label.clone()),
        ("old_root", old.to_owned()),
        ("new_root", target.to_owned()),
        ("verified", verified.to_string()),
        ("absent", absent.to_string()),
    ];
    if let Some(problem) = first_problem {
        rows.push((
            "problem",
            format!("{problems} original(s) could not be verified. {problem}"),
        ));
        return Ok(fields(rows));
    }
    if verified == 0 {
        let message = "at least one original must match its stored content hash";
        if confirm.is_some() {
            return Err(bad(message));
        }
        rows.push(("problem", message.into()));
        return Ok(fields(rows));
    }
    let token = format!("{:x}", digest.finalize());
    if let Some(confirm) = confirm {
        check_token(confirm, &token)?;
        ctx.catalog()
            .relink_source(source.id, target, &crate::time::utc_now_iso8601())?;
        ctx.check_cancelled()?;
        Ok(Outcome::text(format!(
            "Relinked {} to {target}",
            source.label
        )))
    } else {
        rows.push(("confirm", token));
        Ok(fields(rows))
    }
}

fn safe_absolute(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|part| part == Component::ParentDir)
}

fn same_root(recorded: &Path, selected: &Path, resolved: &Path) -> bool {
    recorded == selected || fs::canonicalize(recorded).is_ok_and(|path| path == resolved)
}

fn verify_asset(
    ctx: &Context,
    root: &RelinkRoot,
    old: &Path,
    target: &Path,
    asset: &Asset,
) -> Result<(String, bool)> {
    let unsafe_path = || bad(format!("asset {} has an unsafe recorded path", asset.id));
    let relative = Path::new(&asset.path)
        .strip_prefix(old)
        .map_err(|_| unsafe_path())?;
    if asset.path_raw.is_some()
        || relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
        || relative.components().count() > super::scan::MAX_DEPTH + 1
        || relative.components().collect::<PathBuf>().as_os_str() != relative.as_os_str()
    {
        return Err(unsafe_path());
    }
    #[cfg(windows)]
    if relative.to_str().is_none_or(|path| path.contains(':')) {
        return Err(unsafe_path());
    }
    let destination = target
        .join(relative)
        .into_os_string()
        .into_string()
        .map_err(|_| unsafe_path())?;
    let present = verify_file(ctx, root, relative, asset.content_hash.as_deref())
        .map_err(|e| bad(format!("cannot verify {destination}: {e}")))?;
    // The picker can return a different spelling of the same root. Check both
    // spellings, and the filesystem's spelling of a visible original.
    let canonical_candidate = root.path.join(relative);
    let resolved_asset = if present {
        let resolved = fs::canonicalize(&canonical_candidate)?;
        if !resolved.starts_with(&root.path) {
            return Err(bad(format!(
                "original is outside the replacement root: {destination}"
            )));
        }
        Some(resolved)
    } else {
        None
    };
    let resolved_relative = resolved_asset
        .as_ref()
        .and_then(|p| p.strip_prefix(&root.path).ok());
    let resolved_under_target = resolved_relative.map(|p| target.join(p));
    let aliases = [
        Some(Path::new(&asset.path)),
        Some(Path::new(&destination)),
        Some(canonical_candidate.as_path()),
        resolved_asset.as_deref(),
        resolved_under_target.as_deref(),
    ];
    for path in aliases.into_iter().flatten() {
        if let Some(path) = path.to_str() {
            if path_conflicts(ctx, path, asset.id)? {
                return Err(bad(format!(
                    "another asset uses the current or replacement path {destination}"
                )));
            }
        }
    }
    if let Some(resolved) = resolved_asset {
        // A detached asset may have been imported through a third spelling
        // of the directory, so the indexed path checks above can miss it.
        if another_asset_resolves_to(ctx, asset.id, &resolved)? {
            return Err(bad(format!(
                "another asset uses the replacement path {destination}"
            )));
        }
    }
    Ok((destination, present))
}

fn another_asset_resolves_to(ctx: &Context, id: i64, resolved: &Path) -> Result<bool> {
    let Some(name) = resolved.file_name().and_then(|name| name.to_str()) else {
        return Ok(false);
    };
    let mut after = None;
    loop {
        let candidates = ctx.catalog().asset_paths_named_after(name, after)?;
        if candidates.is_empty() {
            return Ok(false);
        }
        for (candidate, path) in candidates {
            ctx.check_cancelled()?;
            after = Some(candidate);
            if candidate != id
                && Path::new(&path).is_absolute()
                && fs::canonicalize(&path).is_ok_and(|path| path == resolved)
            {
                return Ok(true);
            }
        }
    }
}

fn path_conflicts(ctx: &Context, path: &str, id: i64) -> Result<bool> {
    #[cfg(windows)]
    {
        // Windows canonicalization returns verbatim paths. Imports can record
        // the same drive or share using its ordinary spelling.
        let ordinary = path
            .strip_prefix(r"\\?\UNC\")
            .map(|rest| format!(r"\\{rest}"))
            .or_else(|| path.strip_prefix(r"\\?\").map(str::to_owned));
        if let Some(ordinary) = ordinary {
            if ctx.catalog().asset_path_conflicts(&ordinary, id)? {
                return Ok(true);
            }
        }
    }
    Ok(ctx.catalog().asset_path_conflicts(path, id)?)
}

fn verify_file(
    ctx: &Context,
    root: &RelinkRoot,
    relative: &Path,
    expected: Option<&str>,
) -> io::Result<bool> {
    const LIMIT: u64 = super::scan::MAX_FILE;
    let mut file = match root.open_file(relative) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return Err(io::Error::other("original must be a bounded regular file"));
    }
    let (hash, bytes) =
        icatalog_media::content_hash_reader(CancellableReader(ctx, file.by_ref().take(LIMIT + 1)))?;
    if bytes > LIMIT
        || bytes != metadata.len()
        || file.metadata()?.modified()? != metadata.modified()?
    {
        return Err(io::Error::other("original changed while it was being read"));
    }
    if expected != Some(hash.as_str()) {
        return Err(io::Error::other(
            "original does not match its stored content hash",
        ));
    }
    Ok(true)
}

struct CancellableReader<'a, R>(&'a Context, R);

impl<R: Read> Read for CancellableReader<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.check_cancelled().map_err(io::Error::other)?;
        self.1.read(buffer)
    }
}

struct RelinkRoot {
    path: PathBuf,
    #[cfg(unix)]
    directory: File,
}

impl RelinkRoot {
    fn open(path: PathBuf) -> io::Result<Self> {
        #[cfg(unix)]
        let directory = {
            use rustix::fs::{open, Mode, OFlags};
            open(
                &path,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map(File::from)?
        };
        Ok(Self {
            path,
            #[cfg(unix)]
            directory,
        })
    }

    fn still_at(&self, path: &Path) -> io::Result<bool> {
        if fs::canonicalize(path)? != self.path {
            return Ok(false);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let original = self.directory.metadata()?;
            let current = fs::metadata(path)?;
            Ok((original.dev(), original.ino()) == (current.dev(), current.ino()))
        }
        #[cfg(not(unix))]
        Ok(true)
    }

    #[cfg(unix)]
    fn open_file(&self, relative: &Path) -> io::Result<File> {
        use rustix::fs::{openat, statat, AtFlags, FileType, Mode, OFlags};
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        let mut current = None;
        let mut parts = relative.components().peekable();
        while let Some(part) = parts.next() {
            let dir = current.as_ref().unwrap_or(&self.directory);
            if parts.peek().is_some() {
                current = Some(File::from(openat(
                    dir,
                    part.as_os_str(),
                    flags | OFlags::DIRECTORY,
                    Mode::empty(),
                )?));
                continue;
            }
            let name = part.as_os_str();
            let metadata = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
            if FileType::from_raw_mode(metadata.st_mode) != FileType::RegularFile {
                return Err(io::Error::other("original is not a regular file"));
            }
            return Ok(File::from(openat(dir, name, flags, Mode::empty())?));
        }
        Err(io::Error::other("original path is empty"))
    }

    #[cfg(not(unix))]
    fn open_file(&self, relative: &Path) -> io::Result<File> {
        let mut path = self.path.clone();
        let mut parts = relative.components().peekable();
        while let Some(part) = parts.next() {
            path.push(part.as_os_str());
            let metadata = fs::symlink_metadata(&path)?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    return Err(io::Error::other("original path contains a reparse point"));
                }
            }
            if metadata.file_type().is_symlink()
                || (parts.peek().is_some() && !metadata.is_dir())
                || (parts.peek().is_none() && !metadata.is_file())
            {
                return Err(io::Error::other(
                    "original path is not a regular file under the root",
                ));
            }
        }
        if !fs::canonicalize(&path)?.starts_with(&self.path) {
            return Err(io::Error::other("original is outside the replacement root"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(0x0020_0000)
                .open(path)?;
            use std::os::windows::fs::MetadataExt;
            if file.metadata()?.file_attributes() & 0x400 != 0 {
                return Err(io::Error::other("original path contains a reparse point"));
            }
            Ok(file)
        }
        #[cfg(not(windows))]
        File::open(path)
    }
}
