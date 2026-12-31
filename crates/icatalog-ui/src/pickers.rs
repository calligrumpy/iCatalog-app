//! Deferred native pickers. Paths remain drafts until the existing command is dispatched.
use super::*;
use craft_dialogs::{Answer, Dialogs, FileDialog};

#[derive(Clone, Copy, Debug)]
pub(super) enum Intent {
    Import,
    Open,
    New,
    ContactSheet,
    Destination,
    SyncClientFolder,
    SyncToken,
    SyncCa,
    SettingsClientFolder,
    SettingsToken,
    SettingsCa,
    ConflictToken,
    ConflictCa,
    PreviewToken,
    PreviewCa,
    SettingsApplication,
    OtherApplication,
    SourceRoot,
}

#[derive(Default)]
pub(super) struct Pickers {
    dialogs: Option<Dialogs<Intent>>,
    pending: bool,
}

impl Pickers {
    pub fn pending(&self) -> bool {
        self.pending
    }

    fn dialogs(&mut self, ctx: &egui::Context) -> &mut Dialogs<Intent> {
        self.dialogs.get_or_insert_with(|| {
            let ctx = ctx.clone();
            Dialogs::new(std::sync::Arc::new(move || ctx.request_repaint()))
        })
    }

    #[cfg(test)]
    pub(super) fn override_answer(&mut self, ctx: &egui::Context, answer: Answer) {
        self.dialogs(ctx)
            .set_override(Some(Box::new(move |_| answer.clone())));
    }

    pub fn ask(&mut self, ctx: &egui::Context, intent: Intent) {
        if self.pending {
            if let Some(dialogs) = &self.dialogs {
                dialogs.raise();
            }
            return;
        }
        let dialogs = self.dialogs(ctx);
        let dialog = match intent {
            Intent::Import => FileDialog::folder(),
            Intent::SyncClientFolder | Intent::SettingsClientFolder => FileDialog::folder()
                .title("Choose the client folder containing sync.token and ca.pem"),
            Intent::SourceRoot => FileDialog::folder().title("Choose the source folder"),
            Intent::ContactSheet => FileDialog::save()
                .title("Save contact sheet as a new PDF")
                .filter("PDF document", &["pdf"])
                .file_name("Contact Sheet.pdf"),
            Intent::Open => {
                FileDialog::open().filter(format!("{APP_NAME} catalogue"), &["icatalog", "sqlite"])
            }
            Intent::Destination | Intent::New => FileDialog::save()
                .filter(format!("{APP_NAME} catalogue"), &["icatalog", "sqlite"])
                .file_name("Library.icatalog"),
            Intent::SettingsApplication | Intent::OtherApplication => {
                FileDialog::open().title("Choose an application")
            }
            _ => FileDialog::open(),
        };
        dialogs.ask(dialog, intent);
        self.pending = true;
    }

    pub fn show(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if !self.pending {
            return;
        }
        // Keep egui controls inert while the native panel owns the interaction.
        egui::Modal::new(egui::Id::unique("native_picker_pending")).show(ctx, |ui| {
            ui.spinner();
            ui.label("Make a selection or cancel in the native dialog.");
        });
        if let Some(dialogs) = &mut self.dialogs {
            dialogs.show_pending(Some(frame));
        }
    }

    pub(super) fn answers(&mut self) -> Vec<(Intent, Answer)> {
        let answers = self
            .dialogs
            .as_mut()
            .map(Dialogs::take_answers)
            .unwrap_or_default();
        if !answers.is_empty() {
            self.pending = false;
        }
        answers
    }
}

// Update both draft paths together. A missing file must leave the previous pair intact.
fn select_client_folder(
    path: &Path,
    token: &mut Option<PathBuf>,
    ca: &mut Option<PathBuf>,
) -> Result<(), String> {
    let (token_file, ca_file) =
        icatalog_sync::security::client_files(path).map_err(|error| error.to_string())?;
    for file in [&token_file, &ca_file] {
        sync_ui::preference_file_path(Some(file), true)?;
    }
    *token = Some(token_file);
    *ca = Some(ca_file);
    Ok(())
}

impl App {
    pub(super) fn dispatch_picker_answer(&mut self) {
        // Dispatch while this is still the catalogue that opened the picker.
        // Starting the worker also prevents a Finder open later in this frame
        // from switching the catalogue beneath an accepted import.
        if let Some(action) = self.poll_pickers() {
            self.run_action(action);
        }
    }

