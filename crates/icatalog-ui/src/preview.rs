//! Stored-preview presentation. Verification and decoding stay in the engine.
use eframe::egui;
use icatalog_engine::{EngineError, Outcome, Params, PreviewImage};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Viewer {
    open: bool,
    expected_file: Option<icatalog_engine::CatalogueFileIdentity>,
    worker: Option<super::worker::Worker>,
    image: Option<Loaded>,
    error: Option<String>,
    actual_size: bool,
    fetch: Option<FetchSource>,
    fetching: bool,
    targets: Vec<Target>,
    index: usize,
    pending_load: Option<PathBuf>,
    can_rebuild: bool,
}

pub(super) struct Target {
    pub id: i64,
    pub uid: String,
    name: String,
}

impl From<&icatalog_catalog::Asset> for Target {
    fn from(asset: &icatalog_catalog::Asset) -> Self {
        Self {
            id: asset.id,
            uid: asset.uid.clone(),
            name: asset.name.clone(),
        }
    }
}

pub(super) enum Action {
    Generate(Params),
    Cancel,
    Navigate(usize),
}

pub(super) struct FetchSource {
    pub path: PathBuf,
    pub hash: String,
    pub url: String,
    pub token_file: Option<PathBuf>,
    pub ca_file: Option<PathBuf>,
    pub disabled_reason: Option<String>,
}

struct Loaded {
    filename: String,
    texture: egui::TextureHandle,
    pixels: egui::Vec2,
}

fn preview_params(asset_id: i64, asset_uid: &str) -> Params {
    let mut params = Params::new();
    params.set("id", asset_id.to_string()).set("uid", asset_uid);
    params
}

const ARROW_SIZE: i8 = 36;

fn caption(ui: &mut egui::Ui, filename: &str) {
    ui.vertical_centered(|ui| {
        super::middle_ellipsis::label(ui, filename);
    });
}

fn carousel_position(ui: &mut egui::Ui, close: egui::Rect, position: String) {
    let text = ui.painter().layout_no_wrap(
        position,
        egui::FontSelection::Default.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    let center = egui::pos2(ui.max_rect().center().x, close.center().y);
    let rect = egui::Rect::from_center_size(center, text.size());
    // In narrow dialogs the action buttons may need the whole row.
    if rect.left() >= close.right() + ui.spacing().item_spacing.x {
        ui.place(rect, egui::Label::new(text));
    } else {
        ui.vertical_centered(|ui| ui.label(text));
    }
}

fn carousel_arrow(ui: &mut egui::Ui, edge: egui::Pos2, forward: bool, enabled: bool) -> bool {
    let (label, direction, hint) = if forward {
        ("Next", 1.0, "Next (Right arrow)")
    } else {
        ("Previous", -1.0, "Previous (Left arrow)")
    };
    let size = f32::from(ARROW_SIZE);
    let center = edge - egui::vec2(direction * size * 0.5, 0.0);
    let rect = egui::Rect::from_center_size(center, egui::Vec2::splat(size));
    let mut button_ui = ui.new_child(egui::UiBuilder::new().id_salt(label).max_rect(rect));
    if !enabled {
        button_ui.disable();
    }
    let mut style = crate::icon_button::toolbar_style(ui);
    style.corner_radius = egui::CornerRadius::same(8);
    style.normal.fill = ui.visuals().widgets.inactive.bg_fill;
    style.normal.stroke = ui.visuals().widgets.inactive.bg_stroke;
    craft_ui::buttons::IconButton::new(label, rect.size(), &style)
        .show(&mut button_ui, |ui, rect, color| {
            let center = rect.center();
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    center + egui::vec2(-5.0 * direction, -8.0),
                    center + egui::vec2(7.0 * direction, 0.0),
                    center + egui::vec2(-5.0 * direction, 8.0),
                ],
                color,
                egui::Stroke::NONE,
            ));
        })
        .on_hover_text(hint)
        .clicked()
}

impl Viewer {
    #[cfg(test)]
    pub(super) fn blocked_for_test(release: std::sync::mpsc::Receiver<()>) -> Self {
        Self {
            open: true,
            worker: Some(super::worker::Worker::blocked_for_test(release)),
            ..Default::default()
        }
    }

    #[cfg(test)]
    pub(super) fn set_fetch_files_for_test(&mut self, token: Option<PathBuf>, ca: Option<PathBuf>) {
        if let Some(source) = &mut self.fetch {
            source.token_file = token;
            source.ca_file = ca;
        }
    }

