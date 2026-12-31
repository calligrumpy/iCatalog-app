//! One read transaction covers the displayed scope, count and all PDF pages.
use crate::{
    Command, ContactSheetLayout, Context, EngineError, Outcome, ParamSpec, Params, Result,
    ScanPhase, ScanProgress,
};
use icatalog_catalog::{AssetQuery, Collection};
use icatalog_media::{ContactSheetPdf, DecodedImage};
use serde::{Deserialize, Serialize};
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

pub(crate) struct ContactSheet;

const fn option(name: &'static str, doc: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        doc,
        required: false,
        positional: false,
    }
}

impl Command for ContactSheet {
    fn id(&self) -> &'static str {
        "contact-sheet"
    }
    fn label(&self) -> &'static str {
        "Export matching assets as a PDF contact sheet"
    }
    fn params(&self) -> &'static [ParamSpec] {
        const OPTIONS: &[ParamSpec] = &[
            ParamSpec {
                required: true,
                ..option("output", "new .pdf file (never overwritten)")
            },
            option("query", "name or path substring, as in find"),
            option("keyword", "required keyword"),
            option("rating", "minimum rating (0-5)"),
            option("label", "exact color category (0-10)"),
            option("collection", "manual or Smart Collection ID"),
            option("paper", "A4 (default), A3, A5, Letter or Legal"),
            option("orientation", "portrait (default) or landscape"),
            option("columns", "images across, 1-6 (default 4)"),
            option("rows", "images down, 1-8 (default 5)"),
            option(
                "view-json",
                "desktop scope with expected catalogue generation and Collection UIDs",
            ),
        ];
        OPTIONS
    }
    fn enabled(&self, ctx: &Context) -> bool {
        super::is_initialised(ctx)
    }

    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        ctx.check_cancelled()?;
        let output = Path::new(params.require("output")?);
        let layout = ContactSheetLayout::new(
            params.get("paper").unwrap_or("A4"),
            params.get("orientation").unwrap_or("portrait"),
            params.get_i64("columns")?.unwrap_or(4),
            params.get_i64("rows")?.unwrap_or(5),
        )
        .map_err(|msg| EngineError::BadParam(msg.into()))?;
        let query = query(ctx, params)?;
        let total = ctx.catalog().count_assets(&query)?;
        if total == 0 {
            return Err(EngineError::BadParam(
                "No matching assets to export.".into(),
            ));
        }
        let total = u32::try_from(total)
            .ok()
            .filter(|&n| n <= ContactSheetLayout::MAX_ASSETS)
            .ok_or_else(|| {
                EngineError::BadParam(
                    "Too many assets for one PDF. Narrow the results and retry.".into(),
                )
            })?;
        let destination = check_destination(ctx, output)?;
        ctx.require_no_pending_media_operation()?;
        // A folder operation can reserve an absent destination before it
        // moves anything. Keep the same lock while staging inside a source.
        let parent = parent_directory(&destination);
        let _lock = if ctx.opened_catalogue_identity().is_some()
            && !ctx.catalog().is_replica()?
            && ctx
                .catalog()
                .all_sources()?
                .iter()
                .filter_map(|s| s.last_mount_path.as_deref())
                .any(|mount| {
                    std::fs::canonicalize(mount).is_ok_and(|root| parent.starts_with(root))
                }) {
            let guard = super::media_operation::lock(ctx)?;
            ctx.require_no_pending_media_operation()?;
            Some(guard)
        } else {
            None
        };
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        let mut pdf =
            ContactSheetPdf::new(std::io::BufWriter::new(temp.as_file_mut()), layout, total)?;
        let mut previews = 0;
        let mut thumbnails = 0;
        let mut completed = 0;
        ctx.catalog()
            .visit_asset_names(&query, |id, name, hash| -> Result<()> {
                ctx.check_cancelled()?;
                let image = if let Some(image) = preview(ctx, id, hash)? {
                    previews += 1;
                    Some(image)
                } else if let Some(image) = thumbnail(ctx, id)? {
                    thumbnails += 1;
                    Some(image)
                } else {
                    None
                };
                // Compose decomposed macOS accents, keeping work bounded for
                // corrupt catalogue names with arbitrarily long combining runs.
                if name.len() <= 4096 {
                    pdf.add(&name.nfc().collect::<String>(), image)?;
                } else {
                    pdf.add(name, image)?;
                }
                completed += 1;
                ctx.report_scan_progress(ScanProgress {
                    phase: ScanPhase::Processing,
                    completed,
                    total: Some(total.into()),
                });
                Ok(())
            })?;
        let pages = pdf.finish()?;
        temp.as_file().sync_all()?;
        if ctx.opened_catalogue_identity().is_some() {
            ctx.verify_catalogue_identity()?;
        }
        ctx.require_no_pending_media_operation()?;
        if std::fs::canonicalize(parent_directory(output))? != parent {
            return Err(EngineError::BadParam(
                "The output folder changed during export.".into(),
            ));
        }
        ctx.check_cancelled()?;
        temp.persist_noclobber(&destination).map_err(|e| e.error)?;
        let placeholders = total - previews - thumbnails;
        let count = |n, noun| format!("{n} {noun}{}", if n == 1 { "" } else { "s" });
        Ok(Outcome::text(format!(
            "Exported {} on {} ({}, {}, {}) to {}",
            count(total, "asset"),
            count(pages, "page"),
            count(previews, "preview"),
            count(thumbnails, "thumbnail"),
            count(placeholders, "placeholder"),
            output.display()
        )))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    generation: i64,
    filter: AssetQuery,
    collection_uids: Vec<String>,
}

