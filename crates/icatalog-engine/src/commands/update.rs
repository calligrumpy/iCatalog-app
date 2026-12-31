use super::folders::{source_for, Folderizer};
use super::is_initialised;
use super::media_root::{MediaRoot, MediaRootIdentity};
use super::require_catalogue;
use super::scan::{
    ingest, note_skip, parse_recursive, preview_cache_directories, skip_rows, walk, CaseAliases,
    Ingested, SidecarExtensions, SkipReason,
};
use crate::{
    Command, Context, EngineError, Outcome, ParamSpec, Params, Result, ScanPhase, ScanProgress,
};
use icatalog_catalog::{Asset, AssetQuery, Source};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub(crate) struct Update;

struct Additions {
    directory: MediaRootIdentity,
    files: Vec<PathBuf>,
    sidecars: SidecarExtensions,
}

impl Command for Update {
    fn id(&self) -> &'static str {
        "update"
    }
    fn label(&self) -> &'static str {
        "Rescan folders for added, changed and missing files"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "path",
                required: false,
                positional: false,
                doc: "directory to rescan (default: every folder holding catalogued files, non-recursive)",
            },
            ParamSpec {
                name: "recursive",
                required: false,
                positional: false,
                doc: "recurse into subdirectories when --path is given (default true)",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx) && matches!(ctx.catalog().is_replica(), Ok(false))
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        require_catalogue(ctx)?;
        let recursive = parse_recursive(params.get("recursive"))?;
        let mut all = ctx.catalog().query_assets(&AssetQuery::default())?;
        // A legacy display spelling cannot choose a scan root, resolve a
        // source alias or establish that an original is missing.
        all.retain(|asset| super::media_root::original_path(asset).is_ok());
        let known_paths: HashSet<&Path> = all.iter().map(|asset| Path::new(&asset.path)).collect();
        let mut aliases = None;
        let sources = ctx.catalog().all_sources()?;
        let folders = ctx.catalog().all_folders()?;
        let folder_source: HashMap<i64, i64> = folders
            .iter()
            .filter_map(|f| f.source_id.map(|s| (f.id, s)))
            .collect();
        // A source whose root is not currently mounted is offline (an optical
        // disc, an unplugged drive, an unavailable share). Never scan it and
        // never mark its assets missing: an offline source is not data loss.
        let offline: HashSet<i64> = sources
            .iter()
            .filter(|s| {
                s.last_mount_path
                    .as_deref()
                    .map(|p| !Path::new(p).is_dir())
                    .unwrap_or(true)
            })
            .map(|s| s.id)
            .collect();
        let offline_asset = |a: &Asset| {
            a.folder_id
                .and_then(|f| folder_source.get(&f).copied())
                .map(|s| offline.contains(&s))
                .unwrap_or(false)
        };
        let offline_count =
            u64::try_from(all.iter().filter(|a| offline_asset(a)).count()).unwrap_or(u64::MAX);
        let explicit = match params.get("path") {
            Some(p) => {
                let root = super::folders::absolute_root(p)?;
                if !std::fs::metadata(&root)?.is_dir() {
                    return Err(EngineError::BadParam(format!("not a directory: {p}")));
                }
                Some(ExplicitScope::new(root, &sources)?)
            }
            None => None,
        };
        // (root, recursive) scan scopes. For aliases the guard uses the
        // recorded source path with any unverified suffix still present.
        let scopes: Vec<(PathBuf, bool)> = match &explicit {
            Some(scope) => vec![(scope.guard_path(&sources), recursive)],
            None => all
                .iter()
                .filter(|a| !offline_asset(a))
                .filter_map(|a| Path::new(&a.path).parent().map(Path::to_path_buf))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|d| (d, false))
                .collect(),
        };
        let mut source_roots = SourceRoots::default();
        let (mut scanned, mut added, mut changed, mut unchanged, mut skipped, mut errors) =
            (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
        let mut skips: Vec<(SkipReason, u64)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        // One folder chain per source root, created on demand.
        let mut folderizers: HashMap<i64, Folderizer> = HashMap::new();
        ctx.report_scan_progress(ScanProgress {
            phase: ScanPhase::Discovering,
            completed: 0,
            total: None,
        });
        let preview_directories = preview_cache_directories(ctx);
        let mut blocked = HashSet::new();
        let mut explicit_blocked = false;
        let mut validated_sources = HashSet::new();
        // Refresh every known asset before comparing new files with the
        // catalogue's content hashes. A copy in one directory may match the
        // old or new bytes of an edited original in a later directory.
        let mut work: VecDeque<_> = scopes
            .iter()
            .map(|(root, recursive)| (root.as_path(), *recursive, None::<Additions>))
            .collect();
        while let Some((root, recursive, additions)) = work.pop_front() {
            ctx.check_cancelled()?;
            let walk_root = explicit.as_ref().map_or(root, |scope| &scope.real);
            let (media, files, sidecars, discovering) = if let Some(pending) = additions {
                // Reopen only the current directory. Holding one descriptor
                // per directory until the last refresh can exhaust handles.
                let media = MediaRoot::open(std::fs::canonicalize(walk_root)?)?;
                if media.identity()? != pending.directory {
                    return Err(EngineError::Unsupported(
                        "scan directory changed during update".into(),
                    ));
                }
                (media, pending.files, pending.sidecars, false)
            } else {
                if let Some(source) = source_for(&sources, root) {
                    if let Some(scope) = &explicit {
                        scope.validate_source(source, &mut validated_sources)?;
                    }
                    // A previously catalogued parent is a scan root in default
                    // mode. The walk's entry checks alone cannot vet that root.
                    let checked = source_roots
                        .access(
                            source,
                            root,
                            explicit.as_ref().and_then(|s| s.source_identity(source)),
                        )
                        .and_then(|(mounted, relative)| mounted.check_directory(relative));
                    if let Err(error) = checked {
                        errors += 1;
                        if error.kind() != ErrorKind::NotFound {
                            explicit_blocked = explicit.is_some();
                            blocked.insert(root);
                        }
                        continue;
                    }
                }
                if explicit.is_some() && std::fs::canonicalize(root)? != walk_root {
                    return Err(EngineError::Unsupported(
                        "selected directory changed during update".into(),
                    ));
                }
                let Ok(media) = std::fs::canonicalize(walk_root).and_then(MediaRoot::open) else {
                    errors += 1;
                    continue;
                };
                let w = walk(walk_root, &media, recursive, ctx, &preview_directories)?;
                errors += w.errors;
                (media, w.files, w.sidecars, true)
            };
            let mut new_files = Vec::new();
            for path in files {
                ctx.check_cancelled()?;
                let mut logical = match &explicit {
                    Some(scope) => scope.catalogue_path(&path, &known_paths),
                    None => Cow::Borrowed(path.as_path()),
                };
                let mut alias = None;
                if discovering
                    && !known_paths.contains(logical.as_ref())
                    && super::scan::has_image_ext(&logical)
                {
                    let index = match &aliases {
                        Some(index) => index,
                        None => {
                            let mut index = CaseAliases::default();
                            for asset in &all {
                                ctx.check_cancelled()?;
                                index.record(&asset.path);
                            }
                            aliases.insert(index)
                        }
                    };
                    alias = index.lookup(&logical)?;
                    if let (None, Some(scope)) = (alias, &explicit) {
                        if let Some((candidate, old)) = scope.recorded_alias(&path, index)? {
                            logical = Cow::Owned(candidate);
                            alias = Some(old);
                        }
                    }
                    let Some(old) = alias else {
                        new_files.push(path);
                        continue;
                    };
                    seen.insert(old.to_owned());
                }
                let f = logical.as_ref();
                if f.to_str().is_none() {
                    // Older imports could store this lossy spelling. Keep it
                    // out of the missing set even though we cannot refresh it.
                    seen.insert(f.to_string_lossy().into_owned());
                    scanned += 1;
                    skipped += 1;
                    note_skip(&mut skips, SkipReason::NonUtf8Path);
                    ctx.report_scan_progress(ScanProgress {
                        phase: ScanPhase::Processing,
                        completed: scanned,
                        total: None,
                    });
                    continue;
                }
                seen.insert(f.to_string_lossy().into_owned());
                scanned += 1;
                let mut folder_id = None;
                let confined = if let Some(src) = source_for(&sources, f) {
                    if let Some(scope) = &explicit {
                        scope.validate_source(src, &mut validated_sources)?;
                    }
                    let access = source_roots.access(
                        src,
                        f,
                        explicit.as_ref().and_then(|s| s.source_identity(src)),
                    );
                    if let std::collections::hash_map::Entry::Vacant(e) = folderizers.entry(src.id)
                    {
                        if let Some(fz) = Folderizer::for_source(ctx, src)? {
                            e.insert(fz);
                        }
                    }
                    if let Some(fz) = folderizers.get_mut(&src.id) {
                        folder_id = fz.folder_for(ctx, f)?;
                    }
                    access
                } else {
                    // Even an unassigned file must be opened beneath the
                    // directory we walked, using its discovered spelling.
                    path.strip_prefix(walk_root)
                        .map(|relative| (&media, relative))
                        .map_err(std::io::Error::other)
                };
                let result = match confined {
                    Ok(confined) => ingest(ctx, f, alias, true, folder_id, confined, sidecars),
                    Err(_) => Ok(Ingested::Failed),
                };
                match result {
                    Ok(Ingested::Added { errors: e }) => {
                        added += 1;
                        errors += e;
                    }
                    Ok(Ingested::Changed { errors: e }) => {
                        changed += 1;
                        errors += e;
                    }
                    Ok(Ingested::Unchanged { errors: e }) => {
                        unchanged += 1;
                        errors += e;
                    }
                    Ok(Ingested::Duplicate) => unchanged += 1,
                    Ok(Ingested::Skipped(s)) => {
                        skipped += 1;
                        note_skip(&mut skips, s);
                    }
                    Ok(Ingested::Failed) => errors += 1,
                    // A catalogue write may already have changed this asset.
                    // Propagate it so dispatch rolls back the whole rescan.
                    Err(error) => return Err(error),
                }
                ctx.report_scan_progress(ScanProgress {
                    phase: ScanPhase::Processing,
                    completed: scanned,
                    total: None,
                });
            }
            if !media.still_at(walk_root)? {
                return Err(EngineError::Unsupported(
                    "scan directory changed during update".into(),
                ));
            }
            if !new_files.is_empty() {
                work.push_back((
                    root,
                    false,
                    Some(Additions {
                        directory: media.identity()?,
                        files: new_files,
                        sidecars,
                    }),
                ));
            }
        }
        // Missing: catalogued files in scope that were not walked and are gone
        // from disk. Assets of an offline source are never considered missing.
        let mut missing = 0u64;
        let total_known = u64::try_from(all.len()).unwrap_or(u64::MAX);
        ctx.report_scan_progress(ScanProgress {
            phase: ScanPhase::CheckingMissing,
            completed: 0,
            total: Some(total_known),
        });
        let mut checked = 0u64;
        for a in &all {
            ctx.check_cancelled()?;
            checked = checked.saturating_add(1);
            ctx.report_scan_progress(ScanProgress {
                phase: ScanPhase::CheckingMissing,
                completed: checked,
                total: Some(total_known),
            });
            if offline_asset(a) {
                continue;
            }
            let p = Path::new(&a.path);
            let in_scope = explicit
                .as_ref()
                .is_none_or(|scope| !explicit_blocked && scope.contains(p, recursive));
            if !in_scope || seen.contains(&a.path) || p.ancestors().any(|p| blocked.contains(p)) {
                continue;
            }
            let probe = match source_for(&sources, p) {
                Some(source) => {
                    if let Some(scope) = &explicit {
                        scope.validate_source(source, &mut validated_sources)?;
                    }
                    source_roots
                        .access(
                            source,
                            p,
                            explicit.as_ref().and_then(|s| s.source_identity(source)),
                        )
                        .and_then(|(root, relative)| root.open_file(relative).map(drop))
                }
                None => std::fs::symlink_metadata(p).map(drop),
            };
            match probe {
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    missing += 1;
                    if !a.missing {
                        ctx.catalog().set_asset_missing(a.id, true)?;
                    }
                }
                Err(_) => errors += 1,
                Ok(_) => {}
            }
        }
        ctx.check_cancelled()?;
        source_roots.verify()?;
        let mut rows: Vec<Vec<String>> = [
            ("scanned", scanned),
            ("added", added),
            ("changed", changed),
            ("unchanged", unchanged),
            ("skipped", skipped),
            ("missing", missing),
            ("offline", offline_count),
            ("errors", errors),
        ]
        .iter()
        .map(|(k, v)| vec![(*k).to_string(), v.to_string()])
        .collect();
        rows.extend(skip_rows(&skips));
        Ok(Outcome::table(vec!["metric".into(), "value".into()], rows))
    }
}

