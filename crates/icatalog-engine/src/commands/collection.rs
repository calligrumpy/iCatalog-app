use super::{asset_table, is_initialised, require_catalogue};
use crate::{Command, Context, EngineError, Outcome, ParamSpec, Params, Result};
use icatalog_catalog::AssetQuery;

pub(crate) struct Collection;

impl Command for Collection {
    fn id(&self) -> &'static str {
        "collection"
    }

    fn label(&self) -> &'static str {
        "Preview, create, convert, rename, delete and browse manual and Smart Collections"
    }

    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "action",
                required: true,
                positional: true,
                doc: "list | create | create-smart | preview-smart | convert-smart | convert-manual | rename | delete | rules | set-rules | show | add | remove. convert-smart replaces membership with rules. convert-manual saves all current matches. preview-smart counts unsaved rules. set-rules replaces all rules",
            },
            ParamSpec {
                name: "name",
                required: false,
                positional: false,
                doc: "collection name for create/create-smart/rename; optional with set-rules to rename atomically (1-1024 bytes after trimming)",
            },
            ParamSpec {
                name: "id",
                required: false,
                positional: false,
                doc: "collection id for show/add/remove/rename/delete/rules/set-rules/convert-smart/convert-manual (see collection list)",
            },
            ParamSpec {
                name: "expected-uid",
                required: false,
                positional: false,
                doc: "expected stable Collection UID for a selected Collection",
            },
            ParamSpec {
                name: "expected-revision",
                required: false,
                positional: false,
                doc: "reviewed local revision for delete or conversion, with expected-uid",
            },
            ParamSpec {
                name: "expected-generation",
                required: false,
                positional: false,
                doc: "reviewed catalogue generation for conversion, with expected-uid and expected-revision",
            },
            ParamSpec {
                name: "expected-name",
                required: false,
                positional: false,
                doc: "original Collection name for rename or set-rules, with expected-uid",
            },
            ParamSpec {
                name: "expected-rules-json",
                required: false,
                positional: false,
                doc: "original Smart rules for set-rules, with expected-uid",
            },
            ParamSpec {
                name: "asset-uids",
                required: false,
                positional: false,
                doc: "JSON array of expected asset UIDs in selection order",
            },
            ParamSpec {
                name: "asset",
                required: false,
                positional: false,
                doc: "asset id for add/remove (see list); repeated operations are harmless",
            },
            ParamSpec {
                name: "format",
                required: false,
                positional: false,
                doc: "Smart Collection: any listed format/extension, ignoring ASCII case (e.g. jpg,png); separate with commas, semicolons or spaces",
            },
            ParamSpec {
                name: "rules-json",
                required: false,
                positional: false,
                doc: "Smart Collection: grouped all/any JSON expression; mutually exclusive with individual rule options",
            },
            ParamSpec {
                name: "output",
                required: false,
                positional: false,
                doc: "collection rules only: json exports rules for reuse with --rules-json; omit for readable rules",
            },
            ParamSpec {
                name: "captured-from",
                required: false,
                positional: false,
                doc: "Smart Collection: inclusive local capture date, YYYY-MM-DD",
            },
            ParamSpec {
                name: "captured-to",
                required: false,
                positional: false,
                doc: "Smart Collection: inclusive local capture end date, YYYY-MM-DD",
            },
            ParamSpec {
                name: "camera",
                required: false,
                positional: false,
                doc: "Smart Collection: camera make/model contains this text (ASCII case-insensitive)",
            },
            ParamSpec {
                name: "lens",
                required: false,
                positional: false,
                doc: "Smart Collection: lens contains this text (ASCII case-insensitive)",
            },
            ParamSpec {
                name: "min-rating",
                required: false,
                positional: false,
                doc: "Smart Collection: minimum rating 0-5 (absent annotations count as zero)",
            },
            ParamSpec {
                name: "max-rating",
                required: false,
                positional: false,
                doc: "Smart Collection: inclusive maximum rating 0-5; must not be below min-rating",
            },
            ParamSpec {
                name: "label",
                required: false,
                positional: false,
                doc: "Smart Collection: exact color category 1-10; 0 matches items without a category",
            },
            ParamSpec {
                name: "keyword",
                required: false,
                positional: false,
                doc: "Smart Collection: exact keyword name",
            },
            ParamSpec {
                name: "text",
                required: false,
                positional: false,
                doc: "Smart Collection: filename/path contains this text (case-insensitive); individual rule options are ANDed",
            },
            ParamSpec {
                name: "assets",
                required: false,
                positional: false,
                doc: "comma-separated asset ids for atomic add/remove; use asset or assets, not both (up to 32000 ids)",
            },
        ]
    }

    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }

    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        let catalogue = require_catalogue(ctx)?;
        let action = params.require("action")?;
        let allowed: &[&str] = match action {
            "list" | "preview-smart" => &[],
            "create" | "create-smart" => &["name"],
            "rename" => &["id", "name", "expected-uid", "expected-name"],
            "delete" => &["id", "expected-uid", "expected-revision"],
            "convert-smart" | "convert-manual" => &["id", "expected-uid", "expected-revision", "expected-generation"],
            "set-rules" => &["id", "name", "expected-uid", "expected-name", "expected-rules-json"],
            "rules" => &["id", "output"],
            "show" => &["id"],
            "add" | "remove" => &["id", "asset", "assets", "asset-uids", "expected-uid"],
            _ => {
                return Err(EngineError::BadParam(
                    "collection action must be list, create, create-smart, preview-smart, convert-smart, convert-manual, rename, delete, rules, set-rules, show, add or remove".into(),
                ))
            }
        };
        let allow_rules = matches!(
            action,
            "create-smart" | "preview-smart" | "set-rules" | "convert-smart"
        );
        for key in [
            "name",
            "id",
            "asset",
            "assets",
            "output",
            "expected-uid",
            "expected-revision",
            "expected-generation",
            "expected-name",
            "expected-rules-json",
            "asset-uids",
        ]
        .into_iter()
        .chain(super::smart_collection::RULE_KEYS.iter().copied())
        {
            if params.get(key).is_some()
                && !allowed.contains(&key)
                && !(allow_rules && super::smart_collection::RULE_KEYS.contains(&key))
            {
                return Err(EngineError::BadParam(format!(
                    "--{key} is not used by collection {action}"
                )));
            }
        }
        if matches!(
            action,
            "rename"
                | "set-rules"
                | "add"
                | "remove"
                | "delete"
                | "convert-smart"
                | "convert-manual"
        ) {
            if let Some(state) = ctx.pending_conflicts(&catalogue.id)? {
                let id = require_id(ctx, params, "id")?;
                if let Some(uid) = ctx.catalog().collection_uid_by_id(id)? {
                    if state.has_conflict(&format!("collection:{uid}"))? {
                        return Err(EngineError::Unsupported(
                            "finish sync recovery before changing this Collection".into(),
                        ));
                    }
                }
            }
        }
        if matches!(action, "rename" | "set-rules")
            && ["expected-uid", "expected-name", "expected-rules-json"]
                .iter()
                .any(|key| params.get(key).is_some())
        {
            let uid = params.require("expected-uid")?;
            let id = positive_id(params, "id")?;
            let current = ctx
                .catalog()
                .collection(id)?
                .ok_or_else(|| EngineError::BadParam(format!("no such collection: {id}")))?;
            if current.uid != uid
                || params
                    .get("expected-name")
                    .is_some_and(|name| name != current.name)
            {
                return Err(EngineError::BadParam(
                    "selected collection changed; select it again".into(),
                ));
            }
            if let Some(json) = params.get("expected-rules-json") {
                let expected = icatalog_catalog::SmartRules::from_json(json)
                    .map_err(|e| EngineError::BadParam(e.to_string()))?;
                if current
                    .rules
                    .as_ref()
                    .map(|r| r.canonical_expr())
                    .transpose()?
                    != Some(expected.canonical_expr()?)
                {
                    return Err(EngineError::BadParam(
                        "Smart Collection rules changed; reopen the editor and review the new rules".into(),
                    ));
                }
            }
        }
        match action {
            "preview-smart" => super::preview_smart::run(ctx, params),
            "create-smart" | "rules" | "set-rules" => super::smart_collection::run(ctx, params),
            "convert-smart" | "convert-manual" => {
                convert(ctx, params, action, catalogue.generation)
            }
            "list" => Ok(collection_table(ctx.catalog().all_collections()?)),
            "rename" => {
                let id = require_id(ctx, params, "id")?;
                let name = name(params)?;
                ctx.catalog().rename_collection(id, name)?;
                Ok(Outcome::text(format!("Renamed collection {id}: {name}")))
            }
            "delete" => {
                let id = require_id(ctx, params, "id")?;
                if let Some(revision) = params.get_i64("expected-revision")? {
                    let uid = params.require("expected-uid")?;
                    if ctx
                        .catalog()
                        .collection(id)?
                        .is_none_or(|c| c.uid != uid || c.revision != Some(revision))
                    {
                        return Err(EngineError::BadParam(
                            "Collection changed since confirmation. Refresh and review it again."
                                .into(),
                        ));
                    }
                }
                if let Some(uid) = params.get("expected-uid") {
                    ctx.catalog().delete_collection_if_uid(id, uid)?;
                } else {
                    ctx.catalog().delete_collection(id)?;
                }
                Ok(Outcome::text(format!("Deleted collection {id}")))
            }
            "create" => {
                let name = name(params)?;
                let id = ctx.catalog().insert_collection(name)?;
                let created = ctx
                    .catalog()
                    .collection(id)?
                    .ok_or_else(|| EngineError::Internal("new collection is missing".into()))?;
                Ok(collection_table(vec![created]))
            }
            "show" => {
                let id = require_id(ctx, params, "id")?;
                Ok(asset_table(ctx.catalog().query_assets(&AssetQuery {
                    collection_id: Some(id),
                    ..Default::default()
                })?))
            }
            "add" | "remove" => {
                let id = require_id(ctx, params, "id")?;
                if let Some(uid) = params.get("expected-uid") {
                    if ctx.catalog().collection_uid_by_id(id)?.as_deref() != Some(uid) {
                        return Err(EngineError::BadParam(
                            "selected collection changed; select it again".into(),
                        ));
                    }
                }
                if ctx.catalog().smart_rules(id)?.is_some() {
                    return Err(EngineError::BadParam(
                        "Smart Collection membership is determined by its rules".into(),
                    ));
                }
                let assets = asset_ids(params)?;
                super::edit::verify_asset_uids(ctx, params, &assets)?;
                for asset in &assets {
                    if ctx.catalog().asset(*asset)?.is_none() {
                        return Err(EngineError::BadParam(format!("no such asset: {asset}")));
                    }
                }
                for asset in &assets {
                    if action == "add" {
                        ctx.catalog().add_to_collection(id, *asset)?;
                    } else {
                        ctx.catalog().remove_from_collection(id, *asset)?;
                    }
                }
                let state = if action == "add" { "in" } else { "not in" };
                if assets.len() == 1 {
                    if let Some(asset) = assets.first() {
                        return Ok(Outcome::text(format!(
                            "asset {asset} is {state} collection {id}"
                        )));
                    }
                }
                Ok(Outcome::text(format!(
                    "{} assets are {state} collection {id}",
                    assets.len()
                )))
            }
            _ => Err(EngineError::BadParam("invalid collection action".into())),
        }
    }
}