fn changed() -> EngineError {
    EngineError::BadParam("Catalogue changed. Refresh the results before exporting.".into())
}

fn collection_ids(filter: &AssetQuery) -> impl Iterator<Item = i64> + '_ {
    filter
        .collection_id
        .into_iter()
        .chain(filter.collection_ids.iter().flatten().copied())
}

/// Freeze the applied desktop filter before opening the output picker.
/// Paging and highlighted assets do not restrict the result set.
pub fn contact_sheet_params(
    filter: &AssetQuery,
    generation: Option<i64>,
    collections: &[Collection],
) -> Result<Params> {
    let mut filter = filter.clone();
    filter.offset = None;
    filter.limit = None;
    let uids: std::collections::HashMap<_, _> =
        collections.iter().map(|c| (c.id, c.uid.as_str())).collect();
    let collection_uids = collection_ids(&filter)
        .map(|id| {
            uids.get(&id)
                .copied()
                .map(str::to_owned)
                .ok_or_else(changed)
        })
        .collect::<Result<_>>()?;
    let view = View {
        generation: generation.ok_or_else(changed)?,
        filter,
        collection_uids,
    };
    let mut params = Params::new();
    params.set(
        "view-json",
        serde_json::to_string(&view).map_err(|e| EngineError::Internal(e.to_string()))?,
    );
    Ok(params)
}

fn reviewed_query(ctx: &Context, raw: &str) -> Result<AssetQuery> {
    if raw.len() > 4 * 1024 * 1024 {
        return Err(EngineError::BadParam("view-json must fit 4 MiB".into()));
    }
    let view: View = serde_json::from_str(raw)
        .map_err(|e| EngineError::BadParam(format!("invalid view-json: {e}")))?;
    if ctx.catalog().generation()? != Some(view.generation) {
        return Err(changed());
    }
    let filter = &view.filter;
    if filter.limit.is_some()
        || filter.offset.is_some()
        || filter
            .source_ids
            .as_ref()
            .is_some_and(|ids| ids.len() > 32_000)
        || view.collection_uids.len() > 32_000
        || collection_ids(filter).count() != view.collection_uids.len()
    {
        return Err(EngineError::BadParam(
            "invalid or oversized contact sheet scope".into(),
        ));
    }
    for (id, uid) in collection_ids(filter).zip(view.collection_uids) {
        ctx.check_cancelled()?;
        if ctx.catalog().collection(id)?.is_none_or(|c| c.uid != uid) {
            return Err(changed());
        }
    }
    Ok(view.filter)
}

