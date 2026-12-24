//! The `sync` and `serve` commands. They live here rather than in the engine
//! registry because `icatalog-sync` (L3) sits above `icatalog-engine` (L2);
//! the L4 shells merge this registry with the engine's (AGENTS section 2).

use icatalog_engine::{
    Command, Context, EngineError, Outcome, ParamSpec, Params, Result as EngineResult,
    SyncCheckResult, SyncCheckStatus, SyncChoice, SyncConflict, SyncEntity, SyncEntityKind,
    SyncFieldConflict, SyncOutcome, SyncPhase, SyncProgress, SyncResolveResult, SyncRules,
    SyncSharedField, SyncValue,
};

use crate::client::{self, SyncAction, SyncReport};
use crate::error::SyncError;
use crate::journal::{self, RecoveryValue};
use crate::server;
use crate::transport::UreqTransport;

pub(crate) static ALL: &[&dyn Command] = &[
    &Sync,
    &SyncCheck,
    &SyncResolve,
    &Serve,
    &crate::clone::CloneCatalogue,
    &crate::update_check::CheckUpdates,
];

/// The sync command registry, merged with the engine's by the shells.
pub fn commands() -> &'static [&'static dyn Command] {
    ALL
}

/// Find a sync command by id.
pub fn find_command(id: &str) -> Option<&'static dyn Command> {
    ALL.iter().copied().find(|c| c.id() == id)
}

/// Ids of all sync commands.
pub fn command_ids() -> Vec<&'static str> {
    ALL.iter().map(|c| c.id()).collect()
}

/// Dispatch a sync command, converting a panic into an error (the last-resort
/// safety net, mirroring `icatalog_engine::dispatch_guarded`).
pub fn dispatch_guarded(ctx: &mut Context, id: &str, params: &Params) -> EngineResult<Outcome> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let cmd = find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
        if ctx.migrations_deferred()
            && (id == "serve" || (id == "sync" && params.get("preview").is_some()))
        {
            return Err(EngineError::Unsupported(
                "sync recovery is pending; inspect sync-resolve list and recover before serving this catalogue or fetching previews".into(),
            ));
        }
        if !cmd.enabled(ctx) {
            return Err(EngineError::Unsupported(format!(
                "command '{id}' is not available for this catalogue"
            )));
        }
        cmd.run(ctx, params)
    }))
    .unwrap_or_else(|_| {
        Err(EngineError::Internal(format!(
            "command '{id}' panicked; reopen the catalogue and check sync status"
        )))
    })
}

fn is_initialised(ctx: &Context) -> bool {
    matches!(ctx.catalog().catalogue(), Ok(Some(_)))
}

struct Sync;

struct SyncCheck;
impl Command for SyncCheck {
    fn id(&self) -> &'static str {
        "sync-check"
    }
    fn label(&self) -> &'static str {
        "Check whether this catalogue needs sync"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "url",
                required: true,
                positional: false,
                doc: "base URL of the sync service",
            },
            crate::security::TOKEN_FILE,
            crate::security::CA_FILE,
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> EngineResult<Outcome> {
        let base = params.require("url")?.trim().to_owned();
        validate_base(&base)?;
        let transport = UreqTransport::from_params(params, &base)?;
        ctx.report_progress(SyncProgress {
            phase: SyncPhase::Checking,
            completed: None,
            total: None,
        });
        let latched_required = ctx.sync_required()?;
        if crate::journal::recovery_phase(ctx)?.as_deref() == Some("snapshot_ready") {
            return Err(EngineError::Unsupported(
                "a snapshot is pending; run sync-resolve --action recover before sync-check".into(),
            ));
        }
        let (row, replica, baseline, base_generation, changes) = {
            let snapshot = ctx
                .catalog()
                .connection()
                .unchecked_transaction()
                .map_err(icatalog_catalog::CatalogError::from)?;
            let row = ctx
                .catalog()
                .catalogue()?
                .ok_or_else(|| EngineError::Unsupported("catalogue is not initialised".into()))?;
            let replica = ctx.catalog().is_replica()?;
            let baseline = ctx.catalog().replica_base()?;
            let changes = client::pending(ctx, &row.id, baseline.as_ref())?;
            snapshot
                .commit()
                .map_err(icatalog_catalog::CatalogError::from)?;
            (row, replica, baseline, changes.generation, changes)
        };
        if !replica {
            return Ok(Outcome::Sync(SyncOutcome::Check(SyncCheckResult {
                status: SyncCheckStatus::Untracked,
                catalogue_id: row.id.clone(),
                baseline_generation: None,
                local_generation: Some(row.generation),
                server_generation: None,
                replica,
                sync_required: latched_required,
                pending: Vec::new(),
                conflicts: Vec::new(),
                recovery_backup: crate::journal::recovery_backup(ctx)?,
            })));
        }
        let remote = match client::info(&transport, &base) {
            Ok(info) => info,
            Err(SyncError::Unreachable(reason)) => {
                ctx.report_progress(SyncProgress {
                    phase: SyncPhase::Deferred,
                    completed: None,
                    total: None,
                });
                return Ok(Outcome::Sync(SyncOutcome::Check(SyncCheckResult {
                    status: SyncCheckStatus::Unreachable(reason),
                    catalogue_id: row.id.clone(),
                    baseline_generation: baseline.as_ref().map(|(generation, _)| *generation),
                    local_generation: Some(row.generation),
                    server_generation: None,
                    replica,
                    sync_required: latched_required,
                    pending: changes.iter().map(pending_entity).collect(),
                    conflicts: journal_conflicts(ctx)?,
                    recovery_backup: crate::journal::recovery_backup(ctx)?,
                })));
            }
            Err(error) => return Err(error.into()),
        };
        if remote.id != row.id {
            return Err(EngineError::Internal(
                "server catalogue id does not match the local catalogue".into(),
            ));
        }
        if baseline.is_some() && remote.generation < base_generation {
            return Err(SyncError::Protocol(
                "server generation moved backwards; refusing to treat the replica as current"
                    .into(),
            )
            .into());
        }
        let required = latched_required
            || baseline.is_none()
            || !changes.is_empty()
            || remote.generation != base_generation;
        if required {
            ctx.set_sync_required(true)?;
        }
        ctx.report_progress(SyncProgress {
            phase: SyncPhase::Complete,
            completed: None,
            total: None,
        });
        Ok(Outcome::Sync(SyncOutcome::Check(SyncCheckResult {
            status: SyncCheckStatus::Reachable,
            catalogue_id: row.id.clone(),
            baseline_generation: baseline.as_ref().map(|(generation, _)| *generation),
            local_generation: Some(row.generation),
            server_generation: Some(remote.generation),
            replica,
            sync_required: required,
            pending: changes.iter().map(pending_entity).collect(),
            conflicts: journal_conflicts(ctx)?,
            recovery_backup: crate::journal::recovery_backup(ctx)?,
        })))
    }
}

