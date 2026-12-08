//! Coordinated filesystem and SQLite changes for imported folders.
mod disk;
mod plan;

use super::{is_initialised, require_catalogue};
use crate::{Command, Context, EngineError, Outcome, ParamSpec, Params, Result};
use disk::{Directory, Entry, Identity};
use plan::{Changes, Paths, Request};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

const MAX_CHANGES: u32 = 4096;
const JOURNAL_LIMIT: u64 = 32 * 1024 * 1024;
const JOURNAL_SUFFIX: &str = ".media-operation.json";
const LOCK_SUFFIX: &str = ".media-operation.lock";

pub(crate) struct ManageFolders;

impl Command for ManageFolders {
    fn id(&self) -> &'static str {
        "folder"
    }
    fn label(&self) -> &'static str {
        "List or manage folders and originals"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "action",
                required: true,
                positional: true,
                doc: "list, create, rename, move, pending, recover or cancel",
            },
            ParamSpec {
                name: "id",
                required: false,
                positional: false,
                doc: "folder ID for rename",
            },
            ParamSpec {
                name: "parent",
                required: false,
                positional: false,
                doc: "destination folder ID for create or move",
            },
            ParamSpec {
                name: "name",
                required: false,
                positional: false,
                doc: "new folder name for create or rename",
            },
            ParamSpec {
                name: "assets",
                required: false,
                positional: false,
                doc: "comma-separated asset IDs for move",
            },
            ParamSpec {
                name: "uids",
                required: false,
                positional: false,
                doc: "expected UIDs in the same order as asset IDs",
            },
            ParamSpec {
                name: "operation",
                required: false,
                positional: false,
                doc: "reviewed operation ID from folder pending (required for recover and cancel)",
            },
            ParamSpec {
                name: "expected-generation",
                required: false,
                positional: false,
                doc: "catalogue generation when the folder was selected",
            },
            ParamSpec {
                name: "expected-path",
                required: false,
                positional: false,
                doc: "expected source-relative folder path",
            },
            ParamSpec {
                name: "expected-root",
                required: false,
                positional: false,
                doc: "expected recorded absolute source root",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }

    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        let catalogue = require_catalogue(ctx)?;
        let action = params.require("action")?;
        let allowed: &[&str] =
            match action {
                "list" | "pending" => &[],
                "recover" | "cancel" => &["operation"],
                "create" => &[
                    "parent",
                    "name",
                    "expected-path",
                    "expected-root",
                    "expected-generation",
                ],
                "rename" => &[
                    "id",
                    "name",
                    "expected-path",
                    "expected-root",
                    "expected-generation",
                ],
                "move" => &[
                    "parent",
                    "assets",
                    "uids",
                    "expected-path",
                    "expected-root",
                    "expected-generation",
                ],
                _ => return Err(bad(
                    "folder action must be list, create, rename, move, pending, recover or cancel",
                )),
            };
        for spec in self.params().iter().filter(|spec| !spec.positional) {
            if params.get(spec.name).is_some() && !allowed.contains(&spec.name) {
                return Err(bad(format!(
                    "--{} is not accepted by folder {action}",
                    spec.name
                )));
            }
        }
        if action == "pending" {
            let rows = match read_journal(ctx, &catalogue.id)? {
                Some((journal, operation)) => journal
                    .changes
                    .entries
                    .iter()
                    .map(|paths| {
                        vec![
                            paths
                                .from
                                .as_ref()
                                .map(|from| journal.root.recorded.join(from).display().to_string())
                                .unwrap_or_default(),
                            journal.root.recorded.join(&paths.to).display().to_string(),
                            operation.clone(),
                        ]
                    })
                    .collect(),
                None => vec![],
            };
            return Ok(table(["from", "to", "operation"], rows));
        }
        if ctx.catalog().schema_version()? < 4 {
            return Err(EngineError::Unsupported(
                "folder management requires catalogue schema 4 or later".into(),
            ));
        }
        if action == "list" {
            let rows = ctx
                .catalog()
                .all_folders()?
                .into_iter()
                .filter_map(|folder| {
                    Some(vec![
                        folder.id.to_string(),
                        folder.source_id?.to_string(),
                        folder.path?,
                        folder.name,
                        folder
                            .parent_id
                            .map(|id| id.to_string())
                            .unwrap_or_default(),
                    ])
                })
                .collect();
            return Ok(table(["id", "source", "path", "name", "parent"], rows));
        }

        require_writable(ctx)?;
        if ctx.catalog().connection().is_autocommit() {
            return Err(EngineError::Unsupported(
                "use the command dispatcher for file operations".into(),
            ));
        }
        // The Context may predate a snapshot staged by a concurrent sync.
        // Recheck under the SQLite writer reservation before making changes.
        ctx.require_no_pending_sync_snapshot(&catalogue.id)?;
        let current = read_journal(ctx, &catalogue.id)?;
        let recovering = matches!(action, "recover" | "cancel");
        let mut journal = if recovering {
            let expected = params
                .get("operation")
                .ok_or_else(|| bad("pass --operation with the ID from folder pending"))?;
            let (journal, operation) = current.ok_or_else(|| bad("no pending file operation"))?;
            if expected != operation {
                return Err(bad(
                    "the reviewed file operation has changed; inspect folder pending again",
                ));
            }
            journal
        } else {
            if current.is_some() {
                return Err(recovery_required());
            }
            if params
                .get("expected-generation")
                .is_some_and(|value| value != catalogue.generation.to_string())
            {
                return Err(bad("selected folder changed; select it again"));
            }
            let request = request(action, params)?;
            let folder = ctx
                .catalog()
                .folder(request.folder_id())?
                .ok_or_else(|| bad("selected folder no longer exists"))?;
            if params
                .get("expected-path")
                .is_some_and(|path| Some(path) != folder.path.as_deref())
            {
                return Err(bad("selected folder changed; select it again"));
            }
            let source = folder
                .source_id
                .ok_or_else(|| bad("select a folder inside an imported source"))?;
            let root = Root::open(ctx, source)?;
            if params
                .get("expected-root")
                .is_some_and(|expected| Path::new(expected) != root.recorded)
            {
                return Err(bad("the source was relinked; select the destination again"));
            }
            let journal = prepare(ctx, catalogue.id, root, request)?;
            write_journal(ctx, &journal, false)?;
            journal
        };
        let live_root = Root::open(ctx, journal.root.source)?;
        if live_root != journal.root {
            return Err(bad(
                "source root has changed since the file operation was recorded",
            ));
        }
        let applied = recovering && journal.changes.applied(ctx, journal.root.source)?;
        if recovering
            && !applied
            && plan::build(ctx, &journal.root, &journal.request)? != journal.changes
        {
            return Err(bad(
                "catalogue paths changed since the file operation was recorded",
            ));
        }
        // Inspect the entire batch before touching disk again. A collision or
        // unexpected identity in a later entry must not trigger another move.
        let boundaries = Boundaries::read(ctx)?;
        if action == "cancel" {
            if applied {
                return Err(bad(
                    "catalogue changes are already committed; run folder recover --operation with the reviewed ID",
                ));
            }
            for (paths, record) in journal.changes.entries.iter().zip(&journal.entries) {
                let pair = journal.root.resolve(&boundaries, paths)?;
                if !pair.can_cancel(record)? {
                    return Err(ambiguous(paths));
                }
            }
            return Ok(Outcome::text("Cleared pending file operation"));
        }
        for (paths, record) in journal.changes.entries.iter().zip(&journal.entries) {
            let pair = journal.root.resolve(&boundaries, paths)?;
            let complete = pair.inspect_pending(paths, record)?;
            if applied && !complete {
                return Err(ambiguous(paths));
            }
            if recovering {
                pair.verify(paths, record, complete)?;
            }
        }
        if !applied {
            journal.changes.apply(ctx, journal.root.source)?;
        }
        for index in 0..journal.changes.entries.len() {
            let paths = journal
                .changes
                .entries
                .get(index)
                .ok_or_else(|| bad("missing journal paths"))?;
            let pair = journal.root.resolve(&boundaries, paths)?;
            let record = journal
                .entries
                .get(index)
                .ok_or_else(|| bad("missing journal entry"))?;
            let complete = pair.inspect_pending(paths, record)?;
            if applied && !complete {
                return Err(ambiguous(paths));
            }
            if !complete {
                if let Some((from, name)) = &pair.from {
                    from.rename(name, &pair.to, &pair.name)
                        .map_err(|err| io_at(&paths.to, err))?;
                    if !pair.inspect_pending(paths, record)? {
                        return Err(ambiguous(paths));
                    }
                } else {
                    pair.to
                        .create(&pair.name)
                        .map_err(|err| io_at(&paths.to, err))?;
                    let entry = pair
                        .to
                        .entry(&pair.name)?
                        .filter(|entry| entry.directory)
                        .ok_or_else(|| ambiguous(paths))?;
                    let record = journal
                        .entries
                        .get_mut(index)
                        .ok_or_else(|| bad("missing journal entry"))?;
                    record.entry = Some(entry.id);
                    pair.to.sync()?;
                    write_journal(ctx, &journal, true)?;
                }
            }
            // Repeat on recovery, including after an interruption during a flush.
            pair.sync()?;
        }
        Ok(Outcome::text(match journal.request {
            Request::Create { .. } => "Created subfolder on disk",
            Request::Rename { .. } => "Renamed subfolder on disk",
            Request::Move { .. } => "Moved originals on disk",
        }))
    }
}

