//! List-row presentation and a viewport-sized cache of catalogue display data.
use eframe::egui;
use icatalog_catalog::{Annotation, Asset, AssetMeta, Catalog};

use crate::formatting::file_size;

pub const HEIGHT: f32 = 136.0;
pub const MIN_WIDTH: f32 = 840.0;

pub struct Metadata {
    annotation: Option<Annotation>,
    meta: Option<AssetMeta>,
    color: Option<String>,
    profile: Option<String>,
}

impl Metadata {
    pub fn load(catalog: &Catalog, id: i64) -> icatalog_catalog::Result<Self> {
        let raw = catalog.metadata_raw_for_asset_scheme(id, "image_info")?;
        let value = |key| {
            raw.iter()
                .find(|m| m.scheme == "image_info" && m.key == key)
                .and_then(|m| std::str::from_utf8(&m.value).ok())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        };
        Ok(Self {
            annotation: catalog.annotation(id)?,
            meta: catalog.asset_meta(id)?,
            color: value("color_model"),
            profile: value("icc_profile"),
        })
    }
}

pub fn draw(
    ui: &mut egui::Ui,
    asset: &Asset,
    texture: Option<&egui::TextureHandle>,
    metadata: Option<&Metadata>,
    dates: &crate::dates::DateFormatter,
    selected: bool,
    index: usize,
) -> egui::Response {
    // Reserve a trailing gutter for rectangle selection and the vertical scrollbar.
    let width = (ui.available_width() - 24.0).max(MIN_WIDTH - 24.0);
    let (id, rect) = ui.allocate_space(egui::vec2(width, HEIGHT));
    let hovered = ui.rect_contains_pointer(rect);
    let visuals = if hovered {
        ui.visuals().widgets.hovered
    } else {
        ui.visuals().widgets.inactive
    };
    let fill = if selected {
        ui.visuals().selection.bg_fill
    } else if hovered {
        visuals.bg_fill
    } else if index.is_multiple_of(2) {
        crate::typography::tile_fill(ui.visuals())
    } else {
        ui.visuals().panel_fill
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    if selected {
        ui.painter().rect_stroke(
            rect,
            4.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    let inner = rect.shrink(10.0);
    let thumb = egui::Rect::from_center_size(
        egui::pos2(inner.left() + 48.0, inner.center().y),
        egui::vec2(96.0, 96.0),
    );
    ui.painter()
        .rect_filled(thumb, 3.0, ui.visuals().extreme_bg_color);
    if let Some(texture) = texture {
        let size = texture.size_vec2();
        let scale = (thumb.width() / size.x.max(1.0)).min(thumb.height() / size.y.max(1.0));
        let size = size * scale;
        egui::Image::new(egui::load::SizedTexture::new(texture.id(), size))
            .paint_at(ui, egui::Rect::from_center_size(thumb.center(), size));
    } else {
        ui.painter().text(
            thumb.center(),
            egui::Align2::CENTER_CENTER,
            "No thumbnail",
            egui::TextStyle::Small.resolve(ui.style()),
            ui.visuals().weak_text_color(),
        );
    }
    let x = thumb.right() + 16.0;
    let available = (inner.right() - x - 32.0).max(1.0);
    let widths = [available * 0.42, available * 0.32, available * 0.26];
    let meta = metadata.and_then(|m| m.meta.as_ref());
    let rating = metadata
        .and_then(|m| m.annotation.as_ref())
        .map_or(0, |a| a.rating)
        .clamp(0, 5);
    let captured = dates.captured(meta.and_then(|m| m.captured_local.as_deref()));
    let filename = vec![
        asset.name.clone(),
        format!("Captured: {captured}"),
        format!("Modified: {}", dates.modified(asset.mtime)),
        format!(
            "Size: {}{}",
            file_size(asset.file_size),
            if asset.missing { " · Missing" } else { "" }
        ),
    ];
    let camera = meta
        .map(|m| {
            let make = m.make.as_deref().unwrap_or("").trim();
            let model = m.model.as_deref().unwrap_or("").trim();
            if model.to_lowercase().starts_with(&make.to_lowercase()) {
                model.to_owned()
            } else {
                format!("{make} {model}").trim().to_owned()
            }
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "—".into());
    let focal = meta
        .and_then(|m| m.focal_length_mm)
        .filter(|f| f.is_finite() && *f > 0.0)
        .map(|f| format!("{f} mm"))
        .unwrap_or_else(|| "—".into());
    let document = vec![
        format!(
            "Type: {}",
            asset
                .format
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("—")
                .to_uppercase()
        ),
        format!("Camera: {camera}"),
        format!(
            "Lens: {}",
            meta.and_then(|m| m.lens.as_deref())
                .filter(|s| !s.is_empty())
                .unwrap_or("—")
        ),
        format!("Focal length: {focal}"),
    ];
    let dimensions = match (asset.width, asset.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => format!("{w} × {h} px"),
        _ => "Dimensions: —".into(),
    };
    let image = vec![
        dimensions,
        format!(
            "Colour: {}",
            metadata.and_then(|m| m.color.as_deref()).unwrap_or("—")
        ),
        format!(
            "Profile: {}",
            metadata.and_then(|m| m.profile.as_deref()).unwrap_or("—")
        ),
    ];
    let mut left = x;
    for (column_index, (width, lines)) in widths
        .into_iter()
        .zip([filename, document, image])
        .enumerate()
    {
        let column = egui::Rect::from_min_size(
            egui::pos2(left, inner.top()),
            egui::vec2(width, inner.height()),
        );
        // The full row has already advanced the parent cursor. A scope would
        // advance it again to the shorter column and make successive rows overlap.
        let mut column_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(column)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        {
            let ui = &mut column_ui;
            ui.set_clip_rect(column.intersect(ui.clip_rect()));
            ui.spacing_mut().item_spacing.y = 3.0;
            for (i, line) in lines.iter().enumerate() {
                let color = if selected {
                    ui.visuals().selection.stroke.color
                } else {
                    ui.visuals().text_color()
                };
                if column_index == 0 && i == 1 {
                    crate::rating::display(ui, rating, 12.0, color);
                }
                let text = egui::RichText::new(line).color(color);
                ui.add(
                    egui::Label::new(if i == 0 { text.strong() } else { text })
                        .truncate()
                        .sense(egui::Sense::hover()),
                )
                .on_hover_text(line);
            }
        }
        left += width + 16.0;
    }
    // Register the row after its display-only children, so the whole row owns
    // clicks and drags even where a metadata label or child UI is underneath.
    let sense = if ui.input(|input| {
        input.any_touches()
            || input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Touch { .. }))
    }) {
        egui::Sense::click()
    } else {
        egui::Sense::click_and_drag()
    };
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &asset.name)
    });
    // A wide row can scroll beneath neighbouring dock panels. Expose only its
    // visible hit area so accessibility activation stays inside this browser.
    let visible = rect.intersect(ui.clip_rect());
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_bounds(egui::accesskit::Rect {
            x0: f64::from(visible.left()),
            y0: f64::from(visible.top()),
            x1: f64::from(visible.right()),
            y1: f64::from(visible.bottom()),
        });
    });
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