fn convert(ctx: &Context, params: &Params, action: &str, generation: i64) -> Result<Outcome> {
    let id = positive_id(params, "id")?;
    let collection = ctx
        .catalog()
        .collection(id)?
        .ok_or_else(|| EngineError::BadParam(format!("no such collection: {id}")))?;
    let revision = collection.revision.ok_or_else(|| {
        EngineError::Unsupported(
            "Collection revision is missing. Repair the catalogue before converting.".into(),
        )
    })?;
    let expected_generation = params.get_i64("expected-generation")?;
    let expected_revision = params.get_i64("expected-revision")?;
    if params.get("expected-uid").is_some()
        || expected_revision.is_some()
        || expected_generation.is_some()
    {
        let uid = params.require("expected-uid")?;
        let reviewed = expected_revision.ok_or_else(|| {
            EngineError::BadParam(
                "Collection conversion requires expected-revision with expected-uid".into(),
            )
        })?;
        if uid != collection.uid
            || reviewed != revision
            || expected_generation.is_some_and(|g| g != generation)
        {
            return Err(EngineError::BadParam(
                "Collection or catalogue changed. Refresh and review the conversion again.".into(),
            ));
        }
    }
    if action == "convert-smart" {
        let rules = super::smart_collection::parse(params)?;
        ctx.catalog().convert_to_smart(id, &rules)?;
        Ok(Outcome::text(format!(
            "Converted Collection {id} to Smart. Membership now follows the rules."
        )))
    } else {
        let count = ctx.catalog().convert_to_manual(id)?;
        Ok(Outcome::text(format!(
            "Converted Collection {id} to manual. Saved {count} matching {}.",
            if count == 1 { "asset" } else { "assets" }
        )))
    }
}