pub(crate) fn writes_media(id: &str, params: &Params) -> bool {
    id == "folder"
        && matches!(
            params.get("action"),
            Some("create" | "rename" | "move" | "recover" | "cancel")
        )
}

pub(crate) fn changes_media_paths(id: &str, params: &Params) -> bool {
    matches!(id, "import" | "update" | "refresh")
        || (id == "source"
            && (params.get("action") == Some("rename") || params.get("confirm").is_some()))
}

pub(crate) fn require_writable(ctx: &Context) -> Result<()> {
    if ctx.media_read_only() {
        return Err(EngineError::Unsupported(
            "originals are protected for this session".into(),
        ));
    }
    if ctx.is_read_only() || ctx.migrations_deferred() || ctx.catalog().is_replica()? {
        return Err(EngineError::Unsupported(
            "file operations require an editable standalone or server catalogue".into(),
        ));
    }
    Ok(())
}

fn bad(message: impl Into<String>) -> EngineError {
    EngineError::BadParam(message.into())
}

pub(crate) fn recovery_required() -> EngineError {
    EngineError::Unsupported(
        "a file operation is pending; inspect folder pending and pass its ID to folder recover --operation".into(),
    )
}

fn table<const N: usize>(columns: [&str; N], rows: Vec<Vec<String>>) -> Outcome {
    Outcome::table(columns.map(str::to_owned).to_vec(), rows)
}