struct ExplicitScope<'a> {
    requested: PathBuf,
    real: PathBuf,
    mounts: Vec<(&'a Path, PathBuf, Option<MediaRootIdentity>)>,
}

impl<'a> ExplicitScope<'a> {
    fn new(requested: PathBuf, sources: &'a [Source]) -> std::io::Result<Self> {
        let real = std::fs::canonicalize(&requested)?;
        let mounts = sources
            .iter()
            .filter_map(|source| {
                let mount = Path::new(source.last_mount_path.as_deref()?);
                if !mount.is_absolute() {
                    return None;
                }
                let canonical = std::fs::canonicalize(mount).ok()?;
                let identity = MediaRoot::open(canonical.clone())
                    .and_then(|root| root.identity())
                    .ok();
                Some((mount, canonical, identity))
            })
            .collect();
        Ok(Self {
            requested,
            real,
            mounts,
        })
    }

    fn validate_source(&self, source: &Source, validated: &mut HashSet<i64>) -> Result<()> {
        if validated.contains(&source.id) {
            return Ok(());
        }
        let Some(mount) = source.last_mount_path.as_deref().map(Path::new) else {
            return Ok(());
        };
        if let Some((_, _, expected)) = self.mounts.iter().find(|(path, _, _)| *path == mount) {
            if !expected
                .as_ref()
                .is_some_and(|identity| identity.still_at(mount).unwrap_or(false))
            {
                return Err(EngineError::Unsupported(format!(
                    "source root changed during update: {}",
                    mount.display()
                )));
            }
            validated.insert(source.id);
        }
        Ok(())
    }

