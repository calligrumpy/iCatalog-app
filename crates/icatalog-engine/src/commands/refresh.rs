//! Refresh one recorded original without walking its folder.
use super::media_root::MediaRoot;
use super::scan::{refresh_opened, Ingested, MAX_DEPTH};
use super::{is_initialised, require_catalogue};
use crate::{Command, Context, EngineError, Outcome, ParamSpec, Params, Result};
use icatalog_catalog::Asset;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path};

pub(crate) struct Refresh;

impl Command for Refresh {
    fn id(&self) -> &'static str {
        "refresh"
    }

    fn label(&self) -> &'static str {
        "Refresh one catalogued asset from its original"
    }

    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "id",
                required: true,
                positional: false,
                doc: "asset ID to refresh",
            },
            ParamSpec {
                name: "uid",
                required: false,
                positional: false,
                doc: "expected stable asset UID",
            },
        ]
    }

    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
            && !ctx.is_read_only()
            && matches!(ctx.catalog().is_replica(), Ok(false))
    }

    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        require_catalogue(ctx)?;
        let id = params
            .get_i64("id")?
            .filter(|&id| id > 0)
            .ok_or_else(|| EngineError::BadParam("id must be a positive asset ID".into()))?;
        let asset = ctx
            .catalog()
            .asset(id)?
            .ok_or_else(|| EngineError::BadParam(format!("asset {id} does not exist")))?;
        if params.get("uid").is_some_and(|uid| uid != asset.uid) {
            return Err(EngineError::BadParam(
                "this row now belongs to a different asset; reopen the catalogue and select the asset again".into(),
            ));
        }
        refresh(ctx, asset)
    }
}

fn refresh(ctx: &Context, asset: Asset) -> Result<Outcome> {
    let path = Path::new(&asset.path);
    if !path.is_absolute() || asset.path_raw.is_some() {
        return Err(EngineError::Unsupported(
            "Refresh needs an absolute original path on this computer".into(),
        ));
    }
    let source_id = match asset.folder_id {
        Some(folder) => {
            ctx.catalog()
                .folder(folder)?
                .ok_or_else(|| {
                    EngineError::BadParam("asset folder is missing from the catalogue".into())
                })?
                .source_id
        }
        None => None,
    };
    let source = match source_id {
        Some(id) => Some(ctx.catalog().source(id)?.ok_or_else(|| {
            EngineError::BadParam("asset source is missing from the catalogue".into())
        })?),
        None => None,
    };
    let root = match &source {
        Some(source) => source
            .last_mount_path
            .as_deref()
            .map(Path::new)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| {
                EngineError::Unsupported(format!("Source {} is offline", source.label))
            })?,
        None => path
            .parent()
            .ok_or_else(|| EngineError::BadParam("original has no parent directory".into()))?,
    };
    let relative = path
        .strip_prefix(root)
        .ok()
        .filter(|path| valid_relative(path))
        .ok_or_else(|| {
            EngineError::BadParam("original path is outside its source or is invalid".into())
        })?;
    let name = asset.name.clone();
    let resolved = match fs::canonicalize(root) {
        Ok(resolved) => resolved,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return match source {
                Some(source) => Err(EngineError::Unsupported(format!(
                    "Source {} is offline",
                    source.label
                ))),
                None => mark_missing(ctx, &asset),
            };
        }
        Err(error) => return Err(cannot_refresh(&name, error)),
    };
    let root_dir = MediaRoot::open(resolved).map_err(|error| cannot_refresh(&name, error))?;
    let file = match root_dir.open_file(relative) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            // The root can disappear between the initial check and the probe.
            if let Some(source) = &source {
                if !root_dir.still_at(root).unwrap_or(false) {
                    return Err(EngineError::Unsupported(format!(
                        "Source {} is offline",
                        source.label
                    )));
                }
            }
            return mark_missing(ctx, &asset);
        }
        Err(error) => return Err(cannot_refresh(&name, error)),
    };
    match refresh_opened(ctx, file, asset)? {
        Ingested::Changed { errors: 0 } => Ok(Outcome::text(format!("Refreshed {name}"))),
        Ingested::Changed { .. } => Ok(Outcome::text(format!(
            "Refreshed {name} (some metadata could not be read)"
        ))),
        Ingested::Unchanged => Ok(Outcome::text(format!("{name} is up to date"))),
        Ingested::Skipped(reason) => Err(cannot_refresh(&name, reason.label())),
        Ingested::Failed => Err(cannot_refresh(&name, "original could not be read")),
        Ingested::Added { .. } | Ingested::Duplicate => Err(EngineError::Internal(
            "refresh did not select the existing asset".into(),
        )),
    }
}

fn valid_relative(path: &Path) -> bool {
    #[cfg(windows)]
    if path.to_str().is_none_or(|path| path.contains(':')) {
        return false;
    }
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        && path.components().count() <= MAX_DEPTH + 1
}

fn mark_missing(ctx: &Context, asset: &Asset) -> Result<Outcome> {
    if !asset.missing {
        ctx.catalog().set_asset_missing(asset.id, true)?;
    }
    Ok(Outcome::text(format!(
        "Original is missing: {}",
        asset.name
    )))
}

fn cannot_refresh(name: &str, error: impl std::fmt::Display) -> EngineError {
    EngineError::Unsupported(format!("Cannot refresh {name}: {error}"))
}
