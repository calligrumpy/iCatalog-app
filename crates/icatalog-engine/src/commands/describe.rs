//! Resumable, local captioning. Only selection and result publication need
//! transactions. In particular, model loading and inference hold no SQLite lock.
use super::{collection, is_initialised, require_catalogue};
use crate::{Command, Context, EngineError, Outcome, ParamSpec, Params, Result};

pub(crate) struct Describe;

impl Command for Describe {
    fn id(&self) -> &'static str {
        "describe"
    }
    fn label(&self) -> &'static str {
        "Generate or show local image descriptions"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "action",
                required: true,
                positional: true,
                doc: "generate (requires the descriptions feature) | show",
            },
            ParamSpec {
                name: "model",
                required: false,
                positional: false,
                doc: "smolvlm (default), blip or florence2. Generating with another model replaces each successfully processed description",
            },
            ParamSpec {
                name: "regenerate",
                required: false,
                positional: false,
                doc: "run the model again even for current descriptions",
            },
            ParamSpec {
                name: "expected-description",
                required: false,
                positional: false,
                doc: "JSON description shown before regenerating a single selected asset",
            },
            ParamSpec {
                name: "id",
                required: false,
                positional: false,
                doc: "asset ID for show",
            },
            ParamSpec {
                name: "assets",
                required: false,
                positional: false,
                doc: "generate for comma-separated asset IDs (maximum 32000)",
            },
            ParamSpec {
                name: "collection",
                required: false,
                positional: false,
                doc: "generate for one manual or Smart Collection",
            },
            ParamSpec {
                name: "all",
                required: false,
                positional: false,
                doc: "generate for the whole catalogue",
            },
            ParamSpec {
                name: "asset-uids",
                required: false,
                positional: false,
                doc: "JSON array of expected asset UIDs in selection order",
            },
            ParamSpec {
                name: "collection-uid",
                required: false,
                positional: false,
                doc: "expected Collection UID",
            },
            ParamSpec {
                name: "catalogue-id",
                required: false,
                positional: false,
                doc: "expected catalogue identity",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        match params.require("action")? {
            "show" => {
                if [
                    "model",
                    "regenerate",
                    "expected-description",
                    "assets",
                    "collection",
                    "all",
                    "asset-uids",
                    "collection-uid",
                ]
                .iter()
                .any(|key| params.get(key).is_some())
                {
                    return Err(EngineError::BadParam(
                        "show requires only --id <asset>".into(),
                    ));
                }
                check_catalogue(ctx, params)?;
                let id = collection::positive_id(params, "id")?;
                if ctx.catalog().asset(id)?.is_none() {
                    return Err(EngineError::BadParam(format!("no such asset: {id}")));
                }
                Ok(match ctx.catalog().description(id)? {
                    Some(description) => Outcome::text(format!(
                        "{}\nModel: {}",
                        description.text, description.model
                    )),
                    None => Outcome::text("No current generated description."),
                })
            }
            "generate" => generate_descriptions(ctx, params),
            _ => Err(EngineError::BadParam(
                "describe expects generate or show".into(),
            )),
        }
    }
}

fn check_catalogue(ctx: &Context, params: &Params) -> Result<String> {
    let id = require_catalogue(ctx)?.id;
    if params
        .get("catalogue-id")
        .is_some_and(|expected| expected != id)
    {
        return Err(EngineError::BadParam(
            "catalogue changed; reopen it before continuing".into(),
        ));
    }
    Ok(id)
}

#[cfg(any(test, all(feature = "descriptions", not(target_arch = "wasm32"))))]
mod generation;
#[cfg(all(feature = "descriptions", not(target_arch = "wasm32")))]
use generation::generate_descriptions;
#[cfg(not(all(feature = "descriptions", not(target_arch = "wasm32"))))]
fn generate_descriptions(_ctx: &mut Context, _params: &Params) -> Result<Outcome> {
    Err(EngineError::Unsupported("Generation requires the descriptions feature. For the default SmolVLM model, run task model:smolvlm, then task cli:describe -- <catalogue> generate <selection>.".into()))
}
