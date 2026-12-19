//! Desktop entry points for the engine's local description job.
use super::{App, Params};

pub(super) const ALL: &str = "Generate descriptions for all images";
pub(super) const GENERATE: &str = "Generate descriptions";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Model {
    Blip,
    Florence,
    #[default]
    SmolVlm,
}

impl Model {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Blip => "blip",
            Self::Florence => "florence2",
            Self::SmolVlm => "smolvlm",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Blip => "BLIP Base",
            Self::Florence => "Florence-2 Base FT",
            Self::SmolVlm => "SmolVLM-500M-Instruct",
        }
    }

    pub(super) fn settings(&mut self, ui: &mut egui::Ui) {
        ui.label("Local image description model");
        for model in [Self::SmolVlm, Self::Blip, Self::Florence] {
            ui.radio_value(self, model, model.label());
        }
        ui.small("This choice applies to all catalogues until you quit. Choosing a model does not start generation.");
        ui.label("When you generate with a different model, each new description replaces the previous one for that image.");
    }

    pub(super) fn help(self) -> String {
        format!(
            "Use {} with stored previews. Change the model in Settings → Descriptions.",
            self.label()
        )
    }
}

impl App {
    pub(super) fn description_details(
        &mut self,
        ui: &mut egui::Ui,
        asset: &icatalog_catalog::Asset,
    ) {
        if self.detail_for != Some(asset.id) {
            return;
        }
        let saved = self.description.as_ref().filter(|description| {
            description.asset_uid == asset.uid
                && Some(&description.source_hash) == asset.content_hash.as_ref()
        });
        let show_action =
            cfg!(feature = "descriptions") && !self.replica && self.can_edit_catalogue();
        if saved.is_none() && !show_action {
            return;
        }
        super::spacing::section(ui);
        if let Some(description) = saved {
            ui.heading("Generated description");
            ui.add(egui::Label::new(&description.text).wrap().selectable(true))
                .on_hover_text(&description.model);
        }
        if !show_action {
            return;
        }
        let label = if saved.is_some() {
            "Regenerate description"
        } else {
            "Generate description"
        };
        let clicked = ui
            .push_id((&asset.uid, label), |ui| {
                ui.add_enabled(self.can_describe(), egui::Button::new(label))
                    .on_hover_text(self.description_model.help())
                    .clicked()
            })
            .inner;
        if clicked {
            let Ok(uids) = serde_json::to_string(&[&asset.uid]) else {
                self.status = "Cannot encode selected asset.".into();
                return;
            };
            let mut params = super::selection_edit_params(&[asset.id], "asset-uids", &uids);
            if let Some(description) = saved {
                let Ok(expected) = serde_json::to_string(description) else {
                    self.status = "Cannot encode the saved description.".into();
                    return;
                };
                params
                    .set("regenerate", "true")
                    .set("expected-description", expected);
            }
            self.describe(params);
        }
    }

    pub(super) fn can_describe(&self) -> bool {
        cfg!(feature = "descriptions")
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
        if !cfg!(feature = "descriptions") {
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
            .on_hover_text(self.description_model.help())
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
            .set("model", self.description_model.id())
            .set("catalogue-id", &self.sync_preferences.catalogue_id);
        self.run_command("describe", &params);
    }
}
