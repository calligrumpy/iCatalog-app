use crate::command::{Command, Outcome};
use crate::commands::media_operation;
use crate::context::Context;
use crate::error::{EngineError, Result};
use crate::params::Params;

/// All registered commands.
pub fn commands() -> &'static [&'static dyn Command] {
    crate::commands::ALL
}

/// Find a command by id.
pub fn find_command(id: &str) -> Option<&'static dyn Command> {
    commands().iter().copied().find(|c| c.id() == id)
}

/// Ids of all commands.
pub fn command_ids() -> Vec<&'static str> {
    commands().iter().map(|c| c.id()).collect()
}

/// Run a command by id.
pub fn dispatch(ctx: &mut Context, id: &str, params: &Params) -> Result<Outcome> {
    let cmd = find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
    let read_only = matches!(
        id,
        "open" | "status" | "list" | "find" | "preview" | "original"
    ) || (id == "semantic" && params.get("action") == Some("search"))
        || (id == "collection"
            && matches!(
                params.get("action"),
                Some("list" | "rules" | "show" | "preview-smart")
            ))
        || (id == "describe" && params.get("action") == Some("show"))
        || (id == "previews" && params.get("action") == Some("status"))
        || (id == "source" && matches!(params.get("action"), Some("list" | "show")))
        || (id == "folder" && matches!(params.get("action"), Some("list" | "pending")));
    if ctx.migrations_deferred() && !read_only {
        return Err(EngineError::Unsupported(
            "sync recovery is pending; inspect sync-resolve list and recover before editing".into(),
        ));
    }
    if !cmd.enabled(ctx) {
        return Err(EngineError::Unsupported(format!(
            "command '{id}' is not available for this catalogue"
        )));
    }
    // Inference must release the SQLite reader between the selection snapshot
    // and the individual, independently resumable commits.
    if matches!(id, "semantic" | "find")
        || (id == "describe" && params.get("action") == Some("generate"))
    {
        return cmd.run(ctx, params);
    }
    let writes_media = media_operation::writes_media(id, params);
    let changes_paths = media_operation::changes_media_paths(id, params);
    let _file_lock = if writes_media {
        media_operation::require_writable(ctx)?;
        Some(media_operation::lock(ctx)?)
    } else {
        None
    };
    let result = run_atomic_with_lock(ctx, id, writes_media || changes_paths, |ctx| {
        if changes_paths && ctx.media_operation_pending()? {
            return Err(media_operation::recovery_required());
        }
        cmd.run(ctx, params)
    });
    if writes_media {
        match result {
            Ok(outcome) => {
                media_operation::finish(ctx)?;
                Ok(outcome)
            }
            Err(error) if ctx.media_operation_pending().unwrap_or(false) => {
                Err(EngineError::Unsupported(format!(
                    "{error}; {}",
                    media_operation::recovery_required()
                )))
            }
            Err(error) => Err(error),
        }
    } else {
        result
    }
}

/// Engine commands commit as a unit, including writes performed before an
/// error or panic. Sync uses a separate dispatcher and file-replacement policy.
#[cfg(test)]
fn run_atomic(
    ctx: &mut Context,
    id: &str,
    run: impl FnOnce(&mut Context) -> Result<Outcome>,
) -> Result<Outcome> {
    run_atomic_with_lock(ctx, id, false, run)
}

pub(crate) fn run_atomic_with_lock<T>(
    ctx: &mut Context,
    id: &str,
    immediate: bool,
    run: impl FnOnce(&mut Context) -> Result<T>,
) -> Result<T> {
    use icatalog_catalog::CatalogError;
    ctx.catalog()
        .connection()
        .execute_batch(if immediate && !ctx.is_read_only() {
            "BEGIN IMMEDIATE"
        } else {
            "BEGIN DEFERRED"
        })
        .map_err(CatalogError::from)?;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(ctx)))
        .unwrap_or_else(|_| Err(EngineError::Internal(format!("command '{id}' panicked"))));
    let result = result.and_then(|outcome| {
        ctx.catalog()
            .connection()
            .execute_batch("COMMIT")
            .map_err(CatalogError::from)?;
        Ok(outcome)
    });
    if let Err(error) = result {
        // SQLite can already have rolled back after a disk/I/O failure.
        if !ctx.catalog().connection().is_autocommit() {
            if let Err(rollback) = ctx.catalog().connection().execute_batch("ROLLBACK") {
                return Err(EngineError::Internal(format!(
                    "{error}; rollback failed: {rollback}; close and reopen the catalogue before retrying"
                )));
            }
        }
        return Err(error);
    }
    result
}

/// Last-resort guard for dispatch, in addition to the command transaction.
/// Failures outside command execution make no claim about earlier commands.
pub fn dispatch_guarded(ctx: &mut Context, id: &str, params: &Params) -> Result<Outcome> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dispatch(ctx, id, params)))
        .unwrap_or_else(|_| Err(EngineError::Internal(format!("command '{id}' panicked"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_after_write_rolls_back_and_session_remains_usable() {
        let mut ctx = Context::open_in_memory().unwrap();
        let result = run_atomic(&mut ctx, "synthetic", |ctx| {
            ctx.catalog().insert_catalogue("rolled-back", "t")?;
            panic!("synthetic failure after a write");
        });
        assert!(result.is_err());
        assert!(ctx.catalog().catalogue().unwrap().is_none());
        assert!(ctx.catalog().connection().is_autocommit());
        dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
        assert!(ctx.catalog().catalogue().unwrap().is_some());
    }

    #[test]
    fn failed_commit_rolls_back() {
        let mut ctx = Context::open_in_memory().unwrap();
        let result = run_atomic(&mut ctx, "synthetic", |ctx| {
            ctx.catalog().connection().execute_batch(
                "PRAGMA defer_foreign_keys = ON; INSERT INTO folder (parent_id, name) VALUES (999, 'orphan');"
            ).map_err(icatalog_catalog::CatalogError::from)?;
            Ok(Outcome::text("must not commit"))
        });
        assert!(result.is_err());
        assert!(ctx.catalog().all_folders().unwrap().is_empty());
        assert!(ctx.catalog().connection().is_autocommit());
    }
}