    fn source_identity(&self, source: &Source) -> Option<&MediaRootIdentity> {
        let mount = Path::new(source.last_mount_path.as_deref()?);
        self.mounts
            .iter()
            .find(|(path, _, _)| *path == mount)
            .and_then(|(_, _, identity)| identity.as_ref())
    }

    fn guard_path(&self, sources: &[Source]) -> PathBuf {
        if source_for(sources, &self.requested).is_none() {
            // Find the first source boundary along an alternate spelling.
            // Resolving the full path first could hide a nested symlink.
            let ancestors: Vec<_> = self.requested.ancestors().collect();
            for ancestor in ancestors.into_iter().rev() {
                if let Ok(real) = std::fs::canonicalize(ancestor) {
                    if let Some(recorded) = self.recorded_path(&real) {
                        if let Ok(suffix) = self.requested.strip_prefix(ancestor) {
                            return recorded.join(suffix);
                        }
                    }
                }
            }
        }
        self.requested.clone()
    }

    fn recorded_path(&self, path: &Path) -> Option<PathBuf> {
        self.mounts
            .iter()
            .filter_map(|(mount, real, _)| {
                let relative = path.strip_prefix(real).ok()?;
                Some((mount, real, relative))
            })
            .max_by_key(|(mount, real, _)| {
                (real.as_os_str().len(), self.requested.starts_with(mount))
            })
            .map(|(mount, _, relative)| mount.join(relative))
    }

