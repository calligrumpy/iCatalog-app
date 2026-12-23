use super::{is_initialised, require_catalogue};
use crate::{Command, Context, EngineError, Outcome, ParamSpec, Params, Result};
use icatalog_catalog::{Annotation, MAX_LABEL};
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) struct Edit;

impl Command for Edit {
    fn id(&self) -> &'static str {
        "edit"
    }
    fn label(&self) -> &'static str {
        "Edit assets' keywords, rating and category"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "id",
                required: false,
                positional: false,
                doc: "asset row id to edit (see `list`)",
            },
            ParamSpec {
                name: "assets",
                required: false,
                positional: false,
                doc: "comma-separated asset row ids to edit together (maximum 32000)",
            },
            ParamSpec {
                name: "asset-uids",
                required: false,
                positional: false,
                doc: "JSON array of expected asset UIDs in selection order",
            },
            ParamSpec {
                name: "expected-generation",
                required: false,
                positional: false,
                doc: "reject the edit if the catalogue changed since review",
            },
            ParamSpec {
                name: "rating",
                required: false,
                positional: false,
                doc: "set rating 0-5",
            },
            ParamSpec {
                name: "label",
                required: false,
                positional: false,
                doc: "set color category 1-10, or clear it with 0",
            },
            ParamSpec {
                name: "keyword",
                required: false,
                positional: false,
                doc: "add keyword(s); comma-separated for several",
            },
            ParamSpec {
                name: "keyword-exact",
                required: false,
                positional: false,
                doc: "add one keyword verbatim, including commas",
            },
            ParamSpec {
                name: "remove-keyword",
                required: false,
                positional: false,
                doc: "remove keyword(s); comma-separated for several",
            },
            ParamSpec {
                name: "remove-keyword-exact",
                required: false,
                positional: false,
                doc: "remove one keyword verbatim, including commas",
            },
            ParamSpec {
                name: "clear-keywords",
                required: false,
                positional: false,
                doc: "remove every keyword ('true')",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        let catalogue = require_catalogue(ctx)?;
        let ids = asset_ids(params)?;
        verify_asset_uids(ctx, params, &ids)?;
        if params
            .get_i64("expected-generation")?
            .is_some_and(|generation| generation != catalogue.generation)
        {
            return Err(EngineError::BadParam(
                "catalogue changed since review. Check the current annotations and try again."
                    .into(),
            ));
        }

        let rating = params
            .get("rating")
            .map(|v| bounded(v, "rating", 5))
            .transpose()?;
        let label = params
            .get("label")
            .map(|v| bounded(v, "label", MAX_LABEL))
            .transpose()?;
        let mut add_names = names(params.get("keyword"), "--keyword")?;
        let mut remove_names = names(params.get("remove-keyword"), "--remove-keyword")?;
        if let Some(name) = params.get("keyword-exact") {
            add_names.push(exact_name(name, "--keyword-exact")?);
        }
        if let Some(name) = params.get("remove-keyword-exact") {
            remove_names.push(exact_name(name, "--remove-keyword-exact")?);
        }
        let clear = match params.get("clear-keywords") {
            None => false,
            Some("true") => true,
            Some("false") => false,
            Some(v) => {
                return Err(EngineError::BadParam(format!(
                    "--clear-keywords must be 'true' or 'false' (got '{v}')"
                )));
            }
        };
        if rating.is_none()
            && label.is_none()
            && add_names.is_empty()
            && remove_names.is_empty()
            && !clear
        {
            return Err(EngineError::BadParam(
                "no edits requested (--rating, --label, --keyword, --keyword-exact, --remove-keyword, --remove-keyword-exact or --clear-keywords)"
                    .into(),
            ));
        }

        let conflicts = ctx.pending_conflicts(&catalogue.id)?;
        let mut changed = 0;
        let mut single_result = None;
        for id in &ids {
            let asset = ctx
                .catalog()
                .asset(*id)?
                .ok_or_else(|| EngineError::BadParam(format!("no such asset: {id}")))?;
            if let Some(state) = &conflicts {
                if state.has_conflict(&format!("asset:{}", asset.uid))? {
                    return Err(EngineError::Unsupported(
                        "finish sync recovery before editing this asset".into(),
                    ));
                }
            }
            let changes = apply_edit(ctx, *id, rating, label, &add_names, &remove_names, clear)?;
            if !changes.is_empty() {
                changed += 1;
            }
            if ids.len() == 1 {
                single_result = Some(if changes.is_empty() {
                    format!(
                        "asset {id} ({}) already has these values; nothing changed",
                        asset.name
                    )
                } else {
                    format!("edited asset {id} ({}): {}", asset.name, changes.join(", "))
                });
            }
        }
        if let Some(result) = single_result {
            return Ok(Outcome::text(result));
        }
        Ok(Outcome::text(format!(
            "edited {changed} of {} assets",
            ids.len()
        )))
    }
}

