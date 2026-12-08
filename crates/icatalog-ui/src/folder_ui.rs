//! Review and dispatch file operations from the browser and Folders panel.
use super::*;
use icatalog_engine::Outcome;

#[derive(Clone)]
pub(super) struct MoveSelection {
    assets: Vec<(i64, String)>,
    source: i64,
    folders: HashSet<i64>,
}

impl MoveSelection {
    pub(super) fn can_target(&self, folder: &Folder) -> bool {
        folder.source_id == Some(self.source)
            && folder.path.is_some()
            && !self.folders.contains(&folder.id)
    }
}

pub(super) enum TreeAction {
    Create(i64),
    Rename(i64),
    Drop(MoveSelection, i64),
}

#[derive(Clone)]
struct Target {
    id: i64,
    relative: String,
    root: String,
    display: String,
    generation: i64,
}

enum Operation {
    Name {
        target: Target,
        name: String,
        rename: bool,
        focus: bool,
    },
    Move {
        selection: MoveSelection,
        destination: Option<Target>,
    },
    Recover {
        operation: Option<String>,
        paths: Vec<(String, String)>,
    },
}

#[derive(PartialEq, Eq)]
enum Job {
    Inspect,
    Write,
}

pub(super) struct Dialog {
    operation: Operation,
    job: Option<Job>,
    error: Option<String>,
}

impl Dialog {
    pub(super) fn pending(&self) -> bool {
        self.job.is_some()
    }
}

fn command(action: &str) -> Params {
    let mut params = Params::new();
    params.set("action", action);
    params
}

pub(super) fn action_button(
    ui: &mut egui::Ui,
    label: &str,
    reason: Option<&str>,
) -> egui::Response {
    let response = ui.add_enabled(reason.is_none(), egui::Button::new(label));
    if let Some(reason) = reason {
        response.on_disabled_hover_text(reason)
    } else {
        response
    }
}

fn folder_target(sources: &[Source], folder: &Folder, generation: i64) -> Option<Target> {
    let source = sources
        .iter()
        .find(|source| Some(source.id) == folder.source_id)?;
    let relative = folder.path.clone()?;
    let root = source.last_mount_path.clone().unwrap_or_default();
    let display = Path::new(if root.is_empty() {
        &source.label
    } else {
        &root
    })
    .join(&relative)
    .display()
    .to_string();
    Some(Target {
        id: folder.id,
        relative,
        root,
        display,
        generation,
    })
}

