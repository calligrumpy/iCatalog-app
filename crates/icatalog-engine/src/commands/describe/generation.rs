use super::{check_catalogue, collection, require_catalogue};
use crate::commands::{edit, preview, previews};
use crate::registry::run_atomic_with_lock;
use crate::{Context, EngineError, Outcome, Params, PreviewImage, Result, ScanPhase, ScanProgress};
use icatalog_catalog::{AssetQuery, Description};

#[cfg(all(feature = "descriptions", not(target_arch = "wasm32")))]
pub(super) fn generate_descriptions(ctx: &mut Context, params: &Params) -> Result<Outcome> {
    use icatalog_media::caption_model::Model;
    let model = params
        .get("model")
        .map(Model::parse)
        .transpose()
        .map_err(|_| EngineError::BadParam("choose --model smolvlm, blip or florence2".into()))?
        .unwrap_or_default();
    let mut loaded = None;
    generate(ctx, params, model.id(), |image| {
        let captioner = match &mut loaded {
            Some(captioner) => captioner,
            None => loaded.insert(
                model
                    .load()
                    .map_err(|e| EngineError::Unsupported(e.to_string()))?,
            ),
        };
        captioner
            .caption(image.width, image.height, &image.rgba)
            .map_err(|e| {
                EngineError::Unsupported(format!(
                    "{} could not describe asset {}: {e}",
                    model.key(),
                    image.asset_id
                ))
            })
    })
}

type Target = (i64, String, Option<String>);

struct Selection {
    catalogue: String,
    collection: Option<(i64, String)>,
    targets: Vec<Target>,
    regenerate: bool,
    expected_description: Option<Description>,
}

fn selection(ctx: &Context, params: &Params) -> Result<Selection> {
    if ctx.is_read_only() || ctx.catalog().is_replica()? {
        return Err(EngineError::Unsupported(
            "Generate descriptions on a writable standalone or server catalogue.".into(),
        ));
    }
    let catalogue = check_catalogue(ctx, params)?;
    let regenerate = match params.get("regenerate") {
        None | Some("false") => false,
        Some("true") => true,
        _ => return Err(EngineError::BadParam("invalid regenerate flag".into())),
    };
    if params.get("id").is_some()
        || (params.get("asset-uids").is_some() && params.get("assets").is_none())
        || (params.get("collection-uid").is_some() && params.get("collection").is_none())
    {
        return Err(EngineError::BadParam(
            "invalid selection for generate".into(),
        ));
    }
    let mut collection = None;
    let targets = match (
        params.get("assets"),
        params.get("collection"),
        params.get("all"),
    ) {
        (Some(_), None, None) => {
            let ids = edit::asset_ids(params)?;
            edit::verify_asset_uids(ctx, params, &ids)?;
            ids.into_iter()
                .map(|id| {
                    let asset = ctx
                        .catalog()
                        .asset(id)?
                        .ok_or_else(|| EngineError::BadParam(format!("no such asset: {id}")))?;
                    if asset.uid.is_empty()
                        || asset.uid.len() > 1024
                        || asset
                            .content_hash
                            .as_ref()
                            .is_some_and(|hash| hash.len() > 1024)
                    {
                        return Err(EngineError::BadParam(format!(
                            "invalid identity for asset {id}"
                        )));
                    }
                    Ok((id, asset.uid, asset.content_hash))
                })
                .collect::<Result<_>>()?
        }
        (None, Some(_), None) => {
            let id = collection::positive_id(params, "collection")?;
            let row = ctx
                .catalog()
                .collection(id)?
                .ok_or_else(|| EngineError::BadParam(format!("no such collection: {id}")))?;
            if params
                .get("collection-uid")
                .is_some_and(|expected| expected != row.uid)
            {
                return Err(EngineError::BadParam(
                    "Collection changed; select it again".into(),
                ));
            }
            collection = Some((id, row.uid));
            ctx.catalog().description_targets(&AssetQuery {
                collection_id: Some(id),
                ..Default::default()
            })?
        }
        (None, None, Some("true")) => ctx.catalog().description_targets(&AssetQuery::default())?,
        _ => {
            return Err(EngineError::BadParam(
                "choose one of --assets, --collection or --all".into(),
            ))
        }
    };
    let expected_description = if let Some(raw) = params.get("expected-description") {
        if !regenerate
            || params.get("assets").is_none()
            || targets.len() != 1
            || raw.len() > 16 * 1024
        {
            return Err(EngineError::BadParam(
                "expected-description requires regeneration of one selected asset".into(),
            ));
        }
        Some(
            serde_json::from_str(raw)
                .map_err(|_| EngineError::BadParam("invalid expected description".into()))?,
        )
    } else {
        None
    };
    Ok(Selection {
        catalogue,
        collection,
        targets,
        regenerate,
        expected_description,
    })
}

#[derive(Default)]
struct Counts {
    generated: u64,
    unchanged: u64,
    current: u64,
    unavailable: u64,
    changed: u64,
}