pub(super) fn verify_asset_uids(ctx: &Context, params: &Params, ids: &[i64]) -> Result<()> {
    let Some(raw) = params.get("asset-uids") else {
        return Ok(());
    };
    if raw.len() > 4_096_000 {
        return Err(EngineError::BadParam(
            "asset identities are too long".into(),
        ));
    }
    let uids: Vec<String> = serde_json::from_str(raw)
        .map_err(|_| EngineError::BadParam("invalid asset identities".into()))?;
    if uids.len() != ids.len() {
        return Err(EngineError::BadParam(
            "asset identities do not match selection".into(),
        ));
    }
    for (id, uid) in ids.iter().zip(uids) {
        if ctx
            .catalog()
            .asset(*id)?
            .is_none_or(|asset| asset.uid != uid)
        {
            return Err(EngineError::BadParam(
                "selected asset changed; select it again".into(),
            ));
        }
    }
    Ok(())
}

fn apply_edit(
    ctx: &mut Context,
    id: i64,
    rating: Option<i64>,
    label: Option<i64>,
    add_names: &[String],
    remove_names: &[String],
    clear: bool,
) -> Result<Vec<String>> {
    let mut changes: Vec<String> = Vec::new();
    let existing = ctx.catalog().asset_keywords(id)?;
    let present: HashSet<&str> = existing
        .iter()
        .map(|keyword| keyword.name.as_str())
        .collect();
    let mut desired: HashSet<String> = present.iter().map(|name| (*name).to_owned()).collect();

    desired.extend(add_names.iter().cloned());
    for name in remove_names {
        desired.remove(name);
    }
    if clear {
        desired.clear();
    }

    let mut added = HashSet::new();
    for name in add_names {
        if !desired.contains(name) || present.contains(name.as_str()) || !added.insert(name) {
            continue;
        }
        let kid = ctx.catalog().ensure_keyword(name, None)?;
        ctx.catalog().add_asset_keyword(id, kid)?;
        changes.push(format!("+{name}"));
    }
    for k in &existing {
        if !desired.contains(&k.name) {
            ctx.catalog().remove_asset_keyword(id, k.id)?;
            if !clear {
                changes.push(format!("-{}", k.name));
            }
        }
    }
    if clear && !existing.is_empty() {
        changes.push("keywords cleared".to_string());
    }

    if rating.is_some() || label.is_some() {
        let mut ann = ctx.catalog().annotation(id)?.unwrap_or(Annotation {
            asset_id: id,
            rating: 0,
            label: 0,
            caption: None,
            headline: None,
            creator: None,
            copyright: None,
            updated_utc: None,
        });
        let mut annotation_changed = false;
        if let Some(r) = rating {
            if r != ann.rating {
                ann.rating = r;
                annotation_changed = true;
                changes.push(format!("rating {r}"));
            }
        }
        if let Some(l) = label {
            if l != ann.label {
                ann.label = l;
                annotation_changed = true;
                changes.push(format!("label {l}"));
            }
        }
        if annotation_changed {
            ann.updated_utc = Some(utc_iso_now());
            ctx.catalog().set_annotation(&ann)?;
        }
    }

    Ok(changes)
}

pub(super) fn asset_ids(params: &Params) -> Result<Vec<i64>> {
    match (params.get_i64("id")?, params.get("assets")) {
        (Some(id), None) if id > 0 => Ok(vec![id]),
        (None, Some(raw)) => {
            if raw.len() > 704_000 {
                return Err(EngineError::BadParam(
                    "assets is too long (maximum 32000 ids)".into(),
                ));
            }
            let mut ids = Vec::new();
            let mut seen = HashSet::new();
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
                            "assets must be comma-separated positive integer ids".into(),
                        )
                    })?;
                if seen.insert(id) {
                    ids.push(id);
                }
            }
            Ok(ids)
        }
        (Some(_), Some(_)) => Err(EngineError::BadParam(
            "use either id or assets, not both".into(),
        )),
        _ => Err(EngineError::BadParam("provide id or assets".into())),
    }
}

/// Split a comma-separated keyword parameter into trimmed, non-empty names.
fn names(v: Option<&str>, option: &str) -> Result<Vec<String>> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    let out: Vec<String> = v
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if out.is_empty() {
        return Err(EngineError::BadParam(format!(
            "{option} needs at least one name"
        )));
    }
    Ok(out)
}

fn exact_name(name: &str, option: &str) -> Result<String> {
    if name.trim().is_empty() {
        return Err(EngineError::BadParam(format!("{option} needs a name")));
    }
    Ok(name.to_owned())
}

/// Parse `0..=max`; anything else (non-integer or out of range) is a `BadParam`.
fn bounded(v: &str, name: &str, max: i64) -> Result<i64> {
    let n = v.parse::<i64>().map_err(|_| {
        EngineError::BadParam(format!("{name} must be an integer 0-{max} (got '{v}')"))
    })?;
    if !(0..=max).contains(&n) {
        return Err(EngineError::BadParam(format!(
            "{name} must be an integer 0-{max} (got '{v}')"
        )));
    }
    Ok(n)
}

/// Current time as `YYYY-MM-DDTHH:MM:SSZ` (UTC).
pub(super) fn utc_iso_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Day number to a civil (proleptic Gregorian) date.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}
