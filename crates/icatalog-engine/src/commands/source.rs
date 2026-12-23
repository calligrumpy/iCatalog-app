//! Manage imported roots through the same commands on desktop and CLI.
use super::media_root::MediaRoot;
use super::{is_initialised, require_catalogue};
use crate::{
    Command, Context, EngineError, Outcome, ParamSpec, Params, Result, ScanPhase, ScanProgress,
};
use caseless::Caseless;
use icatalog_catalog::{Asset, CatalogueRow, Source};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

pub(crate) struct ManageSource;
type AliasIndex = HashMap<Vec<OsString>, Vec<(i64, String)>>;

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
                name: "expected-token",
                required: false,
                positional: false,
                doc: "source identity token from show for rename",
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
            "rename" => &["id", "name", "expected-token"],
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
                    (
                        "rename_token",
                        format!(
                            "{:x}",
                            confirmation(ctx, &catalogue, &source, "rename")?.finalize()
                        ),
                    ),
                ]);
                Ok(fields(rows))
            }
            "rename" => {
                if let Some(token) = params.get("expected-token") {
                    let expected = format!(
                        "{:x}",
                        confirmation(ctx, &catalogue, &source, "rename")?.finalize()
                    );
                    check_token(token, &expected)?;
                }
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
                let mut digest = confirmation(ctx, &catalogue, &source, mode)?;
                let mut last = None;
                loop {
                    ctx.check_cancelled()?;
                    let assets = ctx.catalog().source_assets_after(id, last)?;
                    if assets.is_empty() {
                        break;
                    }
                    for asset in assets {
                        last = Some(asset.id);
                        add_asset(&mut digest, &asset);
                    }
                }
                let token = format!("{:x}", digest.finalize());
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

fn add_asset(digest: &mut Sha256, asset: &Asset) {
    digest.update(asset.id.to_le_bytes());
    add_field(digest, asset.uid.as_bytes());
    add_field(digest, asset.path.as_bytes());
    add_field(
        digest,
        asset.content_hash.as_deref().unwrap_or_default().as_bytes(),
    );
}

fn confirmation(
    ctx: &Context,
    catalogue: &CatalogueRow,
    source: &Source,
    action: &str,
) -> Result<Sha256> {
    let mut digest = Sha256::new();
    add_field(&mut digest, b"icatalog-source-v2");
    digest.update(ctx.reviewed_file_id()?);
    let path = fs::canonicalize(ctx.path()).unwrap_or_else(|_| ctx.path().to_path_buf());
    add_field(&mut digest, path.as_os_str().as_encoded_bytes());
    add_field(&mut digest, catalogue.id.as_bytes());
    digest.update(catalogue.generation.to_le_bytes());
    digest.update(source.id.to_le_bytes());
    add_field(&mut digest, source.identity.as_bytes());
    for field in source_row(source) {
        add_field(&mut digest, field.as_bytes());
    }
    add_field(&mut digest, action.as_bytes());
    Ok(digest)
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
    let root = MediaRoot::open(resolved)?;
    let aliases = alias_index(ctx)?;
    let mut digest = confirmation(ctx, catalogue, source, "relink")?;
    add_field(&mut digest, target.as_bytes());
    add_field(&mut digest, root.path.as_os_str().as_encoded_bytes());
    let mut last = None;
    let mut destinations: HashMap<String, Vec<(String, bool)>> = HashMap::new();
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
            match verify_asset(ctx, &root, old_path, &new_path, &asset, &aliases) {
                Ok((destination, present)) => {
                    let group = destinations.entry(name_key(&destination)).or_default();
                    let conflicts = group.iter().any(|(previous, previous_present)| {
                        if *previous_present && present {
                            return fs::canonicalize(previous).ok()
                                == fs::canonicalize(&destination).ok();
                        }
                        true
                    });
                    if conflicts {
                        if confirm.is_some() {
                            return Err(bad("multiple assets use the replacement path"));
                        }
                        problems += 1;
                        first_problem.get_or_insert_with(|| {
                            format!("multiple assets use the replacement path {destination}")
                        });
                        continue;
                    }
                    group.push((destination.clone(), present));
                    if present {
                        verified += 1;
                    } else {
                        absent += 1;
                    }
                    add_asset(&mut digest, &asset);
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
    for (expected, entries) in &aliases {
        for (_, path) in entries {
            ctx.check_cancelled()?;
            if &alias_path_key(Path::new(path))? != expected {
                return Err(bad(
                    "an original path changed during verification; select the replacement again",
                ));
            }
        }
    }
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
    root: &MediaRoot,
    old: &Path,
    target: &Path,
    asset: &Asset,
    aliases: &AliasIndex,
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
    let path_aliases = [
        Some(Path::new(&asset.path)),
        Some(Path::new(&destination)),
        Some(canonical_candidate.as_path()),
        resolved_asset.as_deref(),
        resolved_under_target.as_deref(),
    ];
    for path in path_aliases.into_iter().flatten() {
        if let Some(path) = path.to_str() {
            if path_conflicts(ctx, path, asset.id)? {
                return Err(bad(format!(
                    "another asset uses the current or replacement path {destination}"
                )));
            }
        }
    }
    // A detached asset may have been imported through a third spelling
    // of the directory, so the indexed path checks above can miss it.
    let resolved = resolved_asset.as_ref().unwrap_or(&canonical_candidate);
    if another_asset_resolves_to(ctx, asset.id, resolved, aliases)? {
        return Err(bad(format!(
            "another asset uses the replacement path {destination}"
        )));
    }
    Ok((destination, present))
}

fn name_key(name: &str) -> String {
    name.chars().nfd().default_case_fold().nfd().collect()
}

fn alias_index(ctx: &Context) -> Result<AliasIndex> {
    let mut index = AliasIndex::new();
    let mut stmt = ctx
        .catalog()
        .connection()
        .prepare("SELECT id, path FROM asset")
        .map_err(icatalog_catalog::CatalogError::from)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(icatalog_catalog::CatalogError::from)?;
    for row in rows {
        ctx.check_cancelled()?;
        let (id, path) = row.map_err(icatalog_catalog::CatalogError::from)?;
        let candidate = Path::new(&path);
        if candidate.is_absolute() {
            let key = alias_path_key(candidate)?;
            index.entry(key).or_default().push((id, path));
        }
    }
    Ok(index)
}

fn another_asset_resolves_to(
    ctx: &Context,
    id: i64,
    resolved: &Path,
    aliases: &AliasIndex,
) -> Result<bool> {
    let key = alias_path_key(resolved)?;
    if let Some(candidates) = aliases.get(&key) {
        for (candidate, path) in candidates {
            ctx.check_cancelled()?;
            if *candidate != id && Path::new(&path).is_absolute() {
                let candidate_path = Path::new(&path);
                if let (Ok(candidate_real), Ok(destination_real)) =
                    (fs::canonicalize(candidate_path), fs::canonicalize(resolved))
                {
                    if candidate_real == destination_real {
                        return Ok(true);
                    }
                    // Two existing, distinct paths are distinct originals even
                    // when their names differ only by case on this filesystem.
                    continue;
                }
                if alias_path_key(candidate_path)? == key {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

fn alias_path_key(path: &Path) -> io::Result<Vec<OsString>> {
    Ok(canonical_with_missing(path)?
        .components()
        .map(|component| {
            let name = component.as_os_str();
            name.to_str()
                .map(|name| OsString::from(name_key(name)))
                .unwrap_or_else(|| name.to_os_string())
        })
        .collect())
}

fn canonical_with_missing(path: &Path) -> io::Result<PathBuf> {
    let mut ancestor = path;
    loop {
        match fs::canonicalize(ancestor) {
            Ok(real) => {
                let suffix = path.strip_prefix(ancestor).map_err(io::Error::other)?;
                return Ok(real.join(suffix));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        ancestor = ancestor.parent().ok_or_else(|| {
            io::Error::new(
                ErrorKind::NotFound,
                "no accessible ancestor for original path",
            )
        })?;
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
    root: &MediaRoot,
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

#[cfg(test)]
mod alias_index_tests {
    use super::{alias_index, name_key};
    use crate::{dispatch, Context, Params};
    use std::collections::HashMap;

    #[test]
    fn canonical_names_share_a_bucket_and_unrelated_names_do_not() {
        let mut buckets = HashMap::new();
        for number in 0..1000 {
            buckets.insert(name_key(&format!("image-{number}.jpg")), number);
        }
        assert_eq!(buckets.get(&name_key("IMAGE-542.JPG")), Some(&542));
        assert_eq!(name_key("É.png"), name_key("e\u{301}.PNG"));
        assert_eq!(buckets.len(), 1000);
    }

    #[test]
    fn repeated_filenames_in_distinct_directories_have_distinct_buckets(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let mut context = Context::open(directory.path().join("catalog.icatalog"))?;
        dispatch(&mut context, "init", &Params::new())?;
        for number in 0..256 {
            let path = directory.path().join(number.to_string()).join("image.jpg");
            context.catalog().connection().execute(
                "INSERT INTO asset (uid, path, name) VALUES (?1, ?2, 'image.jpg')",
                rusqlite::params![
                    format!("asset-{number}"),
                    path.to_str().ok_or("non-UTF-8 test path")?
                ],
            )?;
        }
        let index = alias_index(&context)?;
        assert_eq!(index.len(), 256);
        assert!(index.values().all(|entries| entries.len() == 1));
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn missing_original_alias_with_non_utf8_canonical_parent_is_indexed(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::ffi::OsStringExt;
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir()?;
        let real = directory
            .path()
            .join(std::ffi::OsString::from_vec(vec![b'd', 0xff]));
        std::fs::create_dir(&real)?;
        let alias = directory.path().join("alias");
        symlink(&real, &alias)?;
        let mut context = Context::open(directory.path().join("catalog.icatalog"))?;
        dispatch(&mut context, "init", &Params::new())?;
        let recorded = alias.join("missing.jpg");
        context.catalog().connection().execute(
            "INSERT INTO asset (uid, path, name) VALUES ('first', ?1, 'missing.jpg')",
            [recorded.to_str().ok_or("non-UTF-8 test alias")?],
        )?;
        let aliases = alias_index(&context)?;
        assert!(super::another_asset_resolves_to(
            &context,
            -1,
            &real.join("missing.jpg"),
            &aliases,
        )?);
        Ok(())
    }
}