    #[cfg(test)]
    pub(super) fn block_load_for_test(&mut self, release: std::sync::mpsc::Receiver<()>) {
        self.worker = Some(super::worker::Worker::blocked_for_test(release));
        self.image = None;
        self.error = None;
    }

    #[cfg(test)]
    pub(super) fn block_fetch_for_test(&mut self, release: std::sync::mpsc::Receiver<()>) {
        self.block_load_for_test(release);
        self.fetching = true;
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn is_loading(&self) -> bool {
        self.worker.is_some()
    }

    pub(super) fn is_fetching(&self) -> bool {
        self.fetching && self.worker.is_some()
    }

    pub(super) fn start(
        &mut self,
        path: &Path,
        expected_file: Option<icatalog_engine::CatalogueFileIdentity>,
        targets: Vec<Target>,
        index: usize,
        fetch: Option<FetchSource>,
    ) {
        // Retain a dismissed worker until it finishes: rapid open/close gestures
        // must never accumulate decode threads or let a stale result appear.
        if self.worker.is_some() || self.open || index >= targets.len() {
            return;
        }
        self.open = true;
        // Navigation, queued loads and retries all belong to this viewer.
        self.expected_file = expected_file;
        self.targets = targets;
        self.actual_size = false;
        self.navigate(path, index, fetch);
    }

    pub(super) fn target(&self, index: usize) -> Option<&Target> {
        self.targets.get(index)
    }

    pub(super) fn navigate(&mut self, path: &Path, index: usize, fetch: Option<FetchSource>) {
        if !self.open || self.is_fetching() || index >= self.targets.len() {
            return;
        }
        self.index = index;
        self.image = None;
        self.fetch = fetch;
        self.load(path);
    }

    fn load(&mut self, path: &Path) {
        self.can_rebuild = false;
        self.error = None;
        // Coalesce rapid arrow presses. Only the latest target needs decoding.
        if self.worker.is_some() {
            self.pending_load = Some(path.to_owned());
            return;
        }
        let Some(target) = self.target(self.index) else {
            self.error = Some("Reopen the preview to select this asset again.".into());
            return;
        };
        let params = preview_params(target.id, &target.uid);
        match super::worker::Worker::start_with_media_protection(
            path.to_owned(),
            "preview".into(),
            params,
            false,
            self.expected_file,
        ) {
            Ok(worker) => self.worker = Some(worker),
            Err(error) => self.error = Some(format!("Cannot load preview: {error}")),
        }
    }

    pub(super) fn generation_error(&mut self, error: String) {
        self.error = Some(error);
    }

    pub(super) fn finish_generation(
        &mut self,
        path: &Path,
        result: icatalog_engine::Result<Outcome>,
    ) {
        self.error = Some(match result {
            Ok(Outcome::PreviewGeneration(report)) if report.failed == 0 => {
                self.load(path);
                return;
            }
            Ok(Outcome::PreviewGeneration(_)) => "Check that the original is accessible and supported. Run Update if the file has changed.".into(),
            Ok(_) => "Unexpected preview generation result.".into(),
            Err(EngineError::Cancelled) => "Preview generation cancelled. Catalogue changes were rolled back.".into(),
            Err(error) => format!("Cannot generate preview: {error}"),
        });
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.worker.as_mut().and_then(super::worker::Worker::poll) {
            self.worker = None;
            if let Some(path) = self.pending_load.take() {
                self.load(&path);
            } else if self.fetching {
                self.fetching = false;
                if let Err(error) = result {
                    self.error = Some(format!("Cannot fetch preview: {error}"));
                } else if let Some(source) = &self.fetch {
                    self.load(&source.path.clone());
                }
            } else if self.open {
                self.can_rebuild = matches!(
                    &result,
                    Err(EngineError::MissingPreview(_)
                        | EngineError::CorruptPreview
                        | EngineError::InvalidPreview(_))
                );
                let image = result
                    .map_err(|error| match error {
                        EngineError::MissingPreview(_) if self.fetch.is_none() => {
                            "Generating a preview requires access to the original file.".into()
                        }
                        _ => error.to_string(),
                    })
                    .and_then(|outcome| match outcome {
                        Outcome::Preview(image) => load_texture(ctx, image),
                        _ => Err("Cannot read preview response".into()),
                    });
                match image {
                    Ok(image) => self.image = Some(image),
                    Err(error) => self.error = Some(error),
                }
            }
        }
        if self.worker.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(25));
        }
    }

    pub(super) fn picker_result(&mut self, token: bool, result: Result<PathBuf, String>) {
        if !self.open || self.is_loading() {
            return;
        }
        match result {
            Ok(path) => {
                if let Some(source) = &mut self.fetch {
                    if token {
                        source.token_file = Some(path);
                    } else {
                        source.ca_file = Some(path);
                    }
                }
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn navigation(&self, ui: &mut egui::Ui, viewport: egui::Rect, enabled: bool) -> usize {
        let count = self.targets.len();
        let mut index = self.index;
        let mut step = |forward| {
            index = if forward {
                let next = index.saturating_add(1);
                if next < count {
                    next
                } else {
                    0
                }
            } else {
                index
                    .checked_sub(1)
                    .unwrap_or_else(|| count.saturating_sub(1))
            };
        };
        if carousel_arrow(ui, viewport.left_center(), false, enabled) {
            step(false);
        }
        if carousel_arrow(ui, viewport.right_center(), true, enabled) {
            step(true);
        }
        if enabled && !ui.ctx().text_edit_focused() && !egui::Popup::is_any_open(ui.ctx()) {
            ui.input_mut(|input| {
                // Several presses can arrive in one frame while decoding.
                input.events.retain(|event| match event {
                    egui::Event::Key {
                        key: key @ (egui::Key::ArrowLeft | egui::Key::ArrowRight),
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.is_none() => {
                        step(*key == egui::Key::ArrowRight);
                        false
                    }
                    _ => true,
                });
            });
        }
        index
    }

    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        pickers: &mut super::pickers::Pickers,
        generation_allowed: bool,
        progress: Option<super::preview_generation::Progress>,
    ) -> Option<Action> {
        let picking = pickers.pending();
        if !self.open {
            return None;
        }
        let mut generate = false;
        let mut cancel = false;
        let offer_generation = generation_allowed && self.can_rebuild && self.fetch.is_none();
        let screen = ctx.content_rect().size();
        let width = (screen.x - 64.0).clamp(160.0, 1000.0);
        let height = (screen.y - 190.0).clamp(80.0, 700.0);
        let mut close = false;
        let mut fetch = false;
        let fetching = self.is_fetching();
        let busy = fetching || progress.is_some();
        let carousel = self.targets.len() > 1;
        let mut index = self.index;
        let response = egui::Modal::new(egui::Id::unique("asset_preview"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(12))
            .show(ctx, |ui| {
                if picking {
                    ui.disable();
                }
                super::spacing::dialog(ui);
                ui.set_width(width);
                close = super::dialog::header(ui, "Preview", !busy);
                if let Some(image) = &self.image {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.actual_size, false, "Fit");
                        ui.selectable_value(&mut self.actual_size, true, "100%")
                            .on_hover_text("One image pixel per screen pixel");
                        ui.label(format!(
                            "{} × {} pixels",
                            image.pixels.x as u32, image.pixels.y as u32
                        ));
                    });
                }
                // Reserve equal side margins so navigation never covers pixels or scrollbars.
                let margin = if carousel { ARROW_SIZE + 8 } else { 0 };
                let frame = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(margin, 0));
                let body = frame.show(ui, |ui| {
                    if carousel && self.image.is_none() {
                        ui.set_min_height(height + ui.spacing().interact_size.y + ui.spacing().item_spacing.y);
                    }
                    if let Some(progress) = &progress {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            cancel = progress.show(ui);
                        });
                    } else if let Some(image) = &self.image {
                        egui::ScrollArea::both()
                            .id_salt("preview_image")
                            .auto_shrink([false, false])
                            .max_height(height)
                            .min_scrolled_height(height)
                            .show_viewport(ui, |ui, viewport| {
                                let available = viewport.size();
                                let size = if self.actual_size {
                                    image.pixels / ctx.pixels_per_point()
                                } else {
                                    let scale = (available.x / image.pixels.x)
                                        .min(available.y / image.pixels.y)
                                        .min(1.0 / ctx.pixels_per_point());
                                    image.pixels * scale
                                };
                                // Keep the leading edge reachable on each axis that needs scrolling.
                                let (canvas, _) =
                                    ui.allocate_exact_size(available.max(size), egui::Sense::hover());
                                ui.place(
                                    egui::Rect::from_center_size(canvas.center(), size),
                                    egui::Image::new((image.texture.id(), size))
                                        .alt_text("Stored preview"),
                                );
                            });
                    } else if let Some(error) = &self.error {
                        ui.strong("Preview unavailable");
                        egui::ScrollArea::vertical()
                            .max_height(if self.fetch.is_some() {
                                (height - 180.0).max(60.0)
                            } else {
                                height
                            })
                            .show(ui, |ui| {
                                ui.add(egui::Label::new(error).wrap().selectable(true));
                            });
                        if self.can_rebuild && !offer_generation && self.fetch.is_none() {
                            ui.label("Use an editable standalone or server catalogue. For a replica, sync after generating on the server.");
                        }
                        if let Some(source) = &mut self.fetch {
                            ui.separator();
                            ui.add(egui::Label::new(format!("Server: {}", source.url)).truncate());
                            ui.add_enabled_ui(source.disabled_reason.is_none(), |ui| {
                                egui::CollapsingHeader::new("Security settings").show(ui, |ui| {
                                    super::sync_ui::security_file(
                                        ui,
                                        "Choose token file…",
                                        "Clear token file",
                                        &mut source.token_file,
                                        pickers,
                                        super::pickers::Intent::PreviewToken,
                                    );
                                    super::sync_ui::security_file(
                                        ui,
                                        "Choose CA file…",
                                        "Clear CA file",
                                        &mut source.ca_file,
                                        pickers,
                                        super::pickers::Intent::PreviewCa,
                                    );
                                    ui.small("These selections apply only to this preview dialog.");
                                });
                                fetch = ui.button("Fetch preview").clicked();
                            });
                            if let Some(reason) = &source.disabled_reason {
                                ui.add(egui::Label::new(reason).wrap());
                            }
                        }
                    } else {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(if fetching {
                                "Fetching preview from server…"
                            } else {
                                "Loading stored preview…"
                            });
                        });
                    }
                });
                if carousel {
                    let center_y = body.response.rect.bottom() - height * 0.5;
                    let viewport = egui::Rect::from_center_size(
                        egui::pos2(ui.max_rect().center().x, center_y),
                        egui::vec2(width, height),
                    );
                    index = self.navigation(ui, viewport, !busy && !picking);
                    if let Some(target) = self.target(self.index) {
                        caption(ui, &target.name);
                    }
                } else if let Some(image) = &self.image {
                    caption(ui, &image.filename);
                }
                ui.separator();
                let close_button = if offer_generation {
                    ui.horizontal_wrapped(|ui| {
                        generate = ui.button("Generate preview").on_hover_text(super::preview_generation::HELP).clicked();
                        ui.button("Close")
                    }).inner
                } else {
                    ui.add_enabled(!busy, egui::Button::new("Close"))
                };
                close |= close_button.clicked();
                if carousel {
                    let count = format!("{} of {}", self.index.saturating_add(1), self.targets.len());
                    carousel_position(ui, close_button.rect, count);
                }
            });
        if cancel {
            return Some(Action::Cancel);
        }
        if !picking && !pickers.pending() && !busy {
            if close || response.should_close() {
                self.dismiss();
            } else if index != self.index {
                ctx.request_repaint();
                return Some(Action::Navigate(index));
            } else if fetch {
                self.start_fetch();
            } else if generate && offer_generation {
                let target = self.target(self.index)?;
                match serde_json::to_string(&[&target.uid]) {
                    Ok(uids) => {
                        return Some(Action::Generate(super::selection_edit_params(
                            &[target.id],
                            "asset-uids",
                            &uids,
                        )))
                    }
                    Err(_) => self.error = Some("Cannot encode selected asset.".into()),
                }
            }
        }
        None
    }
    fn start_fetch(&mut self) {
        let Some(source) = &self.fetch else {
            return;
        };
        if self.worker.is_some() || source.disabled_reason.is_some() {
            return;
        }
        let prepared = (|| -> Result<Params, String> {
            if source.url.len() > 8192 {
                return Err("server address exceeds 8 KiB".into());
            }
            icatalog_sync::validate_server_url(&source.url).map_err(|error| error.to_string())?;
            let mut params = Params::new();
            params.set("url", &source.url);
            params.set("preview", &source.hash);
            for (key, path) in [
                ("token-file", source.token_file.as_deref()),
                ("ca-file", source.ca_file.as_deref()),
            ] {
                if let Some(path) = path {
                    let value = path
                        .to_str()
                        .ok_or_else(|| "Security file path must be valid UTF-8".to_owned())?;
                    if value.len() > 8192 {
                        return Err("Security file path exceeds 8 KiB".into());
                    }
                    params.set(key, value);
                }
            }
            Ok(params)
        })();
        match prepared.and_then(|params| {
            super::worker::Worker::start_with_media_protection(
                source.path.clone(),
                "sync".into(),
                params,
                false,
                self.expected_file,
            )
            .map_err(|error| error.to_string())
        }) {
            Ok(worker) => {
                self.worker = Some(worker);
                self.fetching = true;
                self.error = None;
            }
            Err(error) => self.error = Some(format!("Cannot fetch preview: {error}")),
        }
    }

    fn dismiss(&mut self) {
        self.open = false;
        self.expected_file = None;
        self.image = None;
        self.error = None;
        self.fetch = None;
        self.targets.clear();
        self.pending_load = None;
        self.can_rebuild = false;
    }
}

