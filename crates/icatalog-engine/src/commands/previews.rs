use super::is_initialised;
use super::scan::{read_source, MAX_FILE};
use crate::{
    Command, Context, EngineError, Outcome, ParamSpec, Params, PreviewGeneration, Result,
    ScanPhase, ScanProgress,
};
use icatalog_catalog::{Asset, AssetQuery};

pub(crate) struct Previews;
impl Command for Previews {
    fn id(&self) -> &'static str {
        "previews"
    }
    fn label(&self) -> &'static str {
        "Generate and manage catalogue previews"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "action",
                required: true,
                positional: true,
                doc: "status | generate | remove | external | embed; generation uses stored media paths",
            },
            ParamSpec {
                name: "assets",
                required: false,
                positional: false,
                doc: "generate or remove: comma-separated asset IDs (generate defaults to all)",
            },
            ParamSpec {
                name: "asset-uids",
                required: false,
                positional: false,
                doc: "generate or remove: expected asset UIDs as a JSON array in assets order",
            },
            ParamSpec {
                name: "expected-catalogue-id",
                required: false,
                positional: false,
                doc: "generate or remove: require this catalogue identity",
            },
            ParamSpec {
                name: "all",
                required: false,
                positional: false,
                doc: "remove only: pass true instead of --assets to remove all stored previews",
            },
            ParamSpec {
                name: "expected-generation",
                required: false,
                positional: false,
                doc: "remove only: require this catalogue generation",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }
    fn run(&self, ctx: &mut Context, p: &Params) -> Result<Outcome> {
        let action = p.require("action")?;
        if action != "remove" && (p.get("all").is_some() || p.get("expected-generation").is_some())
        {
            return Err(EngineError::BadParam(
                "all and expected-generation are only valid for preview removal".into(),
            ));
        }
        if !matches!(action, "generate" | "remove")
            && ["assets", "asset-uids", "expected-catalogue-id"]
                .iter()
                .any(|name| p.get(name).is_some())
        {
            return Err(EngineError::BadParam(
                "preview selection and catalogue identity require generate or remove".into(),
            ));
        }
        if action == "status" {
            return Ok(Outcome::text(format!(
                "previews: {}; {} referenced blobs",
                ctx.catalog().preview_mode()?,
                ctx.catalog().preview_hashes()?.len()
            )));
        }
        if !matches!(action, "generate" | "remove" | "external" | "embed") {
            return Err(EngineError::BadParam(
                "previews action must be status, generate, remove, external or embed".into(),
            ));
        }
        if ctx.is_read_only() {
            return Err(EngineError::Unsupported(
                "this catalogue is read-only".into(),
            ));
        }
        if ctx.catalog().is_replica()? {
            return Err(EngineError::Unsupported("generate, remove or convert previews on the server or a standalone catalogue; replicas fetch previews with sync --preview".into()));
        }
        if action == "remove" {
            return remove(ctx, p);
        }
        if action != "generate" {
            let mode = if action == "embed" {
                "embedded"
            } else {
                "external"
            };
            if mode == ctx.catalog().preview_mode()? {
                ctx.catalog().prune_unreferenced_preview_blobs()?;
                return Ok(Outcome::text(format!("previews already {mode}")));
            }
            let storage = crate::previews::Storage::new(ctx.catalog(), mode)?;
            for hash in ctx.catalog().preview_hashes()? {
                let bytes =
                    crate::previews::read(ctx.catalog(), ctx.path(), &hash)?.ok_or_else(|| {
                        EngineError::Unsupported(format!(
                            "preview {hash} is missing; conversion cancelled"
                        ))
                    })?;
                storage.store(ctx.catalog(), ctx.path(), &hash, &bytes)?;
            }
            ctx.catalog().set_preview_mode(mode)?;
            ctx.catalog().prune_unreferenced_preview_blobs()?;
            return Ok(Outcome::text(format!("previews stored {mode}")));
        }
        generate(ctx, p)
    }
}

fn targets(ctx: &Context, params: &Params) -> Result<Option<Vec<i64>>> {
    ctx.check_cancelled()?;
    if params.get("id").is_some() {
        return Err(EngineError::BadParam(
            "use assets to select previews".into(),
        ));
    }
    if let Some(expected) = params.get("expected-catalogue-id") {
        if super::require_catalogue(ctx)?.id != expected {
            return Err(EngineError::BadParam(
                "catalogue changed; reopen it before managing previews".into(),
            ));
        }
    }

    // Validate every target in the command transaction before touching original
    // media or the external cache. Never fall back to all assets on bad input.
    if params.get("assets").is_some() {
        let ids = super::edit::asset_ids(params)?;
        super::edit::verify_asset_uids(ctx, params, &ids)?;
        if params.get("asset-uids").is_none() {
            for &id in &ids {
                ctx.check_cancelled()?;
                selected_asset(ctx, id)?;
            }
        }
        Ok(Some(ids))
    } else if params.get("asset-uids").is_some() {
        Err(EngineError::BadParam("asset-uids requires assets".into()))
    } else {
        Ok(None)
    }
}

fn remove(ctx: &Context, params: &Params) -> Result<Outcome> {
    if !matches!(
        (params.get("all"), params.get("assets")),
        (Some("true"), None) | (None, Some(_))
    ) {
        return Err(EngineError::BadParam(
            "remove requires either --assets <ids> or --all true".into(),
        ));
    }
    let selection = targets(ctx, params)?;
    if let Some(expected) = params.get_i64("expected-generation")? {
        if ctx.catalog().generation()? != Some(expected) {
            return Err(EngineError::BadParam(
                "catalogue changed; review the previews again before removing them".into(),
            ));
        }
    }
    let removed = ctx.catalog().remove_previews(selection.as_deref())?;
    let noun = if removed == 1 { "preview" } else { "previews" };
    Ok(Outcome::text(format!("Removed {removed} {noun}.")))
}