impl App {
    pub(super) fn folder_write_error(&self, recovery: bool) -> Option<&'static str> {
        if self.media_protected() {
            Some("Originals are protected. See Protect originals in Settings.")
        } else if self.replica {
            Some("Change original files in the server catalogue.")
        } else if !self.can_edit_catalogue() {
            Some("Open an editable catalogue to change original files.")
        } else if self.media_operation_pending && !recovery {
            Some("Review the pending file operation in Folders.")
        } else if self.worker.is_some() || self.pickers.pending() {
            Some("Wait for the current action to finish.")
        } else if !self.keyword_input.is_empty() {
            Some("Finish the keyword draft before changing files.")
        } else {
            None
        }
    }

    pub(super) fn move_selection(&self, ids: &[i64]) -> Option<MoveSelection> {
        let mut assets = Vec::with_capacity(ids.len());
        let mut folders = HashSet::new();
        for id in ids {
            let asset = self.assets.iter().find(|asset| asset.id == *id)?;
            if asset.missing {
                return None;
            }
            folders.insert(asset.folder_id?);
            assets.push((asset.id, asset.uid.clone()));
        }
        let mut source = None;
        let mut matched = 0;
        for folder in self
            .folders
            .iter()
            .filter(|folder| folders.contains(&folder.id))
        {
            let owner = folder.source_id?;
            if source.is_some_and(|previous| previous != owner) || folder.path.is_none() {
                return None;
            }
            source = Some(owner);
            matched += 1;
        }
        if matched != folders.len() {
            return None;
        }
        Some(MoveSelection {
            assets,
            source: source?,
            folders,
        })
    }

    fn folder_target(&self, id: i64) -> Option<Target> {
        folder_target(
            &self.sources,
            self.folders.iter().find(|folder| folder.id == id)?,
            self.folder_generation?,
        )
    }

    fn open_folder_dialog(&mut self, operation: Operation) {
        self.pending_collection_toggle = None;
        self.folder_dialog = Some(Dialog {
            operation,
            job: None,
            error: None,
        });
        self.set_menu_enabled(false);
    }

    pub(super) fn open_folder_tree_action(&mut self, action: TreeAction) {
        if self.workspace_blocked() || self.folder_write_error(false).is_some() {
            return;
        }
        let (id, rename) = match action {
            TreeAction::Create(id) => (id, false),
            TreeAction::Rename(id) => (id, true),
            TreeAction::Drop(selection, id) => {
                self.open_folder_move(selection, Some(id));
                return;
            }
        };
        let Some(target) = self.folder_target(id) else {
            return;
        };
        let name = if rename {
            let Some(folder) = self.folders.iter().find(|folder| folder.id == id) else {
                return;
            };
            folder.name.clone()
        } else {
            String::new()
        };
        self.open_folder_dialog(Operation::Name {
            target,
            name,
            rename,
            focus: true,
        });
    }

    pub(super) fn open_folder_move(&mut self, selection: MoveSelection, destination: Option<i64>) {
        if self.workspace_blocked() || self.folder_write_error(false).is_some() {
            return;
        }
        let destination = match destination {
            Some(id) => {
                let Some(folder) = self.folders.iter().find(|folder| folder.id == id) else {
                    return;
                };
                if !selection.can_target(folder) {
                    return;
                }
                let Some(target) = self
                    .folder_generation
                    .and_then(|generation| folder_target(&self.sources, folder, generation))
                else {
                    return;
                };
                Some(target)
            }
            None => None,
        };
        self.open_folder_dialog(Operation::Move {
            selection,
            destination,
        });
    }

    pub(super) fn inspect_folder_recovery(&mut self) {
        if self.workspace_blocked() {
            return;
        }
        self.open_folder_dialog(Operation::Recover {
            operation: None,
            paths: Vec::new(),
        });
        self.start_folder_operation(Job::Inspect, command("pending"));
    }

    fn start_folder_operation(&mut self, job: Job, params: Params) {
        if self.worker.is_some() || self.pickers.pending() || self.folder_dialog.is_none() {
            return;
        }
        let write_error =
            self.folder_write_error(matches!(params.get("action"), Some("recover" | "cancel")));
        if let (Job::Write, Some(error)) = (&job, write_error) {
            if let Some(dialog) = &mut self.folder_dialog {
                dialog.error = Some(error.into());
            }
            return;
        }
        let worker = self.start_worker(self.path.clone(), "folder", params);
        let Some(dialog) = self.folder_dialog.as_mut() else {
            return;
        };
        match worker {
            Ok(worker) => {
                self.worker = Some(worker);
                dialog.job = Some(job);
                dialog.error = None;
            }
            Err(error) => dialog.error = Some(format!("Cannot start file operation: {error}")),
        }
    }

    pub(super) fn finish_folder_operation(&mut self, result: icatalog_engine::Result<Outcome>) {
        let Some(dialog) = self.folder_dialog.as_mut() else {
            return;
        };
        let job = dialog.job.take();
        match (job, result) {
            (Some(Job::Inspect), Ok(Outcome::Table { columns, rows }))
                if columns == ["from", "to", "operation"] =>
            {
                let operation = rows.first().and_then(|row| row.get(2)).cloned();
                let paths = rows
                    .into_iter()
                    .map(|row| {
                        let [from, to, id] = <[String; 3]>::try_from(row).ok()?;
                        (!id.is_empty() && Some(&id) == operation.as_ref()).then_some((from, to))
                    })
                    .collect::<Option<_>>();
                if let Some(paths) = paths {
                    dialog.operation = Operation::Recover { operation, paths };
                } else {
                    dialog.error = Some("Cannot read pending file operation details.".into());
                }
            }
            (Some(Job::Inspect), Ok(_)) => {
                dialog.error = Some("Unexpected pending file operation details.".into());
            }
            (_, Ok(outcome)) => {
                if let Operation::Name {
                    target,
                    rename: false,
                    ..
                } = &dialog.operation
                {
                    self.expanded.insert(target.id);
                }
                self.status = outcome.render();
                self.folder_dialog = None;
                self.set_menu_enabled(true);
            }
            (_, Err(error)) => dialog.error = Some(error.to_string()),
        }
        self.dirty = true;
    }

    pub(super) fn folder_modal(&mut self, ctx: &egui::Context) {
        let write_error = self.folder_write_error(
            self.folder_dialog
                .as_ref()
                .is_some_and(|dialog| matches!(dialog.operation, Operation::Recover { .. })),
        );
        let Some(dialog) = &mut self.folder_dialog else {
            return;
        };
        let pending = dialog.pending();
        let mut close = false;
        let mut submit = None;
        let response = egui::Modal::new(egui::Id::unique("file_operation"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(12))
            .show(ctx, |ui| {
                super::spacing::dialog(ui);
                ui.set_width(450.0_f32.min((ctx.content_rect().width() - 48.0).max(180.0)));
                let recovery = matches!(dialog.operation, Operation::Recover { .. });
                let title = match &dialog.operation {
                    Operation::Name { rename: true, .. } => "Rename Folder",
                    Operation::Name { .. } => "New Subfolder",
                    Operation::Move { .. } => "Move to Folder",
                    Operation::Recover { .. } => "Recover File Operation",
                };
                close = super::dialog::header(ui, title, !pending);
                let mut params = None;
                let mut enter = false;
                let button = match &mut dialog.operation {
                    Operation::Name {
                        target,
                        name,
                        rename,
                        focus,
                    } => {
                        ui.label(&target.display);
                        let label = ui.label("Folder name");
                        let name_field = ui
                            .add_enabled(
                                !pending,
                                egui::TextEdit::singleline(name)
                                    .char_limit(255)
                                    .desired_width(ui.available_width()),
                            )
                            .labelled_by(label.id);
                        if std::mem::take(focus) {
                            name_field.request_focus();
                            if *rename {
                                if let Some(mut state) =
                                    egui::text_edit::TextEditState::load(ui.ctx(), name_field.id)
                                {
                                    state.cursor.set_char_range(Some(
                                        egui::text::CCursorRange::two(
                                            egui::text::CCursor::new(0),
                                            egui::text::CCursor::new(name.chars().count()),
                                        ),
                                    ));
                                    state.store(ui.ctx(), name_field.id);
                                }
                            }
                        }
                        enter = name_field.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        if !name.trim().is_empty() {
                            let mut draft = command(if *rename { "rename" } else { "create" });
                            draft
                                .set(if *rename { "id" } else { "parent" }, target.id.to_string())
                                .set("name", name.as_str())
                                .set("expected-path", &target.relative)
                                .set("expected-root", &target.root)
                                .set("expected-generation", target.generation.to_string());
                            params = Some(draft);
                        }
                        if *rename {
                            "Rename"
                        } else {
                            "Create"
                        }
                    }
                    Operation::Move {
                        selection,
                        destination,
                    } => {
                        let count = selection.assets.len();
                        ui.label(if count == 1 {
                            "Move 1 original file".into()
                        } else {
                            format!("Move {count} original files")
                        });
                        ui.add_enabled_ui(!pending, |ui| {
                            let label = ui.label("Destination folder");
                            let combo = egui::ComboBox::from_id_salt("move_destination")
                                .selected_text(
                                    destination
                                        .as_ref()
                                        .map_or("Choose a destination", |target| &target.display),
                                )
                                .truncate()
                                .width(ui.available_width())
                                .height(180.0)
                                .show_ui(ui, |ui| {
                                    for folder in &self.folders {
                                        if !selection.can_target(folder) {
                                            continue;
                                        }
                                        if let Some(target) = self.folder_generation.and_then(|generation| folder_target(&self.sources, folder, generation)) {
                                            let selected = destination
                                                .as_ref()
                                                .is_some_and(|old| old.id == target.id);
                                            if ui
                                                .selectable_label(selected, &target.display)
                                                .clicked()
                                            {
                                                *destination = Some(target);
                                            }
                                        }
                                    }
                                });
                            let response = combo.response.labelled_by(label.id);
                            if let Some(target) = destination {
                                response.on_hover_text(&target.display);
                            }
                        });
                        if let Some(target) = destination {
                            let mut draft = command("move");
                            let (ids, uids): (Vec<_>, Vec<_>) = selection
                                .assets
                                .iter()
                                .map(|(id, uid)| (id.to_string(), uid.as_str()))
                                .unzip();
                            draft
                                .set("parent", target.id.to_string())
                                .set("expected-path", &target.relative)
                                .set("expected-root", &target.root)
                                .set("expected-generation", target.generation.to_string())
                                .set("assets", ids.join(","))
                                .set("uids", uids.join(","));
                            params = Some(draft);
                        }
                        "Move"
                    }
                    Operation::Recover { operation, paths } => {
                        if paths.is_empty() && !pending && dialog.error.is_none() {
                            ui.label("No file operation is pending.");
                        }
                        let line = ui.text_style_height(&egui::TextStyle::Body);
                        let row_height = 2.0 * (line + ui.spacing().item_spacing.y);
                        egui::ScrollArea::vertical()
                            .max_height((ctx.content_rect().height() - 220.0).max(row_height))
                            .show_rows(ui, row_height, paths.len(), |ui, visible| {
                                for index in visible {
                                    if let Some((from, to)) = paths.get(index) {
                                        ui.add(
                                            egui::Label::new(if from.is_empty() {
                                                "New folder"
                                            } else {
                                                from
                                            })
                                            .truncate(),
                                        )
                                        .on_hover_text(from);
                                        ui.add(egui::Label::new(format!("→ {to}")).truncate())
                                            .on_hover_text(to);
                                    }
                                }
                            });
                        if let Some(id) = operation {
                            let mut draft = command("recover");
                            draft.set("operation", id.as_str());
                            params = Some(draft);
                        }
                        "Recover"
                    }
                };
                if let Some(error) = &dialog.error {
                    egui::ScrollArea::vertical()
                        .id_salt("file_operation_error")
                        .max_height(90.0)
                        .show(ui, |ui| {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        });
                }
                if pending {
                    ui.spinner();
                }
                ui.horizontal_wrapped(|ui| {
                    let disabled = write_error.or(if pending {
                        Some("A file operation is running.")
                    } else if params.is_none() {
                        Some("Choose the folder details first.")
                    } else {
                        None
                    });
                    if action_button(ui, button, disabled).clicked()
                        || (disabled.is_none() && enter)
                    {
                        submit = params.take();
                    }
                    if recovery
                        && action_button(ui, "Cancel Pending Operation", disabled)
                            .on_hover_text("Clear the pending operation if all originals are still at their starting paths.")
                            .clicked()
                    {
                        if let Some(mut draft) = params {
                            draft.set("action", "cancel");
                            submit = Some(draft);
                        }
                    }
                    close |= ui
                        .add_enabled(!pending, egui::Button::new(if recovery { "Close" } else { "Cancel" }))
                        .clicked();
                });
            });
        if !pending && (close || response.should_close()) {
            self.folder_dialog = None;
            self.set_menu_enabled(true);
        } else if let Some(params) = submit {
            self.start_folder_operation(Job::Write, params);
        }
    }
}
