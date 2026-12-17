//! Desktop entry points for the engine's local description job.
use super::{App, Params};

pub(super) const ALL: &str = "Generate descriptions for all images";
pub(super) const GENERATE: &str = "Generate descriptions";

impl App {
    pub(super) fn can_describe(&self) -> bool {
        cfg!(feature = "blip")
            && self.can_edit()
            && !self.replica
            && !self.workspace_blocked()
            && self.keyword_input.is_empty()
    }

    pub(super) fn describe_all(&mut self) {
        let mut params = Params::new();
        params.set("all", "true");
        self.describe(params);
    }

    pub(super) fn description_menu(&mut self, ui: &mut egui::Ui, widget: egui::Id) {
        if !cfg!(feature = "blip") {
            return;
        }
        let Some(target) = self
            .asset_menu
            .as_ref()
            .filter(|target| target.widget == widget)
        else {
            return;
        };
        if ui
            .add_enabled(self.can_describe(), egui::Button::new(GENERATE))
            .on_hover_text("Use stored previews for the selected images")
            .clicked()
        {
            self.describe(super::selection_edit_params(
                &target.ids,
                "asset-uids",
                &target.uids,
            ));
            ui.close();
        }
    }

    pub(super) fn describe(&mut self, mut params: Params) {
        if !self.can_describe() {
            return;
        }
        params
            .set("action", "generate")
            .set("catalogue-id", &self.sync_preferences.catalogue_id);
        self.run_command("describe", &params);
    }
}