struct SyncResolve;
impl Command for SyncResolve {
    fn id(&self) -> &'static str {
        "sync-resolve"
    }
    fn label(&self) -> &'static str {
        "Inspect and resolve sync conflicts"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "action",
                required: true,
                positional: false,
                doc: "list, show, choose, apply or recover",
            },
            ParamSpec {
                name: "key",
                required: false,
                positional: false,
                doc: "conflict key such as asset:<uid>",
            },
            ParamSpec {
                name: "field",
                required: false,
                positional: false,
                doc: "conflicting field name (type selects the complete Smart rules or manual membership)",
            },
            ParamSpec {
                name: "choice",
                required: false,
                positional: false,
                doc: "local, server or combined (sets only)",
            },
            ParamSpec {
                name: "session-id",
                required: false,
                positional: false,
                doc: "current conflict session ID from list or the most recent choose result",
            },
            ParamSpec {
                name: "page",
                required: false,
                positional: false,
                doc: "zero-based conflict-list page (default 0)",
            },
            ParamSpec {
                name: "page-size",
                required: false,
                positional: false,
                doc: "conflicts per page, 1 through 200 (default 50)",
            },
            ParamSpec {
                name: "url",
                required: false,
                positional: false,
                doc: "server URL, required by apply",
            },
            crate::security::TOKEN_FILE,
            crate::security::CA_FILE,
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> EngineResult<Outcome> {
        match params.require("action")? {
            "list" => {
                let page = parse_page(params.get("page"), 0)?;
                let page_size = parse_page(params.get("page-size"), 50)?;
                if page_size == 0 || page_size > 200 {
                    return Err(EngineError::BadParam(
                        "page-size must be between 1 and 200".into(),
                    ));
                }
                Ok(Outcome::Sync(SyncOutcome::Resolve(resolve_result(
                    ctx,
                    params.get("session-id"),
                    None,
                    false,
                    page,
                    page_size,
                )?)))
            }
            "show" => Ok(Outcome::Sync(SyncOutcome::Resolve(resolve_result(
                ctx,
                Some(params.require("session-id")?),
                Some(params.require("key")?),
                false,
                0,
                1,
            )?))),
            "choose" => {
                validate_action_session(ctx, params)?;
                let session = params.require("session-id")?;
                let key = params.require("key")?;
                let field = params.require("field")?;
                let choice = params.require("choice")?;
                let valid_choice = matches!(choice, "local" | "server" | "combined");
                if !valid_choice {
                    return Err(EngineError::BadParam(
                        "choice must be local, server or combined".into(),
                    ));
                }
                let conflicts = journal_conflicts(ctx)?;
                let item = conflicts
                    .iter()
                    .find(|item| item.key == key)
                    .ok_or_else(|| EngineError::BadParam("unknown sync conflict key".into()))?;
                let value = item
                    .fields
                    .iter()
                    .find(|candidate| candidate.field == field)
                    .ok_or_else(|| {
                        EngineError::BadParam("field is not conflicted for this entity".into())
                    })?;
                if item.absent_server_draft.is_some() && choice != "server" {
                    return Err(EngineError::BadParam(
                        "an absent server record requires the server choice for existence".into(),
                    ));
                }
                if choice == "combined" && !matches!(value.local, SyncValue::Set(_)) {
                    return Err(EngineError::BadParam(
                        "combined is available only for keyword or manual membership sets".into(),
                    ));
                }
                let saved = crate::journal::choose(ctx, session, key, choice_field(field), choice)?;
                Ok(Outcome::Sync(SyncOutcome::Resolve(resolve_result(
                    ctx,
                    Some(&saved),
                    Some(key),
                    false,
                    0,
                    1,
                )?)))
            }
            "apply" => apply_conflict_choices(ctx, params),
            "recover" => {
                if crate::journal::recovery_phase(ctx)?.as_deref() != Some("snapshot_ready") {
                    return Err(EngineError::Unsupported(
                        "there is no verified staged snapshot awaiting recovery; retry sync or apply the prepared conflict resolution".into(),
                    ));
                }
                let recovered = client::recover_staged_snapshot(ctx)?;
                let mut result = resolve_result(ctx, None, None, false, 0, 50)?;
                result.recovered = recovered;
                Ok(Outcome::Sync(SyncOutcome::Resolve(result)))
            }
            _ => Err(EngineError::BadParam(
                "action must be list, show, choose, apply or recover".into(),
            )),
        }
    }
}