fn query(ctx: &Context, params: &Params) -> Result<AssetQuery> {
    let query = if let Some(raw) = params.get("view-json") {
        if ["query", "keyword", "rating", "label", "collection"]
            .iter()
            .any(|name| params.get(name).is_some())
        {
            return Err(EngineError::BadParam(
                "view-json cannot be combined with other filters".into(),
            ));
        }
        reviewed_query(ctx, raw)?
    } else {
        AssetQuery {
            text_like: params.get("query").map(str::to_owned),
            keyword: params.get("keyword").map(str::to_owned),
            min_rating: params.get_i64("rating")?,
            label: params.get_i64("label")?,
            collection_id: super::collection::filter_id(ctx, params)?,
            ..Default::default()
        }
    };
    if query.min_rating.is_some_and(|r| !(0..=5).contains(&r))
        || query.label.is_some_and(|l| !(0..=10).contains(&l))
    {
        return Err(EngineError::BadParam(
            "rating must be 0-5 and label must be 0-10".into(),
        ));
    }
    Ok(query)
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn check_destination(ctx: &Context, output: &Path) -> Result<std::path::PathBuf> {
    if !output
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    {
        return Err(EngineError::BadParam(
            "Choose a new file with a .pdf extension.".into(),
        ));
    }
    match std::fs::symlink_metadata(output) {
        Ok(_) => {
            return Err(EngineError::BadParam(
                "Output already exists. Choose a new PDF filename.".into(),
            ))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let real = std::fs::canonicalize(parent_directory(output))?;
    let name = output
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| EngineError::BadParam("invalid PDF filename".into()))?;
    // Even an absent original can be reserved in the catalogue, including
    // through a different spelling of the same directory.
    let mut after = None;
    loop {
        ctx.check_cancelled()?;
        let matches = ctx.catalog().asset_paths_with_suffix_after(".pdf", after)?;
        if matches.is_empty() {
            break;
        }
        for (id, path) in matches {
            after = Some(id);
            let original = Path::new(&path);
            if !original
                .file_name()
                .and_then(|f| f.to_str())
                .is_some_and(|f| caseless::canonical_caseless_match_str(f, name))
            {
                continue;
            }
            if original == output
                || std::fs::canonicalize(parent_directory(original)).is_ok_and(|p| p == real)
            {
                return Err(EngineError::BadParam(
                    "This PDF path belongs to a catalogued original.".into(),
                ));
            }
        }
    }
    Ok(real.join(name))
}

// Bad/missing cache entries fall back locally. Database failures must still
// abort the entire export rather than silently omitting catalogue data.
fn preview(ctx: &Context, id: i64, source: Option<&str>) -> Result<Option<DecodedImage>> {
    let Some(reference) = ctx.catalog().preview(id)? else {
        return Ok(None);
    };
    if Some(reference.source_hash.as_str()) != source {
        return Ok(None);
    }
    let bytes = match crate::previews::read(ctx.catalog(), ctx.path(), &reference.hash) {
        Ok(Some(bytes)) => bytes,
        Err(e @ EngineError::Catalog(_)) => return Err(e),
        _ => return Ok(None),
    };
    if !bytes.ends_with(&[0xff, 0xd9]) || !super::preview::matches_header(&reference, &bytes) {
        return Ok(None);
    }
    Ok(icatalog_media::decode_preview_rgba(&bytes).ok())
}

fn thumbnail(ctx: &Context, id: i64) -> Result<Option<DecodedImage>> {
    let Some(t) =
        ctx.catalog()
            .thumbnail_bounded(id, i64::from(icatalog_media::GRID_LONG_EDGE), 8 << 20)?
    else {
        return Ok(None);
    };
    let orientation = if t.orientation_applied {
        None
    } else {
        ctx.catalog().asset_meta(id)?.and_then(|m| m.orientation)
    };
    Ok(icatalog_media::decode_thumbnail_rgba_with_orientation(&t.bytes, orientation).ok())
}
