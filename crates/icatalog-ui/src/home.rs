//! Catalogue-free desktop landing screen.
use super::*;
use craft_dialogs::Answer;

pub(super) struct Home {
    icon: Option<egui::TextureHandle>,
    menu: Option<NativeMenu>,
    menu_events: std::sync::mpsc::Receiver<String>,
    update_check: update_check::Controller,
    pickers: pickers::Pickers,
    recent: recent::Controller,
    workspace: workspace::Controller,
    appearance: appearance::Controller,
    description_model: descriptions::Model,
    semantic_enabled: bool,
    protect_launch: bool,
    applications: applications::Controller,
    pub(super) status: String,
    #[cfg(target_os = "macos")]
    pub mac_events: Option<fmv_macos_events::Inbox>,
}

impl Home {
    pub(super) fn from_app(app: &mut App) -> Self {
        app.workspace.flush();
        let (_, empty_receiver) = std::sync::mpsc::channel();
        let home = Self {
            icon: None,
            menu: app.menu.take(),
            menu_events: std::mem::replace(&mut app.menu_events, empty_receiver),
            update_check: std::mem::take(&mut app.update_check),
            pickers: pickers::Pickers::default(),
            recent: std::mem::take(&mut app.recent),
            workspace: std::mem::take(&mut app.workspace),
            appearance: std::mem::take(&mut app.appearance),
            description_model: app.description_model,
            semantic_enabled: app.semantic_enabled,
            protect_launch: app.protect_launch,
            applications: std::mem::take(&mut app.applications),
            status: "Closed catalogue.".into(),
            #[cfg(target_os = "macos")]
            mac_events: app.mac_events.take(),
        };
        home.set_menu_enabled(true);
        home
    }

    pub(super) fn flush_workspace(&mut self) {
        self.workspace.flush();
    }

    #[cfg(test)]
    pub(super) fn for_test(recent: recent::Controller) -> Self {
        let (_, menu_events) = std::sync::mpsc::channel();
        Self {
            icon: None,
            menu: None,
            menu_events,
            update_check: update_check::Controller::default(),
            pickers: pickers::Pickers::default(),
            recent,
            workspace: workspace::Controller::default(),
            appearance: appearance::Controller::default(),
            description_model: descriptions::Model::default(),
            semantic_enabled: cfg!(feature = "descriptions"),
            protect_launch: false,
            applications: applications::Controller::default(),
            status: String::new(),
            #[cfg(target_os = "macos")]
            mac_events: None,
        }
    }

    pub fn new(cc: &eframe::CreationContext<'_>, protect_launch: bool) -> Self {
        typography::configure(&cc.egui_ctx);
        interaction::configure(&cc.egui_ctx);
        let (tx, menu_events) = std::sync::mpsc::channel();
        let menu = install_native_menu(&cc.egui_ctx, tx);
        let appearance = appearance::Controller::load_default();
        appearance.apply(&cc.egui_ctx);
        let home = Self {
            icon: None,
            menu,
            menu_events,
            update_check: update_check::Controller::default(),
            pickers: pickers::Pickers::default(),
            recent: recent::Controller::load_default(),
            workspace: workspace::Controller::load_default(),
            appearance,
            description_model: descriptions::Model::default(),
            semantic_enabled: cfg!(feature = "descriptions"),
            protect_launch,
            applications: applications::Controller::load_default(),
            status: String::new(),
            #[cfg(target_os = "macos")]
            mac_events: None,
        };
        home.set_menu_enabled(true);
        home
    }

    fn heading(&mut self, ui: &mut egui::Ui) {
        const SIZE: f32 = 40.0;
        ui.horizontal(|ui| {
            ui.set_height(SIZE);
            ui.spacing_mut().item_spacing.x = 12.0;
            // Keep the title legible when the pane only has room for text.
            if ui.available_width() >= 144.0 {
                // Rerender the vector when moving between displays or changing zoom.
                let pixels = (SIZE * ui.ctx().pixels_per_point()).round();
                let edge = if pixels.is_finite() {
                    pixels.clamp(1.0, 1024.0) as u32
                } else {
                    SIZE as u32
                };
                if self
                    .icon
                    .as_ref()
                    .is_none_or(|t| t.size()[0] != edge as usize)
                {
                    self.icon = home_icon(ui.ctx(), edge);
                }
                if let Some(texture) = &self.icon {
                    let (_, rect) = ui.allocate_space(egui::Vec2::splat(SIZE));
                    egui::Image::new(texture)
                        .corner_radius(8)
                        .paint_at(ui, rect);
                }
            }
            ui.label(egui::RichText::new(APP_NAME).size(21.0).strong());
        });
    }