fn validate_action_session(ctx: &Context, params: &Params) -> EngineResult<()> {
    let supplied = params.require("session-id")?;
    crate::journal::validate_session(ctx, supplied)?;
    Ok(())
}

fn parse_page(raw: Option<&str>, default: usize) -> EngineResult<usize> {
    match raw {
        None => Ok(default),
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| EngineError::BadParam("page values must be non-negative integers".into())),
    }
}

fn resolve_result(
    ctx: &Context,
    expected_session: Option<&str>,
    key: Option<&str>,
    applied: bool,
    page: usize,
    page_size: usize,
) -> EngineResult<SyncResolveResult> {
    let (session_id, stored) = journal::review(ctx)?;
    if let Some(expected) = expected_session {
        journal::validate_session_id(expected, session_id.as_deref())?;
    }
    let mut all = display_conflicts(ctx, stored)?;
    let all_choices_made = all
        .iter()
        .all(|conflict| conflict.fields.iter().all(|field| field.choice.is_some()));
    if let Some(key) = key {
        all.retain(|item| item.key == key);
        if all.is_empty() {
            return Err(EngineError::BadParam("unknown sync conflict key".into()));
        }
    }
    let total_conflicts = all.len();
    let start = page
        .checked_mul(page_size)
        .ok_or_else(|| EngineError::BadParam("page offset is too large".into()))?;
    let conflicts = all.into_iter().skip(start).take(page_size).collect();
    let recovery_backup = crate::journal::recovery_backup(ctx)?;
    let recovery_phase = crate::journal::recovery_phase(ctx)?;
    if crate::journal::session_id(ctx)? != session_id {
        return Err(EngineError::Unsupported(
            "conflict session changed; refresh the conflict list before continuing".into(),
        ));
    }
    Ok(SyncResolveResult {
        conflicts,
        applied,
        recovery_backup,
        session_id,
        total_conflicts,
        page,
        page_size,
        all_choices_made,
        recovery_pending: matches!(
            recovery_phase.as_deref(),
            Some("snapshot_ready" | "retry" | "applying" | "applied")
        ),
        recovery_phase,
        recovered: false,
    })
}

fn apply_conflict_choices(ctx: &mut Context, params: &Params) -> EngineResult<Outcome> {
    // Refuse a stale action before attempting to recover an interrupted swap.
    validate_action_session(ctx, params)?;
    client::recover_staged_snapshot(ctx)?;
    let base = params.require("url")?.trim().to_owned();
    validate_base(&base)?;
    let transport = UreqTransport::from_params(params, &base)?;
    let draft_backup = {
        let tx = rusqlite::Transaction::new_unchecked(
            ctx.catalog().connection(),
            rusqlite::TransactionBehavior::Immediate,
        )
        .map_err(icatalog_catalog::CatalogError::from)?;
        ctx.verify_open_catalogue_path()?;
        let backup = apply_reviewed_conflicts(ctx, params)?;
        tx.commit().map_err(icatalog_catalog::CatalogError::from)?;
        backup
    };
    journal::mark_applied(ctx, params.require("session-id")?)?;
    match client::sync_once_with_requirement(ctx, &transport, &base, true) {
        Ok(report) => {
            let mut result = resolve_result(ctx, None, None, report.conflicts.is_empty(), 0, 50)?;
            if result.applied && draft_backup.is_some() {
                result.recovery_backup = draft_backup;
            }
            Ok(Outcome::Sync(SyncOutcome::Resolve(result)))
        }
        Err(error) => Err(error.into()),
    }
}

