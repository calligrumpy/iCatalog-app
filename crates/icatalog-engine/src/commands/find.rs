use super::{
    is_initialised,
    semantic::{SearchOptions, MIN_SIMILARITY, SHOW_SCORES},
};
use crate::{Command, Context, Outcome, ParamSpec, Params, Result};
use icatalog_catalog::AssetQuery;

pub(crate) struct Find;

impl Command for Find {
    fn id(&self) -> &'static str {
        "find"
    }
    fn label(&self) -> &'static str {
        "Find assets"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            MIN_SIMILARITY,
            SHOW_SCORES,
            ParamSpec {
                name: "query",
                required: true,
                positional: true,
                doc: "nearest SigLIP 2 images when indexed, plus name, path or description substrings",
            },
            ParamSpec {
                name: "text-only",
                required: false,
                positional: false,
                doc: "skip semantic ranking and only match text",
            },
            ParamSpec {
                name: "description-only",
                required: false,
                positional: false,
                doc: "match only generated descriptions",
            },
            ParamSpec {
                name: "keyword",
                required: false,
                positional: false,
                doc: "keyword the asset must carry",
            },
            ParamSpec {
                name: "rating",
                required: false,
                positional: false,
                doc: "minimum rating 0-5; zero includes assets without annotations",
            },
            ParamSpec {
                name: "label",
                required: false,
                positional: false,
                doc: "exact color category 1-10; 0 finds items without a category",
            },
            ParamSpec {
                name: "limit",
                required: false,
                positional: false,
                doc: "maximum number of assets to list",
            },
            ParamSpec {
                name: "collection",
                required: false,
                positional: false,
                doc: "restrict to members of this collection id",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        let query = params.require("query")?;
        let options = SearchOptions::parse(params)?;
        let text_only = match params.get("text-only") {
            None => false,
            Some("true") if params.get("description-only").is_none() => true,
            _ => {
                return Err(crate::EngineError::BadParam(
                    "use either --text-only or --description-only".into(),
                ))
            }
        };
        if (text_only || params.get("description-only").is_some())
            && params.get(MIN_SIMILARITY.name).is_some()
        {
            return Err(crate::EngineError::BadParam(
                "--min-similarity requires visual search".into(),
            ));
        }
        // The default remains usable offline if a local model or cache is
        // unavailable. The explicit semantic search command reports errors.
        let matches = if !text_only
            && !query.trim().is_empty()
            && params.get("description-only").is_none()
            && crate::semantic_available(ctx)
        {
            match super::semantic::search(ctx, query) {
                Ok(matches) => Some(matches),
                Err(crate::EngineError::Unsupported(_) | crate::EngineError::Io(_)) => None,
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        crate::registry::run_atomic_with_lock(ctx, "find", false, |ctx| {
            let keyword = params.get("keyword").map(str::to_owned);
            let min_rating = params.get_i64("rating")?;
            let label = params.get_i64("label")?;
            let limit = params.get_i64("limit")?;
            let mut q = AssetQuery {
                collection_id: super::collection::filter_id(ctx, params)?,
                keyword,
                min_rating,
                label,
                limit,
                ..Default::default()
            };
            match params.get("description-only") {
                None => q.text_like = Some(query.to_owned()),
                Some("true") => q.description_like = Some(query.to_owned()),
                Some(_) => {
                    return Err(crate::EngineError::BadParam(
                        "expected --description-only".into(),
                    ))
                }
            }
            let hits = match matches {
                Some(matches) => matches.apply_at(ctx.catalog(), &mut q, options.minimum)?,
                None => Vec::new(),
            };
            Ok(options.table(
                ctx.catalog().query_assets(&q)?,
                query,
                &hits,
                q.description_like.is_some(),
            ))
        })
    }
}
