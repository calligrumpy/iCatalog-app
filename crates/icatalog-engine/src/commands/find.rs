use super::{asset_table, is_initialised};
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
            ParamSpec {
                name: "query",
                required: true,
                positional: true,
                doc: "substring to match against asset name, path or generated description",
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
        let query = params.require("query")?.to_owned();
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
            None => q.text_like = Some(query),
            Some("true") => q.description_like = Some(query),
            Some(_) => {
                return Err(crate::EngineError::BadParam(
                    "expected --description-only".into(),
                ))
            }
        }
        Ok(asset_table(ctx.catalog().query_assets(&q)?))
    }
}