    fn set_menu_enabled(&self, enabled: bool) {
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.menu {
            menu.new.set_enabled(enabled);
            menu.open.set_enabled(enabled);
            menu.close.set_enabled(false);
            menu.import.set_enabled(false);
            menu.update.set_enabled(false);
            menu.describe.set_enabled(false);
            menu.index_images.set_enabled(false);
            menu.generate_previews.set_enabled(false);
            menu.remove_previews.set_enabled(false);
            menu.connect.set_enabled(false);
            menu.sync.set_enabled(false);
            menu.settings.set_enabled(false);
            menu.last_scan.set_enabled(false);
            menu.reset_layout.set_enabled(false);
            for (_, item) in &menu.panels {
                item.set_enabled(false);
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = enabled;
    }

    fn close_allowed(&mut self) -> bool {
        if self.pickers.pending() {
            self.status =
                "Finish choosing a file or cancel the native dialog before closing.".into();
            false
        } else {
            true
        }
    }

    fn open(&mut self, path: PathBuf, create: bool, finder: bool) -> Option<App> {
        if self.pickers.pending() {
            self.status =
                "Finish choosing a file or cancel the native dialog before opening a catalogue."
                    .into();
            return None;
        }
        let ctx = match if create {
            create_new_catalogue(&path)
        } else {
            worker::open_initialized_existing(&path)
        } {
            Ok(ctx) => ctx,
            Err(error) => {
                self.status = format!(
                    "Cannot {} {}catalogue: {error}",
                    if create { "create" } else { "open" },
                    if finder { "Finder " } else { "" },
                );
                return None;
            }
        };
        let (_, receiver) = std::sync::mpsc::channel();
        let (mut app, refresh) = App::with_menu_and_refresh_result(ctx, path, None, receiver);
        if let Err(error) = refresh {
            self.status = format!("Cannot open catalogue: {error}");
            return None;
        }
        app.workspace = std::mem::take(&mut self.workspace);
        app.appearance = std::mem::take(&mut self.appearance);
        app.description_model = self.description_model;
        app.semantic_enabled = self.semantic_enabled;
        app.protect_launch = self.protect_launch;
        app.apply_media_protection();
        app.applications = std::mem::take(&mut self.applications);
        app.recent = std::mem::take(&mut self.recent);
        app.update_check = std::mem::take(&mut self.update_check);
        app.menu = self.menu.take();
        let (_, empty_receiver) = std::sync::mpsc::channel();
        app.menu_events = std::mem::replace(&mut self.menu_events, empty_receiver);
        #[cfg(target_os = "macos")]
        {
            app.mac_events = self.mac_events.take();
        }
        if app.status.is_empty() {
            app.status = if create {
                "Created catalogue."
            } else if finder {
                "Opened catalogue from Finder."
            } else {
                "Opened catalogue."
            }
            .into();
        }
        app.record_recent();
        app.set_menu_enabled(app.worker.is_none());
        Some(app)
    }

    fn poll_picker(&mut self) -> Option<App> {
        for (intent, answer) in self.pickers.answers() {
            match answer {
                Answer::Paths(paths) => {
                    let Some(mut path) = paths.into_iter().next() else {
                        continue;
                    };
                    let create = matches!(intent, pickers::Intent::New);
                    if create && path.extension().is_none() {
                        path.set_extension("icatalog");
                    }
                    if matches!(intent, pickers::Intent::New | pickers::Intent::Open) {
                        if let Some(app) = self.open(path, create, false) {
                            return Some(app);
                        }
                    }
                }
                Answer::Unavailable(error) => {
                    self.status = format!("Cannot show file dialog: {error}")
                }
                Answer::Cancelled | Answer::Message(_) => {}
            }
        }
        self.set_menu_enabled(!self.pickers.pending());
        None
    }

    #[cfg(target_os = "macos")]
    fn poll_finder(&mut self, ctx: &egui::Context) -> Option<App> {
        let Some(inbox) = &self.mac_events else {
            return None;
        };
        let events = inbox.drain();
        for event in events {
            match event {
                fmv_macos_events::Event::Open(paths) => {
                    let count = paths.len();
                    if let Some(path) = paths.into_iter().last() {
                        if let Some(mut app) = self.open(path, false, true) {
                            if count > 1 {
                                app.status.push_str(&format!(
                                    " Finder sent {count} catalogues; only the last was opened."
                                ));
                            }
                            return Some(app);
                        }
                    }
                }
                fmv_macos_events::Event::Quit => {
                    if self.close_allowed() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }
        None
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) -> Option<App> {
        let ctx = ui.ctx().clone();
        self.update_check.show(&ctx);
        self.workspace.poll_save(&ctx);
        let was_picking = self.pickers.pending();
        if let Some(app) = self.poll_picker() {
            return Some(app);
        }
        if was_picking && !self.pickers.pending() {
            ui.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            });
        }
        #[cfg(target_os = "macos")]
        if let Some(app) = self.poll_finder(&ctx) {
            return Some(app);
        }
        while let Ok(id) = self.menu_events.try_recv() {
            match id.as_str() {
                "app.about" => self.update_check.open(&ctx),
                "app.quit" => {
                    if self.close_allowed() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                "file.new" if !self.pickers.pending() => {
                    self.pickers.ask(&ctx, pickers::Intent::New)
                }
                "file.open" if !self.pickers.pending() => {
                    self.pickers.ask(&ctx, pickers::Intent::Open)
                }
                _ => {}
            }
        }
        if self.menu.is_none() {
            egui::Panel::top("home_menu").show(ui, |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        if ui.button("New").clicked() {
                            ui.close();
                            self.pickers.ask(&ctx, pickers::Intent::New);
                        }
                        if ui.button("Open").clicked() {
                            ui.close();
                            self.pickers.ask(&ctx, pickers::Intent::Open);
                        }
                        ui.add_enabled(false, egui::Button::new("Close"));
                    });
                    ui.menu_button("Help", |ui| {
                        if ui.button("About").clicked() {
                            ui.close();
                            self.update_check.open(&ctx);
                        }
                    });
                });
            });
        }
        if !self.status.is_empty()
            || self.recent.warning().is_some()
            || self.appearance.warning().is_some()
            || self.workspace.warning().is_some()
        {
            footer::show(ui, "home_status", |ui| {
                if !self.status.is_empty() {
                    ui.label(&self.status);
                }
                if let Some(warning) = self.recent.warning() {
                    ui.label(warning);
                }
                if let Some(warning) = self.appearance.warning() {
                    ui.label(warning);
                }
                if let Some(warning) = self.workspace.warning() {
                    ui.label(warning);
                }
            });
        }
        egui::Panel::left("home_actions")
            .exact_size(190.0)
            .resizable(false)
            .frame(
                egui::Frame::default()
                    .fill(typography::tile_fill(ui.visuals()))
                    .inner_margin(egui::Margin::symmetric(20, 24)),
            )
            .show(ui, |ui| {
                ui.add_space(36.0);
                let button_width = ui.available_width();
                if ui
                    .add_sized(
                        [button_width, 36.0],
                        egui::Button::new(
                            egui::RichText::new("Open catalogue").color(egui::Color32::WHITE),
                        )
                        .fill(egui::Color32::from_rgb(0, 112, 224)),
                    )
                    .clicked()
                {
                    self.pickers.ask(&ctx, pickers::Intent::Open);
                }
                ui.add_space(8.0);
                if ui
                    .add_sized([button_width, 36.0], egui::Button::new("New catalogue"))
                    .clicked()
                {
                    self.pickers.ask(&ctx, pickers::Intent::New);
                }
                ui.add_space(24.0);
                ui.separator();
                ui.add_space(12.0);
                ui.strong("Home");
            });
        let mut selected = None;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(typography::canvas_fill(ui.visuals()))
                    .inner_margin(egui::Margin::symmetric(30, 24)),
            )
            .show(ui, |ui| {
                ui.add_space(34.0);
                self.heading(ui);
                ui.add_space(7.0);
                ui.separator();
                ui.add_space(26.0);
                ui.label(egui::RichText::new("Recent catalogues").size(15.0).strong());
                ui.add_space(14.0);
                if self.recent.paths().is_empty() {
                    ui.label("No recent catalogues yet.");
                } else {
                    ui.scope(|ui| {
                        let dark = ui.visuals().dark_mode;
                        let hovered = &mut ui.visuals_mut().widgets.hovered;
                        let fill = egui::Color32::from_gray(if dark { 88 } else { 176 });
                        hovered.bg_fill = fill;
                        hovered.weak_bg_fill = fill;
                        hovered.bg_stroke = egui::Stroke::NONE;
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for path in self.recent.paths() {
                                let name = path
                                    .file_name()
                                    .map(|part| part.to_string_lossy())
                                    .unwrap_or_default();
                                let parent = path
                                    .parent()
                                    .map(|dir| dir.display().to_string())
                                    .unwrap_or_default();
                                if ui
                                    .add_sized(
                                        [ui.available_width(), 30.0],
                                        egui::Button::new(name.as_ref())
                                            .shortcut_text(parent.as_str())
                                            .truncate()
                                            .frame(true)
                                            .frame_when_inactive(false),
                                    )
                                    .on_hover_text(path.display().to_string())
                                    .clicked()
                                {
                                    selected = Some(path.clone());
                                }
                            }
                        });
                    });
                }
            });
        if let Some(path) = selected {
            if let Some(app) = self.open(path, false, false) {
                return Some(app);
            }
            ctx.request_repaint();
        }
        if self.pickers.pending() {
            self.set_menu_enabled(false);
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            if ctx.input(|input| input.viewport().close_requested()) && !self.close_allowed() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        self.pickers.show(&ctx, frame);
        None
    }
}