    // As for an exact match, prefer an existing row on the most specific
    // recorded mount over a new path under a different source spelling.
    fn recorded_alias<'b>(
        &self,
        path: &Path,
        aliases: &'b CaseAliases,
    ) -> Result<Option<(PathBuf, &'b str)>> {
        let mut found = None;
        let mut specificity = 0;
        for (mount, real, _) in &self.mounts {
            if real.as_os_str().len() > specificity {
                if let Ok(relative) = path.strip_prefix(real) {
                    let candidate = mount.join(relative);
                    if let Some(old) = aliases.lookup(&candidate)? {
                        found = Some((candidate, old));
                        specificity = real.as_os_str().len();
                    }
                }
            }
        }
        Ok(found)
    }

    fn catalogue_path<'b>(&self, path: &'b Path, known: &HashSet<&Path>) -> Cow<'b, Path> {
        let Ok(relative) = path.strip_prefix(&self.real) else {
            return Cow::Borrowed(path);
        };
        let provided = self.requested.join(relative);
        if known.contains(provided.as_path()) {
            return Cow::Owned(provided);
        }
        // Multiple overlapping source roots can name the same file. Prefer
        // the most specific source that already owns a recorded path.
        if let Some(existing) = self
            .mounts
            .iter()
            .filter_map(|(mount, real, _)| {
                let relative = path.strip_prefix(real).ok()?;
                let candidate = mount.join(relative);
                known
                    .contains(candidate.as_path())
                    .then_some((real, candidate))
            })
            .max_by_key(|(real, _)| real.as_os_str().len())
        {
            return Cow::Owned(existing.1);
        }
        // Preserve an already-correct spelling, including a path inside an
        // outer source whose child was also imported through another alias.
        let recorded = self.mounts.iter().any(|(mount, real, _)| {
            provided
                .strip_prefix(mount)
                .is_ok_and(|relative| real.join(relative) == path)
        });
        if recorded {
            Cow::Owned(provided)
        } else {
            Cow::Owned(self.recorded_path(path).unwrap_or(provided))
        }
    }

    fn contains(&self, path: &Path, recursive: bool) -> bool {
        let within = |path: &Path, root: &Path| {
            path.starts_with(root) && (recursive || path.parent() == Some(root))
        };
        if within(path, &self.requested) {
            return true;
        }
        self.mounts.iter().any(|(mount, real, _)| {
            path.strip_prefix(mount)
                .is_ok_and(|relative| within(&real.join(relative), &self.real))
        })
    }
}

