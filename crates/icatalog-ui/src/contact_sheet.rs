//! Export the applied browser query, independent of the page and selection.
use super::{dialog, egui, pickers, spacing, worker, App, Params, PathBuf};
use icatalog_engine::{
    contact_sheet_params, CatalogueFileIdentity, ContactSheetLayout, EngineError, Outcome,
};

pub(super) const MENU_ID: &str = "file.contact-sheet";
pub(super) const LABEL: &str = "Export Contact Sheet…";

pub(super) struct Dialog {
    // Capture once when the menu action runs, before either dialog opens.
    params: Params,
    expected_file: Option<CatalogueFileIdentity>,
    count: i64,
    paper: &'static str,
    orientation: &'static str,
    columns: u32,
    rows: u32,
    pub(super) error: Option<String>,
}

impl Dialog {
    fn fields(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            egui::Grid::new("contact_sheet_layout")
                .spacing([16.0, 10.0])
                .show(ui, |ui| {
                    choice(
                        ui,
                        "Paper size",
                        &mut self.paper,
                        ContactSheetLayout::PAPERS,
                    );
                    choice(
                        ui,
                        "Orientation",
                        &mut self.orientation,
                        ["Portrait", "Landscape"],
                    );
                    choice(
                        ui,
                        "Columns",
                        &mut self.columns,
                        1..=ContactSheetLayout::MAX_COLUMNS,
                    );
                    choice(ui, "Rows", &mut self.rows, 1..=ContactSheetLayout::MAX_ROWS);
                });
            if ui.available_width() >= 120.0 {
                self.diagram(ui);
            }
        });
        let per_page = i64::from(self.columns.saturating_mul(self.rows).max(1));
        let pages = self.count.saturating_sub(1) / per_page + 1;
        let results = if self.count == 1 {
            "1 result".into()
        } else {
            format!("{} results", self.count)
        };
        let page_count = if pages == 1 {
            "1 page".into()
        } else {
            format!("{pages} pages")
        };
        ui.strong(format!(
            "{results}  ·  {per_page} per page  ·  {page_count}"
        ));
        ui.label("Uses saved previews, then thumbnails or a placeholder.");
    }

    // A schematic only. The shared layout supplies the paper proportions.
    fn diagram(&self, ui: &mut egui::Ui) {
        let Some((width, height)) = ContactSheetLayout::paper_points(self.paper) else {
            return;
        };
        let (frame, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 148.0),
            egui::Sense::hover(),
        );
        let size = if self.orientation == "Landscape" {
            egui::vec2(height, width)
        } else {
            egui::vec2(width, height)
        };
        let scale = (frame.width() / size.x).min(frame.height() / size.y);
        let page = egui::Rect::from_center_size(frame.center(), size * scale);
        let painter = ui.painter();
        painter.rect_filled(page, 1.0, egui::Color32::WHITE);
        painter.rect_stroke(
            page,
            1.0,
            ui.visuals().widgets.noninteractive.bg_stroke,
            egui::StrokeKind::Inside,
        );
        let grid = page.shrink2(egui::vec2(5.0, 8.0));
        let step = grid.size() / egui::vec2(self.columns.max(1) as f32, self.rows.max(1) as f32);
        for row in 0..self.rows {
            for column in 0..self.columns {
                let index = row.saturating_mul(self.columns).saturating_add(column);
                if i64::from(index) >= self.count {
                    return;
                }
                let position = grid.min + step * egui::vec2(column as f32, row as f32);
                let slot = egui::Rect::from_min_size(position, step).shrink(1.0);
                painter.rect_filled(slot, 1.0, egui::Color32::from_rgb(169, 190, 209));
            }
        }
    }
}

fn choice<T: Copy + PartialEq + ToString>(
    ui: &mut egui::Ui,
    label: &str,
    selected: &mut T,
    choices: impl IntoIterator<Item = T>,
) {
    let caption = ui.label(label);
    egui::ComboBox::from_id_salt(label)
        .width(124.0)
        .selected_text(selected.to_string())
        .show_ui(ui, |ui| {
            for value in choices {
                ui.selectable_value(selected, value, value.to_string());
            }
        })
        .response
        .labelled_by(caption.id);
    ui.end_row();
}

impl App {
    pub(super) fn can_export_contact_sheet(&self) -> bool {
        self.asset_total > 0
            && self.asset_filter.is_some()
            && !self.workspace_blocked()
            && !self.preview.is_loading()
            && self.original_open.is_none()
            && !self.close_catalogue_requested
    }