fn load_texture(ctx: &egui::Context, image: PreviewImage) -> Result<Loaded, String> {
    // ColorImage requires exact RGBA geometry. Guard that boundary even though
    // the engine already validates its typed response before returning it.
    let width = usize::try_from(image.width).map_err(|_| "Invalid preview width")?;
    let height = usize::try_from(image.height).map_err(|_| "Invalid preview height")?;
    if width == 0
        || height == 0
        || width > 1920
        || height > 1920
        || width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(image.rgba.len())
    {
        return Err("Invalid preview pixel dimensions".into());
    }
    let pixels = egui::vec2(image.width as f32, image.height as f32);
    let texture = ctx.load_texture(
        "stored-preview",
        egui::ColorImage::from_rgba_unmultiplied([width, height], &image.rgba),
        egui::TextureOptions::LINEAR,
    );
    Ok(Loaded {
        filename: image.filename,
        texture,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{kittest::Queryable, Harness};

    #[test]
    fn centered_caption_keeps_the_full_accessible_name_on_its_own_line() {
        let name = "A very long filename that cannot fit in this narrow preview area.bmp";
        let mut h = Harness::builder().with_size([240.0, 120.0]).build_ui(|ui| {
            crate::typography::configure(ui.ctx());
            caption(ui, name);
            ui.separator();
            let close = ui
                .horizontal(|ui| {
                    let _ = ui.button("Generate preview");
                    ui.button("Close")
                })
                .inner;
            carousel_position(ui, close.rect, "512 of 512".into());
        });
        h.run();
        let count = h.get_by_label("512 of 512").rect();
        let file = h.get_by_label(name).rect();
        let close = h.get_by_label("Close").rect();
        assert!(file.bottom() < close.top() && close.bottom() < count.top());
        assert!(file.width() <= 240.0);
        for line in [count, file] {
            assert!((line.center().x - 120.0).abs() < 1.0);
        }
    }

    #[test]
    fn invalid_typed_pixels_cannot_panic_in_texture_upload() {
        let ctx = egui::Context::default();
        for (width, height, rgba) in [(0, 1, vec![]), (1921, 1, vec![]), (2, 2, vec![0; 4])] {
            assert!(load_texture(
                &ctx,
                PreviewImage {
                    asset_id: 1,
                    filename: "Synthetic.jpg".into(),
                    hash: String::new(),
                    width,
                    height,
                    rgba,
                },
            )
            .is_err());
        }
    }

    #[test]
    fn dismissing_a_load_keeps_one_worker_and_discards_its_result() {
        let (release, receiver) = std::sync::mpsc::channel();
        let mut viewer = Viewer {
            open: true,
            worker: Some(super::super::worker::Worker::blocked_for_test(receiver)),
            ..Default::default()
        };
        viewer.dismiss();
        let target = Target {
            id: 2,
            uid: "other-asset".into(),
            name: "Other.bmp".into(),
        };
        viewer.start(
            Path::new("must-not-open.sqlite"),
            None,
            vec![target],
            0,
            None,
        );
        assert!(!viewer.is_open());
        assert!(viewer.is_loading());
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let ctx = egui::Context::default();
        while viewer.is_loading() {
            assert!(std::time::Instant::now() < deadline);
            viewer.poll(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!viewer.is_open());
        assert!(viewer.image.is_none());
        assert!(viewer.error.is_none());
    }
}
