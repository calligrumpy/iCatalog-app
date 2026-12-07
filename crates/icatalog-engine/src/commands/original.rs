use super::is_initialised;
use crate::{Command, Context, EngineError, Outcome, ParamSpec, Params, Result};
use std::path::Path;

pub(crate) struct Original;

impl Command for Original {
    fn id(&self) -> &'static str {
        "original"
    }
    fn label(&self) -> &'static str {
        "Find an accessible original file"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "id",
                required: true,
                positional: false,
                doc: "asset ID; prints the locally accessible original path",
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
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        let id = params
            .get_i64("id")?
            .filter(|id| *id > 0)
            .ok_or_else(|| EngineError::BadParam("id must be a positive asset ID".into()))?;
        let asset = ctx
            .catalog()
            .asset(id)?
            .ok_or_else(|| EngineError::BadParam("asset does not exist".into()))?;
        if params.get("uid").is_some_and(|uid| uid != asset.uid) {
            return Err(EngineError::BadParam(
                "this row now belongs to a different asset; select the asset again".into(),
            ));
        }
        let path = Path::new(&asset.path);
        if !path.is_absolute() {
            return Err(EngineError::Unsupported(
                "Original file path is not absolute on this computer".into(),
            ));
        }
        let metadata = std::fs::metadata(path).map_err(|e| {
            EngineError::Unsupported(format!(
                "Cannot access original file {}: {e}",
                path.display()
            ))
        })?;
        if !metadata.is_file() {
            return Err(EngineError::Unsupported(
                "Original path is not a regular file".into(),
            ));
        }
        let file = std::fs::File::open(path).map_err(|e| {
            EngineError::Unsupported(format!(
                "Cannot access original file {}: {e}",
                path.display()
            ))
        })?;
        if !file
            .metadata()
            .map_err(|e| EngineError::Unsupported(format!("Cannot inspect original file: {e}")))?
            .is_file()
        {
            return Err(EngineError::Unsupported(
                "Original path is not a regular file".into(),
            ));
        }
        Ok(Outcome::text(asset.path))
    }
}