fn request(action: &str, params: &Params) -> Result<Request> {
    let id = |key| {
        params
            .get_i64(key)?
            .filter(|id| *id > 0)
            .ok_or_else(|| bad(format!("{key} must be a positive folder ID")))
    };
    match action {
        "create" => Ok(Request::Create {
            parent: id("parent")?,
            name: params.require("name")?.into(),
        }),
        "rename" => Ok(Request::Rename {
            folder: id("id")?,
            name: params.require("name")?.into(),
        }),
        "move" => {
            let value = params.require("assets")?;
            if value.len() > MAX_CHANGES as usize * 21 {
                return Err(bad("asset selection exceeds the file operation limit"));
            }
            let uids = params.get("uids");
            if uids.is_some_and(|uids| uids.len() > MAX_CHANGES as usize * 128) {
                return Err(bad("expected UIDs exceed the file operation limit"));
            }
            let mut uids = uids.map(|uids| uids.split(','));
            let mut seen = HashSet::new();
            let mut assets = Vec::new();
            for value in value.split(',') {
                let id = value
                    .parse::<i64>()
                    .ok()
                    .filter(|id| *id > 0)
                    .ok_or_else(|| bad("expected comma-separated positive asset IDs"))?;
                let uid = uids
                    .as_mut()
                    .map(|uids| {
                        uids.next()
                            .filter(|uid| !uid.is_empty() && uid.len() <= 128)
                            .map(str::to_owned)
                            .ok_or_else(|| bad("expected one UID per asset ID"))
                    })
                    .transpose()?;
                if !seen.insert(id) || assets.len() >= MAX_CHANGES as usize {
                    return Err(bad(
                        "asset selection has duplicate IDs or exceeds the file operation limit",
                    ));
                }
                assets.push((id, uid));
            }
            if uids.is_some_and(|mut uids| uids.next().is_some()) {
                return Err(bad("expected one UID per asset ID"));
            }
            Ok(Request::Move {
                parent: id("parent")?,
                assets,
            })
        }
        _ => Err(bad("unknown file action")),
    }
}

