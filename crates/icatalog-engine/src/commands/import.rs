use super::folders::Folderizer;
use super::is_initialised;
use super::media_root::MediaRoot;
use super::scan::{
    ingest, note_skip, parse_recursive, preview_cache_directories, skip_rows, walk, CaseAliases,
    Ingested, SkipReason,
};
use crate::{
    Command, Context, EngineError, Outcome, ParamSpec, Params, Result, ScanPhase, ScanProgress,
};

pub(crate) struct Import;

/// Source kinds accepted by `import --kind` (D21).
const SOURCE_KINDS: &[&str] = &["local", "optical", "removable", "network"];

impl Command for Import {
    fn id(&self) -> &'static str {
        "import"
    }
    fn label(&self) -> &'static str {
        "Import images from a directory"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "path",
                required: true,
                positional: false,
                doc: "directory to scan",
            },
            ParamSpec {
                name: "recursive",
                required: false,
                positional: false,
                doc: "recurse into subdirectories (default true)",
            },
            ParamSpec {
                name: "kind",
                required: false,
                positional: false,
                doc: "source kind: local, optical, removable or network (default: existing kind or local)",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx) && matches!(ctx.catalog().is_replica(), Ok(false))
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        let root = params.require("path")?;
        let recursive = parse_recursive(params.get("recursive"))?;
        let kind = params.get("kind");
        if let Some(kind) = kind.filter(|kind| !SOURCE_KINDS.contains(kind)) {
            return Err(EngineError::BadParam(format!(
                "unknown source kind '{kind}' (expected one of {})",
                SOURCE_KINDS.join(", ")
            )));
        }
        if !std::fs::metadata(root)?.is_dir() {
            return Err(EngineError::BadParam(format!("not a directory: {root}")));
        }
        // Scan an absolute root so catalogued paths, folder chains and the
        // source's `last_mount_path` all agree without resolving symlinks.
        let root_abs = super::folders::absolute_root(root)?;
        let media = MediaRoot::open(std::fs::canonicalize(&root_abs)?)?;
        // The import root is the source; its directory tree becomes the folder
        // tree, and each asset points at the folder for its own directory.
        let mut folderizer = Folderizer::for_import(ctx, &root_abs, kind)?;
        // An alias chosen in the picker and the recorded source spelling
        // must keep pointing to the same directory through the last read.
        let verify_root = |recorded: &std::path::Path| -> Result<()> {
            if !media.still_at(&root_abs)? || !media.still_at(recorded)? {
                return Err(EngineError::Unsupported(
                    "source root changed during import".into(),
                ));
            }
            Ok(())
        };
        let (mut scanned, mut imported, mut duplicates, mut skipped, mut errors) =
            (0u64, 0u64, 0u64, 0u64, 0u64);
        let mut skips: Vec<(SkipReason, u64)> = Vec::new();
        ctx.report_scan_progress(ScanProgress {
            phase: ScanPhase::Discovering,
            completed: 0,
            total: None,
        });
        verify_root(folderizer.root())?;
        let w = walk(
            folderizer.root(),
            &media,
            recursive,
            ctx,
            &preview_cache_directories(ctx),
        )?;
        errors += w.errors;
        // Read only the indexed path range under the recorded import root.
        let mut aliases = CaseAliases::default();
        let prefix = folderizer.root().join("");
        let prefix = prefix
            .to_str()
            .ok_or_else(|| EngineError::Unsupported("non-UTF-8 source path".into()))?;
        let mut paths = ctx
            .catalog()
            .connection()
            .prepare("SELECT path FROM asset WHERE path >= ?1 AND path_raw IS NULL ORDER BY path")
            .map_err(icatalog_catalog::CatalogError::from)?;
        let rows = paths
            .query_map([prefix], |row| row.get::<_, String>(0))
            .map_err(icatalog_catalog::CatalogError::from)?;
        for row in rows {
            ctx.check_cancelled()?;
            let path = row.map_err(icatalog_catalog::CatalogError::from)?;
            if !path.starts_with(prefix) {
                break;
            }
            aliases.record(&path);
        }
        let total = u64::try_from(w.files.len()).unwrap_or(u64::MAX);
        ctx.report_scan_progress(ScanProgress {
            phase: ScanPhase::Processing,
            completed: 0,
            total: Some(total),
        });
        for f in &w.files {
            ctx.check_cancelled()?;
            scanned += 1;
            if f.to_str().is_none() {
                skipped += 1;
                note_skip(&mut skips, SkipReason::NonUtf8Path);
                ctx.report_scan_progress(ScanProgress {
                    phase: ScanPhase::Processing,
                    completed: scanned,
                    total: Some(total),
                });
                continue;
            }
            let folder_id = folderizer.folder_for(ctx, f)?;
            let relative = f
                .strip_prefix(folderizer.root())
                .map_err(|_| EngineError::Unsupported("file is outside the import root".into()))?;
            match ingest(
                ctx,
                f,
                aliases.lookup(f)?,
                false,
                folder_id,
                (&media, relative),
                w.sidecars,
            ) {
                Ok(Ingested::Added { errors: e }) => {
                    imported += 1;
                    errors += e;
                }
                Ok(Ingested::Duplicate) => duplicates += 1,
                Ok(Ingested::Skipped(s)) => {
                    skipped += 1;
                    note_skip(&mut skips, s);
                }
                Ok(Ingested::Failed) => errors += 1,
                Ok(Ingested::Changed { .. } | Ingested::Unchanged { .. }) => {}
                Err(e) => return Err(e),
            }
            ctx.report_scan_progress(ScanProgress {
                phase: ScanPhase::Processing,
                completed: scanned,
                total: Some(total),
            });
        }
        ctx.check_cancelled()?;
        verify_root(folderizer.root())?;
        let mut rows: Vec<Vec<String>> = [
            ("scanned", scanned),
            ("imported", imported),
            ("duplicates", duplicates),
            ("skipped", skipped),
            ("errors", errors),
        ]
        .iter()
        .map(|(k, v)| vec![(*k).to_string(), v.to_string()])
        .collect();
        rows.extend(skip_rows(&skips));
        Ok(Outcome::table(vec!["metric".into(), "value".into()], rows))
    }
}
