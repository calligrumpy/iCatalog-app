//! Folder-panel source management. Commands own validation and catalogue changes.
use super::*;
use icatalog_engine::Outcome;

pub(super) const MANAGE: &str = "Manage Sources…";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ForgetAssets {
    #[default]
    Keep,
    Remove,
}

impl ForgetAssets {
    fn param(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Remove => "remove",
        }
    }
}

#[derive(Clone)]
enum Review {
    Relink(String),
    Forget(ForgetAssets),
}

enum Job {
    List,
    Show,
    Rename,
    Preview(Review),
    Apply(Review),
}

enum Page {
    Details,
    Rename { name: String, focus: bool },
    Forget(ForgetAssets),
    Review(Review, Fields),
}

#[derive(Default)]
struct Fields(HashMap<String, String>);

impl Fields {
    fn parse(outcome: Outcome) -> Option<Self> {
        let Outcome::Table { columns, rows } = outcome else {
            return None;
        };
        if columns != ["field", "value"] {
            return None;
        }
        rows.into_iter()
            .map(|row| {
                let [field, value] = <[String; 2]>::try_from(row).ok()?;
                Some((field, value))
            })
            .collect::<Option<_>>()
            .map(Self)
    }

    fn get(&self, field: &str) -> Option<&str> {
        self.0.get(field).map(String::as_str)
    }

    fn label(&self, ui: &mut egui::Ui, title: &str, field: &str) {
        let value = self
            .get(field)
            .filter(|value| !value.is_empty())
            .unwrap_or("—");
        ui.label(format!("{title}  {value}"));
    }
}

struct SourceRow {
    id: i64,
    name: String,
    kind: String,
    root: String,
}

impl SourceRow {
    fn parse(outcome: Outcome) -> Option<Vec<Self>> {
        let Outcome::Table { columns, rows } = outcome else {
            return None;
        };
        if columns != ["id", "name", "kind", "root", "device", "last_seen"] {
            return None;
        }
        rows.into_iter()
            .map(|row| {
                let [id, name, kind, root, ..] = <[String; 6]>::try_from(row).ok()?;
                Some(Self {
                    id: id.parse().ok()?,
                    name,
                    kind,
                    root,
                })
            })
            .collect()
    }
}

pub(super) struct Dialog {
    sources: Vec<SourceRow>,
    selected: Option<i64>,
    details: Option<Fields>,
    page: Page,
    job: Option<Job>,
    error: Option<String>,
    message: Option<String>,
}

impl Dialog {
    pub(super) fn pending(&self) -> bool {
        self.job.is_some()
    }
}

enum Action {
    Select(i64),
    Run(Job, Params),
    PickRoot,
    CancelWork,
    Reload,
}

fn command(action: &str, id: Option<i64>) -> Params {
    let mut params = Params::new();
    params.set("action", action);
    if let Some(id) = id {
        params.set("id", id.to_string());
    }
    params
}

fn review_command(review: &Review, confirm: Option<&str>, id: Option<i64>) -> Params {
    let mut params = match review {
        Review::Relink(path) => {
            let mut params = command("relink", id);
            params.set("path", path);
            params
        }
        Review::Forget(mode) => {
            let mut params = command("forget", id);
            params.set("assets", mode.param());
            params
        }
    };
    if let Some(token) = confirm {
        params.set("confirm", token);
    }
    params
}

impl App {
    pub(super) fn can_manage_sources(&self) -> bool {
        !self.workspace_blocked()
            && !self.preview.is_loading()
            && self.original_open.is_none()
            && self.keyword_input.is_empty()
    }

    pub(super) fn open_source_manager(&mut self, selected: Option<i64>) {
        if !self.can_manage_sources() {
            return;
        }
        self.pending_collection_toggle = None;
        self.source_dialog = Some(Dialog {
            sources: Vec::new(),
            selected,
            details: None,
            page: Page::Details,
            job: None,
            error: None,
            message: None,
        });
        self.set_menu_enabled(false);
        self.start_source_command(Job::List, command("list", None));
    }

    fn can_write_sources(&self) -> bool {
        self.can_edit_catalogue() && !self.replica
    }

