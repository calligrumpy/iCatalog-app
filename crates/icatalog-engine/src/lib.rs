//! L2 session and command registry for iCatalog. Every user-visible action
//! is a command; the CLI, GUI and sync all dispatch by id.

mod command;
mod commands;
mod context;
mod error;
mod params;
pub mod previews;
mod registry;
mod time;

pub use command::{
    Command, Outcome, ParamSpec, PreviewGeneration, PreviewImage, ScanPhase, ScanProgress,
    SyncCheckResult, SyncCheckStatus, SyncChoice, SyncConflict, SyncEntity, SyncEntityKind,
    SyncFieldConflict, SyncOutcome, SyncPhase, SyncProgress, SyncResolveResult, SyncRules,
    SyncRunResult, SyncSharedField, SyncValue,
};
pub use commands::contact_sheet::contact_sheet_params;
pub use context::{media_protection_from_env, CatalogueFileIdentity, Context};
pub use error::{EngineError, Result};
pub use icatalog_media::ContactSheetLayout;
pub use params::Params;
pub use registry::{command_ids, commands, dispatch, dispatch_guarded, find_command};
pub use time::utc_now_iso8601;
