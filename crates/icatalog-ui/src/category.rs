use eframe::egui::{self, Color32};
use icatalog_catalog::{category_name, CATEGORY_NAMES, MAX_LABEL};

const COLORS: [[u8; 3]; MAX_LABEL as usize] = [
    [220, 65, 69],   // Red
    [242, 135, 42],  // Orange
    [235, 200, 53],  // Yellow
    [91, 178, 65],   // Green
    [65, 125, 227],  // Blue
    [141, 85, 208],  // Purple
    [230, 119, 173], // Pink
    [41, 170, 159],  // Teal
    [151, 100, 66],  // Brown
    [140, 144, 153], // Gray
];

fn color(label: i64) -> Option<Color32> {
    let index = usize::try_from(label.checked_sub(1)?).ok()?;
    let &[r, g, b] = COLORS.get(index)?;
    Some(Color32::from_rgb(r, g, b))
}

pub fn editor(ui: &mut egui::Ui, current: Option<i64>) -> Option<i64> {
    crate::fieldset::show(ui, "Category", |ui| {
        ui.label(current_name(current));
        palette(ui, current, 1.5).filter(|&label| current != Some(label))
    })
    .inner
}

pub fn current_name(current: Option<i64>) -> &'static str {
    match current {
        Some(label) => category_name(label).unwrap_or("Unknown"),
        None => "Mixed",
    }
}

pub fn palette(ui: &mut egui::Ui, current: Option<i64>, spacing: f32) -> Option<i64> {
    let mut change = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = spacing;
        for (label, name) in (0..=MAX_LABEL).zip(CATEGORY_NAMES) {
            let chosen = current == Some(label);
            let button = egui::Button::selectable(chosen, "").min_size(egui::vec2(23.0, 23.0));
            let clear = label == 0;
            let response =
                ui.add(button)
                    .on_hover_text(if clear { "Clear category" } else { name });
            response.widget_info(|| {
                let caption = if clear {
                    "Clear category".to_owned()
                } else {
                    format!("Category {name}")
                };
                egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), chosen, caption)
            });
            let swatch =
                egui::Rect::from_center_size(response.rect.center(), egui::vec2(13.0, 13.0));
            ui.painter().rect(
                swatch,
                3.0,
                color(label).unwrap_or(Color32::from_gray(250)),
                egui::Stroke::new(1.0, Color32::from_gray(40)),
                egui::StrokeKind::Outside,
            );
            if clear {
                let inset = swatch.shrink(2.0);
                ui.painter().line_segment(
                    [inset.left_bottom(), inset.right_top()],
                    egui::Stroke::new(1.75, Color32::from_rgb(204, 39, 46)),
                );
            }
            if chosen {
                ui.painter().rect_stroke(
                    swatch.expand(2.2),
                    4.0,
                    egui::Stroke::new(1.5, ui.visuals().selection.stroke.color),
                    egui::StrokeKind::Inside,
                );
            }
            if response.clicked() {
                change = Some(label);
            }
        }
    });
    change
}

/// Draw a small marker within the thumbnail and expose its name on the row.
pub fn marker(ui: &egui::Ui, thumb: egui::Rect, response: &egui::Response, label: i64) {
    if let (Some(color), Some(name)) = (color(label), category_name(label)) {
        let center = thumb.right_top() + egui::vec2(-10.0, 10.0);
        ui.painter().circle(
            center,
            5.5,
            color,
            egui::Stroke::new(1.5, Color32::from_gray(30)),
        );
        let description = format!("Category {name}");
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(&description));
        if response
            .hover_pos()
            .is_some_and(|pointer| pointer.distance(center) <= 10.0)
        {
            response.clone().on_hover_text_at_pointer(description);
        }
    }
}
