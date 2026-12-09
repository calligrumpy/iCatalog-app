use super::folders::{source_for, Folderizer};
use super::is_initialised;
use super::media_root::{MediaRoot, MediaRootIdentity};
use super::require_catalogue;
use super::scan::{
    ingest, note_skip, parse_recursive, preview_cache_directories, skip_rows, walk, Ingested,
    SkipReason,
};
use crate::{
    Command, Context, EngineError, Outcome, ParamSpec, Params, Result, ScanPhase, ScanProgress,
};
use icatalog_catalog::{Asset, AssetQuery, Source};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub(crate) struct Update;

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
        let all = ctx.catalog().query_assets(&AssetQuery::default())?;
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
        // (root, recursive) scan scopes.
        let scopes: Vec<(PathBuf, bool)> = match params.get("path") {
            Some(p) => {
                let root = std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p));
                if !std::fs::metadata(&root)?.is_dir() {
                    return Err(EngineError::BadParam(format!("not a directory: {p}")));
                }
                vec![(root, recursive)]
            }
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
        for (root, rec) in &scopes {
            if let Some(source) = source_for(&sources, root) {
                // A previously catalogued parent is a scan root in default
                // mode. The walk's entry checks alone cannot vet that root.
                let checked = source_roots
                    .access(source, root)
                    .and_then(|(mounted, relative)| mounted.check_directory(relative));
                if let Err(error) = checked {
                    errors += 1;
                    if error.kind() != ErrorKind::NotFound {
                        blocked.insert(root.as_path());
                    }
                    continue;
                }
            }
            let w = walk(root, *rec, ctx, &preview_directories)?;
            errors += w.errors;
            for f in &w.files {
                ctx.check_cancelled()?;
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
                let mut confined = None;
                if let Some(src) = source_for(&sources, f) {
                    confined = Some(source_roots.access(src, f));
                    if let std::collections::hash_map::Entry::Vacant(e) = folderizers.entry(src.id)
                    {
                        if let Some(fz) = Folderizer::for_source(ctx, src)? {
                            e.insert(fz);
                        }
                    }
                    if let Some(fz) = folderizers.get_mut(&src.id) {
                        folder_id = fz.folder_for(ctx, f)?;
                    }
                }
                let result = match confined.transpose() {
                    Ok(confined) => ingest(ctx, f, true, folder_id, confined),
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
                    Ok(Ingested::Unchanged | Ingested::Duplicate) => unchanged += 1,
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
            let in_scope = match params.get("path") {
                Some(_) => scopes.iter().any(|(root, rec)| {
                    p.starts_with(root) && (*rec || p.parent() == Some(root.as_path()))
                }),
                None => true,
            };
            if !in_scope || seen.contains(&a.path) || p.ancestors().any(|p| blocked.contains(p)) {
                continue;
            }
            let probe = match source_for(&sources, p) {
                Some(source) => source_roots
                    .access(source, p)
                    .and_then(|(root, relative)| root.open_file(relative).map(drop)),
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

#[derive(Default)]
struct SourceRoots<'a> {
    active: Option<(i64, MediaRoot)>,
    observed: HashMap<i64, (&'a Path, MediaRootIdentity)>,
}

impl<'a> SourceRoots<'a> {
    fn access<'b>(
        &'b mut self,
        source: &'a Source,
        path: &'b Path,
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
