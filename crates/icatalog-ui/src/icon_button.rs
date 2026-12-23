//! Application styling for craft-ui's accessible icon controls.
use craft_ui::buttons::{ButtonVisuals, IconButtonStyle};
use eframe::egui;

/// Keep the frame close to the text height and the hit target at 24 points.
pub fn bin(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let style = unframed_style(ui);
    craft_ui::buttons::IconButton::new(label, egui::Vec2::splat(24.0), &style)
        .show(ui, |ui, rect, color| {
            let widgets = &ui.visuals().widgets;
            let frame = if ui.is_enabled() && ui.rect_contains_pointer(rect) {
                &widgets.hovered
            } else {
                &widgets.inactive
            };
            let painter = ui.painter();
            painter.rect(
                rect.shrink(3.0),
                frame.corner_radius,
                frame.bg_fill,
                frame.bg_stroke,
                egui::StrokeKind::Inside,
            );
            let point = |x, y| rect.center() + egui::vec2(x, y);
            let stroke = egui::Stroke::new(1.0, color);
            painter.line_segment([point(-1.5, -5.0), point(1.5, -5.0)], stroke);
            painter.line_segment([point(-4.5, -3.0), point(4.5, -3.0)], stroke);
            painter.add(egui::Shape::line(
                vec![
                    point(-3.5, -3.0),
                    point(-3.0, 5.0),
                    point(3.0, 5.0),
                    point(3.5, -3.0),
                ],
                stroke,
            ));
            for x in [-1.0, 1.0] {
                painter.line_segment([point(x, -1.0), point(x, 3.0)], stroke);
            }
        })
        .on_hover_text(label)
}

/// Flat toolbar controls with a persistent selected surface and keyboard focus.
pub fn toolbar_style(ui: &egui::Ui) -> IconButtonStyle {
    let widgets = &ui.visuals().widgets;
    let state = |visuals: &egui::style::WidgetVisuals| ButtonVisuals {
        fill: visuals.bg_fill,
        stroke: egui::Stroke::NONE,
        icon: visuals.fg_stroke.color,
    };
    IconButtonStyle {
        normal: ButtonVisuals {
            fill: egui::Color32::TRANSPARENT,
            ..state(&widgets.inactive)
        },
        hovered: state(&widgets.hovered),
        pressed: Some(state(&widgets.active)),
        selected: ButtonVisuals {
            fill: ui.visuals().selection.bg_fill,
            stroke: egui::Stroke::NONE,
            icon: ui.visuals().selection.stroke.color,
        },
        corner_radius: widgets.inactive.corner_radius,
        focus_stroke: widgets.active.bg_stroke,
    }
}

/// Preserve the shell's unframed icon appearance while sharing pointer,
/// keyboard, accessibility and disabled-state behavior with craft-ui.
pub fn unframed_style(ui: &egui::Ui) -> IconButtonStyle {
    let widgets = &ui.visuals().widgets;
    let state = |visuals: &egui::style::WidgetVisuals| ButtonVisuals {
        fill: egui::Color32::TRANSPARENT,
        stroke: egui::Stroke::NONE,
        icon: visuals.fg_stroke.color,
    };
    IconButtonStyle {
        normal: state(&widgets.inactive),
        hovered: state(&widgets.hovered),
        pressed: Some(state(&widgets.active)),
        selected: state(&widgets.inactive),
        corner_radius: widgets.inactive.corner_radius,
        focus_stroke: widgets.hovered.bg_stroke,
    }
}