    pub(super) fn request_contact_sheet(&mut self) {
        if !self.can_export_contact_sheet() {
            return;
        }
        let Some(filter) = &self.asset_filter else {
            return;
        };
        match contact_sheet_params(filter, self.collection_generation, &self.collections) {
            Ok(params) => {
                self.pending_collection_toggle = None;
                self.scan_result_visible = false;
                self.contact_sheet = Some(Dialog {
                    params,
                    expected_file: self.ctx.opened_catalogue_identity(),
                    count: self.asset_total,
                    paper: "A4",
                    orientation: "Portrait",
                    columns: 4,
                    rows: 5,
                    error: None,
                });
                self.set_menu_enabled(false);
            }
            Err(error) => self.status = format!("Cannot export contact sheet: {error}"),
        }
    }

    pub(super) fn contact_sheet_modal(&mut self, ctx: &egui::Context) {
        let Some(sheet) = &mut self.contact_sheet else {
            return;
        };
        let running = self.worker.is_some();
        let picking = self.pickers.pending();
        let mut close = false;
        let mut choose = false;
        let response = egui::Modal::new(egui::Id::unique("contact_sheet"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(12))
            .show(ctx, |ui| {
                spacing::dialog(ui);
                ui.set_width((ctx.content_rect().width() - 48.0).clamp(240.0, 406.0));
                close = dialog::header(ui, "Export Contact Sheet", !picking && !running);
                ui.add_enabled_ui(!picking && !running, |ui| sheet.fields(ui));
                if let Some(error) = &sheet.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                spacing::section(ui);
                if running {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let label = match self.scan_progress {
                            _ if self.scan_cancel_requested => "Cancelling export…".into(),
                            Some(icatalog_engine::ScanProgress {
                                completed,
                                total: Some(total),
                                ..
                            }) => format!("Exporting {completed} of {total}"),
                            _ => "Exporting…".into(),
                        };
                        ui.label(label);
                        if ui
                            .add_enabled(
                                !self.scan_cancel_requested,
                                egui::Button::new("Cancel export"),
                            )
                            .clicked()
                            && self.worker.as_ref().is_some_and(worker::Worker::cancel)
                        {
                            self.scan_cancel_requested = true;
                        }
                    });
                } else {
                    ui.add_enabled_ui(!picking, |ui| {
                        ui.horizontal(|ui| {
                            close |= ui.button("Cancel").clicked();
                            choose = ui.button("Save PDF…").clicked();
                        })
                    });
                }
            });
        if !picking && !running {
            if close || response.should_close() {
                self.contact_sheet = None;
                self.set_menu_enabled(true);
            } else if choose {
                sheet.error = None;
                self.pickers.ask(ctx, pickers::Intent::ContactSheet);
            }
        }
    }

    pub(super) fn export_contact_sheet(&mut self, mut path: PathBuf) {
        let Some(sheet) = &mut self.contact_sheet else {
            return;
        };
        if self.worker.is_some() {
            return;
        }
        if let Err(error) = worker::check_opened_file(&self.ctx, sheet.expected_file) {
            sheet.error = Some(error.to_string());
            return;
        }
        if path.extension().is_none() {
            path.set_extension("pdf");
        }
        let Some(output) = path.to_str() else {
            sheet.error = Some(
                "Cannot export a PDF to a non-UTF-8 path. Choose another name or folder.".into(),
            );
            return;
        };
        let mut params = sheet.params.clone();
        params
            .set("paper", sheet.paper)
            .set("orientation", sheet.orientation.to_ascii_lowercase())
            .set("columns", sheet.columns.to_string())
            .set("rows", sheet.rows.to_string())
            .set("output", output);
        match self.start_worker(self.path.clone(), "contact-sheet", params) {
            Ok(worker) => {
                self.worker = Some(worker);
                self.scan_progress = None;
                self.scan_cancel_requested = false;
            }
            Err(error) => self.finish_contact_sheet(Err(error.into())),
        }
    }

    pub(super) fn finish_contact_sheet(&mut self, result: icatalog_engine::Result<Outcome>) {
        self.scan_progress = None;
        self.scan_cancel_requested = false;
        match result {
            Ok(outcome) => self.status = outcome.render(),
            Err(EngineError::Cancelled) => self.status = "Contact sheet export cancelled.".into(),
            Err(error) => {
                if let Some(sheet) = &mut self.contact_sheet {
                    sheet.error = Some(format!("Cannot export contact sheet: {error}"));
                }
                return;
            }
        }
        self.contact_sheet = None;
        self.set_menu_enabled(true);
    }
}
