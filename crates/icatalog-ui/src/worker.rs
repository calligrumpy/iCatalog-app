//! Background command execution; all catalogue behaviour stays in the engine.
use icatalog_engine::{dispatch_guarded, Context, EngineError, Outcome, Params, Result};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::JoinHandle;

pub struct Worker {
    handle: Option<JoinHandle<Result<Outcome>>>,
    pub(super) annotation_edit: bool,
    pub(super) removing_previews: bool,
    pub(super) exporting_contact_sheet: bool,
    edit_generations: Arc<Mutex<Option<EditGenerations>>>,
    progress: std::sync::Arc<std::sync::Mutex<Option<icatalog_engine::SyncProgress>>>,
    scan_progress: Arc<Mutex<Option<icatalog_engine::ScanProgress>>>,
    cancel: Arc<AtomicBool>,
    cancellable: bool,
}

#[derive(Clone, Copy)]
pub(super) struct EditGenerations {
    pub before: Option<i64>,
    pub after: Option<i64>,
}

#[derive(Clone, Default)]
struct LatestScanProgress(Arc<Mutex<Option<icatalog_engine::ScanProgress>>>);

impl LatestScanProgress {
    fn store(&self, progress: icatalog_engine::ScanProgress) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(progress);
    }

    fn take(&self) -> Option<icatalog_engine::ScanProgress> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

#[derive(Clone, Default)]
struct LatestProgress(std::sync::Arc<std::sync::Mutex<Option<icatalog_engine::SyncProgress>>>);

impl LatestProgress {
    fn store(&self, progress: icatalog_engine::SyncProgress) {
        let mut latest = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *latest = Some(progress);
    }

    fn take(&self) -> Option<icatalog_engine::SyncProgress> {
        let mut latest = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        latest.take()
    }
}

pub(crate) fn open_initialized_existing(path: &Path) -> Result<Context> {
    if std::fs::metadata(path)?.len() == 0 {
        return Err(EngineError::BadParam(
            "catalogue file is empty; restore a backup or initialise a new file".into(),
        ));
    }
    let context = Context::open_existing(path)?;
    if context.catalog().catalogue()?.is_none() {
        return Err(EngineError::BadParam(
            "catalogue is not initialised; restore a backup or initialise a new file".into(),
        ));
    }
    Ok(context)
}

/// A copy can have the same catalogue ID, generation and asset UIDs.
pub(super) fn check_opened_file(
    current: &Context,
    expected_file: Option<icatalog_engine::CatalogueFileIdentity>,
) -> Result<()> {
    if expected_file.is_none() || current.opened_catalogue_identity() != expected_file {
        return Err(EngineError::BadParam(
            "catalogue changed at this path. Reopen it before continuing.".into(),
        ));
    }
    Ok(())
}

