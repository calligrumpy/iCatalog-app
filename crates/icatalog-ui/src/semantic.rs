//! Indexing and search share the regular catalogue worker. This keeps file
//! replacement, cancellation and UI refresh on the same path as other commands.
use super::{appearance, App, Params};
use eframe::egui;
use icatalog_engine::{
    Outcome, SemanticMatches, BROAD_SIMILARITY, DEFAULT_SIMILARITY, STRICT_SIMILARITY,
};
use serde::{Deserialize, Serialize};

pub(super) const INDEX: &str = "Index images for search";
pub(super) const MENU_ID: &str = "catalogue.index_images";
pub(super) const SETTING: &str = "Search image content with SigLIP 2";

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Sensitivity {
    Broad,
    #[default]
    Balanced,
    Strict,
    Custom(f32),
}

impl Sensitivity {
    pub fn minimum(self) -> f32 {
        match self {
            Self::Broad => BROAD_SIMILARITY,
            Self::Balanced => DEFAULT_SIMILARITY,
            Self::Strict => STRICT_SIMILARITY,
            Self::Custom(value) => value,
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::Balanced
    }

    pub fn validate(self) -> Result<(), String> {
        if (-1.0..=1.0).contains(&self.minimum()) {
            Ok(())
        } else {
            Err("Enter a minimum similarity from −1 to 1.".into())
        }
    }
}

pub(super) struct SensitivityEditor {
    pub custom: String,
    error: Option<String>,
}

impl SensitivityEditor {
    pub fn new(active: Sensitivity) -> Self {
        Self {
            custom: active.minimum().to_string(),
            error: None,
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, controller: &mut appearance::Controller) {
        let active = controller.image_search();
        let mut selected = None;
        ui.horizontal_wrapped(|ui| {
            ui.label("Search sensitivity");
            if ui.small_button("Reset to Balanced").clicked() {
                selected = Some(Sensitivity::Balanced);
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (preset, name) in [
                (Sensitivity::Broad, "Broad"),
                (Sensitivity::Balanced, "Balanced"),
                (Sensitivity::Strict, "Strict"),
            ] {
                if ui
                    .radio(
                        active == preset,
                        format!("{name} ({:.3})", preset.minimum()),
                    )
                    .clicked()
                {
                    selected = Some(preset);
                }
            }
            if ui
                .radio(matches!(active, Sensitivity::Custom(_)), "Custom")
                .clicked()
            {
                selected = Some(Sensitivity::Custom(active.minimum()));
            }
        });
        if matches!(active, Sensitivity::Custom(_)) {
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Minimum similarity");
                let field = ui
                    .add(
                        egui::TextEdit::singleline(&mut self.custom)
                            .desired_width(86.0)
                            .char_limit(24),
                    )
                    .labelled_by(label.id);
                if field.changed() {
                    self.error = None;
                }
                if ui.button("Apply").clicked()
                    || (field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    match self.custom.trim().parse::<f32>() {
                        Ok(value) => selected = Some(Sensitivity::Custom(value)),
                        Err(_) => {
                            self.error = Some("Enter a minimum similarity from −1 to 1.".into())
                        }
                    }
                }
            });
        }
        if let Some(choice) = selected {
            self.error = choice.validate().err();
            if self.error.is_none() && controller.set_image_search(choice).is_ok() {
                self.custom = choice.minimum().to_string();
            }
        }
        ui.small("Higher minimums show fewer images. Sensitivity is saved on this computer.");
        if let Some(error) = self.error.as_deref().or_else(|| controller.warning()) {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
    }
}

// Keep diagnostics with the successfully loaded page, even if a later refresh fails.
#[derive(Default)]
pub(super) struct DisplayScores {
    minimum: f32,
    hits: Vec<(i64, f32)>,
    pub description_matches: std::collections::HashSet<i64>,
}

impl DisplayScores {
    pub fn explain(&self, ui: &mut egui::Ui, asset: &icatalog_catalog::Asset, query: &str) {
        let score = self
            .hits
            .iter()
            .find(|(id, _)| *id == asset.id)
            .map(|(_, score)| *score);
        let hit = icatalog_engine::SearchMatch::combined(
            asset,
            query,
            score,
            self.description_matches.contains(&asset.id),
        );
        super::spacing::section(ui);
        ui.strong("Search match");
        super::middle_ellipsis::label_without_tooltip(ui, &format!("“{query}”"));
        for source in hit.sources() {
            let label = ui.label(format!("• {source}"));
            if let ("SigLIP 2", Some(score)) = (source, hit.score) {
                label.on_hover_text(format!("Cosine {score:.6} · minimum {:.6}", self.minimum));
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Search {
    pub running: bool,
    queued: bool,
    matches: Option<SemanticMatches>,
    error: Option<String>,
    pub displayed: DisplayScores,
}

impl Search {
    pub fn has_status(&self) -> bool {
        self.running || self.error.is_some() || self.matches.is_some()
    }

    pub fn show_status(&self, ui: &mut egui::Ui) {
        let (message, hint) = if self.running {
            ("Searching with SigLIP 2…", None)
        } else if let Some(error) = &self.error {
            ui.add(egui::Label::new(format!("Text matches only. {error}")).truncate())
                .on_hover_text(error);
            return;
        } else if self.displayed.hits.is_empty() {
            ("No visual matches at this sensitivity", None)
        } else {
            ("SigLIP 2 results and text matches", Some("Visual similarity can include unrelated images. For text only, turn off SigLIP 2 in Settings → Descriptions."))
        };
        let label = ui.add(egui::Label::new(egui::RichText::new(message).small()).truncate());
        if let Some(hint) = hint {
            label.on_hover_text(hint);
        }
    }

    pub fn apply(
        &mut self,
        catalog: &icatalog_catalog::Catalog,
        query: &mut icatalog_catalog::AssetQuery,
        minimum: f32,
    ) -> DisplayScores {
        if let Some(matches) = &self.matches {
            let mut ranked = query.clone();
            match matches.apply_at(catalog, &mut ranked, minimum) {
                Ok(hits) => {
                    *query = ranked;
                    return DisplayScores {
                        minimum,
                        hits,
                        ..Default::default()
                    };
                }
                Err(error) => {
                    self.matches = None;
                    self.error = Some(error.to_string());
                }
            }
        }
        DisplayScores::default()
    }
}

impl App {
    pub(super) fn index_images(&mut self) {
        if self.can_describe() {
            self.run_command(
                "semantic",
                Params::new()
                    .set("action", "index")
                    .set("catalogue-id", &self.sync_preferences.catalogue_id),
            );
        }
    }

    // Only the submitted query may be replayed after a model setting change,
    // indexing or a catalogue reopen. Keep any text being typed in the field.
    pub(super) fn queue_semantic_search(&mut self) {
        if self.semantic.running {
            if let Some(worker) = &self.worker {
                worker.cancel();
            }
        }
        self.semantic.matches = None;
        self.semantic.error = None;
        self.semantic.queued = self.semantic_enabled && self.submitted_search.is_some();
        self.dirty = true;
    }

    pub(super) fn start_queued_search(&mut self, ctx: &egui::Context) {
        if !self.semantic.queued || self.workspace_blocked() || egui::Popup::is_any_open(ctx) {
            return;
        }
        self.semantic.queued = false;
        let Some(query) = &self.submitted_search else {
            return;
        };
        if !icatalog_engine::semantic_available(&self.ctx) {
            return;
        }
        let mut params = Params::new();
        params
            .set("action", "search")
            .set("query", query)
            .set(
                "min-similarity",
                self.appearance.image_search().minimum().to_string(),
            )
            .set("catalogue-id", &self.sync_preferences.catalogue_id);
        match self.start_worker(self.path.clone(), "semantic", params) {
            Ok(worker) => {
                self.worker = Some(worker);
                self.semantic.running = true;
                self.set_menu_enabled(false);
                ctx.request_repaint();
            }
            Err(error) => self.semantic.error = Some(error.to_string()),
        }
    }

    pub(super) fn finish_semantic_search(&mut self, result: icatalog_engine::Result<Outcome>) {
        self.semantic.running = false;
        self.set_menu_enabled(true);
        // Ignore late results, including when the same text was resubmitted.
        if self.semantic.queued || self.submitted_search.is_none() || !self.semantic_enabled {
            return;
        }
        match result {
            Ok(Outcome::Semantic(matches)) => {
                self.semantic.matches = Some(matches);
                self.dirty = true;
            }
            Ok(_) => self.semantic.error = Some("Unexpected search result.".into()),
            Err(error) => self.semantic.error = Some(error.to_string()),
        }
    }
}

#[test]
fn only_the_siglip_bullet_shows_the_score_on_hover() {
    use egui_kittest::{kittest::Queryable, Harness};

    let catalog = icatalog_catalog::Catalog::open_in_memory().unwrap();
    catalog
        .connection()
        .execute(
            "INSERT INTO asset(id,uid,path,name) VALUES(1,'one','/birds.jpg','birds.jpg')",
            [],
        )
        .unwrap();
    let asset = catalog.asset(1).unwrap().unwrap();
    let scores = DisplayScores {
        hits: vec![(asset.id, 0.100663)],
        minimum: STRICT_SIMILARITY,
        ..Default::default()
    };
    let mut h = Harness::builder().build_ui(|ui| scores.explain(ui, &asset, "birds"));
    h.ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
    let text = "Cosine 0.100663 · minimum 0.090000";
    assert!(h.query_by_label_contains("Cosine ").is_none());
    h.get_by_label("“birds”").hover();
    h.run_steps(3);
    assert_eq!(h.get_all_by_label("“birds”").count(), 1);
    h.get_by_label("• SigLIP 2").hover();
    h.run_steps(3);
    assert!(h.query_by_label(text).is_some());
    h.get_by_label("• Filename").hover();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Cosine ").is_none());
}