    pub(super) fn poll_pickers(&mut self) -> Option<Action> {
        let mut action = None;
        let answers = self.pickers.answers();
        if !answers.is_empty() {
            self.set_menu_enabled(
                self.worker.is_none()
                    && self.settings_dialog.is_none()
                    && self.create_collection.is_none()
                    && self.sync_dialog.is_none()
                    && !self.preview.is_open(),
            );
        }
        for (intent, answer) in answers {
            match answer {
                Answer::Cancelled => {
                    if matches!(intent, Intent::OtherApplication) {
                        self.original_picker_asset = None;
                    }
                }
                Answer::Paths(paths) => {
                    let Some(path) = paths.into_iter().next() else {
                        continue;
                    };
                    match intent {
                        Intent::Open => self.open_selected_catalogue(path, false, false),
                        Intent::ContactSheet => self.export_contact_sheet(path),
                        Intent::New => {
                            let mut path = path;
                            if path.extension().is_none() {
                                path.set_extension("icatalog");
                            }
                            self.open_selected_catalogue(path, false, true);
                        }
                        Intent::Import if self.can_edit() && !self.replica => {
                            action = Some(Action::Import(path));
                        }
                        Intent::SourceRoot => self.relink_source_path(path),
                        Intent::SyncClientFolder => {
                            if let Some(dialog) = self.sync_dialog.as_mut().filter(|d| !d.pending) {
                                dialog.error = select_client_folder(
                                    &path,
                                    &mut dialog.token_file,
                                    &mut dialog.ca_file,
                                )
                                .err();
                                if dialog.error.is_none() {
                                    dialog.result = None;
                                }
                            }
                        }
                        Intent::SettingsClientFolder => {
                            if let Some(dialog) = &mut self.settings_dialog {
                                dialog.error = select_client_folder(
                                    &path,
                                    &mut dialog.token_file,
                                    &mut dialog.ca_file,
                                )
                                .err();
                                dialog.saved = false;
                            }
                        }
                        Intent::Destination | Intent::SyncToken | Intent::SyncCa => {
                            if let Some(dialog) = &mut self.sync_dialog {
                                if !dialog.pending {
                                    match intent {
                                        Intent::Destination => dialog.destination = Some(path),
                                        Intent::SyncToken => dialog.token_file = Some(path),
                                        Intent::SyncCa => dialog.ca_file = Some(path),
                                        _ => {}
                                    }
                                    dialog.error = None;
                                    dialog.result = None;
                                }
                            }
                        }
                        Intent::SettingsToken | Intent::SettingsCa => {
                            if let Some(dialog) = &mut self.settings_dialog {
                                match intent {
                                    Intent::SettingsToken => dialog.token_file = Some(path),
                                    Intent::SettingsCa => dialog.ca_file = Some(path),
                                    _ => {}
                                }
                                dialog.error = None;
                                dialog.saved = false;
                            }
                        }
                        Intent::ConflictToken | Intent::ConflictCa => {
                            if let Some(dialog) = &mut self.conflict_dialog {
                                if self.worker.is_none() {
                                    match intent {
                                        Intent::ConflictToken => dialog.token_file = Some(path),
                                        Intent::ConflictCa => dialog.ca_file = Some(path),
                                        _ => {}
                                    }
                                }
                            }
                        }
                        Intent::PreviewToken | Intent::PreviewCa => {
                            self.preview
                                .picker_result(matches!(intent, Intent::PreviewToken), Ok(path));
                        }
                        Intent::SettingsApplication => {
                            if let Some(dialog) = &mut self.settings_dialog {
                                if dialog.application_name.is_empty() {
                                    dialog.application_name = path
                                        .file_stem()
                                        .map(|name| name.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                }
                                dialog.application_path = Some(path);
                                dialog.error = None;
                            }
                        }
                        Intent::OtherApplication => {
                            if let Some(asset) = self.original_picker_asset.take() {
                                self.pending_original_app = Some((asset, path));
                            }
                        }
                        Intent::Import => {}
                    }
                }
                Answer::Unavailable(error) => {
                    let message = format!("Cannot show file dialog: {error}");
                    match intent {
                        Intent::ContactSheet => {
                            if let Some(dialog) = &mut self.contact_sheet {
                                dialog.error = Some(message.clone());
                            }
                        }
                        Intent::Destination
                        | Intent::SyncClientFolder
                        | Intent::SyncToken
                        | Intent::SyncCa => {
                            if let Some(dialog) = &mut self.sync_dialog {
                                dialog.error = Some(message.clone());
                            }
                        }
                        Intent::SettingsClientFolder
                        | Intent::SettingsToken
                        | Intent::SettingsCa
                        | Intent::SettingsApplication => {
                            if let Some(dialog) = &mut self.settings_dialog {
                                dialog.error = Some(message.clone());
                            }
                        }
                        Intent::ConflictToken | Intent::ConflictCa => {
                            if let Some(dialog) = &mut self.conflict_dialog {
                                dialog.error = Some(message.clone());
                            }
                        }
                        Intent::PreviewToken | Intent::PreviewCa => self.preview.picker_result(
                            matches!(intent, Intent::PreviewToken),
                            Err(message.clone()),
                        ),
                        Intent::SourceRoot => self.source_error(message.clone()),
                        _ => {}
                    }
                    if matches!(intent, Intent::OtherApplication) {
                        self.original_picker_asset = None;
                    }
                    self.status = message;
                }
                Answer::Message(_) => {}
            }
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("picker.icatalog");
        let mut ctx = Context::open(&path).unwrap();
        dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
        let (_, receiver) = std::sync::mpsc::channel();
        let app = App::with_menu(ctx, path, None, receiver);
        assert!(app.can_edit(), "{}", app.status);
        (dir, app)
    }

    fn answer(app: &mut App, intent: Intent, answer: Answer) {
        app.pickers.ask(&egui::Context::default(), intent);
        let dialogs = app.pickers.dialogs.as_mut().unwrap();
        dialogs.set_override(Some(Box::new(move |_| answer.clone())));
        dialogs.show_pending::<eframe::Frame>(None);
    }

    #[test]
    fn application_picker_routes_settings_and_cancels_other() {
        let (_dir, mut app) = app();
        app.open_settings();
        answer(
            &mut app,
            Intent::SettingsApplication,
            Answer::Paths(vec!["/synthetic/Editor.app".into()]),
        );
        app.poll_pickers();
        let dialog = app.settings_dialog.as_ref().unwrap();
        assert_eq!(dialog.application_name, "Editor");
        assert_eq!(
            dialog.application_path.as_deref(),
            Some(std::path::Path::new("/synthetic/Editor.app"))
        );
        app.settings_dialog = None;
        app.original_picker_asset = Some(OriginalAsset {
            id: 42,
            uid: "uid".into(),
            expected_file: app.ctx.opened_catalogue_identity(),
        });
        answer(&mut app, Intent::OtherApplication, Answer::Cancelled);
        app.poll_pickers();
        assert!(app.original_picker_asset.is_none());
        assert!(app.pending_original_app.is_none());
    }

    #[test]
    fn queued_security_choices_preserve_drafts_on_cancel_and_report_failure() {
        let (_dir, mut app) = app();
        app.open_sync_dialog(true);
        app.sync_dialog.as_mut().unwrap().token_file = Some("original.token".into());
        answer(&mut app, Intent::SyncToken, Answer::Cancelled);
        assert!(app.pickers.pending());
        assert!(!app.can_edit());
        assert!(!app.close_allowed());
        assert!(app.poll_pickers().is_none());
        assert!(!app.pickers.pending());
        assert_eq!(
            app.sync_dialog.as_ref().unwrap().token_file,
            Some("original.token".into())
        );
        answer(
            &mut app,
            Intent::Destination,
            Answer::Unavailable("synthetic failure".into()),
        );
        app.poll_pickers();
        assert!(app.sync_dialog.as_ref().unwrap().destination.is_none());
        assert!(app
            .sync_dialog
            .as_ref()
            .unwrap()
            .error
            .as_ref()
            .unwrap()
            .contains("synthetic failure"));
        answer(
            &mut app,
            Intent::SyncToken,
            Answer::Paths(vec!["replacement.token".into()]),
        );
        assert_eq!(
            app.sync_dialog.as_ref().unwrap().token_file,
            Some("original.token".into())
        );
        app.poll_pickers();
        assert_eq!(
            app.sync_dialog.as_ref().unwrap().token_file,
            Some("replacement.token".into())
        );
        assert!(app.sync_dialog.as_ref().unwrap().error.is_none());
    }

    #[test]
    fn settings_picker_routes_drafts_and_ignores_late_answers() {
        let (_dir, mut app) = app();
        app.open_settings();
        answer(
            &mut app,
            Intent::SettingsToken,
            Answer::Paths(vec!["/synthetic/token".into()]),
        );
        app.poll_pickers();
        assert_eq!(
            app.settings_dialog.as_ref().unwrap().token_file,
            Some("/synthetic/token".into())
        );
        assert!(app.sync_preferences.token_file.is_none());
        answer(&mut app, Intent::SettingsToken, Answer::Cancelled);
        app.poll_pickers();
        assert!(app.settings_dialog.as_ref().unwrap().token_file.is_some());
        answer(
            &mut app,
            Intent::SettingsCa,
            Answer::Unavailable("synthetic".into()),
        );
        app.poll_pickers();
        assert!(app
            .settings_dialog
            .as_ref()
            .unwrap()
            .error
            .as_ref()
            .unwrap()
            .contains("synthetic"));
        answer(
            &mut app,
            Intent::SettingsCa,
            Answer::Paths(vec!["/synthetic/ca.pem".into()]),
        );
        app.settings_dialog = None;
        app.poll_pickers();
        assert!(app.settings_dialog.is_none());
        assert!(app.sync_preferences.ca_file.is_none());
    }

    #[test]
    fn queued_import_rechecks_access_and_cancel_never_dispatches() {
        let (dir, mut app) = app();
        let selected = dir.path().to_path_buf();
        answer(&mut app, Intent::Import, Answer::Cancelled);
        assert!(app.poll_pickers().is_none());
        answer(
            &mut app,
            Intent::Import,
            Answer::Paths(vec![selected.clone()]),
        );
        app.replica = true;
        assert!(app.poll_pickers().is_none());
        app.replica = false;
        answer(
            &mut app,
            Intent::Import,
            Answer::Paths(vec![selected.clone()]),
        );
        assert!(matches!(app.poll_pickers(), Some(Action::Import(path)) if path == selected));
    }

    #[test]
    fn new_picker_creates_an_initialized_catalogue_without_overwriting() {
        let (dir, mut app) = app();
        let original = app.path.clone();
        answer(&mut app, Intent::New, Answer::Cancelled);
        app.poll_pickers();
        assert_eq!(app.path, original);
        let occupied = dir.path().join("occupied.icatalog");
        std::fs::write(&occupied, b"preserve").unwrap();
        answer(&mut app, Intent::New, Answer::Paths(vec![occupied.clone()]));
        app.poll_pickers();
        assert_eq!(app.path, original);
        assert_eq!(std::fs::read(&occupied).unwrap(), b"preserve");
        assert!(app.status.contains("Cannot create catalogue"));
        let sidecar_target = dir.path().join("sidecar.icatalog");
        std::fs::write(dir.path().join("sidecar.icatalog-wal"), b"keep").unwrap();
        answer(
            &mut app,
            Intent::New,
            Answer::Paths(vec![sidecar_target.clone()]),
        );
        app.poll_pickers();
        assert!(!sidecar_target.exists());
        assert_eq!(app.path, original);
        let requested = dir.path().join("new library");
        answer(&mut app, Intent::New, Answer::Paths(vec![requested]));
        app.poll_pickers();
        let created = dir.path().join("new library.icatalog");
        assert_eq!(app.path, created);
        assert!(open_catalogue(&created)
            .unwrap()
            .catalog()
            .catalogue()
            .unwrap()
            .is_some());
    }

    #[test]
    fn open_picker_switches_only_to_a_valid_existing_catalogue() {
        let (dir, mut app) = app();
        let original = app.path.clone();
        let missing = dir.path().join("missing.icatalog");
        answer(&mut app, Intent::Open, Answer::Cancelled);
        app.poll_pickers();
        assert_eq!(app.path, original);
        answer(&mut app, Intent::Open, Answer::Paths(vec![missing.clone()]));
        app.poll_pickers();
        assert_eq!(app.path, original);
        assert!(!missing.exists());
        assert!(app.status.contains("Cannot open catalogue"));
        let other = dir.path().join("other.icatalog");
        let mut context = Context::open(&other).unwrap();
        dispatch_guarded(&mut context, "init", &Params::new()).unwrap();
        drop(context);
        answer(&mut app, Intent::Open, Answer::Paths(vec![other.clone()]));
        app.poll_pickers();
        assert_eq!(app.path, other);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn accepted_import_is_dispatched_before_same_frame_finder_open() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original.icatalog");
        let other = dir.path().join("other.icatalog");
        let ctx = open_catalogue(&original).unwrap();
        drop(open_catalogue(&other).unwrap());
        let (_, receiver) = std::sync::mpsc::channel();
        let mut app = App::with_menu(ctx, original.clone(), None, receiver);
        answer(
            &mut app,
            Intent::Import,
            Answer::Paths(vec![dir.path().into()]),
        );
        app.dispatch_picker_answer();
        assert!(app.worker.is_some());
        app.open_finder_catalogue(other);
        assert_eq!(app.path, original);
        assert!(app.status.contains("Finish the current command or draft"));
    }

    #[test]
    fn only_one_picker_is_queued_and_late_answers_do_not_reopen_a_dialog() {
        let (_dir, mut app) = app();
        app.open_sync_dialog(true);
        let ctx = egui::Context::default();
        app.pickers.ask(&ctx, Intent::SyncToken);
        app.pickers.ask(&ctx, Intent::SyncCa);
        assert_eq!(app.pickers.dialogs.as_ref().unwrap().queued(), 1);
        app.sync_dialog = None;
        let dialogs = app.pickers.dialogs.as_mut().unwrap();
        dialogs.set_override(Some(Box::new(|_| {
            Answer::Paths(vec!["/synthetic/token".into()])
        })));
        dialogs.show_pending::<eframe::Frame>(None);
        app.poll_pickers();
        assert!(app.sync_dialog.is_none());
        assert!(!app.pickers.pending());
    }
}