fn home_icon(ctx: &egui::Context, edge: u32) -> Option<egui::TextureHandle> {
    let icon = icatalog_media::app_icon(edge)?;
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    Some(ctx.load_texture("app-icon", image, egui::TextureOptions::LINEAR))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{
        kittest::{NodeT, Queryable},
        Harness,
    };

    #[test]
    fn new_and_missing_recent_keep_home_until_open_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let mut home = Home::for_test(recent::Controller::default());
        let missing = dir.path().join("missing.icatalog");
        assert!(home.open(missing.clone(), false, false).is_none());
        assert!(!missing.exists());
        assert!(home.status.contains("Cannot open catalogue"));
        let created = dir.path().join("new.icatalog");
        let app = home.open(created.clone(), true, false).unwrap();
        assert_eq!(app.path, created);
        assert_eq!(app.recent.paths(), &[created]);
    }

    #[test]
    fn home_icon_sits_beside_the_title_and_yields_to_it_in_a_narrow_pane() {
        let icon = native_options().viewport.icon.unwrap();
        assert_eq!((icon.width, icon.height), (256, 256));
        #[cfg(target_os = "macos")]
        assert_eq!(icon.rgba[3], 0, "the Dock margin should be transparent");
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            for scale in [1.0, 1.5, 2.0] {
                for width in [360.0, 800.0] {
                    let mut h = Harness::builder()
                        .allow_missing_glyphs()
                        .with_size([width, 480.0])
                        .with_theme(theme)
                        .with_pixels_per_point(scale)
                        .build_eframe(|cc| {
                            typography::configure(&cc.egui_ctx);
                            Desktop::Home(Box::new(Home::for_test(recent::Controller::default())))
                        });
                    h.run();
                    let title = h.get_by_label(APP_NAME).rect();
                    let recent = h.get_by_label("Recent catalogues").rect();
                    assert!(title.right() <= width && title.bottom() < recent.top());
                    let Desktop::Home(home) = h.state() else {
                        panic!("expected Home");
                    };
                    if width == 360.0 {
                        assert!(home.icon.is_none());
                        continue;
                    }
                    let texture = home.icon.as_ref().unwrap();
                    assert_eq!(texture.size(), [(40.0 * scale) as usize; 2]);
                    let id = texture.id();
                    let rect = h
                        .output()
                        .shapes
                        .iter()
                        .find(|shape| shape.shape.texture_id() == id)
                        .unwrap()
                        .shape
                        .visual_bounding_rect();
                    assert_eq!(rect.size(), egui::Vec2::splat(40.0));
                    assert!(rect.right() < title.left());
                    assert!((rect.center().y - title.center().y).abs() <= 1.0);
                    assert!((rect.left() - recent.left()).abs() <= 1.0);
                }
            }
        }
    }

    #[test]
    fn home_renders_actions_and_opens_a_recent_catalogue() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Photos.icatalog");
        drop(create_new_catalogue(&path).unwrap());
        let mut recent = recent::Controller::default();
        recent.record(&path).unwrap();
        let label = format!("Photos.icatalog {}", dir.path().display());
        let mut harness = Harness::builder()
            .allow_missing_glyphs()
            .with_size([900.0, 650.0])
            .build_eframe(move |_| Desktop::Home(Box::new(Home::for_test(recent))));
        assert!(harness.query_by_label("New catalogue").is_some());
        assert!(harness.query_by_label("Open catalogue").is_some());
        assert!(
            harness.get_by_label("Open catalogue").rect().right()
                < harness.get_by_label(&label).rect().left()
        );
        harness.get_by_label(&label).click();
        harness.run_steps(3);
        assert!(matches!(harness.state(), Desktop::Catalogue(_)));
        if let Desktop::Catalogue(app) = harness.state() {
            assert_eq!(app.path, path);
        }
    }

    fn assert_arrow_over(harness: &mut Harness<'_, Desktop>, label: &str) {
        let pos = harness.get_by_label(label).rect().center();
        harness.hover_at(pos);
        harness.run_steps(2);
        assert_eq!(
            harness.output().platform_output.cursor_icon,
            egui::CursorIcon::Default,
            "{label}"
        );
    }

    #[test]
    fn file_close_returns_to_home_and_recent_reopens_the_catalogue() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Photos.icatalog");
        drop(create_new_catalogue(&path).unwrap());
        let opened = path.clone();
        let mut harness = Harness::builder()
            .allow_missing_glyphs()
            .with_size([900.0, 650.0])
            .build_eframe(move |cc| {
                typography::configure(&cc.egui_ctx);
                let (_, menu_events) = std::sync::mpsc::channel();
                let mut app = App::with_menu(
                    worker::open_initialized_existing(&opened).unwrap(),
                    opened.clone(),
                    None,
                    menu_events,
                );
                app.recent.record(&opened).unwrap();
                app.description_model = descriptions::Model::Florence;
                Desktop::Catalogue(Box::new(app))
            });
        assert_arrow_over(&mut harness, "Ready");
        assert_arrow_over(&mut harness, "Photos.icatalog");
        harness.get_by_label("File").click();
        harness.run_steps(2);
        assert!(!harness.get_by_label("Close").accesskit_node().is_disabled());
        harness.get_by_label("Close").click();
        harness.run_steps(3);
        assert!(matches!(harness.state(), Desktop::Home(_)));
        assert_arrow_over(&mut harness, "Closed catalogue.");
        harness.get_by_label("File").click();
        harness.run_steps(2);
        assert!(harness.get_by_label("Close").accesskit_node().is_disabled());
        harness.key_press(egui::Key::Escape);
        harness.run_steps(2);
        let label = format!("Photos.icatalog {}", dir.path().display());
        harness.get_by_label(&label).click();
        harness.run_steps(3);
        assert!(matches!(harness.state(), Desktop::Catalogue(_)));
        if let Desktop::Catalogue(app) = harness.state() {
            assert_eq!(app.path, path);
            assert_eq!(app.description_model, descriptions::Model::Florence);
        }
    }

    #[test]
    fn close_keeps_a_catalogue_with_an_unsaved_keyword_draft_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Photos.icatalog");
        let context = create_new_catalogue(&path).unwrap();
        let (_, menu_events) = std::sync::mpsc::channel();
        let mut app = App::with_menu(context, path, None, menu_events);
        app.keyword_input = "unfinished keyword".into();
        app.request_close_catalogue();
        assert!(!app.close_catalogue_requested);
        assert!(app.status.contains("Finish the current command or draft"));
    }

    #[test]
    fn close_event_during_recovery_does_not_run_after_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Photos.icatalog");
        let context = create_new_catalogue(&path).unwrap();
        let (menu_tx, menu_events) = std::sync::mpsc::channel();
        let mut app = App::with_menu(context, path, None, menu_events);
        app.recovering_snapshot = true;
        menu_tx.send("file.close".into()).unwrap();
        let mut harness = Harness::builder()
            .allow_missing_glyphs()
            .with_size([900.0, 650.0])
            .build_eframe(move |_| Desktop::Catalogue(Box::new(app)));
        harness.run_steps(2);
        if let Desktop::Catalogue(app) = harness.state_mut() {
            app.recovering_snapshot = false;
        }
        harness.run_steps(2);
        assert!(matches!(harness.state(), Desktop::Catalogue(_)));
    }
}