fn generate(ctx: &Context, params: &Params) -> Result<Outcome> {
    let selection = targets(ctx, params)?;
    let total = match &selection {
        Some(ids) => i64::try_from(ids.len())
            .map_err(|_| EngineError::BadParam("too many selected assets".into()))?,
        None => ctx.catalog().count_assets(&Default::default())?,
    };
    let storage = crate::previews::Storage::new(ctx.catalog(), &ctx.catalog().preview_mode()?)?;
    let mut summary = PreviewGeneration::default();
    let mut progress = ScanProgress {
        phase: ScanPhase::Processing,
        completed: 0,
        total: Some(
            u64::try_from(total)
                .map_err(|_| EngineError::Internal("invalid asset count".into()))?,
        ),
    };
    ctx.report_scan_progress(progress);
    let mut process = |asset: Asset| -> Result<()> {
        ctx.check_cancelled()?;
        let count = match generate_asset(ctx, &asset, &storage)? {
            Generated::Cached => &mut summary.cached,
            Generated::Unavailable => &mut summary.failed,
            Generated::Created => &mut summary.generated,
        };
        *count = count.saturating_add(1);
        progress.completed = progress.completed.saturating_add(1);
        ctx.report_scan_progress(progress);
        Ok(())
    };

    if let Some(ids) = selection {
        for id in ids {
            process(selected_asset(ctx, id)?)?;
        }
    } else {
        // The asset order is stable for the transaction. Keep only one page in memory.
        for offset in (0..total).step_by(512) {
            ctx.check_cancelled()?;
            let page = ctx.catalog().query_assets(&AssetQuery {
                limit: Some(512),
                offset: Some(offset),
                ..Default::default()
            })?;
            for asset in page {
                process(asset)?;
            }
        }
    }
    ctx.check_cancelled()?;
    ctx.catalog().prune_unreferenced_preview_blobs()?;
    ctx.check_cancelled()?;
    Ok(Outcome::PreviewGeneration(summary))
}

fn selected_asset(ctx: &Context, id: i64) -> Result<Asset> {
    ctx.catalog()
        .asset(id)?
        .ok_or_else(|| EngineError::BadParam(format!("asset {id} does not exist")))
}

enum Generated {
    Created,
    Cached,
    Unavailable,
}

fn generate_asset(
    ctx: &Context,
    asset: &Asset,
    storage: &crate::previews::Storage,
) -> Result<Generated> {
    let version = icatalog_media::generator_version(asset.format.as_deref());
    if let Some(p) = ctx.catalog().preview(asset.id)? {
        if current_generator(ctx, &p, version)?
            && Some(p.source_hash.as_str()) == asset.content_hash.as_deref()
            && crate::previews::read_recoverable(ctx.catalog(), ctx.path(), &p.hash)?
                .is_some_and(|bytes| super::preview::matches_header(&p, &bytes))
        {
            return Ok(Generated::Cached);
        }
    }
    // Media paths are catalogued data, explicitly used only by Generate.
    let (Ok(path), Some(expected)) = (
        super::media_root::original_path(asset),
        asset.content_hash.as_deref(),
    ) else {
        return Ok(Generated::Unavailable);
    };
    let Some(bytes) = read_original(path) else {
        return Ok(Generated::Unavailable);
    };
    let source_hash = icatalog_media::content_hash(&bytes);
    if source_hash != expected {
        return Ok(Generated::Unavailable);
    }
    let orientation = ctx
        .catalog()
        .asset_meta(asset.id)?
        .and_then(|m| m.orientation);
    let preview = match icatalog_media::prepare_media_with_orientation(
        &bytes,
        asset.format.as_deref().unwrap_or_default(),
        1920,
        orientation,
    ) {
        Ok(prepared) => prepared.thumbnail,
        Err(_) => return Ok(Generated::Unavailable),
    };
    ctx.check_cancelled()?;
    let hash = crate::previews::hash(&preview.bytes);
    storage.store(ctx.catalog(), ctx.path(), &hash, &preview.bytes)?;
    ctx.catalog().store_preview(&icatalog_catalog::Preview {
        asset_id: asset.id,
        hash: hash.clone(),
        width: preview.width,
        height: preview.height,
        source_hash,
    })?;
    ctx.catalog()
        .insert_metadata_raw(&icatalog_catalog::MetadataRaw {
            asset_id: asset.id,
            scheme: "preview_generator".into(),
            key: "jpeg".into(),
            seq: 0,
            value: format!("{version}:{hash}").into_bytes(),
        })?;
    Ok(Generated::Created)
}

pub(super) fn current_generator(
    ctx: &Context,
    preview: &icatalog_catalog::Preview,
    version: i64,
) -> Result<bool> {
    let marker = format!("{version}:{}", preview.hash);
    Ok(ctx
        .catalog()
        .preview_generator_matches(preview.asset_id, marker.as_bytes())?)
}

fn read_original(path: &std::path::Path) -> Option<Vec<u8>> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    #[cfg(unix)]
    let file = {
        use rustix::fs::{open, Mode, OFlags};
        // The path can be replaced by a pipe after the initial check.
        std::fs::File::from(
            open(
                path,
                OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
                Mode::empty(),
            )
            .ok()?,
        )
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    read_source(file, metadata.len(), MAX_FILE).ok()
}
