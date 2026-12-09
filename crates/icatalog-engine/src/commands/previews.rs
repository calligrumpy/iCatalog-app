use super::is_initialised;
use super::scan::{read_source, MAX_FILE};
use crate::{Command, Context, EngineError, Outcome, ParamSpec, Params, Result};

pub(crate) struct Previews;
impl Command for Previews {
    fn id(&self) -> &'static str {
        "previews"
    }
    fn label(&self) -> &'static str {
        "Generate and manage catalogue previews"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[ParamSpec {
            name: "action",
            required: true,
            positional: true,
            doc: "status | generate | external | embed; generation uses stored media paths",
        }]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }
    fn run(&self, ctx: &mut Context, p: &Params) -> Result<Outcome> {
        let action = p.require("action")?;
        if action == "status" {
            return Ok(Outcome::text(format!(
                "previews: {}; {} referenced blobs",
                ctx.catalog().preview_mode()?,
                ctx.catalog().preview_hashes()?.len()
            )));
        }
        if !matches!(action, "generate" | "external" | "embed") {
            return Err(EngineError::BadParam(
                "previews action must be status, generate, external or embed".into(),
            ));
        }
        if ctx.catalog().is_replica()? {
            return Err(EngineError::Unsupported("generate or convert previews on the server or a standalone catalogue; replicas fetch previews with sync --preview".into()));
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
            for hash in ctx.catalog().preview_hashes()? {
                let bytes =
                    crate::previews::read(ctx.catalog(), ctx.path(), &hash)?.ok_or_else(|| {
                        EngineError::Unsupported(format!(
                            "preview {hash} is missing; conversion cancelled"
                        ))
                    })?;
                crate::previews::store(ctx.catalog(), ctx.path(), &hash, &bytes, mode)?;
            }
            ctx.catalog().set_preview_mode(mode)?;
            ctx.catalog().prune_unreferenced_preview_blobs()?;
            return Ok(Outcome::text(format!("previews stored {mode}")));
        }
        let assets = ctx.catalog().query_assets(&Default::default())?;
        let mode = ctx.catalog().preview_mode()?;
        let (mut generated, mut cached, mut failed) = (0usize, 0usize, 0usize);
        for asset in assets {
            if let Some(p) = ctx.catalog().preview(asset.id)? {
                let marker = format!("{}:{}", icatalog_media::GENERATOR_VERSION, p.hash);
                let current_generator = ctx
                    .catalog()
                    .metadata_raw_for_asset_scheme(asset.id, "preview_generator")?
                    .iter()
                    .any(|m| m.key == "jpeg" && m.seq == 0 && m.value == marker.as_bytes());
                if current_generator
                    && Some(p.source_hash.as_str()) == asset.content_hash.as_deref()
                    && crate::previews::read_recoverable(ctx.catalog(), ctx.path(), &p.hash)?
                        .is_some()
                {
                    cached += 1;
                    continue;
                }
            }
            // Media paths are catalogued data, explicitly used only by Generate.
            let Some(bytes) = read_original(&asset.path) else {
                failed += 1;
                continue;
            };
            let source_hash = icatalog_media::content_hash(&bytes);
            if asset
                .content_hash
                .as_ref()
                .is_some_and(|h| h != &source_hash)
            {
                failed += 1;
                continue;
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
                Err(_) => {
                    failed += 1;
                    continue;
                }
            };
            let hash = crate::previews::hash(&preview.bytes);
            crate::previews::store(ctx.catalog(), ctx.path(), &hash, &preview.bytes, &mode)?;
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
                    value: format!("{}:{hash}", icatalog_media::GENERATOR_VERSION).into_bytes(),
                })?;
            generated += 1;
        }
        ctx.catalog().prune_unreferenced_preview_blobs()?;
        Ok(Outcome::text(format!(
            "previews: generated {generated}; cached {cached}; unavailable, changed or unsupported {failed} (run update for changed media)"
        )))
    }
}

fn read_original(path: &str) -> Option<Vec<u8>> {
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