#[derive(Default)]
struct SourceRoots<'a> {
    active: Option<(i64, MediaRoot)>,
    observed: HashMap<i64, (&'a Path, MediaRootIdentity)>,
    changed: bool,
}

impl<'a> SourceRoots<'a> {
    fn access<'b>(
        &'b mut self,
        source: &'a Source,
        path: &'b Path,
        expected: Option<&MediaRootIdentity>,
    ) -> std::io::Result<(&'b MediaRoot, &'b Path)> {
        let mount = source
            .last_mount_path
            .as_deref()
            .map(Path::new)
            .filter(|mount| mount.is_absolute())
            .ok_or_else(|| std::io::Error::other("source has no absolute mount path"))?;
        let relative = path
            .strip_prefix(mount)
            .map_err(|_| std::io::Error::other("path is outside its source"))?;
        if self.active.as_ref().is_none_or(|(id, _)| *id != source.id) {
            let canonical = std::fs::canonicalize(mount).map_err(|error| {
                std::io::Error::other(format!("cannot resolve source root: {error}"))
            })?;
            let root = MediaRoot::open(canonical).map_err(|error| {
                std::io::Error::other(format!("cannot open source root: {error}"))
            })?;
            let identity = root.identity()?;
            if expected.is_some_and(|expected| expected != &identity) {
                self.changed = true;
                return Err(std::io::Error::other("source root changed during update"));
            }
            if !identity.still_at(mount).unwrap_or(false)
                || self
                    .observed
                    .get(&source.id)
                    .is_some_and(|(_, prior)| *prior != identity)
            {
                return Err(std::io::Error::other("source root changed during update"));
            }
            self.observed.entry(source.id).or_insert((mount, identity));
            self.active = Some((source.id, root));
        }
        self.active
            .as_ref()
            .map(|(_, root)| (root, relative))
            .ok_or_else(|| std::io::Error::other("source root is unavailable"))
    }

    fn verify(self) -> Result<()> {
        if self.changed {
            return Err(EngineError::Unsupported(
                "source root changed during update".into(),
            ));
        }
        for (mount, identity) in self.observed.values() {
            if !identity.still_at(mount).unwrap_or(false) {
                return Err(EngineError::Unsupported(format!(
                    "source root changed during update: {}",
                    mount.display()
                )));
            }
        }
        Ok(())
    }
}
