//! Confirm a captured preview selection before dispatching catalogue-only removal.
use super::{dialog, egui, App, Params};

pub(super) const MENU_ID: &str = "catalogue.remove-previews";
pub(super) const ALL: &str = "Remove Previews from Entire Catalogue…";

pub(super) struct Confirmation {
    params: Params,
    question: String,
}

impl App {
    pub(super) fn request_remove_all_previews(&mut self) {
        let mut params = Params::new();
        params.set("all", "true");
        self.request_preview_removal(params, None);
    }

    pub(super) fn request_preview_removal(&mut self, mut params: Params, selected: Option<usize>) {
        if !self.can_manage_previews() {
            return;
        }
        let Some(generation) = self.folder_generation else {
            self.status = "Reopen the catalogue before removing previews.".into();
            return;
        };
        let question = match selected {
            None => "Remove all stored previews from this catalogue, including items outside the current view?".into(),
            Some(1) => "Remove the stored preview for the selected item?".into(),
            Some(count) => format!("Remove stored previews for {count} selected items?"),
        };
        params
            .set("action", "remove")
            .set("expected-catalogue-id", &self.sync_preferences.catalogue_id)
            .set("expected-generation", generation.to_string());
        self.pending_collection_toggle = None;
        self.scan_result_visible = false;
        self.preview_removal = Some(Confirmation { params, question });
        self.set_menu_enabled(false);
    }

    pub(super) fn preview_removal_modal(&mut self, ctx: &egui::Context) {
        let Some(request) = &self.preview_removal else {
            return;
        };
        let mut cancel = false;
        let mut confirm = false;
        let response = egui::Modal::new(egui::Id::unique("remove_previews")).show(ctx, |ui| {
            super::spacing::dialog(ui);
            ui.set_width((ctx.content_rect().width() - 64.0).clamp(180.0, 380.0));
            cancel = dialog::header(ui, "Remove Previews", true);
            ui.strong(&request.question);
            ui.label("Original files, grid thumbnails and annotations will stay intact. External preview files will remain on disk.");
            ui.label("You will need access to the originals to generate previews again.");
            ui.separator();
            ui.horizontal(|ui| {
                cancel |= ui.button("Cancel").clicked();
                confirm = ui.button("Remove").clicked();
            });
        });
        if cancel || response.should_close() {
            self.preview_removal = None;
            self.set_menu_enabled(true);
        } else if confirm {
            let Some(request) = self.preview_removal.take() else {
                return;
            };
            self.set_menu_enabled(true);
            if self.can_manage_previews() {
                self.run_command("previews", &request.params);
            } else {
                self.status =
                    "Cannot remove previews while this catalogue is busy or read-only.".into();
            }
        }
    }
}