fn apply_reviewed_conflicts(
    ctx: &Context,
    params: &Params,
) -> EngineResult<Option<std::path::PathBuf>> {
    validate_action_session(ctx, params)?;
    let phase = crate::journal::recovery_phase(ctx)?;
    if phase.as_deref() == Some("retry") {
        return Err(EngineError::Unsupported("the prior sync stopped before replacing the local catalogue; run sync again before resolving conflicts".into()));
    }
    let stored = crate::journal::conflicts(ctx)?;
    if stored.is_empty() {
        return Err(EngineError::Unsupported(
            "there are no unresolved sync conflicts".into(),
        ));
    }
    journal::verify_resolution_base(ctx, &stored)?;
    let backup = journal::verify_absent_backup(ctx, &stored)?;
    // Once the local transaction is durable, only the transfer remains.
    // A later edit can legitimately undo a choice before that retry.
    if phase.as_deref() == Some("applied") {
        return Ok(backup);
    }
    let resuming = phase.as_deref() == Some("applying");
    let merged = if resuming {
        crate::journal::resolution_records(ctx)?
    } else {
        let mut reviewed_fields: std::collections::BTreeMap<_, _> = journal_conflicts(ctx)?
            .into_iter()
            .map(|conflict| (conflict.key, conflict.fields))
            .collect();
        let mut merged = Vec::new();
        for item in &stored {
            let mut value = item.server.clone();
            let changed_fields = reviewed_fields.remove(&item.key).ok_or_else(|| {
                EngineError::Unsupported(
                    "conflicts changed during review; refresh the conflict list".into(),
                )
            })?;
            for conflict in changed_fields {
                let choice = reviewed_choice(&item.choices, &conflict.field).ok_or_else(|| {
                    EngineError::Unsupported(format!(
                        "choose a value for {} in {} before applying",
                        conflict.field, item.key
                    ))
                })?;
                match &mut value {
                    RecoveryValue::Change(value) => {
                        apply_field_choice(value, &item.local, &conflict.field, choice)?;
                    }
                    RecoveryValue::DeletedAsset { .. } | RecoveryValue::AbsentCollection
                        if conflict.field == "existence" && choice == "server" => {}
                    RecoveryValue::DeletedAsset { .. } | RecoveryValue::AbsentCollection => {
                        return Err(EngineError::BadParam(
                            "an absent server record requires the server choice for existence"
                                .into(),
                        ))
                    }
                }
            }
            merged.push((item.key.clone(), value));
        }
        merged
    };
    // Check every live value under the same write reservation that protects
    // application. A crash can be retried from the prepared merged records.
    let active: std::collections::BTreeMap<_, _> = crate::delta::current(ctx.catalog())?
        .into_iter()
        .map(|v| (v.key(), v))
        .collect();
    if merged.len() != stored.len() {
        return Err(EngineError::Internal(
            "incomplete prepared conflict resolution".into(),
        ));
    }
    for (item, (key, prepared)) in stored.iter().zip(&merged) {
        if key != &item.key {
            return Err(EngineError::Internal(
                "prepared resolution does not match the conflict".into(),
            ));
        }
        let valid = match (&item.server, prepared, active.get(&item.key)) {
            (server, _, None) if server.is_absent() => {
                item.server == *prepared
                    && choice_for(&item.choices, "existence") == Some(SyncChoice::Server)
            }
            (RecoveryValue::Change(server), RecoveryValue::Change(prepared), Some(expected)) => {
                (expected.same_value(server) && expected.revision() == server.revision())
                    || (resuming && expected.same_value(prepared))
            }
            (RecoveryValue::Change(_), RecoveryValue::Change(prepared), None) => {
                resuming
                    && matches!(
                        prepared.value,
                        crate::delta::Value::CollectionDeletion { .. }
                    )
            }
            _ => false,
        };
        if !valid {
            return Err(EngineError::Unsupported(
                "catalogue changed since the conflict was reviewed; sync again before resolving"
                    .into(),
            ));
        }
        if let RecoveryValue::Change(crate::delta::Change {
            value: crate::delta::Value::Collection(collection),
            ..
        }) = prepared
        {
            if collection
                .members
                .iter()
                .any(|uid| !active.contains_key(&format!("asset:{uid}")))
            {
                let field = if item.different_collection_types() {
                    "type"
                } else {
                    "membership"
                };
                return Err(EngineError::Unsupported(format!(
                    "the chosen members for {} include an asset absent from the catalogue. Choose the server {field} before applying",
                    collection.name
                )));
            }
        }
    }
    if !resuming {
        crate::journal::prepare_resolution(
            ctx,
            params.require("session-id")?,
            phase.as_deref(),
            &stored,
            &merged,
        )?;
    }
    let now = icatalog_engine::utc_now_iso8601();
    for (_, value) in &merged {
        let RecoveryValue::Change(change) = value else {
            continue;
        };
        if active
            .get(&change.key())
            .is_some_and(|v| v.same_value(change))
        {
            continue;
        }
        match &change.value {
            crate::delta::Value::Annotation(state) => {
                ctx.catalog().apply_annotation_state(state, &now)?
            }
            crate::delta::Value::Collection(state) => {
                ctx.catalog().apply_collection_state(state)?
            }
            crate::delta::Value::CollectionDeletion { uid, .. } => {
                if let Some(id) = ctx.catalog().collection_id_by_uid(uid)? {
                    ctx.catalog().delete_collection(id)?;
                }
            }
        }
    }
    Ok(backup)
}