fn validate_name(name: &str) -> Result<()> {
    let dos = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(dos.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            dos.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
    if name.is_empty()
        || name.len() > 255
        || name.ends_with(['.', ' '])
        || reserved
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:<>\u{22}|?*".contains(c))
    {
        return Err(bad(format!("invalid file or folder name: {name:?}")));
    }
    Ok(())
}

fn relative(path: &str) -> Result<()> {
    if path.len() > 8192
        || (!path.is_empty() && path.split('/').any(|part| validate_name(part).is_err()))
    {
        return Err(bad("invalid source-relative folder path"));
    }
    Ok(())
}

fn text_path(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| bad("file operation requires UTF-8 media paths"))
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Root {
    source: i64,
    recorded: PathBuf,
    real: PathBuf,
    identity: Identity,
}

impl Root {
    fn open(ctx: &Context, source: i64) -> Result<Self> {
        let recorded = PathBuf::from(
            ctx.catalog()
                .source(source)?
                .and_then(|source| source.last_mount_path)
                .ok_or_else(|| bad("source has no mounted path"))?,
        );
        if !recorded.is_absolute()
            || recorded
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        {
            return Err(bad("invalid source root path"));
        }
        let metadata = fs::symlink_metadata(&recorded).map_err(|err| io_at(&recorded, err))?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(bad(
                "source root must be a real directory; relink the source to its mounted path",
            ));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(bad(
                    "source root is a reparse point; relink the source to its mounted path",
                ));
            }
        }
        let real = fs::canonicalize(&recorded).map_err(|err| io_at(&recorded, err))?;
        let identity = Directory::open(&real)?.identity()?;
        Ok(Self {
            source,
            recorded,
            real,
            identity,
        })
    }

    fn resolve(&self, boundaries: &Boundaries, paths: &Paths) -> Result<Pair> {
        let locate = |path: &Path| {
            validate_entry_path(path)?;
            let parent = path
                .parent()
                .ok_or_else(|| bad("entry requires a parent directory"))?;
            let name = path
                .file_name()
                .ok_or_else(|| bad("entry requires a filename"))?;
            let actual = self.real.join(path);
            let stored = self.recorded.join(path);
            let canonical = match fs::canonicalize(&actual) {
                Ok(path) => path,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    fs::canonicalize(self.real.join(parent))?.join(name)
                }
                Err(error) => return Err(io_at(&actual, error)),
            };
            if !canonical.starts_with(&self.real)
                || boundaries.catalogue_paths.iter().any(|path| {
                    protected_prefix(path, &canonical) || protected_prefix(path, &actual)
                })
                || [&canonical, &actual].iter().any(|entry| {
                    protected_prefix(&boundaries.preview_dir, entry)
                        || protected_prefix(entry, &boundaries.preview_dir)
                })
                || (boundaries.external_previews
                    && protects_possible_preview_store(&self.real, &actual)?)
                || boundaries.roots.iter().any(|(id, raw, real)| {
                    *id != self.source
                        && (overlap(raw, &self.recorded, &stored)
                            || real.as_ref().is_some_and(|root| {
                                overlap(root, &self.real, &canonical)
                                    || overlap(root, &self.real, &actual)
                            }))
                })
            {
                return Err(bad(format!(
                    "entry crosses a source or catalogue boundary: {}",
                    actual.display()
                )));
            }
            let root_dir = Directory::open(&self.real)?;
            let dir = root_dir.below(parent).map_err(|err| io_at(&actual, err))?;
            if root_dir.identity()? != self.identity
                || dir.identity()?.device != self.identity.device
            {
                return Err(bad(format!(
                    "entry is outside the mounted source filesystem: {}",
                    actual.display()
                )));
            }
            Ok((dir, name.to_owned()))
        };
        let (to, name) = locate(&paths.to)?;
        let from = paths.from.as_deref().map(locate).transpose()?;
        Ok(Pair { from, to, name })
    }
}

