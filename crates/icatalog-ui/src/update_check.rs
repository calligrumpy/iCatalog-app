//! UI state for an explicitly requested release check.
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(super) struct Controller {
    open: bool,
    receiver: Option<Receiver<String>>,
    message: Option<String>,
}
impl Controller {
    pub fn open(&mut self, ctx: &egui::Context) {
        self.open = true;
        ctx.request_repaint();
    }

    fn start(&mut self, ctx: &egui::Context) {
        if self.receiver.is_some() {
            return;
        }
        self.message = Some("Checking for updates…".into());
        ctx.request_repaint();
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        match std::thread::Builder::new()
            .name("update-check".into())
            .spawn(move || {
                let result = Context::open_in_memory().and_then(|mut session| {
                    let mut params = Params::new();
                    params.set("version", env!("CARGO_PKG_VERSION"));
                    icatalog_sync::dispatch_guarded(&mut session, "check-updates", &params)
                });
                let text = match result {
                    Ok(outcome) => outcome.render(),
                    Err(error) => format!("Could not check for updates: {error}"),
                };
                let _ = tx.send(text);
                repaint.request_repaint();
            }) {
            Ok(_) => self.receiver = Some(rx),
            Err(error) => self.message = Some(format!("Could not start update check: {error}")),
        }
    }
    pub fn show(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.receiver {
            match rx.try_recv() {
                Ok(message) => {
                    self.message = Some(message);
                    self.receiver = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.message = Some("Update check stopped unexpectedly.".into());
                    self.receiver = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.open {
            let mut window_open = true;
            let mut close = false;
            let mut check = false;
            egui::Window::new(format!("About {APP_NAME}"))
                .open(&mut window_open)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    spacing::dialog(ui);
                    ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                    ui.label("A native media catalogue.");
                    ui.hyperlink_to(
                        "iCatalog on GitHub",
                        "https://github.com/giant-jungle-squirrel/iCatalog-app",
                    );
                    ui.separator();
                    ui.horizontal(|ui| {
                        check = ui
                            .add_enabled(
                                self.receiver.is_none(),
                                egui::Button::new("Check for Updates"),
                            )
                            .clicked();
                        close = ui.button("Close").clicked();
                    });
                    if let Some(message) = &self.message {
                        for line in message.lines() {
                            if line == "https://github.com/atwright147/iCatalog/releases" {
                                ui.hyperlink_to("View releases", line);
                            } else {
                                ui.label(line);
                            }
                        }
                    }
                });
            if check {
                self.start(ctx);
            }
            if close || !window_open {
                self.open = false;
                self.message = None;
                self.receiver = None;
            }
        }
    }
}