fn apply_field_choice(
    target: &mut crate::delta::Change,
    local: &crate::delta::Change,
    field: &str,
    choice: &str,
) -> EngineResult<()> {
    if field == "existence" {
        return match (&target.value, &local.value, choice) {
            (
                crate::delta::Value::Collection(_),
                crate::delta::Value::CollectionDeletion { .. },
                "local",
            ) => {
                *target = local.clone();
                Ok(())
            }
            (
                crate::delta::Value::Collection(_),
                crate::delta::Value::CollectionDeletion { .. },
                "server",
            ) => Ok(()),
            _ => Err(EngineError::BadParam(
                "choice is incompatible with the conflict field".into(),
            )),
        };
    }
    match (&mut target.value, &local.value, field, choice) {
        (
            crate::delta::Value::Annotation(server),
            crate::delta::Value::Annotation(local),
            "rating",
            "local",
        ) => server.rating = local.rating,
        (
            crate::delta::Value::Annotation(server),
            crate::delta::Value::Annotation(local),
            "label",
            "local",
        ) => server.label = local.label,
        (
            crate::delta::Value::Annotation(server),
            crate::delta::Value::Annotation(local),
            "keywords",
            "local",
        ) => server.keywords = local.keywords.clone(),
        (
            crate::delta::Value::Annotation(server),
            crate::delta::Value::Annotation(local),
            "keywords",
            "combined",
        ) => {
            server.keywords.extend(local.keywords.clone());
            server.keywords.sort();
            server.keywords.dedup();
        }
        (
            crate::delta::Value::Collection(server),
            crate::delta::Value::Collection(local),
            "name",
            "local",
        ) => server.name = local.name.clone(),
        (
            crate::delta::Value::Collection(server),
            crate::delta::Value::Collection(local),
            "members",
            "local",
        ) if server.rules.is_none() && local.rules.is_none() => {
            server.members = local.members.clone()
        }
        (
            crate::delta::Value::Collection(server),
            crate::delta::Value::Collection(local),
            "members",
            "combined",
        ) if server.rules.is_none() && local.rules.is_none() => {
            server.members.extend(local.members.clone());
            server.members.sort();
            server.members.dedup();
        }
        (
            crate::delta::Value::Collection(server),
            crate::delta::Value::Collection(local),
            "type",
            "local",
        ) if server.rules.is_some() != local.rules.is_some() => {
            // Keep the independently selected name and server revision.
            server.rules = local.rules.clone();
            server.members = local.members.clone();
        }
        (
            crate::delta::Value::Collection(server),
            crate::delta::Value::Collection(local),
            field,
            "local",
        ) => {
            let (Some(server_rules), Some(local_rules)) = (&mut server.rules, &local.rules) else {
                return Err(EngineError::Unsupported(
                    "Smart Collection rules cannot be merged across a type conversion".into(),
                ));
            };
            if field == "rules" {
                *server_rules = local_rules.clone();
                return Ok(());
            }
            // Persisted pre-group recovery sessions keep their field choices
            // only when both drafts still have the exact legacy shape.
            let Some(mut merged) = server_rules.legacy_rules() else {
                return Err(EngineError::Unsupported(
                    "choose the complete Rules value for grouped Smart Collection conflicts".into(),
                ));
            };
            let Some(local_rules) = local_rules.legacy_rules() else {
                return Err(EngineError::Unsupported(
                    "legacy rule-field choices cannot be applied to grouped rules".into(),
                ));
            };
            match field {
                "format" => merged.format = local_rules.format.clone(),
                "captured_from" => merged.captured_from = local_rules.captured_from.clone(),
                "captured_to" => merged.captured_to = local_rules.captured_to.clone(),
                "camera" => merged.camera = local_rules.camera.clone(),
                "lens" => merged.lens = local_rules.lens.clone(),
                "min_rating" => merged.min_rating = local_rules.min_rating,
                "max_rating" => merged.max_rating = local_rules.max_rating,
                "label" => merged.label = local_rules.label,
                "keyword" => merged.keyword = local_rules.keyword.clone(),
                "text" => merged.text = local_rules.text.clone(),
                _ => {
                    return Err(EngineError::BadParam(
                        "unsupported Collection conflict field".into(),
                    ));
                }
            }
            *server_rules = merged;
        }
        (_, _, _, "server") => {}
        _ => {
            return Err(EngineError::BadParam(
                "choice is incompatible with the conflict field".into(),
            ));
        }
    }
    Ok(())
}

fn pending_entity(change: &crate::delta::Change) -> SyncEntity {
    match &change.value {
        crate::delta::Value::Annotation(_) => SyncEntity {
            key: change.key(),
            kind: SyncEntityKind::Asset,
            fields: vec!["rating".into(), "label".into(), "keywords".into()],
        },
        crate::delta::Value::Collection(c) => SyncEntity {
            key: change.key(),
            kind: SyncEntityKind::Collection,
            fields: if c.rules.is_some() {
                vec!["name".into(), "rules".into()]
            } else {
                vec!["name".into(), "members".into()]
            },
        },
        crate::delta::Value::CollectionDeletion { .. } => SyncEntity {
            key: change.key(),
            kind: SyncEntityKind::Collection,
            fields: vec!["existence".into()],
        },
    }
}

pub(crate) fn journal_conflicts(ctx: &Context) -> EngineResult<Vec<SyncConflict>> {
    display_conflicts(ctx, crate::journal::conflicts(ctx)?)
}

fn collection_summary(collection: &icatalog_catalog::CollectionState) -> Vec<SyncSharedField> {
    let mut shared = Vec::new();
    shared.push(SyncSharedField {
        field: "name".into(),
        value: SyncValue::Text(collection.name.clone()),
    });
    shared.push(SyncSharedField {
        field: "type".into(),
        value: SyncValue::Text(
            if collection.rules.is_some() {
                "smart"
            } else {
                "manual"
            }
            .into(),
        ),
    });
    if let Some(rules) = &collection.rules {
        shared.push(SyncSharedField {
            field: "rules".into(),
            value: SyncValue::Rules(SyncRules {
                summary: rules.summary(),
            }),
        });
    } else {
        shared.push(SyncSharedField {
            field: "member_count".into(),
            value: SyncValue::Integer(i64::try_from(collection.members.len()).unwrap_or(i64::MAX)),
        });
        shared.push(SyncSharedField {
            field: if collection.members.len() > 50 {
                format!("members (first 50 of {})", collection.members.len())
            } else {
                "members".into()
            },
            value: SyncValue::Set(collection.members.iter().take(50).cloned().collect()),
        });
    }
    shared
}

fn collection_definition(collection: &icatalog_catalog::CollectionState) -> SyncValue {
    if let Some(rules) = &collection.rules {
        return SyncValue::Rules(SyncRules {
            summary: format!("Smart (complete rules) — {}", rules.summary()),
        });
    }
    let count = collection.members.len();
    let noun = if count == 1 { "member" } else { "members" };
    let mut preview = format!("Manual (complete list of {count} {noun})");
    if count > 0 {
        preview.push_str(" — ");
        for (i, uid) in collection.members.iter().take(5).enumerate() {
            if i > 0 {
                preview.push_str(", ");
            }
            preview.extend(uid.chars().take(48));
            if uid.chars().nth(48).is_some() {
                preview.push('…');
            }
        }
        if count > 5 {
            preview.push_str(" …");
        }
    }
    SyncValue::Text(preview)
}