struct Boundaries {
    catalogue_paths: Vec<PathBuf>,
    preview_dir: PathBuf,
    external_previews: bool,
    roots: Vec<(i64, PathBuf, Option<PathBuf>)>,
}

impl Boundaries {
    fn read(ctx: &Context) -> Result<Self> {
        let catalogue = fs::canonicalize(ctx.path())?;
        let preview_dir = catalogue
            .parent()
            .ok_or_else(|| bad("catalogue has no parent directory"))?
            .join("previews");
        let mut catalogue_paths = vec![catalogue.clone()];
        for suffix in [
            JOURNAL_SUFFIX,
            LOCK_SUFFIX,
            "-journal",
            "-shm",
            "-wal",
            ".sync-state.sqlite",
            ".sync.toml",
            ".sync-url",
        ] {
            let mut path = catalogue.as_os_str().to_owned();
            path.push(suffix);
            catalogue_paths.push(PathBuf::from(path));
        }
        // Check recorded and canonical spelling for overlapping source roots.
        let roots = ctx
            .catalog()
            .all_sources()?
            .into_iter()
            .filter_map(|row| {
                let recorded = PathBuf::from(row.last_mount_path?);
                let resolved = fs::canonicalize(&recorded).ok();
                Some((row.id, recorded, resolved))
            })
            .collect();
        Ok(Self {
            catalogue_paths,
            preview_dir,
            external_previews: ctx.catalog().preview_mode()? == "external",
            roots,
        })
    }
}

// A catalogue opened through a symlink can have a preview store beside that
// symlink. Its location is not recorded, so preserve any possible store.
fn protects_possible_preview_store(root: &Path, path: &Path) -> Result<bool> {
    let is_preview = |name: &std::ffi::OsStr| {
        name.to_str()
            .is_some_and(|name| caseless::canonical_caseless_match_str(name, "previews"))
    };
    path.strip_prefix(root)
        .map_err(|_| bad("entry is outside the source"))?;
    if path.components().any(|part| is_preview(part.as_os_str())) {
        return Ok(true);
    }
    let mut pending = vec![path.to_path_buf()];
    let mut visited = 0usize;
    while let Some(directory) = pending.pop() {
        let metadata = match fs::symlink_metadata(&directory) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_at(&directory, error)),
        };
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            continue;
        }
        for entry in fs::read_dir(&directory).map_err(|error| io_at(&directory, error))? {
            let entry = entry.map_err(|error| io_at(&directory, error))?;
            visited += 1;
            if visited > 100_000 {
                return Err(bad(
                    "folder contains too many entries to check for external previews",
                ));
            }
            if is_preview(&entry.file_name()) && entry.file_type()?.is_dir() {
                return Ok(true);
            }
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Ok(false)
}

fn protected_prefix(path: &Path, prefix: &Path) -> bool {
    let mut parts = path.components();
    prefix.components().all(|part| {
        parts.next().is_some_and(|candidate| {
            candidate == part
                || match (candidate.as_os_str().to_str(), part.as_os_str().to_str()) {
                    (Some(a), Some(b)) => caseless::canonical_caseless_match_str(a, b),
                    _ => false,
                }
        })
    })
}

fn overlap(other: &Path, source: &Path, entry: &Path) -> bool {
    // Moving within an inner source is fine. An outer source may not move an
    // inner source, an ancestor of it, or assets below it.
    other == source
        || (other.starts_with(source) && (other.starts_with(entry) || entry.starts_with(other)))
}

fn validate_entry_path(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() || text_path(path)?.len() > 8192 {
        return Err(bad("invalid operation path"));
    }
    for part in path.components() {
        let Component::Normal(part) = part else {
            return Err(bad("operation path must stay inside its source"));
        };
        validate_name(
            part.to_str()
                .ok_or_else(|| bad("operation path is not UTF-8"))?,
        )?;
    }
    Ok(())
}

fn io_at(path: &Path, error: io::Error) -> EngineError {
    EngineError::Io(io::Error::new(
        error.kind(),
        format!("{}: {error}", path.display()),
    ))
}

fn ambiguous(paths: &Paths) -> EngineError {
    let from = paths
        .from
        .as_deref()
        .map_or_else(|| "(new folder)".into(), |from| from.display().to_string());
    bad(format!(
        "file operation is ambiguous: {from} → {}; inspect both locations with folder pending",
        paths.to.display()
    ))
}