fn asset_ids(params: &Params) -> Result<Vec<i64>> {
    let Some(raw) = params.get("assets") else {
        return Ok(vec![positive_id(params, "asset")?]);
    };
    if params.get("asset").is_some() {
        return Err(EngineError::BadParam(
            "use either asset or assets, not both".into(),
        ));
    }
    if raw.len() > 704_000 {
        return Err(EngineError::BadParam(
            "assets is too long (maximum 32000 ids)".into(),
        ));
    }
    let mut ids = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (index, value) in raw.split(',').enumerate() {
        if index >= 32_000 {
            return Err(EngineError::BadParam(
                "select at most 32000 assets at once".into(),
            ));
        }
        let id = value
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|id| *id > 0)
            .ok_or_else(|| {
                EngineError::BadParam(
                    "assets must be a comma-separated list of positive integer ids".into(),
                )
            })?;
        if seen.insert(id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

fn collection_table(collections: Vec<icatalog_catalog::Collection>) -> Outcome {
    Outcome::table(
        vec!["id".into(), "name".into(), "kind".into()],
        collections
            .into_iter()
            .map(|c| {
                vec![
                    c.id.to_string(),
                    c.name,
                    if c.rules.is_some() { "smart" } else { "manual" }.into(),
                ]
            })
            .collect(),
    )
}

pub(super) fn positive_id(params: &Params, key: &str) -> Result<i64> {
    let id = params
        .get_i64(key)?
        .ok_or_else(|| EngineError::BadParam(format!("missing required parameter '{key}'")))?;
    if id <= 0 {
        return Err(EngineError::BadParam(format!(
            "{key} must be a positive integer"
        )));
    }
    Ok(id)
}

pub(super) fn require_id(ctx: &Context, params: &Params, key: &str) -> Result<i64> {
    let id = positive_id(params, key)?;
    if ctx.catalog().collection(id)?.is_none() {
        return Err(EngineError::BadParam(format!("no such collection: {id}")));
    }
    Ok(id)
}

pub(super) fn name(params: &Params) -> Result<&str> {
    let name = params.require("name")?.trim();
    if name.is_empty() || name.len() > 1024 || name.chars().any(char::is_control) {
        return Err(EngineError::BadParam(
            "collection name must be 1-1024 bytes and contain no control characters".into(),
        ));
    }
    Ok(name)
}

pub(super) fn filter_id(ctx: &Context, params: &Params) -> Result<Option<i64>> {
    params
        .get("collection")
        .map(|_| require_id(ctx, params, "collection"))
        .transpose()
}
