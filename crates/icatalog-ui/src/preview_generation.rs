//! Desktop entry points for the engine's stored-preview generator.
use super::{egui, selection_edit_params, App, Params, ScanResult};
use icatalog_engine::{PreviewGeneration, ScanProgress};

pub(super) const MENU_ID: &str = "catalogue.generate-previews";
pub(super) const ALL: &str = "Generate Previews for Entire Catalogue";
pub(super) const HELP: &str = "Read available originals to create stored previews. Reuse current previews and leave originals unchanged.";

pub(super) struct Progress {
    progress: Option<ScanProgress>,
    cancelling: bool,
}

impl Progress {
    pub(super) fn show(&self, ui: &mut egui::Ui) -> bool {
        let label = if self.cancelling {
            "Cancelling preview generation…".into()
        } else if let Some(ScanProgress {
            completed,
            total: Some(total),
            ..
        }) = self.progress
        {
            format!("Generating previews: {completed} of {total}")
        } else {
            "Generating previews…".into()
        };
        ui.label(label);
        ui.add_enabled(!self.cancelling, egui::Button::new("Cancel"))
            .clicked()
    }
}

impl ScanResult {
    pub(super) fn previews(report: &PreviewGeneration) -> Self {
        let PreviewGeneration {
            generated,
            cached,
            failed,
        } = report;
        let mut details = format!("Generated {generated} · Cached {cached} · Unavailable {failed}");
        if *failed > 0 {
            details.push_str("\nCheck that the originals are accessible and supported. Run Update if files have changed.");
        }
        Self {
            title: "Preview generation complete".into(),
            details,
            needs_attention: *failed > 0,
        }
    }
}

impl App {
    fn preview_generation_allowed(&self) -> bool {
        self.can_edit_catalogue()
            && !self.replica
            && !self.workspace_blocked_except_preview()
            && !self.preview.is_loading()
            && self.keyword_input.is_empty()
            && !self.close_catalogue_requested
    }

    pub(super) fn can_manage_previews(&self) -> bool {
        !self.preview.is_open() && self.preview_generation_allowed()
    }

    pub(super) fn generate_all_previews(&mut self) {
        if self.can_manage_previews() {
            self.generate_previews(Params::new());
        }
    }

    pub(super) fn preview_actions_menu(&mut self, ui: &mut egui::Ui, widget: egui::Id) {
        let Some(target) = self
            .asset_menu
            .as_ref()
            .filter(|t| t.widget == widget && !t.ids.is_empty())
        else {
            return;
        };
        let label = if target.ids.len() == 1 {
            "Generate preview"
        } else {
            "Generate previews"
        };
        if ui
            .add_enabled(self.can_manage_previews(), egui::Button::new(label))
            .on_hover_text(HELP)
            .clicked()
        {
            let params = selection_edit_params(&target.ids, "asset-uids", &target.uids);
            ui.close();
            self.generate_previews(params);
            return;
        }
        let label = if target.ids.len() == 1 {
            "Remove preview…"
        } else {
            "Remove previews…"
        };
        if ui
            .add_enabled(self.can_manage_previews(), egui::Button::new(label))
            .clicked()
        {
            let params = selection_edit_params(&target.ids, "asset-uids", &target.uids);
            ui.close();
            self.request_preview_removal(params, Some(target.ids.len()));
        }
    }

    fn generate_previews(&mut self, mut params: Params) {
        if !self.preview_generation_allowed() {
            return;
        }
        // Use the catalogue identity captured on open. The worker opens the path again.
        params
            .set("action", "generate")
            .set("expected-catalogue-id", &self.sync_preferences.catalogue_id);
        self.run_command("previews", &params);
    }

    pub(super) fn preview_progress(&self) -> Option<Progress> {
        (self.scan_command == Some("previews")).then_some(Progress {
            progress: self.scan_progress,
            cancelling: self.scan_cancel_requested,
        })
    }

    pub(super) fn cancel_preview_generation(&mut self) {
        if self
            .worker
            .as_ref()
            .is_some_and(super::worker::Worker::cancel)
        {
            self.scan_cancel_requested = true;
        }
    }

    pub(super) fn show_preview(&mut self, ctx: &egui::Context) {
        let progress = self.preview_progress();
        let available = self.preview_generation_allowed();
        match self
            .preview
            .show(ctx, &mut self.pickers, available, progress)
        {
            Some(super::preview::Action::Generate(params)) => {
                self.generate_previews(params);
                if self.worker.is_none() {
                    self.preview.generation_error(self.status.clone());
                }
            }
            Some(super::preview::Action::Cancel) => self.cancel_preview_generation(),
            Some(super::preview::Action::Navigate(index)) => {
                if let Some(target) = self.preview.target(index) {
                    let source = self.preview_fetch_source(target.id, &target.uid.clone());
                    self.preview.navigate(&self.path, index, source);
                }
            }
            None => {}
        }
        // Draft and viewer state can change without a catalogue refresh.
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.menu {
            let enabled = self.can_manage_previews();
            menu.generate_previews.set_enabled(enabled);
            menu.remove_previews.set_enabled(enabled);
        }
    }
}