struct Pair {
    from: Option<(Directory, std::ffi::OsString)>,
    to: Directory,
    name: std::ffi::OsString,
}

#[derive(Debug, Serialize, Deserialize)]
struct RecordedEntry {
    from_parent: Option<Identity>,
    to_parent: Identity,
    entry: Option<Identity>,
}

impl Pair {
    fn inspect_new(&self, paths: &Paths) -> Result<RecordedEntry> {
        if self
            .to
            .entry(&self.name)
            .map_err(|error| io_at(&paths.to, error))?
            .is_some()
        {
            return Err(bad(format!(
                "destination already exists: {}",
                paths.to.display()
            )));
        }
        let (from_parent, entry) = if let Some((from, name)) = &self.from {
            let entry = from
                .entry(name)?
                .filter(|entry| {
                    entry.directory == paths.directory
                        && from
                            .identity()
                            .is_ok_and(|parent| parent.device == entry.id.device)
                })
                .ok_or_else(|| {
                    bad("original is missing, changed type, or is on another filesystem")
                })?;
            (Some(from.identity()?), Some(entry.id))
        } else {
            (None, None)
        };
        Ok(RecordedEntry {
            from_parent,
            to_parent: self.to.identity()?,
            entry,
        })
    }

    fn inspect_pending(&self, paths: &Paths, recorded: &RecordedEntry) -> Result<bool> {
        if self.to.identity()? != recorded.to_parent {
            return Err(ambiguous(paths));
        }
        let dest = self
            .to
            .entry(&self.name)
            .map_err(|error| io_at(&paths.to, error))?;
        let expected = recorded.entry.map(|id| Entry {
            id,
            directory: paths.directory,
        });
        if let Some((from, name)) = &self.from {
            if Some(from.identity()?) != recorded.from_parent || expected.is_none() {
                return Err(ambiguous(paths));
            }
            let source = from.entry(name)?;
            if source == expected && dest.is_none() {
                return Ok(false);
            }
            if source.is_none() && dest == expected {
                return Ok(true);
            }
        } else if recorded.from_parent.is_none() {
            return match (expected, dest) {
                (None, None) => Ok(false),
                (Some(expected), Some(dest)) if expected == dest => Ok(true),
                _ => Err(ambiguous(paths)),
            };
        }
        Err(ambiguous(paths))
    }

    fn verify(&self, paths: &Paths, record: &RecordedEntry, complete: bool) -> Result<()> {
        if let Some(hash) = &paths.expected_hash {
            let id = record.entry.ok_or_else(|| ambiguous(paths))?;
            let (dir, name) = if complete {
                (&self.to, &self.name)
            } else {
                self.from
                    .as_ref()
                    .map(|(dir, name)| (dir, name))
                    .ok_or_else(|| ambiguous(paths))?
            };
            let path = if complete {
                &paths.to
            } else {
                paths.from.as_ref().unwrap_or(&paths.to)
            };
            dir.verify_file(name, id, hash)
                .map_err(|err| io_at(path, err))?;
        }
        Ok(())
    }

    fn can_cancel(&self, recorded: &RecordedEntry) -> Result<bool> {
        if self.to.identity()? != recorded.to_parent {
            return Ok(false);
        }
        if let Some((from, name)) = &self.from {
            return Ok(Some(from.identity()?) == recorded.from_parent
                && from
                    .entry(name)?
                    .is_some_and(|entry| Some(entry.id) == recorded.entry));
        }
        Ok(self.to.entry(&self.name)?.is_none())
    }

    fn sync(&self) -> Result<()> {
        if let Some((from, _)) = &self.from {
            from.sync()?;
        }
        self.to.sync()?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Journal {
    version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    operation: Option<String>,
    catalogue: String,
    root: Root,
    request: Request,
    changes: Changes,
    entries: Vec<RecordedEntry>,
}

fn prepare(ctx: &Context, catalogue: String, root: Root, request: Request) -> Result<Journal> {
    let changes = plan::build(ctx, &root, &request)?;
    let boundaries = Boundaries::read(ctx)?;
    let entries = changes
        .entries
        .iter()
        .map(|paths| {
            let pair = root.resolve(&boundaries, paths)?;
            let record = pair.inspect_new(paths)?;
            pair.verify(paths, &record, false)?;
            Ok(record)
        })
        .collect::<Result<_>>()?;
    let operation = ctx
        .catalog()
        .connection()
        .query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))
        .map_err(icatalog_catalog::CatalogError::from)?;
    Ok(Journal {
        version: 2,
        operation: Some(operation),
        catalogue,
        root,
        request,
        changes,
        entries,
    })
}