fn display_conflicts(
    ctx: &Context,
    stored: Vec<journal::StoredConflict>,
) -> EngineResult<Vec<SyncConflict>> {
    let mut out = Vec::new();
    for item in stored {
        let mut fields = Vec::new();
        let mut shared = Vec::new();
        let server = match &item.server {
            RecoveryValue::Change(server) => server,
            absent => {
                let (kind, display_name, status, draft) = match (absent, &item.local.value) {
                    (
                        RecoveryValue::DeletedAsset { name },
                        crate::delta::Value::Annotation(local),
                    ) => (
                        SyncEntityKind::Asset,
                        name.clone(),
                        "deleted",
                        vec![
                            SyncSharedField {
                                field: "rating".into(),
                                value: SyncValue::Integer(local.rating),
                            },
                            SyncSharedField {
                                field: "label".into(),
                                value: SyncValue::Integer(local.label),
                            },
                            SyncSharedField {
                                field: "keywords".into(),
                                value: SyncValue::Set(local.keywords.clone()),
                            },
                        ],
                    ),
                    (RecoveryValue::AbsentCollection, crate::delta::Value::Collection(local)) => (
                        SyncEntityKind::Collection,
                        bounded_display_name(&local.name),
                        "absent",
                        collection_summary(local),
                    ),
                    _ => {
                        return Err(EngineError::Internal(
                            "invalid draft for absent server record".into(),
                        ))
                    }
                };
                out.push(SyncConflict {
                    key: item.key,
                    kind,
                    display_name,
                    fields: vec![SyncFieldConflict {
                        field: "existence".into(),
                        local: SyncValue::Text("present".into()),
                        server: SyncValue::Text(status.into()),
                        choice: choice_for(&item.choices, "existence")
                            .filter(|choice| *choice == SyncChoice::Server),
                    }],
                    shared: Vec::new(),
                    absent_server_draft: Some(draft),
                });
                continue;
            }
        };
        match (&item.local.value, &server.value) {
            (crate::delta::Value::Annotation(local), crate::delta::Value::Annotation(server)) => {
                for (field, a, b) in [
                    (
                        "rating",
                        SyncValue::Integer(local.rating),
                        SyncValue::Integer(server.rating),
                    ),
                    (
                        "label",
                        SyncValue::Integer(local.label),
                        SyncValue::Integer(server.label),
                    ),
                    (
                        "keywords",
                        SyncValue::Set(local.keywords.clone()),
                        SyncValue::Set(server.keywords.clone()),
                    ),
                ] {
                    if a != b {
                        fields.push(SyncFieldConflict {
                            field: field.into(),
                            local: a,
                            server: b,
                            choice: choice_for(&item.choices, field),
                        });
                    } else {
                        shared.push(SyncSharedField {
                            field: field.into(),
                            value: a,
                        });
                    }
                }
            }
            (crate::delta::Value::Collection(local), crate::delta::Value::Collection(server)) => {
                if local.name != server.name {
                    fields.push(SyncFieldConflict {
                        field: "name".into(),
                        local: SyncValue::Text(local.name.clone()),
                        server: SyncValue::Text(server.name.clone()),
                        choice: choice_for(&item.choices, "name"),
                    });
                } else {
                    shared.push(SyncSharedField {
                        field: "name".into(),
                        value: SyncValue::Text(local.name.clone()),
                    });
                }
                if local.rules.is_some() != server.rules.is_some() {
                    fields.push(SyncFieldConflict {
                        field: "type".into(),
                        local: collection_definition(local),
                        server: collection_definition(server),
                        choice: choice_for(&item.choices, "type"),
                    });
                } else {
                    shared.push(SyncSharedField {
                        field: "type".into(),
                        value: SyncValue::Text(
                            if local.rules.is_some() {
                                "smart"
                            } else {
                                "manual"
                            }
                            .into(),
                        ),
                    });
                }
                if let (Some(local_rules), Some(server_rules)) = (&local.rules, &server.rules) {
                    if let (Some(local_rules), Some(server_rules)) =
                        (local_rules.legacy_rules(), server_rules.legacy_rules())
                    {
                        let fields_to_compare = [
                            (
                                "format",
                                local_rules
                                    .format
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                                server_rules
                                    .format
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                            ),
                            (
                                "captured_from",
                                local_rules
                                    .captured_from
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                                server_rules
                                    .captured_from
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                            ),
                            (
                                "captured_to",
                                local_rules
                                    .captured_to
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                                server_rules
                                    .captured_to
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                            ),
                            (
                                "camera",
                                local_rules
                                    .camera
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                                server_rules
                                    .camera
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                            ),
                            (
                                "lens",
                                local_rules
                                    .lens
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                                server_rules
                                    .lens
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                            ),
                            (
                                "min_rating",
                                local_rules
                                    .min_rating
                                    .map(SyncValue::Integer)
                                    .unwrap_or(SyncValue::None),
                                server_rules
                                    .min_rating
                                    .map(SyncValue::Integer)
                                    .unwrap_or(SyncValue::None),
                            ),
                            (
                                "max_rating",
                                local_rules
                                    .max_rating
                                    .map(SyncValue::Integer)
                                    .unwrap_or(SyncValue::None),
                                server_rules
                                    .max_rating
                                    .map(SyncValue::Integer)
                                    .unwrap_or(SyncValue::None),
                            ),
                            (
                                "label",
                                local_rules
                                    .label
                                    .map(SyncValue::Integer)
                                    .unwrap_or(SyncValue::None),
                                server_rules
                                    .label
                                    .map(SyncValue::Integer)
                                    .unwrap_or(SyncValue::None),
                            ),
                            (
                                "keyword",
                                local_rules
                                    .keyword
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                                server_rules
                                    .keyword
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                            ),
                            (
                                "text",
                                local_rules
                                    .text
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                                server_rules
                                    .text
                                    .as_ref()
                                    .map(|v| SyncValue::Text(v.clone()))
                                    .unwrap_or(SyncValue::None),
                            ),
                        ];
                        for (field, local_value, server_value) in fields_to_compare {
                            if local_value != server_value {
                                fields.push(SyncFieldConflict {
                                    field: field.into(),
                                    local: local_value,
                                    server: server_value,
                                    choice: choice_for(&item.choices, field),
                                });
                            } else {
                                shared.push(SyncSharedField {
                                    field: field.into(),
                                    value: local_value,
                                });
                            }
                        }
                    } else {
                        let local_value = SyncValue::Rules(SyncRules {
                            summary: local_rules.summary(),
                        });
                        if local_rules.canonical_expr()? != server_rules.canonical_expr()? {
                            fields.push(SyncFieldConflict {
                                field: "rules".into(),
                                local: local_value,
                                server: SyncValue::Rules(SyncRules {
                                    summary: server_rules.summary(),
                                }),
                                choice: choice_for(&item.choices, "rules"),
                            });
                        } else {
                            shared.push(SyncSharedField {
                                field: "rules".into(),
                                value: local_value,
                            });
                        }
                    }
                }
                // Across types the definition decision includes all membership.
                if local.rules.is_some() == server.rules.is_some() {
                    if local.members != server.members {
                        fields.push(SyncFieldConflict {
                            field: "members".into(),
                            local: SyncValue::Set(local.members.clone()),
                            server: SyncValue::Set(server.members.clone()),
                            choice: choice_for(&item.choices, "members"),
                        });
                    } else {
                        shared.push(SyncSharedField {
                            field: "members".into(),
                            value: SyncValue::Set(local.members.clone()),
                        });
                    }
                }
            }
            (
                crate::delta::Value::CollectionDeletion { .. },
                crate::delta::Value::Collection(server),
            ) => {
                fields.push(SyncFieldConflict {
                    field: "existence".into(),
                    local: SyncValue::Text("deleted".into()),
                    server: SyncValue::Text("present".into()),
                    choice: choice_for(&item.choices, "existence"),
                });
                shared = collection_summary(server);
            }
            _ => {}
        }
        let kind = match item.local.value {
            crate::delta::Value::Annotation(_) => SyncEntityKind::Asset,
            _ => SyncEntityKind::Collection,
        };
        let display_name = match &item.local.value {
            crate::delta::Value::Annotation(annotation) => ctx
                .catalog()
                .asset_by_uid(&annotation.uid)?
                .map(|asset| bounded_display_name(&asset.name))
                .unwrap_or_else(|| bounded_display_name(&annotation.uid)),
            crate::delta::Value::Collection(collection) => bounded_display_name(&collection.name),
            crate::delta::Value::CollectionDeletion { .. } => match &server.value {
                crate::delta::Value::Collection(collection) => {
                    bounded_display_name(&collection.name)
                }
                _ => bounded_display_name(&item.key),
            },
        };
        out.push(SyncConflict {
            key: item.key,
            kind,
            display_name,
            fields,
            shared,
            absent_server_draft: None,
        });
    }
    Ok(out)
}