impl Worker {
    #[cfg(test)]
    pub(crate) fn blocked_for_test(release: std::sync::mpsc::Receiver<()>) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        Self {
            handle: Some(std::thread::spawn(move || {
                let _ = release.recv();
                if worker_cancel.load(Ordering::Relaxed) {
                    return Err(EngineError::Cancelled);
                }
                Ok(Outcome::Text("test worker finished".into()))
            })),
            progress: LatestProgress::default().0,
            scan_progress: LatestScanProgress::default().0,
            cancel,
            cancellable: true,
            annotation_edit: false,
            removing_previews: false,
            exporting_contact_sheet: false,
            edit_generations: Arc::new(Mutex::new(None)),
        }
    }

    pub fn start(path: PathBuf, id: String, params: Params) -> std::io::Result<Self> {
        Self::start_with_media_protection(path, id, params, false, None)
    }

    pub fn start_with_media_protection(
        path: PathBuf,
        id: String,
        params: Params,
        media_read_only: bool,
        expected_file: Option<icatalog_engine::CatalogueFileIdentity>,
    ) -> std::io::Result<Self> {
        let progress = LatestProgress::default();
        let progress_sink = progress.clone();
        let scan_progress = LatestScanProgress::default();
        let scan_progress_sink = scan_progress.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_for_thread = cancel.clone();
        let source_action = (id == "source").then(|| params.get("action")).flatten();
        let exporting_contact_sheet = id == "contact-sheet";
        let cancellable = exporting_contact_sheet
            || matches!(id.as_str(), "import" | "update")
            || source_action == Some("relink")
            || (id == "previews" && params.get("action") == Some("generate"));
        let source_inspection = matches!(source_action, Some("list" | "show"));
        let annotation_edit = id == "edit";
        let removing_previews = id == "previews" && params.get("action") == Some("remove");
        let edit_generations = Arc::new(Mutex::new(None));
        let generations_for_thread = Arc::clone(&edit_generations);
        let handle = std::thread::Builder::new()
            .name("icatalog-command".into())
            .spawn(move || {
                let read_only = exporting_contact_sheet
                    || matches!(id.as_str(), "sync-check" | "preview")
                    || source_inspection
                    || (id == "collection" && params.get("action") == Some("preview-smart"))
                    || (id == "folder" && matches!(params.get("action"), Some("list" | "pending")))
                    || (id == "sync-resolve"
                        && matches!(params.get("action"), Some("list" | "show")));
                let mut context = match id.as_str() {
                    "clone" => Context::for_destination(path)?,
                    "init" => Context::open(path)?,
                    _ if read_only
                        && !exporting_contact_sheet
                        && !matches!(id.as_str(), "sync-check" | "sync-resolve" | "preview") =>
                    {
                        Context::open_read_only(&path)?
                    }
                    _ => {
                        let current = if read_only {
                            Context::open_read_only(&path)?
                        } else {
                            Context::open_current(&path)?
                        };
                        check_opened_file(&current, expected_file)?;
                        current
                    }
                };
                context.set_media_read_only(media_read_only);
                context.set_progress_sink(Some(std::sync::Arc::new(move |event| {
                    progress_sink.store(event);
                })));
                if cancellable {
                    context.set_cancel_flag(Some(cancel_for_thread));
                    context.set_scan_progress_sink(Some(Arc::new(move |event| {
                        scan_progress_sink.store(event);
                    })));
                }
                let data_version_before = if annotation_edit {
                    Some(
                        context
                            .catalog()
                            .connection()
                            .query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
                            .map_err(icatalog_catalog::CatalogError::from)?,
                    )
                } else {
                    None
                };
                let before = if annotation_edit {
                    Some(context.catalog().generation()?)
                } else {
                    None
                };
                let result = if icatalog_engine::find_command(&id).is_some() {
                    dispatch_guarded(&mut context, &id, &params)
                } else {
                    icatalog_sync::dispatch_guarded(&mut context, &id, &params)
                };
                if result.is_ok() {
                    if let Some(before) = before {
                        let after = context.catalog().generation()?;
                        let data_version_after = context
                            .catalog()
                            .connection()
                            .query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
                            .map_err(icatalog_catalog::CatalogError::from)?;
                        if data_version_before == Some(data_version_after) {
                            *generations_for_thread
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                Some(EditGenerations { before, after });
                        }
                    }
                }
                result
            })?;
        Ok(Self {
            handle: Some(handle),
            progress: progress.0,
            scan_progress: scan_progress.0,
            cancel,
            cancellable,
            annotation_edit,
            removing_previews,
            exporting_contact_sheet,
            edit_generations,
        })
    }

    pub fn take_latest_progress(&self) -> Option<icatalog_engine::SyncProgress> {
        LatestProgress(self.progress.clone()).take()
    }

    pub fn edit_generations(&self) -> Option<EditGenerations> {
        *self
            .edit_generations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn take_latest_scan_progress(&self) -> Option<icatalog_engine::ScanProgress> {
        LatestScanProgress(self.scan_progress.clone()).take()
    }

    /// Request cooperative cancellation. The worker remains owned until it rolls back.
    pub fn cancel(&self) -> bool {
        if self.cancellable {
            self.cancel.store(true, Ordering::Relaxed);
        }
        self.cancellable
    }

    pub fn poll(&mut self) -> Option<Result<Outcome>> {
        if !self.handle.as_ref()?.is_finished() {
            return None;
        }
        Some(match self.handle.take()?.join() {
            Ok(result) => result,
            Err(_) => Err(EngineError::Internal("command worker panicked".into())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_storage_keeps_only_the_latest_bounded_event() {
        let progress = LatestProgress::default();
        progress.store(icatalog_engine::SyncProgress {
            phase: icatalog_engine::SyncPhase::Downloading,
            completed: Some(32),
            total: None,
        });
        progress.store(icatalog_engine::SyncProgress {
            phase: icatalog_engine::SyncPhase::Validating,
            completed: Some(1),
            total: Some(1),
        });
        assert_eq!(
            progress.take(),
            Some(icatalog_engine::SyncProgress {
                phase: icatalog_engine::SyncPhase::Validating,
                completed: Some(1),
                total: Some(1),
            })
        );
        assert_eq!(progress.take(), None);
    }

    #[test]
    fn background_command_reports_success_and_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("worker.sqlite");
        for (id, success) in [("init", true), ("missing-command", false)] {
            let mut worker = Worker::start(path.clone(), id.into(), Params::new()).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if let Some(result) = worker.poll() {
                    assert_eq!(result.is_ok(), success);
                    assert!(worker.poll().is_none());
                    break;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    #[test]
    fn sync_worker_does_not_create_a_missing_catalogue() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.sqlite");
        let mut worker = Worker::start(path.clone(), "sync".into(), Params::new()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(result) = worker.poll() {
                assert!(result.is_err());
                assert!(!path.exists());
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
