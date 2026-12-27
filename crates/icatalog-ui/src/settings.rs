//! Computer-local presentation and connection preferences; never catalogue data.
use super::{appearance::Preference, pickers, sync_ui, App};
use eframe::egui;
use std::path::PathBuf;

#[derive(Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Appearance,
    Sync,
    Applications,
    Descriptions,
}

pub(super) struct Dialog {
    pub section: Section,
    pub sensitivity: super::semantic::SensitivityEditor,
    pub url: String,
    pub check_on_open: bool,
    pub remember_security_files: bool,
    pub token_file: Option<PathBuf>,
    pub ca_file: Option<PathBuf>,
    pub error: Option<String>,
    pub saved: bool,
    pub application_name: String,
    pub application_path: Option<PathBuf>,
    pub application_edit: Option<usize>,
    focus_url: bool,
}

impl App {
    pub(super) fn can_open_settings(&self) -> bool {
        self.worker.is_none()
            && !self.pickers.pending()
            && self.settings_dialog.is_none()
            && self.preview_removal.is_none()
            && self.create_collection.is_none()
            && self.source_dialog.is_none()
            && self.folder_dialog.is_none()
            && self.sync_dialog.is_none()
            && self.conflict_dialog.is_none()
            && self.sync_decision.is_none()
            && self.sync_job.is_none()
            && self.catalogue_error.is_none()
            && !self.preview.is_open()
            && !self.preview.is_loading()
    }

    pub(super) fn open_settings(&mut self) {
        if !self.can_open_settings() {
            return;
        }
        self.pending_collection_toggle = None;
        self.settings_dialog = Some(Dialog {
            section: Section::Appearance,
            sensitivity: super::semantic::SensitivityEditor::new(self.appearance.image_search()),
            url: self.sync_preferences.url.clone(),
            check_on_open: self.sync_preferences.check_on_open,
            remember_security_files: self.sync_preferences.remember_security_files,
            token_file: self
                .sync_preferences
                .token_file
                .as_deref()
                .map(PathBuf::from),
            ca_file: self.sync_preferences.ca_file.as_deref().map(PathBuf::from),
            error: None,
            saved: false,
            application_name: String::new(),
            application_path: None,
            application_edit: None,
            focus_url: true,
        });
        self.set_menu_enabled(false);
    }