    fn start_source_command(&mut self, job: Job, params: Params) {
        let can_write = self.can_write_sources();
        let Some(dialog) = &mut self.source_dialog else {
            return;
        };
        if dialog.pending() || self.worker.is_some() || self.pickers.pending() {
            return;
        }
        if !matches!(job, Job::List | Job::Show) && !can_write {
            dialog.error = Some("This catalogue does not allow source edits.".into());
            return;
        }
        dialog.error = None;
        let worker = worker::Worker::start_with_media_protection(
            self.path.clone(),
            "source".into(),
            params,
            self.protect_launch || self.appearance.protect_originals(),
            self.ctx.opened_catalogue_identity(),
        );
        match worker {
            Ok(worker) => {
                self.worker = Some(worker);
                self.scan_cancel_requested = false;
                dialog.job = Some(job);
            }
            Err(error) => dialog.error = Some(format!("Cannot start source command: {error}")),
        }
    }

    pub(super) fn source_error(&mut self, message: String) {
        if let Some(dialog) = &mut self.source_dialog {
            dialog.error = Some(message);
        }
    }

    pub(super) fn relink_source_path(&mut self, path: PathBuf) {
        if self.source_dialog.is_none() {
            return;
        }
        let Some(path) = path.to_str() else {
            self.source_error("The selected folder path must be valid UTF-8.".into());
            return;
        };
        let id = self
            .source_dialog
            .as_ref()
            .and_then(|dialog| dialog.selected);
        let review = Review::Relink(path.to_owned());
        let params = review_command(&review, None, id);
        self.start_source_command(Job::Preview(review), params);
    }

    pub(super) fn finish_source_command(&mut self, result: icatalog_engine::Result<Outcome>) {
        let Some(dialog) = &mut self.source_dialog else {
            return;
        };
        let Some(job) = dialog.job.take() else {
            return;
        };
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                dialog.error = Some(error.to_string());
                if let Job::Apply(review) = job {
                    // A confirmation is for a particular preview. Require
                    // another review before attempting the operation again.
                    dialog.page = match review {
                        Review::Relink(_) => Page::Details,
                        Review::Forget(mode) => Page::Forget(mode),
                    };
                }
                return;
            }
        };
        match job {
            Job::List => {
                let Some(sources) = SourceRow::parse(outcome) else {
                    self.source_error("Cannot display the source list.".into());
                    return;
                };
                dialog.selected = dialog
                    .selected
                    .filter(|id| sources.iter().any(|source| source.id == *id))
                    .or_else(|| sources.first().map(|source| source.id));
                dialog.sources = sources;
                if let Some(id) = dialog.selected {
                    self.start_source_command(Job::Show, command("show", Some(id)));
                }
            }
            Job::Show => {
                dialog.details = Fields::parse(outcome);
                if dialog.details.is_none() {
                    self.source_error("Cannot display the source details.".into());
                }
            }
            Job::Preview(review) => match Fields::parse(outcome) {
                Some(fields) => dialog.page = Page::Review(review, fields),
                None => self.source_error("Cannot display the source review.".into()),
            },
            Job::Rename | Job::Apply(_) => {
                if let Job::Apply(Review::Forget(mode)) = job {
                    if matches!(self.folder_sel, FolderSelection::Folder(id) if self.folders.iter().any(|folder| folder.id == id && folder.source_id == dialog.selected))
                    {
                        self.folder_sel = match mode {
                            ForgetAssets::Keep => FolderSelection::Unassigned,
                            ForgetAssets::Remove => FolderSelection::All,
                        };
                    }
                }
                let message = outcome.render();
                dialog.message = Some(message.clone());
                dialog.page = Page::Details;
                dialog.details = None;
                self.status = message;
                self.dirty = true;
                self.list_metadata.clear();
                self.detail_for = None;
                self.selection_membership_for = None;
                self.start_source_command(Job::List, command("list", None));
            }
        }
    }

    pub(super) fn source_modal(&mut self, ctx: &egui::Context) {
        let editable = self.can_write_sources();
        let Some(dialog) = &mut self.source_dialog else {
            return;
        };
        let picking = self.pickers.pending();
        let pending = dialog.pending();
        let can_close = !picking && !pending;
        let mut close = false;
        let mut action = None;
        let response = egui::Modal::new(egui::Id::unique("manage_sources"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(12))
            .show(ctx, |ui| {
                spacing::dialog(ui);
                ui.set_width(560.0_f32.min((ctx.content_rect().width() - 48.0).max(180.0)));
                close = super::dialog::header(ui, "Manage Sources", can_close);
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 150.0).max(100.0))
                    .show(ui, |ui| {
                        ui.add_enabled_ui(can_close, |ui| {
                            action = dialog.contents(ui, editable);
                        });
                        if let Some(error) = &dialog.error {
                            ui.colored_label(egui::Color32::LIGHT_RED, error);
                            if matches!(dialog.page, Page::Details)
                                && dialog.details.is_none()
                                && ui
                                    .add_enabled(can_close, egui::Button::new("Reload sources"))
                                    .clicked()
                            {
                                action = Some(Action::Reload);
                            }
                        } else if let Some(message) = &dialog.message {
                            ui.label(message);
                        }
                    });
                if pending {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        let relink = matches!(
                            &dialog.job,
                            Some(Job::Preview(Review::Relink(_)) | Job::Apply(Review::Relink(_)))
                        );
                        if self.scan_cancel_requested {
                            ui.label("Cancelling…");
                        } else if relink {
                            match self.scan_progress {
                                Some(progress) => {
                                    if let Some(total) = progress.total {
                                        ui.label(format!(
                                            "Checking originals  {} of {total}",
                                            progress.completed
                                        ));
                                    } else {
                                        ui.label(format!(
                                            "Checking originals  {}",
                                            progress.completed
                                        ));
                                    }
                                }
                                None => {
                                    ui.label("Checking originals…");
                                }
                            }
                            if ui.button("Cancel Check").clicked() {
                                action = Some(Action::CancelWork);
                            }
                        } else {
                            ui.label("Working…");
                        }
                    });
                }
                if ui
                    .add_enabled(can_close, egui::Button::new("Close"))
                    .clicked()
                {
                    close = true;
                }
            });
        if can_close && (close || response.should_close()) {
            self.source_dialog = None;
            self.set_menu_enabled(true);
            return;
        }
        match action {
            Some(Action::Select(id)) => {
                dialog.selected = Some(id);
                dialog.details = None;
                dialog.message = None;
                self.start_source_command(Job::Show, command("show", Some(id)));
            }
            Some(Action::Run(job, params)) => self.start_source_command(job, params),
            Some(Action::PickRoot) => self.pickers.ask(ctx, pickers::Intent::SourceRoot),
            Some(Action::CancelWork) => {
                self.scan_cancel_requested =
                    self.worker.as_ref().is_some_and(worker::Worker::cancel);
            }
            Some(Action::Reload) => self.start_source_command(Job::List, command("list", None)),
            None => {}
        }
    }
}