fn bounded_display_name(value: &str) -> String {
    const MAX_CHARS: usize = 256;
    value.chars().take(MAX_CHARS).collect()
}

fn choice_field(field: &str) -> &str {
    match field {
        "type" => journal::COLLECTION_DEFINITION,
        _ => field,
    }
}

fn choice_for(choices: &[(String, String)], field: &str) -> Option<SyncChoice> {
    match reviewed_choice(choices, field)? {
        "local" => Some(SyncChoice::Local),
        "server" => Some(SyncChoice::Server),
        "combined" => Some(SyncChoice::Combined),
        _ => None,
    }
}

fn reviewed_choice<'a>(choices: &'a [(String, String)], field: &str) -> Option<&'a str> {
    // Another client may have saved a legacy choice after we chose the
    // complete definition. Require a fresh decision for both display and Apply.
    if field == "type"
        && choices
            .iter()
            .any(|(name, _)| matches!(name.as_str(), "type" | "members"))
    {
        return None;
    }
    choices
        .iter()
        .find(|(name, _)| name == choice_field(field))
        .map(|(_, value)| value.as_str())
}

impl Command for Sync {
    fn id(&self) -> &'static str {
        "sync"
    }
    fn label(&self) -> &'static str {
        "Sync this catalogue with the NAS"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "url",
                required: true,
                positional: false,
                doc: "base URL of the sync service, e.g. https://nas:8443",
            },
            crate::security::TOKEN_FILE,
            crate::security::CA_FILE,
            ParamSpec {
                name: "require-replica",
                required: false,
                positional: false,
                doc: "require an established replica before the request",
            },
            ParamSpec {
                name: "preview",
                required: false,
                positional: false,
                doc: "fetch one referenced preview by SHA-256 instead of syncing the catalogue",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> EngineResult<Outcome> {
        let base = params.require("url")?.trim().to_owned();
        validate_base(&base)?;
        let transport = UreqTransport::from_params(params, &base)?;
        if let Some(hash) = params.get("preview") {
            let fetched = client::fetch_preview(ctx, &transport, &base, hash)?;
            return Ok(Outcome::text(if fetched {
                "preview downloaded and verified"
            } else {
                "preview already cached"
            }));
        }
        client::recover_staged_snapshot(ctx)?;
        if crate::journal::has_unresolved(ctx)?
            && !matches!(
                crate::journal::recovery_phase(ctx)?.as_deref(),
                Some("applied" | "retry")
            )
        {
            return Err(EngineError::Unsupported(
                "unresolved sync conflicts are stored; use sync-resolve to choose fields and apply"
                    .into(),
            ));
        }
        let require_replica = match params.get("require-replica") {
            None | Some("false") => false,
            Some("true") => true,
            Some(_) => {
                return Err(EngineError::BadParam(
                    "require-replica must be true or false".into(),
                ));
            }
        };
        match client::sync_once_with_requirement(ctx, &transport, &base, require_replica) {
            Ok(report) => Ok(Outcome::Sync(SyncOutcome::Run(
                icatalog_engine::SyncRunResult {
                    text: render(&report).render(),
                    conflicts: journal_conflicts(ctx)?,
                    backup: report.backup.map(|path| path.display().to_string()),
                },
            ))),
            // Offline is deferred and reported, never fatal (docs/sync.md section 1).
            Err(SyncError::Unreachable(m)) => Ok(Outcome::Sync(SyncOutcome::Run(
                icatalog_engine::SyncRunResult {
                    text: format!("sync deferred: {m}. The server may have accepted edits. Retry sync and check the result."),
                    conflicts: journal_conflicts(ctx)?,
                    backup: None,
                },
            ))),
            Err(e) => Err(e.into()),
        }
    }
}