fn companion(ctx: &Context, suffix: &str) -> Result<Option<PathBuf>> {
    if ctx.path() == Path::new(":memory:") {
        return Ok(None);
    }
    let mut path = fs::canonicalize(ctx.path())?.into_os_string();
    path.push(suffix);
    Ok(Some(PathBuf::from(path)))
}

fn journal_path(ctx: &Context) -> Result<PathBuf> {
    companion(ctx, JOURNAL_SUFFIX)?
        .ok_or_else(|| bad("file operations require an on-disk catalogue"))
}

pub(crate) fn pending(ctx: &Context) -> Result<bool> {
    let Some(path) = companion(ctx, JOURNAL_SUFFIX)? else {
        return Ok(false);
    };
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn read_journal(ctx: &Context, catalogue: &str) -> Result<Option<(Journal, String)>> {
    let Some(path) = companion(ctx, JOURNAL_SUFFIX)? else {
        return Ok(None);
    };
    let file = match disk::companion_file(&path, false) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_at(&path, error)),
    };
    let mut bytes = Vec::new();
    (&file).take(JOURNAL_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > JOURNAL_LIMIT {
        return Err(bad("pending file operation journal exceeds the size limit"));
    }
    let journal: Journal = serde_json::from_slice(&bytes)
        .map_err(|err| bad(format!("cannot read pending file operation journal: {err}")))?;
    if journal.catalogue != catalogue
        || journal.entries.is_empty()
        || journal.entries.len() != journal.changes.entries.len()
        || journal.entries.len() > MAX_CHANGES as usize
        || journal
            .changes
            .folders
            .len()
            .saturating_add(journal.changes.assets.len())
            > MAX_CHANGES as usize
    {
        return Err(bad(
            "invalid pending file operation journal for this catalogue",
        ));
    }
    let operation = match (journal.version, journal.operation.as_deref()) {
        (1, None) => disk::legacy_operation_id(&file, &bytes)?,
        (2, Some(id)) if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {
            id.to_owned()
        }
        _ => return Err(bad("invalid pending file operation version or ID")),
    };
    Ok(Some((journal, operation)))
}

fn write_journal(ctx: &Context, journal: &Journal, replace: bool) -> Result<()> {
    let path = journal_path(ctx)?;
    let dir = path
        .parent()
        .ok_or_else(|| bad("file operation journal has no parent"))?;
    let bytes = serde_json::to_vec(journal)
        .map_err(|err| bad(format!("cannot encode file operation: {err}")))?;
    if bytes.len() as u64 > JOURNAL_LIMIT {
        return Err(bad("file operation exceeds the journal size limit"));
    }
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    if replace {
        file.persist(&path).map_err(|err| err.error)?;
    } else {
        file.persist_noclobber(&path).map_err(|err| err.error)?;
    }
    disk::sync_parent(&path)?;
    Ok(())
}

pub(crate) fn lock(ctx: &Context) -> Result<File> {
    ctx.ensure_replaceable_path()?;
    let path = companion(ctx, LOCK_SUFFIX)?
        .ok_or_else(|| bad("file operations require an on-disk catalogue"))?;
    let file = disk::companion_file(&path, true).map_err(|error| io_at(&path, error))?;
    file.try_lock().map_err(|err| {
        EngineError::Unsupported(format!("cannot reserve file operations: {err}"))
    })?;
    Ok(file)
}

pub(crate) fn finish(ctx: &Context) -> Result<()> {
    let path = journal_path(ctx)?;
    fs::remove_file(&path)
        .and_then(|()| disk::sync_parent(&path))
        .map_err(|err| {
            EngineError::Internal(format!(
                "file operation finished, but cleanup of {} failed: {err}",
                path.display()
            ))
        })
}

#[cfg(test)]
mod tests;