impl Dialog {
    fn contents(&mut self, ui: &mut egui::Ui, editable: bool) -> Option<Action> {
        let mut action = None;
        let mut back = false;
        match &mut self.page {
            Page::Details => {
                if self.sources.is_empty() && !self.pending() && self.error.is_none() {
                    ui.label("No sources in this catalogue.");
                }
                egui::ScrollArea::vertical()
                    .id_salt("source_list")
                    .max_height(126.0)
                    .show(ui, |ui| {
                        for source in &self.sources {
                            ui.push_id(source.id, |ui| {
                                let selected = self.selected == Some(source.id);
                                if ui
                                    .selectable_label(
                                        selected,
                                        format!("{} ({})", source.name, source.kind),
                                    )
                                    .on_hover_text(&source.root)
                                    .clicked()
                                    && !selected
                                {
                                    action = Some(Action::Select(source.id));
                                }
                            });
                        }
                    });
                if let Some(fields) = &self.details {
                    ui.separator();
                    fields.label(ui, "Root folder", "root");
                    fields.label(ui, "Device", "device");
                    fields.label(ui, "Last seen", "last_seen");
                    ui.horizontal_wrapped(|ui| {
                        fields.label(ui, "Folders", "folders");
                        fields.label(ui, "Assets", "assets");
                    });
                    if !editable {
                        ui.label("Manage sources in the writable standalone or server catalogue.");
                    }
                    ui.add_enabled_ui(editable, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Rename…").clicked() {
                                self.page = Page::Rename {
                                    name: fields.get("name").unwrap_or_default().to_owned(),
                                    focus: true,
                                };
                                self.error = None;
                                self.message = None;
                            }
                            if ui.button("Relink…").clicked() {
                                self.message = None;
                                action = Some(Action::PickRoot);
                            }
                            if ui.button("Forget Source…").clicked() {
                                self.page = Page::Forget(ForgetAssets::Keep);
                                self.error = None;
                                self.message = None;
                            }
                        });
                    });
                }
            }
            Page::Rename { name, focus } => {
                ui.heading("Rename Source");
                let label = ui.label("Source name");
                let input = ui
                    .add(egui::TextEdit::singleline(name).char_limit(1024))
                    .labelled_by(label.id);
                if *focus {
                    input.request_focus();
                    if let Some(mut state) =
                        egui::text_edit::TextEditState::load(ui.ctx(), input.id)
                    {
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(name.chars().count()),
                            )));
                        state.store(ui.ctx(), input.id);
                    }
                    *focus = false;
                }
                let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.horizontal_wrapped(|ui| {
                    back = ui.button("Back").clicked();
                    let enabled = editable && !name.trim().is_empty();
                    if ui
                        .add_enabled(enabled, egui::Button::new("Rename"))
                        .clicked()
                        || (enabled && enter)
                    {
                        let mut params = command("rename", self.selected);
                        params.set("name", name.as_str());
                        if let Some(token) = self
                            .details
                            .as_ref()
                            .and_then(|details| details.get("rename_token"))
                        {
                            params.set("expected-token", token);
                            action = Some(Action::Run(Job::Rename, params));
                        } else {
                            self.error = Some("Reload source details before renaming.".into());
                        }
                    }
                });
            }
            Page::Forget(mode) => {
                ui.heading("Forget Source");
                if let Some(details) = &self.details {
                    details.label(ui, "Source", "name");
                    details.label(ui, "Root folder", "root");
                    details.label(ui, "Assets", "assets");
                }
                ui.label("Original files stay on disk.");
                ui.radio_value(mode, ForgetAssets::Keep, "Keep assets in Unassigned");
                ui.radio_value(mode, ForgetAssets::Remove, "Remove assets from catalogue");
                ui.horizontal_wrapped(|ui| {
                    back = ui.button("Back").clicked();
                    if ui
                        .add_enabled(editable, egui::Button::new("Review Forget"))
                        .clicked()
                    {
                        let review = Review::Forget(*mode);
                        let params = review_command(&review, None, self.selected);
                        action = Some(Action::Run(Job::Preview(review), params));
                    }
                });
            }
            Page::Review(review, fields) => {
                let label = match review {
                    Review::Relink(_) => {
                        ui.heading("Review Relink");
                        fields.label(ui, "Current root", "old_root");
                        fields.label(ui, "New root", "new_root");
                        fields.label(ui, "Verified originals", "verified");
                        fields.label(ui, "Absent originals", "absent");
                        if let Some(problem) = fields.get("problem") {
                            ui.colored_label(egui::Color32::LIGHT_RED, problem);
                        }
                        "Relink".to_owned()
                    }
                    Review::Forget(mode) => {
                        ui.heading("Confirm Forget Source");
                        fields.label(ui, "Source", "name");
                        fields.label(ui, "Root folder", "old_root");
                        ui.label("Original files stay on disk.");
                        let count = fields.get("assets").unwrap_or("the affected");
                        let noun = if count == "1" { "asset" } else { "assets" };
                        match mode {
                            ForgetAssets::Keep => format!("Keep {count} {noun} in Unassigned"),
                            ForgetAssets::Remove => {
                                ui.label("This removes the assets’ annotations and Collection memberships.");
                                format!("Remove {count} {noun} from catalogue")
                            }
                        }
                    }
                };
                ui.horizontal_wrapped(|ui| {
                    back = ui.button("Back").clicked();
                    if let Some(token) = fields.get("confirm").filter(|token| !token.is_empty()) {
                        if ui.add_enabled(editable, egui::Button::new(label)).clicked() {
                            let review = review.clone();
                            let params = review_command(&review, Some(token), self.selected);
                            action = Some(Action::Run(Job::Apply(review), params));
                        }
                    }
                });
            }
        }
        if back {
            self.page = match self.page {
                Page::Review(Review::Forget(mode), _) => Page::Forget(mode),
                _ => Page::Details,
            };
            self.error = None;
        }
        action
    }
}