struct Serve;

impl Command for Serve {
    fn id(&self) -> &'static str {
        "serve"
    }
    fn label(&self) -> &'static str {
        "Serve this catalogue for sync (NAS side)"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            ParamSpec {
                name: "port",
                required: true,
                positional: false,
                doc: "TCP port to listen on",
            },
            crate::security::TOKEN_FILE,
            ParamSpec {
                name: "tls-cert",
                required: false,
                positional: false,
                doc: "PEM server certificate chain; requires tls-key",
            },
            ParamSpec {
                name: "tls-key",
                required: false,
                positional: false,
                doc: "unencrypted PEM server private key; requires tls-cert",
            },
            ParamSpec {
                name: "auto-tls-host",
                required: false,
                positional: false,
                doc: "generate or reuse HTTPS and token credentials for this DNS name or IP address (requires security-dir, replaces manual security flags)",
            },
            ParamSpec {
                name: "security-dir",
                required: false,
                positional: false,
                doc: "existing private directory for automatic HTTPS (requires auto-tls-host)",
            },
            ParamSpec {
                name: "bind",
                required: false,
                positional: false,
                doc: "address to bind (default 127.0.0.1)",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> EngineResult<Outcome> {
        let port = match params.get_i64("port")? {
            Some(p) if (1..=65535).contains(&p) => p,
            Some(p) => {
                return Err(EngineError::BadParam(format!(
                    "port must be 1-65535 (got {p})"
                )));
            }
            None => {
                return Err(EngineError::BadParam(
                    "missing required parameter 'port'".into(),
                ));
            }
        };
        let bind = params.get("bind").unwrap_or("127.0.0.1").trim();
        if bind.is_empty() {
            return Err(EngineError::BadParam("bind must not be empty".into()));
        }
        let mut security = crate::security::ServerSecurity::from_params(params, bind)?;
        let scheme = if security.uses_tls() { "https" } else { "http" };
        let addr = if bind.contains(':') && !bind.starts_with('[') {
            format!("[{bind}]:{port}")
        } else {
            format!("{bind}:{port}")
        };
        let server = server::bind_with_security(&addr, &mut security)?;
        println!(
            "{} sync service listening on {scheme}://{addr}",
            icatalog_catalog::APP_NAME
        );
        server::serve_loop_with_security(server, ctx, security)?;
        Ok(Outcome::text("sync service stopped"))
    }
}

pub fn validate_base(base: &str) -> EngineResult<()> {
    crate::security::parse_url(base, false)
        .map(|_| ())
        .map_err(Into::into)
}

fn render(r: &SyncReport) -> Outcome {
    let mut lines = Vec::new();
    if r.initial {
        lines.push("initial sync: established the server state; earlier local edits are preserved in the backup and were not uploaded".to_owned());
    }
    match &r.action {
        SyncAction::UpToDate => lines.push(format!(
            "already up to date at generation {}; nothing to push",
            r.local_generation
        )),
        SyncAction::Pushed => lines.push(format!(
            "push: accepted; server generation is now {}",
            r.server_generation
        )),
        SyncAction::Pulled { backup } => {
            lines.push(format!(
                "pull: local copy updated to server generation {}",
                r.server_generation
            ));
            if let Some(b) = backup {
                lines.push(format!("backup: {} (previous local copy)", b.display()));
            }
        }
        SyncAction::Resynced { backup } => {
            lines.push(format!(
                "conflicting user edits preserved in backup; local copy resynced at generation {}",
                r.server_generation
            ));
            if let Some(b) = backup {
                lines.push(format!(
                    "backup: {} (your local edits before the resync)",
                    b.display()
                ));
            }
        }
    }
    if matches!(r.action, SyncAction::Pushed) {
        if let Some(b) = &r.backup {
            lines.push(format!("backup: {} (local copy before sync)", b.display()));
        }
    }
    for key in &r.conflicts {
        lines.push(format!("conflict: {key}"));
    }
    if r.sent_bytes > 0 {
        lines.push(format!("user-edit upload: {} bytes", r.sent_bytes));
    }
    if r.bytes > 0 {
        let method = if r.incremental { "incremental" } else { "full" };
        lines.push(format!(
            "{method} catalogue download: {} bytes received ({} byte snapshot)",
            r.bytes, r.snapshot_bytes,
        ));
    }
    Outcome::text(lines.join("\n"))
}