impl Counts {
    fn summary(&self, cancelled: bool) -> Outcome {
        let prefix = if cancelled {
            "Cancelled. Completed descriptions saved."
        } else {
            "Descriptions complete."
        };
        let mut text = format!(
            "{prefix} Generated {}, current {}, unavailable previews {}, changed assets {}.",
            self.generated, self.current, self.unavailable, self.changed
        );
        if self.unchanged > 0 {
            text.push_str(&format!(
                " Identical results: {}. Kept the saved descriptions.",
                self.unchanged
            ));
        }
        if self.unavailable > 0 {
            text.push_str(
                " Run previews <catalogue> generate where the originals are available, then retry.",
            );
        }
        Outcome::text(text)
    }
}

fn generate(
    ctx: &mut Context,
    params: &Params,
    model: &str,
    mut caption: impl FnMut(&PreviewImage) -> Result<String>,
) -> Result<Outcome> {
    let selection = run_atomic_with_lock(ctx, "describe", false, |ctx| selection(ctx, params))?;
    let mut counts = Counts::default();
    let total = selection.targets.len() as u64;
    let report = |ctx: &Context, completed| {
        ctx.report_scan_progress(ScanProgress {
            phase: ScanPhase::Processing,
            completed,
            total: Some(total),
        })
    };
    report(ctx, 0);
    for (index, target) in selection.targets.iter().enumerate() {
        if ctx.check_cancelled().is_err() {
            return Ok(counts.summary(true));
        }
        if let Some((image, previous)) = prepare(ctx, &selection, target, model, &mut counts)? {
            let (id, uid, source_hash) = target;
            let text = caption(&image)?;
            let description = Description {
                text,
                model: model.into(),
                asset_uid: uid.clone(),
                source_hash: source_hash
                    .clone()
                    .ok_or_else(|| EngineError::Internal("missing source hash".into()))?,
                preview_hash: image.hash,
            };
            run_atomic_with_lock(ctx, "describe", true, |ctx| {
                publish(
                    ctx,
                    &selection,
                    *id,
                    previous.as_ref(),
                    &description,
                    &mut counts,
                )
            })?;
        }
        report(ctx, (index as u64).saturating_add(1));
    }
    Ok(counts.summary(false))
}

fn prepare(
    ctx: &Context,
    selection: &Selection,
    (id, uid, hash): &Target,
    model: &str,
    counts: &mut Counts,
) -> Result<Option<(PreviewImage, Option<Description>)>> {
    let Some(asset) = ctx
        .catalog()
        .asset(*id)?
        .filter(|a| a.uid == *uid && a.content_hash == *hash)
    else {
        counts.changed += 1;
        return Ok(None);
    };
    let previous = ctx.catalog().description(*id)?;
    if selection
        .expected_description
        .as_ref()
        .is_some_and(|expected| previous.as_ref() != Some(expected))
    {
        return Err(EngineError::BadParam(
            "The saved description changed. Review it and try again.".into(),
        ));
    }
    if !selection.regenerate && previous.as_ref().is_some_and(|d| d.model == model) {
        counts.current += 1;
        return Ok(None);
    }
    if let Some(reference) = ctx.catalog().preview(*id)? {
        if Some(&reference.source_hash) == hash.as_ref()
            && previews::current_generator(
                ctx,
                &reference,
                icatalog_media::generator_version(asset.format.as_deref()),
            )?
        {
            match preview::read_image(ctx, asset.name, reference) {
                Ok(image) => return Ok(Some((image, previous))),
                Err(
                    EngineError::Unsupported(_)
                    | EngineError::MissingPreview(_)
                    | EngineError::InvalidPreview(_)
                    | EngineError::CorruptPreview
                    | EngineError::BadParam(_)
                    | EngineError::Io(_),
                ) => {}
                Err(error) => return Err(error),
            }
        }
    }
    counts.unavailable += 1;
    Ok(None)
}

fn publish(
    ctx: &Context,
    selection: &Selection,
    id: i64,
    previous: Option<&Description>,
    description: &Description,
    counts: &mut Counts,
) -> Result<()> {
    ctx.verify_in_place_catalogue()?;
    let catalog = ctx.catalog();
    if require_catalogue(ctx)?.id != selection.catalogue || catalog.is_replica()? {
        return Err(EngineError::Unsupported(
            "catalogue changed during generation; reopen it".into(),
        ));
    }
    if let Some((collection, uid)) = &selection.collection {
        if catalog
            .collection(*collection)?
            .is_none_or(|row| row.uid != *uid)
        {
            return Err(EngineError::Unsupported(
                "Collection changed during generation; select it again".into(),
            ));
        }
    }
    if catalog.asset(id)?.is_none_or(|a| {
        a.uid != description.asset_uid || a.content_hash.as_ref() != Some(&description.source_hash)
    }) || catalog.preview(id)?.is_none_or(|p| {
        p.hash != description.preview_hash || p.source_hash != description.source_hash
    }) {
        counts.changed += 1;
    } else {
        // Another worker may have published a different result while we
        // decoded this preview. Preserve its result and report the change.
        let current = catalog.description(id)?;
        match current.as_ref() {
            result if result != previous => counts.changed += 1,
            Some(d) if d == description => {
                counts.generated += 1;
                counts.unchanged += 1;
            }
            _ => {
                catalog.store_description(id, description)?;
                counts.generated += 1;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