    pub(super) fn open_connection_settings(&mut self) {
        self.open_settings();
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.section = Section::Sync;
        }
    }

    pub(super) fn settings_modal(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.settings_dialog else {
            return;
        };
        let picking = self.pickers.pending();
        let mut close = false;
        let mut save = false;
        let before_protection = self.appearance.protect_originals();
        let before_theme = self.appearance.preference();
        let before_sensitivity = self.appearance.image_search();
        let mut search_changed = false;
        let response = egui::Modal::new(egui::Id::unique("settings"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(12))
            .show(ctx, |ui| {
                if picking { ui.disable(); }
                super::spacing::dialog(ui);
                ui.set_width(480.0_f32.min((ctx.content_rect().width() - 48.0).max(200.0)));
                close = super::dialog::header(ui, "Settings", !picking);
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut dialog.section, Section::Appearance, "Appearance");
                    ui.selectable_value(&mut dialog.section, Section::Sync, "Sync — current catalogue");
                    ui.selectable_value(&mut dialog.section, Section::Applications, "Applications");
                    if cfg!(feature = "descriptions") {
                        ui.selectable_value(&mut dialog.section, Section::Descriptions, "Descriptions");
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 190.0).max(100.0))
                    .show(ui, |ui| {
                        match dialog.section {
                            Section::Descriptions => {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                                ui.strong("Image Search");
                                search_changed = ui.checkbox(&mut self.semantic_enabled, super::semantic::SETTING).changed();
                                ui.small("Run task model:siglip2, then Catalogue → Index images for search.");
                                dialog.sensitivity.show(ui, &mut self.appearance);
                                ui.separator();
                                self.description_model.settings(ui);
                            }
                            Section::Appearance => {
                                ui.label("Appearance on this computer");
                                ui.small("Applies to every catalogue. Changes are saved immediately.");
                                let mut preference = self.appearance.preference();
                                let mut chosen = false;
                                ui.horizontal_wrapped(|ui| {
                                    chosen |= ui.radio_value(&mut preference, Preference::System, "System").clicked();
                                    chosen |= ui.radio_value(&mut preference, Preference::Light, "Light").clicked();
                                    chosen |= ui.radio_value(&mut preference, Preference::Dark, "Dark").clicked();
                                });
                                if chosen {
                                    let _ = self.appearance.set(preference);
                                }
                                ui.small("Panel visibility and Reset Layout are in the View menu.");
                                ui.separator();
                                let mut protect = self.protect_launch || self.appearance.protect_originals();
                                let protection = ui
                                    .add_enabled(!self.protect_launch, egui::Checkbox::new(&mut protect, "Protect originals"))
                                    .on_disabled_hover_text("Originals are protected for this launch.");
                                if protection.changed() {
                                    let _ = self.appearance.set_protect_originals(protect);
                                }
                                ui.small("Prevents moving files and creating or renaming folders on this computer.");
                                if let Some(error) = self.appearance.warning() {
                                    ui.colored_label(ui.visuals().error_fg_color, error);
                                }
                            }
                            Section::Applications => {
                                ui.label("Preferred applications on this computer");
                                ui.small("Available in Open With for every catalogue. Add, save or remove to apply changes.");
                                let mut edit = None;
                                let mut remove = None;
                                let total_width = ui.available_width();
                                let name_width = (total_width * 0.26).clamp(40.0, 120.0);
                                let path_width = (total_width - name_width - 145.0).max(40.0);
                                egui::ScrollArea::vertical().id_salt("applications_table").max_height(180.0).show(ui, |ui| {
                                    egui::Grid::new("applications_grid").striped(true).spacing([8.0, 5.0]).show(ui, |ui| {
                                        ui.strong("Name");
                                        ui.strong("Application path");
                                        ui.strong("Actions");
                                        ui.end_row();
                                        for (index, app) in self.applications.apps().iter().enumerate() {
                                            ui.allocate_ui_with_layout(egui::vec2(name_width, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                                super::middle_ellipsis::label(ui, &app.name);
                                            });
                                            ui.allocate_ui_with_layout(egui::vec2(path_width, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                                super::middle_ellipsis::label(ui, &app.path.display().to_string());
                                            });
                                            ui.horizontal(|ui| {
                                                let response = ui.add_enabled(dialog.application_edit.is_none(), egui::Button::new("Edit"));
                                                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled() && dialog.application_edit.is_none(), format!("Edit {}", app.name)));
                                                if response.on_hover_text(format!("Edit {}", app.name)).clicked() { edit = Some(index); }
                                                let response = ui.add_enabled(dialog.application_edit.is_none(), egui::Button::new("Remove"));
                                                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled() && dialog.application_edit.is_none(), format!("Remove {}", app.name)));
                                                if response.on_hover_text(format!("Remove {}", app.name)).clicked() { remove = Some(index); }
                                            });
                                            ui.end_row();
                                        }
                                    });
                                });
                                if let Some(index) = edit {
                                    if let Some(app) = self.applications.apps().get(index) {
                                        dialog.application_name = app.name.clone();
                                        dialog.application_path = Some(app.path.clone());
                                        dialog.application_edit = Some(index);
                                        dialog.error = None;
                                    }
                                }
                                if let Some(index) = remove {
                                    dialog.error = self.applications.remove(index).err();
                                }
                                ui.separator();
                                ui.label(if dialog.application_edit.is_some() { "Edit application" } else { "Add an application" });
                                let label = ui.label("Application name");
                                ui.add(egui::TextEdit::singleline(&mut dialog.application_name).char_limit(200)).labelled_by(label.id);
                                if ui.button("Choose application…").clicked() {
                                    self.pickers.ask(ctx, pickers::Intent::SettingsApplication);
                                }
                                if let Some(path) = &dialog.application_path {
                                    super::middle_ellipsis::label(ui, &path.display().to_string());
                                }
                                ui.horizontal(|ui| {
                                    let text = if dialog.application_edit.is_some() { "Save application" } else { "Add application" };
                                    if ui.add_enabled(dialog.application_path.is_some(), egui::Button::new(text)).clicked() {
                                        if let Some(path) = dialog.application_path.clone() {
                                            let result = if let Some(index) = dialog.application_edit {
                                                self.applications.update(index, dialog.application_name.clone(), path)
                                            } else {
                                                self.applications.add(dialog.application_name.clone(), path)
                                            };
                                            match result {
                                                Ok(()) => { dialog.application_name.clear(); dialog.application_path = None; dialog.application_edit = None; dialog.error = None; }
                                                Err(error) => dialog.error = Some(error),
                                            }
                                        }
                                    }
                                    if dialog.application_edit.is_some() && ui.button("Cancel edit").clicked() {
                                        dialog.application_name.clear(); dialog.application_path = None; dialog.application_edit = None; dialog.error = None;
                                    }
                                });
                                if let Some(error) = self.applications.warning().or(dialog.error.as_deref()) {
                                    ui.colored_label(ui.visuals().error_fg_color, error);
                                }
                            }
                            Section::Sync => {
                                ui.label("Current catalogue");
                                super::middle_ellipsis::label(ui, &self.path.display().to_string());
                                ui.small("Saved for this catalogue on this computer. Saving does not start a sync.");
                                ui.add_enabled_ui(!self.ctx.is_read_only(), |ui| {
                                    let label = ui.label("Server address");
                                    let response = ui.add(egui::TextEdit::singleline(&mut dialog.url)
                                        .hint_text("https://nas:8443")
                                        .desired_width(f32::INFINITY)
                                        .char_limit(sync_ui::MAX_URL_BYTES)).labelled_by(label.id);
                                    if dialog.focus_url { response.request_focus(); dialog.focus_url = false; }
                                    let mut changed = response.changed();
                                    if changed {
                                        // Credentials are associated with the entered server, never carried
                                        // to another address. Only the draft changes until Save is pressed.
                                        dialog.token_file = None;
                                        dialog.ca_file = None;
                                        dialog.remember_security_files = false;
                                        dialog.check_on_open = false;
                                    }
                                    changed |= ui.add_enabled(!dialog.url.trim().is_empty(),
                                        egui::Checkbox::new(&mut dialog.check_on_open, "Check for updates when opening")).changed();
                                    ui.small("Checks for updates; does not automatically sync.");
                                    sync_ui::client_folder(ui, &mut self.pickers, pickers::Intent::SettingsClientFolder);
                                    changed |= sync_ui::security_file(ui, "Choose token file…", "Clear token file",
                                        &mut dialog.token_file, &mut self.pickers, pickers::Intent::SettingsToken);
                                    changed |= sync_ui::security_file(ui, "Choose CA file…", "Clear CA file",
                                        &mut dialog.ca_file, &mut self.pickers, pickers::Intent::SettingsCa);
                                    changed |= ui.checkbox(&mut dialog.remember_security_files,
                                        "Remember token and CA file paths on this computer").changed();
                                    ui.small("Only paths are remembered, never token contents. Otherwise files are used for this session only.");
                                    if changed { dialog.error = None; dialog.saved = false; }
                                });
                                if self.ctx.is_read_only() {
                                    ui.label("Connection settings cannot be changed while viewing a backup.");
                                }
                                if let Some(error) = &dialog.error {
                                    ui.colored_label(ui.visuals().error_fg_color, error);
                                }
                                if dialog.saved { ui.label("Connection settings saved. No sync started."); }
                            }
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if dialog.section == Section::Sync {
                        save = ui.add_enabled(!self.ctx.is_read_only(), egui::Button::new("Save connection settings")).clicked();
                    }
                    close |= ui.button("Close").clicked();
                });
            });
        if save && !self.pickers.pending() {
            let result = (|| {
                if dialog.check_on_open
                    && !dialog.remember_security_files
                    && (dialog.token_file.is_some() || dialog.ca_file.is_some())
                {
                    return Err("Remember the security file paths to check when opening, or turn off the opening check.".to_owned());
                }
                let prefs = sync_ui::SyncPreferences {
                    catalogue_id: self.sync_preferences.catalogue_id.clone(),
                    url: dialog.url.trim().to_owned(),
                    check_on_open: dialog.check_on_open && !dialog.url.trim().is_empty(),
                    remember_security_files: dialog.remember_security_files,
                    token_file: sync_ui::preference_file_path(dialog.token_file.as_deref(), true)?,
                    ca_file: sync_ui::preference_file_path(dialog.ca_file.as_deref(), true)?,
                };
                sync_ui::update_preferences(&self.path, &self.sync_preferences, prefs)
            })();
            match result {
                Ok(prefs) => {
                    self.sync_url = prefs.url.clone();
                    dialog.check_on_open = prefs.check_on_open;
                    dialog.remember_security_files = prefs.remember_security_files;
                    dialog.token_file = prefs.token_file.as_deref().map(PathBuf::from);
                    dialog.ca_file = prefs.ca_file.as_deref().map(PathBuf::from);
                    self.sync_preferences = prefs;
                    dialog.error = None;
                    dialog.saved = true;
                }
                Err(error) => {
                    dialog.error = Some(format!("Cannot save connection settings: {error}"));
                    dialog.saved = false;
                }
            }
        }
        // Saving any setting also merges changes from other desktop sessions.
        if before_theme != self.appearance.preference() {
            self.appearance.apply(ctx);
        }
        if before_protection != self.appearance.protect_originals() {
            self.apply_media_protection();
        }
        if search_changed {
            self.queue_semantic_search();
        } else if before_sensitivity != self.appearance.image_search()
            && self.submitted_search.is_some()
        {
            // Reuse the worker's scores and refresh just the scoped page.
            self.dirty = true;
            ctx.request_repaint();
        }
        if !picking && !self.pickers.pending() && (close || response.should_close()) {
            self.settings_dialog = None;
            self.set_menu_enabled(self.worker.is_none());
        }
    }
}
