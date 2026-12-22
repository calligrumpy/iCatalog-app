//! Shared status bar for Home and the open catalogue.
use eframe::egui;

pub(super) fn show(ui: &mut egui::Ui, id: &'static str, content: impl FnOnce(&mut egui::Ui)) {
    egui::Panel::bottom(id).show(ui, |ui| {
        content(ui);

        // Keep labels selectable and preserve any cursor set by a button.
        if ui.ui_contains_pointer() {
            ui.ctx().output_mut(|output| {
                if output.cursor_icon == egui::CursorIcon::Text {
                    output.cursor_icon = egui::CursorIcon::Default;
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{kittest::Queryable, Harness};

    #[test]
    fn footer_keeps_the_cursor_requested_by_a_button() {
        let mut h = Harness::builder().build_ui(|ui| {
            show(ui, "status", |ui| {
                ui.button("Cancel")
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
            });
        });
        let pos = h.get_by_label("Cancel").rect().center();
        h.hover_at(pos);
        h.run_steps(2);
        assert_eq!(
            h.output().platform_output.cursor_icon,
            egui::CursorIcon::PointingHand
        );
    }
}
