//! The `icatalog-ui` native egui shell: a thin, data-driven desktop client.
//! Browsing reads the local catalogue; every action (init/import/update) is
//! dispatched as an engine command, so the shell holds no logic of its own.
//! Desktop only for now; a wasm build is a later goal (AGENTS M4).

mod appearance;
mod applications;
mod category;
mod dates;
mod descriptions;
mod dialog;
mod dock_ui;
mod fieldset;
mod folder_ui;
mod footer;
mod formatting;
mod home;
mod icon_button;
mod interaction;
mod list_row;
mod middle_ellipsis;
mod navigation;
mod pickers;
mod preview;
mod preview_generation;
mod preview_removal;
mod rating;
mod recent;
mod search_control;
mod selection;
mod semantic;
mod settings;
mod smart_collection;
mod source_ui;
mod spacing;
mod sync_ui;
mod thumbnail_loader;
mod typography;
#[cfg(test)]
mod ui_tests;
mod update_check;
#[cfg(target_os = "windows")]
mod windows_notification;
mod worker;
mod workspace;

use eframe::egui;
use icatalog_catalog::{
    Annotation, Asset, AssetMeta, AssetQuery, Collection, Folder, Source, APP_NAME,
};
use icatalog_engine::{dispatch_guarded, Context, Params};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn native_options() -> eframe::NativeOptions {
    let mut options = eframe::NativeOptions::default();
    // eframe replaces the Dock icon at launch. Use the bundle's 256 px image.
    #[cfg(target_os = "macos")]
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/icatalog-dock.png"
    ))) {
        options.viewport = options.viewport.with_icon(icon);
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(icon) = icatalog_media::app_icon(256) {
        options.viewport = options.viewport.with_icon(egui::IconData {
            rgba: icon.rgba,
            width: icon.width,
            height: icon.height,
        });
    }
    if cfg!(target_os = "linux") {
        // Match the desktop entry so Wayland can find the launcher icon.
        options.viewport = options.viewport.with_app_id("icatalog");
    }
    options
}

fn main() -> ExitCode {
    match std::panic::catch_unwind(run) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(e)) => {
            eprintln!("icatalog-ui: {e}");
            ExitCode::FAILURE
        }
        Err(_) => {
            eprintln!(
                "icatalog-ui: internal error (panic caught); reopen the catalogue to check its state"
            );
            ExitCode::from(70)
        }
    }
}

fn send_scan_notification(title: &str) {
    let body = "Open iCatalog to view the scan result.";
    #[cfg(target_os = "macos")]
    let _ = mac_notification_sys::send_notification(title, None, body, None);
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("notify-send")
        .args(["-a", APP_NAME, title, body])
        .status();
    #[cfg(target_os = "windows")]
    windows_notification::send(title, body, APP_NAME);
}

fn run() -> eframe::Result<()> {
    let (argument, protect_flag) = desktop_args(std::env::args_os().skip(1))
        .map_err(|error| eframe::Error::AppCreation(std::io::Error::other(error).into()))?;
    let protect_env = icatalog_engine::media_protection_from_env()
        .map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
    let protect_launch = protect_flag || protect_env;
    let options = native_options();
    #[cfg(target_os = "macos")]
    {
        // Finder delivers documents as Apple events, often during launch and
        // never as an argv path. Keep the handler alive until winit returns.
        let (registration, inbox) = fmv_macos_events::Registration::install();
        let result = eframe::run_native(
            APP_NAME,
            options,
            Box::new(move |cc| {
                inbox.set_wake({
                    let repaint = cc.egui_ctx.clone();
                    move || repaint.request_repaint()
                });
                let mut finder_paths = Vec::new();
                let mut quit_requested = false;
                for event in inbox.drain() {
                    match event {
                        fmv_macos_events::Event::Open(paths) => finder_paths.extend(paths),
                        fmv_macos_events::Event::Quit => quit_requested = true,
                    }
                }
                let finder_count = finder_paths.len();
                let finder_path = finder_paths.pop();
                let bundled = std::env::current_exe()
                    .ok()
                    .is_some_and(|exe| is_macos_bundle(&exe));
                let explicit = argument
                    .filter(|path| !ignore_finder_launch_argument(path, bundled, path.exists()));
                let mut desktop = if let Some(path) = finder_path {
                    match worker::open_initialized_existing(&path) {
                        Ok(ctx) => {
                            let mut app = App::new(cc, ctx, path, protect_launch);
                            if finder_count > 1 && app.status.is_empty() {
                                app.status = format!("Opened the last of {finder_count} catalogues sent by Finder; only one can be open.");
                            }
                            Desktop::Catalogue(Box::new(app))
                        }
                        Err(error) => {
                            let mut home = home::Home::new(cc, protect_launch);
                            home.status = format!("Cannot open Finder catalogue: {error}");
                            Desktop::Home(Box::new(home))
                        }
                    }
                } else if let Some(path) = explicit {
                    let ctx = worker::open_initialized_existing(&path)?;
                    Desktop::Catalogue(Box::new(App::new(cc, ctx, path, protect_launch)))
                } else {
                    Desktop::Home(Box::new(home::Home::new(cc, protect_launch)))
                };
                match &mut desktop {
                    Desktop::Home(home) => home.mac_events = Some(inbox),
                    Desktop::Catalogue(app) => app.mac_events = Some(inbox),
                }
                if quit_requested {
                    cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Ok(Box::new(desktop))
            }),
        );
        drop(registration);
        result
    }
    #[cfg(not(target_os = "macos"))]
    {
        eframe::run_native(
            APP_NAME,
            options,
            Box::new(move |cc| {
                let desktop = if let Some(path) = argument {
                    let ctx = worker::open_initialized_existing(&path)?;
                    Desktop::Catalogue(Box::new(App::new(cc, ctx, path, protect_launch)))
                } else {
                    Desktop::Home(Box::new(home::Home::new(cc, protect_launch)))
                };
                Ok(Box::new(desktop))
            }),
        )
    }
}

fn desktop_args(
    arguments: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<(Option<PathBuf>, bool), String> {
    let mut catalogue = None;
    let mut protect = false;
    let mut options = true;
    for arg in arguments {
        if options && arg == "--read-only-media" {
            protect = true;
        } else if options && arg == "--" {
            options = false;
        } else if catalogue.is_none() {
            catalogue = Some(PathBuf::from(arg));
        } else {
            return Err("Expected one catalogue path and optional --read-only-media.".into());
        }
    }
    Ok((catalogue, protect))
}

#[cfg(target_os = "macos")]
fn is_macos_bundle(executable: &Path) -> bool {
    executable
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .is_some_and(|bundle| bundle.extension().is_some_and(|ext| ext == "app"))
}

#[cfg(target_os = "macos")]
fn is_finder_process_serial_number(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Some(value) = path.as_os_str().as_bytes().strip_prefix(b"-psn_") else {
        return false;
    };
    let mut parts = value.split(|byte| *byte == b'_');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(first), Some(second), None) => {
            !first.is_empty()
                && !second.is_empty()
                && first.iter().all(u8::is_ascii_digit)
                && second.iter().all(u8::is_ascii_digit)
        }
        _ => false,
    }
}

#[cfg(target_os = "macos")]
fn ignore_finder_launch_argument(path: &Path, bundled: bool, exists: bool) -> bool {
    bundled && !exists && is_finder_process_serial_number(path)
}

#[cfg(test)]
fn open_catalogue(path: &std::path::Path) -> icatalog_engine::Result<Context> {
    let mut ctx = Context::open(path)?;
    if ctx.catalog().catalogue()?.is_none() {
        dispatch_guarded(&mut ctx, "init", &Params::new())?;
    }
    Ok(ctx)
}

enum Desktop {
    Home(Box<home::Home>),
    Catalogue(Box<App>),
}

impl eframe::App for Desktop {
    fn on_exit(&mut self) {
        match self {
            Self::Home(home) => home.flush_workspace(),
            Self::Catalogue(app) => eframe::App::on_exit(app.as_mut()),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        match self {
            Self::Home(home) => {
                if let Some(app) = home.ui(ui, frame) {
                    *self = Self::Catalogue(Box::new(app));
                    ui.ctx().request_repaint();
                }
            }
            Self::Catalogue(app) => {
                eframe::App::ui(app.as_mut(), ui, frame);
                if app.close_catalogue_requested {
                    let home = home::Home::from_app(app.as_mut());
                    *self = Self::Home(Box::new(home));
                    ui.ctx().request_repaint();
                }
            }
        }
    }
}

// Build in a private sibling directory, then publish without replacing a file.
fn create_new_catalogue(path: &Path) -> icatalog_engine::Result<Context> {
    if path == Path::new(":memory:") || path.file_name().is_none() {
        return Err(icatalog_engine::EngineError::BadParam(
            "choose a catalogue filename".into(),
        ));
    }
    Context::require_new_destination(path)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = tempfile::Builder::new()
        .prefix(".icatalog-new-")
        .tempdir_in(parent)?;
    let staged = dir.path().join("catalogue.icatalog");
    let mut ctx = Context::open(&staged)?;
    dispatch_guarded(&mut ctx, "init", &Params::new())?;
    drop(ctx);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&staged)?
        .sync_all()?;
    Context::require_new_destination(path)?;
    std::fs::hard_link(&staged, path)?;
    drop(dir);
    Context::open_existing(path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    List,
    Grid,
}

enum Action {
    Import(PathBuf),
    Update,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FolderSelection {
    All,
    Unassigned,
    Folder(i64),
    /// All assets from every source on one device (e.g. "This Mac").
    Device(String),
    Collections(Vec<i64>),
}

/// Mutable tree state shared by the recursive folder-tree builder.
struct TreeState<'a> {
    expanded: &'a mut HashSet<i64>,
    collapsed_devices: &'a mut HashSet<String>,
    selected: &'a mut FolderSelection,
    manage_enabled: bool,
    manage_root: &'a mut Option<i64>,
    folder_write_error: Option<&'static str>,
    folder_action: &'a mut Option<folder_ui::TreeAction>,
}

#[cfg(target_os = "macos")]
struct NativeMenu {
    _menu: muda::Menu,
    _quit: muda::MenuItem,
    new: muda::MenuItem,
    open: muda::MenuItem,
    close: muda::MenuItem,
    import: muda::MenuItem,
    update: muda::MenuItem,
    describe: muda::MenuItem,
    index_images: muda::MenuItem,
    generate_previews: muda::MenuItem,
    remove_previews: muda::MenuItem,
    connect: muda::MenuItem,
    sync: muda::MenuItem,
    panels: Vec<(workspace::Panel, muda::CheckMenuItem)>,
    reset_layout: muda::MenuItem,
    last_scan: muda::MenuItem,
    settings: muda::MenuItem,
}
#[cfg(not(target_os = "macos"))]
type NativeMenu = ();

struct OriginalAsset {
    id: i64,
    uid: String,
    expected_file: Option<icatalog_engine::CatalogueFileIdentity>,
}

enum OriginalResult {
    Status(String),
    ChooseApplication(OriginalAsset, PathBuf),
}

#[derive(Clone)]
enum OriginalTarget {
    Default,
    Reveal,
    Application(PathBuf),
    Other,
}

struct App {
    ctx: Context,
    dates: dates::DateFormatter,
    path: PathBuf,
    assets: Vec<Asset>,
    asset_total: i64,
    asset_page: i64,
    loaded_asset_page: i64,
    reset_asset_scroll: bool,
    asset_filter: Option<AssetQuery>,
    folders: Vec<Folder>,
    folder_generation: Option<i64>,
    sources: Vec<Source>,
    source_dialog: Option<source_ui::Dialog>,
    folder_dialog: Option<folder_ui::Dialog>,
    media_operation_pending: bool,
    protect_launch: bool,
    collections: Vec<Collection>,
    collection_counts: HashMap<i64, i64>,
    collection_generation: Option<i64>,
    keyboard_collection_menu: Option<egui::Id>,
    create_collection: Option<CreateCollectionDialog>,
    delete_collection: Option<DeleteCollectionDialog>,
    asset_collections: HashSet<i64>,
    selection_collection_members: HashMap<i64, HashSet<i64>>,
    selection_membership_for: Option<HashSet<i64>>,
    selection_membership_loaded: bool,
    folder_sel: FolderSelection,
    collection_anchor: Option<i64>,
    pending_collection_toggle: Option<PendingCollectionToggle>,
    expanded: HashSet<i64>,
    collapsed_devices: HashSet<String>,
    view_mode: ViewMode,
    workspace: workspace::Controller,
    appearance: appearance::Controller,
    description_model: descriptions::Model,
    semantic_enabled: bool,
    semantic: semantic::Search,
    applications: applications::Controller,
    recent: recent::Controller,
    original_picker_asset: Option<OriginalAsset>,
    settings_dialog: Option<settings::Dialog>,
    asset_labels: HashMap<i64, i64>,
    list_metadata: HashMap<i64, Option<list_row::Metadata>>,
    selection: selection::AssetSelection,
    asset_menu: Option<AssetMenuTarget>,
    pending_asset_selection: Option<selection::SelectedUids>,
    pending_collection_selection: Option<Vec<String>>,
    marquee: Option<selection::Marquee>,
    textures: HashMap<i64, egui::TextureHandle>,
    thumbnail_signatures: HashMap<i64, Option<(String, Option<i64>)>>,
    thumbnail_tokens: HashMap<i64, u64>,
    edit_generations: Option<worker::EditGenerations>,
    thumbnail_loader: thumbnail_loader::Loader,
    preview: preview::Viewer,
    preview_removal: Option<preview_removal::Confirmation>,
    original_open: Option<std::sync::mpsc::Receiver<OriginalResult>>,
    pending_original_app: Option<(OriginalAsset, PathBuf)>,
    annotation: Option<Annotation>,
    keywords: Vec<String>,
    keyword_input: String,
    pending_keyword: Option<String>,
    keyword_for: HashSet<String>,
    meta: Option<AssetMeta>,
    description: Option<icatalog_catalog::Description>,
    detail_for: Option<i64>,
    multi_detail_for: Option<HashSet<i64>>,
    multi_annotation: Option<icatalog_catalog::AnnotationSelection>,
    status: String,
    close_catalogue_requested: bool,
    last_scan_result: Option<ScanResult>,
    scan_result_visible: bool,
    scan_result_elapsed: f32,
    scan_command: Option<&'static str>,
    window_focused: bool,
    dirty: bool,
    stale_assets: bool,
    replica: bool,
    search: String,
    submitted_search: Option<String>,
    /// Native (macOS) menu bar; kept alive for the app's lifetime. `None` when
    /// it could not be installed, in which case the in-app menu bar is shown.
    menu: Option<NativeMenu>,
    /// Menu-item ids delivered from the native menu.
    menu_events: std::sync::mpsc::Receiver<String>,
    update_check: update_check::Controller,
    worker: Option<worker::Worker>,
    pickers: pickers::Pickers,
    sync_dialog: Option<sync_ui::SyncDialog>,
    sync_job: Option<sync_ui::SyncJob>,
    sync_progress: Option<icatalog_engine::SyncProgress>,
    scan_progress: Option<icatalog_engine::ScanProgress>,
    scan_cancel_requested: bool,
    opening_check: bool,
    opening_recovery: bool,
    recovering_snapshot: bool,
    opening_check_pending: bool,
    sync_decision: Option<icatalog_engine::SyncCheckResult>,
    recovery_conflicts: Vec<icatalog_engine::SyncConflict>,
    recovery_backup: Option<PathBuf>,
    recovery_session_id: Option<String>,
    recovery_total_conflicts: usize,
    recovery_page: usize,
    recovery_page_size: usize,
    recovery_all_choices_made: bool,
    conflict_page_pending: Option<usize>,
    recovery_phase: Option<String>,
    recovery_pending: bool,
    recovery_selected_assets: Option<selection::SelectedUids>,
    recovery_selected_collections: Option<Vec<String>>,
    backup_return_path: Option<PathBuf>,
    conflict_dialog: Option<sync_ui::ConflictDialog>,
    conflict_choice_pending: Option<(String, String, icatalog_engine::SyncChoice)>,
    sync_url: String,
    sync_preferences: sync_ui::SyncPreferences,
    sync_read_only: bool,
    sync_latch_error: Option<String>,
    sync_check_error: Option<String>,
    recovery_error: Option<String>,
    offline_editable: bool,
    catalogue_error: Option<String>,
    attempted_thumbnails: HashSet<i64>,
    visible_thumbnails: HashSet<i64>,
    #[cfg(target_os = "macos")]
    mac_events: Option<fmv_macos_events::Inbox>,
}

struct AssetMenuTarget {
    keyboard: bool,
    widget: egui::Id,
    ids: Vec<i64>,
    uids: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CatalogueAccessState {
    Checking,
    Editable,
    OfflineEditable,
    SyncRequired,
    CheckFailed,
    Syncing,
    ResolutionRequired,
    RecoveryRequired,
    BackupReadOnly,
}

struct PendingCollectionToggle {
    id: i64,
    deadline: f64,
}

#[derive(Default)]
struct CreateCollectionDialog {
    name: String,
    smart: bool,
    editing_id: Option<i64>,
    rename_id: Option<i64>,
    reviewed: Option<Collection>,
    conversion: Option<CollectionConversion>,
    rules: smart_collection::RuleInputs,
    preview: smart_collection::RulePreview,
    error: Option<String>,
    pending: bool,
    focus_name: bool,
}

struct CollectionConversion {
    params: Params,
    count: i64,
    focus_cancel: bool,
}

impl CreateCollectionDialog {
    fn for_conversion(collection: &Collection, revision: i64, generation: i64, count: i64) -> Self {
        let smart = collection.rules.is_none();
        let mut params = Params::new();
        params
            .set(
                "action",
                if smart {
                    "convert-smart"
                } else {
                    "convert-manual"
                },
            )
            .set("id", collection.id.to_string())
            .set("expected-uid", &collection.uid)
            .set("expected-revision", revision.to_string());
        if !smart {
            params.set("expected-generation", generation.to_string());
        }
        Self {
            name: collection.name.clone(),
            smart,
            conversion: Some(CollectionConversion {
                params,
                count,
                focus_cancel: true,
            }),
            ..Default::default()
        }
    }

    fn show_name_or_confirmation(&mut self, ui: &mut egui::Ui) -> bool {
        if let Some(conversion) = &self.conversion {
            ui.add(egui::Label::new(egui::RichText::new(&self.name).strong()).truncate())
                .on_hover_text(&self.name);
            if self.smart {
                ui.label("These rules will replace the manual membership. All assets stay in the catalogue.");
            } else {
                let count = conversion.count;
                let noun = if count == 1 { "match" } else { "matches" };
                ui.label(format!("Replace the rules with {count} current {noun} from the whole catalogue, regardless of search or filters?"));
                ui.label("Membership will no longer update automatically.");
            }
            return false;
        }
        let name = if self.rename_id.is_some() || self.editing_id.is_some() {
            egui::Grid::new("collection_name")
                .num_columns(2)
                .min_col_width(0.0)
                .spacing(egui::vec2(16.0, 6.0))
                .show(ui, |ui| {
                    let label = ui.label("Name");
                    let name = ui
                        .add(
                            egui::TextEdit::singleline(&mut self.name)
                                .desired_width(240.0)
                                .char_limit(1024),
                        )
                        .labelled_by(label.id);
                    ui.end_row();
                    name
                })
                .inner
        } else {
            let label = ui.label("Name");
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .desired_width(f32::INFINITY)
                    .char_limit(1024),
            )
            .labelled_by(label.id)
        };
        if self.focus_name {
            name.request_focus();
            if self.rename_id.is_some() {
                if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), name.id) {
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(self.name.chars().count()),
                        )));
                    state.store(ui.ctx(), name.id);
                }
            }
            self.focus_name = false;
        }
        let enter = name.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if self.editing_id.is_none() && self.rename_id.is_none() {
            ui.checkbox(&mut self.smart, "Smart Collection");
        }

        enter
    }
}

struct DeleteCollectionDialog {
    id: i64,
    revision: i64,
    uid: String,
    name: String,
    pending: bool,
    error: Option<String>,
}

struct DraggedAsset {
    ids: Vec<i64>,
    uids: Vec<String>,
    move_selection: Option<folder_ui::MoveSelection>,
    name: String,
}

struct ScanResult {
    title: String,
    details: String,
    needs_attention: bool,
}

impl ScanResult {
    fn from_outcome(command: &str, outcome: &icatalog_engine::Outcome) -> Self {
        if let icatalog_engine::Outcome::PreviewGeneration(report) = outcome {
            return Self::previews(report);
        }
        let title = match command {
            "import" => "Import complete",
            "describe" => "Image descriptions",
            "semantic" => "SigLIP 2 search index",
            _ => "Update complete",
        };
        let (details, needs_attention) = match outcome {
            icatalog_engine::Outcome::Table { rows, .. } => {
                let details = rows
                    .iter()
                    .filter_map(|row| {
                        let (Some(name), Some(value)) = (row.first(), row.get(1)) else {
                            return None;
                        };
                        if !matches!(
                            name.as_str(),
                            "scanned"
                                | "imported"
                                | "added"
                                | "changed"
                                | "unchanged"
                                | "duplicates"
                                | "skipped"
                                | "missing"
                                | "offline"
                                | "errors"
                        ) {
                            return None;
                        }
                        Some(format!("{name}: {value}"))
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");
                let errors = rows.iter().any(|row| {
                    row.first().is_some_and(|name| name == "errors")
                        && row
                            .get(1)
                            .is_some_and(|value| value.parse::<u64>().unwrap_or(0) > 0)
                });
                (details, errors)
            }
            _ => (outcome.render(), false),
        };
        Self {
            title: title.into(),
            details,
            needs_attention,
        }
    }

    fn from_error(command: &str, error: &icatalog_engine::EngineError) -> Self {
        let operation = match command {
            "import" => "Import",
            "describe" => "Description generation",
            "semantic" => "Search indexing",
            "previews" => "Preview generation",
            _ => "Update",
        };
        if command == "previews" && matches!(error, icatalog_engine::EngineError::Cancelled) {
            return Self {
                title: "Preview generation cancelled".into(),
                details: "Catalogue changes were rolled back.".into(),
                needs_attention: false,
            };
        }
        let cancelled = error.to_string().to_lowercase().contains("cancel");
        let title = if cancelled {
            format!("{operation} cancelled")
        } else {
            format!("{operation} failed")
        };
        Self {
            title,
            details: error.to_string(),
            needs_attention: true,
        }
    }
}

/// Build the native macOS menu bar. Returns `None` on other platforms or if
/// the menu cannot be installed, so the in-app menu bar remains the fallback.
fn install_native_menu(
    ctx: &egui::Context,
    tx: std::sync::mpsc::Sender<String>,
) -> Option<NativeMenu> {
    #[cfg(target_os = "macos")]
    {
        use muda::accelerator::{Accelerator, Code, Modifiers};
        use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

        let menu = Menu::new();
        let app_menu = Submenu::new(APP_NAME, true);
        let file_menu = Submenu::new("File", true);
        let catalogue_menu = Submenu::new("Catalogue", true);
        let server_menu = Submenu::new("Server", true);
        let view_menu = Submenu::new("View", true);
        let panels_menu = Submenu::new("Panels", true);
        let panels: Vec<_> = workspace::Panel::AUXILIARY
            .into_iter()
            .map(|panel| {
                let item = muda::CheckMenuItem::with_id(
                    panel.menu_id(),
                    panel.label(),
                    true,
                    true,
                    None::<Accelerator>,
                );
                (panel, item)
            })
            .collect();
        for (_, item) in &panels {
            panels_menu.append(item).ok()?;
        }
        let reset_layout =
            MenuItem::with_id("view.reset", "Reset Layout", true, None::<Accelerator>);
        view_menu
            .append_items(&[&panels_menu, &reset_layout])
            .ok()?;
        let settings = MenuItem::with_id(
            "app.settings",
            "Settings…",
            true,
            Some(Accelerator::new(Modifiers::META, Code::Comma)),
        );
        let quit = MenuItem::with_id(
            "app.quit",
            format!("Quit {APP_NAME}"),
            true,
            Some(Accelerator::new(Modifiers::META, Code::KeyQ)),
        );
        let new = MenuItem::with_id(
            "file.new",
            "New…",
            true,
            Some(Accelerator::new(Modifiers::META, Code::KeyN)),
        );
        let open = MenuItem::with_id(
            "file.open",
            "Open…",
            true,
            Some(Accelerator::new(Modifiers::META, Code::KeyO)),
        );
        let close = MenuItem::with_id(
            "file.close",
            "Close",
            false,
            Some(Accelerator::new(Modifiers::META, Code::KeyW)),
        );
        let import = MenuItem::with_id("catalogue.import", "Import…", true, None::<Accelerator>);
        let update = MenuItem::with_id("catalogue.update", "Update", true, None::<Accelerator>);
        let last_scan = MenuItem::with_id(
            "catalogue.last_scan",
            "Last scan result",
            false,
            None::<Accelerator>,
        );
        let generate_previews = MenuItem::with_id(
            preview_generation::MENU_ID,
            preview_generation::ALL,
            false,
            None::<Accelerator>,
        );
        let remove_previews = MenuItem::with_id(
            preview_removal::MENU_ID,
            preview_removal::ALL,
            false,
            None::<Accelerator>,
        );
        let index_images = MenuItem::with_id(
            semantic::MENU_ID,
            semantic::INDEX,
            false,
            None::<Accelerator>,
        );
        let describe = MenuItem::with_id(
            "catalogue.describe",
            descriptions::ALL,
            false,
            None::<Accelerator>,
        );
        let connect = MenuItem::with_id(
            "server.connect",
            "Connect to Server…",
            true,
            None::<Accelerator>,
        );
        let sync = MenuItem::with_id("server.sync", "Sync…", true, None::<Accelerator>);

        // Route Quit/⌘Q through the same pending-worker close guard as the
        // window button. The predefined item calls NSApp terminate directly.
        let about = MenuItem::with_id(
            "app.about",
            format!("About {APP_NAME}"),
            true,
            None::<Accelerator>,
        );
        app_menu
            .append_items(&[
                &about,
                &PredefinedMenuItem::separator(),
                &settings,
                &PredefinedMenuItem::separator(),
                &quit,
            ])
            .ok()?;
        file_menu.append_items(&[&new, &open, &close]).ok()?;
        catalogue_menu
            .append_items(&[
                &import,
                &update,
                &last_scan,
                &PredefinedMenuItem::separator(),
                &generate_previews,
                &remove_previews,
            ])
            .ok()?;
        if cfg!(feature = "descriptions") {
            catalogue_menu
                .append_items(&[&index_images, &describe])
                .ok()?;
        }
        server_menu.append_items(&[&connect, &sync]).ok()?;
        menu.append_items(&[
            &app_menu,
            &file_menu,
            &catalogue_menu,
            &server_menu,
            &view_menu,
        ])
        .ok()?;

        // muda reports clicks on its own channel; forward them to the UI
        // thread and wake egui so the action runs without another input event.
        let repaint = ctx.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let _ = tx.send(event.id().0.clone());
            repaint.request_repaint();
        }));
        menu.init_for_nsapp();
        // AppKit can replace the top-level item's title with the executable
        // name during installation. Set both it and the submenu title afterward.
        #[cfg(target_os = "macos")]
        {
            use objc2_app_kit::NSApplication;
            use objc2_foundation::{MainThreadMarker, NSString};
            let mtm = MainThreadMarker::new()?;
            let app = NSApplication::sharedApplication(mtm);
            if let Some(item) = app.mainMenu().and_then(|menu| menu.itemAtIndex(0)) {
                let title = NSString::from_str(APP_NAME);
                item.setTitle(&title);
                if let Some(app_menu) = item.submenu() {
                    app_menu.setTitle(&title);
                }
            }
        }
        Some(NativeMenu {
            _menu: menu,
            _quit: quit,
            new,
            open,
            close,
            import,
            update,
            describe,
            index_images,
            generate_previews,
            remove_previews,
            connect,
            sync,
            panels,
            reset_layout,
            last_scan,
            settings,
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (ctx, tx);
        None
    }
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        ctx: Context,
        path: PathBuf,
        protect_launch: bool,
    ) -> Self {
        typography::configure(&cc.egui_ctx);
        interaction::configure(&cc.egui_ctx);
        let (menu_tx, menu_events) = std::sync::mpsc::channel();
        let menu = install_native_menu(&cc.egui_ctx, menu_tx);
        let (mut app, refresh) = Self::with_menu_and_refresh_result(ctx, path, menu, menu_events);
        app.workspace = workspace::Controller::load_default();
        app.appearance = appearance::Controller::load_default();
        app.protect_launch = protect_launch;
        app.apply_media_protection();
        app.applications = applications::Controller::load_default();
        app.recent = recent::Controller::load_default();
        app.appearance.apply(&cc.egui_ctx);
        if let Some(warning) = app.appearance.warning() {
            app.status = warning.to_owned();
        }
        if refresh.is_ok() {
            app.record_recent();
        }
        app
    }

    #[cfg(test)]
    fn with_menu(
        ctx: Context,
        path: PathBuf,
        menu: Option<NativeMenu>,
        menu_events: std::sync::mpsc::Receiver<String>,
    ) -> Self {
        Self::with_menu_and_refresh_result(ctx, path, menu, menu_events).0
    }

    fn with_menu_and_refresh_result(
        ctx: Context,
        path: PathBuf,
        menu: Option<NativeMenu>,
        menu_events: std::sync::mpsc::Receiver<String>,
    ) -> (Self, icatalog_engine::Result<()>) {
        let catalogue_id = ctx
            .catalog()
            .catalogue()
            .ok()
            .flatten()
            .map(|row| row.id)
            .unwrap_or_default();
        let saved_preferences = sync_ui::load_preferences(&path, &catalogue_id);
        let mut app = App {
            ctx,
            dates: dates::DateFormatter::system(),
            path,
            assets: Vec::new(),
            asset_total: 0,
            asset_page: 0,
            loaded_asset_page: 0,
            reset_asset_scroll: false,
            asset_filter: None,
            folders: Vec::new(),
            folder_generation: None,
            sources: Vec::new(),
            collections: Vec::new(),
            collection_counts: HashMap::new(),
            collection_generation: None,
            keyboard_collection_menu: None,
            create_collection: None,
            delete_collection: None,
            asset_collections: HashSet::new(),
            selection_collection_members: HashMap::new(),
            selection_membership_for: None,
            selection_membership_loaded: false,
            folder_sel: FolderSelection::All,
            collection_anchor: None,
            pending_collection_toggle: None,
            expanded: HashSet::new(),
            collapsed_devices: HashSet::new(),
            view_mode: ViewMode::Grid,
            workspace: workspace::Controller::default(),
            appearance: appearance::Controller::default(),
            description_model: descriptions::Model::default(),
            semantic_enabled: cfg!(feature = "descriptions"),
            semantic: semantic::Search::default(),
            applications: applications::Controller::default(),
            recent: recent::Controller::default(),
            original_picker_asset: None,
            settings_dialog: None,
            source_dialog: None,
            folder_dialog: None,
            media_operation_pending: false,
            protect_launch: false,
            asset_labels: HashMap::new(),
            list_metadata: HashMap::new(),
            selection: selection::AssetSelection::default(),
            asset_menu: None,
            pending_asset_selection: None,
            pending_collection_selection: None,
            marquee: None,
            textures: HashMap::new(),
            thumbnail_signatures: HashMap::new(),
            thumbnail_tokens: HashMap::new(),
            edit_generations: None,
            thumbnail_loader: thumbnail_loader::Loader::new(),
            preview: preview::Viewer::default(),
            preview_removal: None,
            original_open: None,
            pending_original_app: None,
            annotation: None,
            keywords: Vec::new(),
            keyword_input: String::new(),
            pending_keyword: None,
            keyword_for: HashSet::new(),
            meta: None,
            description: None,
            detail_for: None,
            multi_detail_for: None,
            multi_annotation: None,
            status: String::new(),
            close_catalogue_requested: false,
            last_scan_result: None,
            scan_result_visible: false,
            scan_result_elapsed: 0.0,
            scan_command: None,
            window_focused: true,
            dirty: true,
            stale_assets: false,
            replica: false,
            search: String::new(),
            submitted_search: None,
            menu,
            menu_events,
            update_check: update_check::Controller::default(),
            worker: None,
            pickers: pickers::Pickers::default(),
            sync_dialog: None,
            sync_job: None,
            sync_progress: None,
            scan_progress: None,
            scan_cancel_requested: false,
            opening_check: false,
            opening_recovery: false,
            recovering_snapshot: false,
            opening_check_pending: false,
            sync_decision: None,
            recovery_conflicts: Vec::new(),
            recovery_backup: None,
            recovery_session_id: None,
            recovery_total_conflicts: 0,
            recovery_page: 0,
            recovery_page_size: 25,
            recovery_all_choices_made: false,
            conflict_page_pending: None,
            recovery_phase: None,
            recovery_pending: false,
            recovery_selected_assets: None,
            recovery_selected_collections: None,
            backup_return_path: None,
            conflict_dialog: None,
            conflict_choice_pending: None,
            sync_url: saved_preferences
                .as_ref()
                .map(|prefs| prefs.url.clone())
                .unwrap_or_default(),
            sync_preferences: saved_preferences.as_ref().cloned().unwrap_or_else(|_| {
                sync_ui::SyncPreferences {
                    catalogue_id: catalogue_id.clone(),
                    ..Default::default()
                }
            }),
            sync_read_only: false,
            sync_latch_error: None,
            sync_check_error: None,
            recovery_error: None,
            offline_editable: false,
            catalogue_error: None,
            attempted_thumbnails: HashSet::new(),
            visible_thumbnails: HashSet::new(),
            #[cfg(target_os = "macos")]
            mac_events: None,
        };
        let refresh_result = app.try_refresh();
        if let Err(error) = &refresh_result {
            app.status = format!("Cannot refresh catalogue: {error}");
        }
        if let Err(error) = saved_preferences {
            let detail = error.to_string();
            app.sync_read_only = true;
            app.sync_check_error = Some(detail.clone());
            app.status = format!("Cannot read saved sync settings: {detail}");
        }
        app.refresh_sync_latch();
        app.opening_check_pending = app.sync_check_error.is_none()
            && app.sync_preferences.check_on_open
            && !app.sync_url.is_empty();
        let has_sync_state = app.ctx.sync_state_path().is_some_and(|path| path.is_file());
        if has_sync_state {
            let mut params = Params::new();
            params.set("action", "list");
            match app.start_worker(app.path.clone(), "sync-resolve", params) {
                Ok(worker) => {
                    app.worker = Some(worker);
                    app.opening_recovery = true;
                    app.status = "Checking for saved sync recovery…".into();
                }
                Err(error) => {
                    app.sync_read_only = true;
                    app.recovery_error = Some(error.to_string());
                    app.status = format!("Cannot check saved sync recovery: {error}");
                }
            }
        } else if app.opening_check_pending {
            app.start_opening_sync_check();
        }
        app.set_menu_enabled(app.worker.is_none());
        (app, refresh_result)
    }

    fn refresh(&mut self) {
        if let Err(error) = self.try_refresh() {
            self.status = format!("Cannot refresh catalogue: {error}");
            self.dirty = true;
        }
    }

    fn refresh_browser(&mut self, ctx: &egui::Context) {
        // A membership change can remove the focused asset from the current filter.
        let focused_asset = self
            .asset_menu
            .as_ref()
            .filter(|target| target.keyboard && ctx.memory(|m| m.has_focus(target.widget)))
            .and_then(|target| {
                self.assets
                    .iter()
                    .position(|a| asset_widget_id(&a.uid) == target.widget)
                    .map(|index| (index, target.widget))
            });
        self.refresh();
        if let Some((index, old_widget)) = focused_asset {
            if !self
                .assets
                .iter()
                .any(|a| asset_widget_id(&a.uid) == old_widget)
            {
                let next = self
                    .assets
                    .get(index)
                    .or_else(|| self.assets.last())
                    .map_or_else(search_control::field_id, |a| asset_widget_id(&a.uid));
                ctx.memory_mut(|m| m.request_focus(next));
            }
        }
    }

    // Capture the displayed rows. A second local client may already have
    // reused a selected numeric ID since the sidebar was populated.
    fn selected_collection_uids(&self) -> Option<Vec<String>> {
        let FolderSelection::Collections(ids) = &self.folder_sel else {
            return None;
        };
        let displayed: HashMap<_, _> = self.collections.iter().map(|c| (c.id, &c.uid)).collect();
        Some(
            ids.iter()
                .filter_map(|id| displayed.get(id).copied().cloned())
                .collect(),
        )
    }

    fn same_folder(&self, id: i64, folders: &[Folder], sources: &[Source]) -> bool {
        let (Some(old), Some(new)) = (
            self.folders.iter().find(|folder| folder.id == id),
            folders.iter().find(|folder| folder.id == id),
        ) else {
            return false;
        };
        let Some(source_id) = old.source_id else {
            // Legacy folders only have a name and parent.
            return old == new;
        };
        // A source label can change without changing the root it represents.
        let previous = self.sources.iter().find(|source| source.id == source_id);
        let current = sources.iter().find(|source| source.id == source_id);
        old.source_id == new.source_id
            && old.path == new.path
            && old.parent_id == new.parent_id
            && matches!((previous, current), (Some(a), Some(b)) if a.identity == b.identity)
    }

    fn refreshed_scope(
        &self,
        collections: &[Collection],
        folders: &[Folder],
        sources: &[Source],
    ) -> FolderSelection {
        let Some(uids) = self
            .pending_collection_selection
            .clone()
            .or_else(|| self.selected_collection_uids())
        else {
            if let FolderSelection::Folder(id) = self.folder_sel {
                if !self.same_folder(id, folders, sources) {
                    return FolderSelection::All;
                }
            }
            return self.folder_sel.clone();
        };
        // Keep selection order when a rename changes the sidebar sort order.
        let current: HashMap<_, _> = collections.iter().map(|c| (&c.uid, c.id)).collect();
        let ids: Vec<_> = uids
            .iter()
            .filter_map(|uid| current.get(uid).copied())
            .collect();
        if ids.is_empty() {
            FolderSelection::All
        } else {
            FolderSelection::Collections(ids)
        }
    }

    fn submit_search(&mut self) {
        let search = self.search.trim();
        self.submitted_search = (!search.is_empty()).then(|| search.to_owned());
        self.queue_semantic_search();
    }

    fn try_refresh(&mut self) -> icatalog_engine::Result<()> {
        self.apply_media_protection();
        let replica = self.ctx.catalog().is_replica()?;
        match self.ctx.media_operation_pending() {
            Ok(pending) => self.media_operation_pending = pending,
            Err(error) => {
                self.media_operation_pending = true;
                self.status = format!("Cannot inspect pending file operation: {error}");
            }
        }
        let folder_generation = self.ctx.catalog().catalogue()?.map(|row| row.generation);
        let cache_matches_edit = self.edit_generations.take().is_some_and(|generations| {
            self.folder_generation == generations.before && folder_generation == generations.after
        });
        if !cache_matches_edit {
            self.validate_thumbnail_cache()?;
        }
        // Resolve displayed folders and Collection UIDs and read their members in one
        // snapshot. Another client can delete and reuse an ID between reads.
        let snapshot = self
            .ctx
            .catalog()
            .connection()
            .unchecked_transaction()
            .map_err(icatalog_catalog::CatalogError::from)?;
        let folders = self.ctx.catalog().all_folders()?;
        let sources = self.ctx.catalog().all_sources()?;
        // The manual conversion confirmation must describe the exact set
        // of matches we counted, even if another client edits an asset.
        let collection_generation = self.ctx.catalog().generation()?;
        let collections = self.ctx.catalog().all_collections()?;
        let collection_counts = self
            .ctx
            .catalog()
            .collection_asset_counts()?
            .into_iter()
            .collect();
        let scope = self.refreshed_scope(&collections, &folders, &sources);
        let source_ids = match &scope {
            FolderSelection::Device(device) => Some(
                sources
                    .iter()
                    .filter(|s| &s.device().0 == device)
                    .map(|s| s.id)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        };
        let mut q = AssetQuery {
            collection_ids: match &scope {
                FolderSelection::Collections(ids) => Some(ids.clone()),
                _ => None,
            },
            folder_id: match &scope {
                FolderSelection::Folder(fid) => Some(*fid),
                _ => None,
            },
            folder_recursive: true,
            folder_id_null: match &scope {
                FolderSelection::Unassigned => Some(true),
                _ => None,
            },
            source_ids,
            text_like: self.submitted_search.clone(),
            ..Default::default()
        };
        let display_scores = self.semantic.apply(
            self.ctx.catalog(),
            &mut q,
            self.appearance.image_search().minimum(),
        );
        const PAGE_SIZE: i64 = 512;
        let scope_changed = self.asset_filter.as_ref() != Some(&q);
        let page = if !scope_changed { self.asset_page } else { 0 };
        let mut result =
            self.ctx
                .catalog()
                .query_assets_page(&q, page.saturating_mul(PAGE_SIZE), PAGE_SIZE)?;
        let last_page = result.total.saturating_sub(1) / PAGE_SIZE;
        let page = page.min(last_page);
        if page != self.asset_page && result.assets.is_empty() {
            result = self.ctx.catalog().query_assets_page(
                &q,
                page.saturating_mul(PAGE_SIZE),
                PAGE_SIZE,
            )?;
        }
        snapshot
            .commit()
            .map_err(icatalog_catalog::CatalogError::from)?;
        self.pending_collection_selection = None;
        if scope != self.folder_sel {
            self.pending_collection_toggle = None;
        }
        self.folder_sel = scope;
        // Ctrl-click can leave the range anchor outside the selected set.
        self.collection_anchor = self.collection_anchor.filter(|id| {
            matches!(self.folder_sel, FolderSelection::Collections(_))
                && self
                    .collections
                    .iter()
                    .find(|c| c.id == *id)
                    .is_some_and(|old| {
                        collections
                            .iter()
                            .any(|new| new.id == old.id && new.uid == old.uid)
                    })
        });
        let selected = self
            .pending_asset_selection
            .take()
            .unwrap_or_else(|| self.selection.capture_uids(&self.assets));
        let previous_media: HashMap<_, _> = self
            .assets
            .iter()
            .map(|asset| (asset.id, (&asset.uid, &asset.content_hash)))
            .collect();
        let unchanged: HashSet<i64> = result
            .assets
            .iter()
            .filter(|asset| {
                previous_media.get(&asset.id) == Some(&(&asset.uid, &asset.content_hash))
            })
            .map(|asset| asset.id)
            .collect();
        if self
            .assets
            .iter()
            .any(|asset| !unchanged.contains(&asset.id))
        {
            // Pending decodes are keyed by row ID and may belong to replaced assets.
            self.attempted_thumbnails
                .retain(|id| unchanged.contains(id));
            self.thumbnail_tokens.retain(|id, _| unchanged.contains(id));
            self.thumbnail_signatures
                .retain(|id, _| unchanged.contains(id));
        }
        if self.folder_generation != folder_generation
            || self.detail_for.is_some_and(|id| !unchanged.contains(&id))
        {
            self.detail_for = None;
        }
        self.folder_generation = folder_generation;
        self.folders = folders;
        self.sources = sources;
        self.collections = collections;
        self.collection_counts = collection_counts;
        self.collection_generation = collection_generation;
        self.assets = result.assets;
        self.stale_assets = false;
        self.asset_labels = result.labels;
        self.asset_total = result.total;
        if scope_changed || page != self.loaded_asset_page {
            self.reset_asset_scroll = true;
        }
        self.asset_page = page;
        self.loaded_asset_page = page;
        self.semantic.displayed = display_scores;
        self.semantic.displayed.description_matches = result.description_matches;
        self.asset_filter = Some(q);
        self.replica = replica;
        self.set_menu_enabled(
            self.worker.is_none()
                && self.settings_dialog.is_none()
                && self.create_collection.is_none()
                && self.delete_collection.is_none()
                && self.sync_dialog.is_none(),
        );
        self.list_metadata.clear();
        self.multi_detail_for = None;
        self.multi_annotation = None;
        self.selection.restore_uids(selected, &self.assets);
        self.selection_membership_for = None;
        self.selection_membership_loaded = false;
        self.marquee = None;
        // keep cached textures only for assets that are still in view
        self.textures.retain(|k, _| unchanged.contains(k));
        Ok(())
    }

    fn validate_thumbnail_cache(&mut self) -> icatalog_engine::Result<()> {
        let ids: Vec<i64> = self.thumbnail_signatures.keys().copied().collect();
        let connection = self.ctx.catalog().connection();
        connection
            .execute_batch("BEGIN DEFERRED")
            .map_err(icatalog_catalog::CatalogError::from)?;
        let checked = ids
            .iter()
            .map(|id| {
                let request = Self::thumbnail_request_checked(self.ctx.catalog(), *id)?;
                Ok((
                    *id,
                    request.map(|(bytes, orientation)| {
                        (icatalog_media::content_hash(&bytes), orientation)
                    }),
                ))
            })
            .collect::<icatalog_engine::Result<Vec<_>>>();
        let finished = connection.execute_batch(if checked.is_ok() {
            "COMMIT"
        } else {
            "ROLLBACK"
        });
        if let Err(error) = finished {
            if !connection.is_autocommit() {
                let _ = connection.execute_batch("ROLLBACK");
            }
            return Err(icatalog_catalog::CatalogError::from(error).into());
        }
        for (id, signature) in checked? {
            if self.thumbnail_signatures.get(&id) != Some(&signature) {
                self.thumbnail_signatures.remove(&id);
                self.thumbnail_tokens.remove(&id);
                self.attempted_thumbnails.remove(&id);
                self.textures.remove(&id);
            }
        }
        Ok(())
    }

    fn run_action(&mut self, action: Action) {
        match action {
            Action::Import(dir) => match import_params(&dir) {
                Ok(params) => self.run_command("import", &params),
                Err(message) => self.status = message.into(),
            },
            Action::Update => self.run_command("update", &Params::new()),
        }
    }

    fn media_protected(&self) -> bool {
        self.protect_launch || self.appearance.protect_originals()
    }

    fn apply_media_protection(&mut self) {
        self.ctx.set_media_read_only(self.media_protected());
    }

    fn start_worker(
        &self,
        path: PathBuf,
        id: &str,
        params: Params,
    ) -> std::io::Result<worker::Worker> {
        worker::Worker::start_with_media_protection(
            path,
            id.into(),
            params,
            self.media_protected(),
            self.ctx.opened_catalogue_identity(),
        )
    }

    fn run_command(&mut self, id: &str, params: &Params) {
        if self.worker.is_some()
            || self.preview.is_fetching()
            || self.preview_removal.is_some()
            || self.pickers.pending()
            || self.source_dialog.is_some()
            || self.folder_dialog.is_some()
        {
            return;
        }
        if matches!(id, "sync" | "sync-resolve") {
            if self.ctx.is_read_only() {
                self.status = "This recovery backup is read-only.".into();
                return;
            }
        } else if !self.can_edit_catalogue() {
            self.status = match self.catalogue_access_state() {
                CatalogueAccessState::ResolutionRequired => {
                    "Resolve saved sync conflicts before editing.".into()
                }
                CatalogueAccessState::CheckFailed => {
                    "The sync check failed; this catalogue remains read-only.".into()
                }
                _ => {
                    "This catalogue is open read-only. Sync with the server before editing.".into()
                }
            };
            return;
        }
        let mut params = params.clone();
        let membership =
            id == "collection" && matches!(params.get("action"), Some("add" | "remove"));
        if id == "edit" || membership {
            let raw = if membership {
                params.get("assets").or_else(|| params.get("asset"))
            } else {
                params.get("assets").or_else(|| params.get("id"))
            };
            let ids = raw.and_then(|raw| {
                raw.split(',')
                    .map(|value| value.trim().parse::<i64>().ok())
                    .collect::<Option<Vec<_>>>()
            });
            let selected = ids.and_then(|ids| selected_asset_uids(&self.assets, &ids));
            let Some(selected) = selected else {
                self.status = "Selected assets changed; select them again.".into();
                return;
            };
            let Ok(uids) = serde_json::to_string(&selected) else {
                self.status = "Cannot encode selected assets.".into();
                return;
            };
            if params.get("asset-uids").is_none() {
                params.set("asset-uids", uids);
            }
            if membership {
                let collection = params.get_i64("id").ok().flatten().and_then(|id| {
                    self.collections
                        .iter()
                        .find(|collection| collection.id == id)
                });
                let Some(collection) = collection else {
                    self.status = "Selected collection changed; select it again.".into();
                    return;
                };
                params.set("expected-uid", collection.uid.clone());
            }
        }
        let keyword = (id == "edit"
            && params.get("keyword-exact") == Some(self.keyword_input.trim())
            && !self.keyword_input.is_empty())
        .then(|| self.keyword_input.clone());
        let generating = id == "previews" && params.get("action") == Some("generate");
        match self.start_worker(self.path.clone(), id, params) {
            Ok(worker) => {
                self.worker = Some(worker);
                self.pending_keyword = keyword;
                self.scan_command = match id {
                    "import" => Some("import"),
                    "update" => Some("update"),
                    "describe" => Some("describe"),
                    "semantic" => Some("semantic"),
                    "previews" if generating => Some("previews"),
                    _ => None,
                };
                if self.scan_command.is_some() {
                    self.scan_result_visible = false;
                }
                self.scan_progress = None;
                self.scan_cancel_requested = false;
                self.selection_membership_for = None;
                self.selection_membership_loaded = false;
                self.set_menu_enabled(false);
                self.status = if id == "describe" {
                    "Preparing descriptions…".into()
                } else if id == "semantic" {
                    "Preparing SigLIP 2…".into()
                } else if generating {
                    String::new()
                } else {
                    format!("Running {id}…")
                };
            }
            Err(error) => self.status = format!("Cannot start {id}: {error}"),
        }
    }

    fn catalogue_access_state(&self) -> CatalogueAccessState {
        if self.ctx.is_read_only() || self.backup_return_path.is_some() {
            CatalogueAccessState::BackupReadOnly
        } else if self.opening_check || self.opening_recovery {
            CatalogueAccessState::Checking
        } else if self.sync_job.is_some() || self.recovering_snapshot {
            CatalogueAccessState::Syncing
        } else if self.recovery_pending {
            match self.recovery_phase.as_deref() {
                Some("snapshot_ready" | "retry" | "applying" | "applied") => {
                    CatalogueAccessState::RecoveryRequired
                }
                _ => CatalogueAccessState::CheckFailed,
            }
        } else if !self.recovery_conflicts.is_empty() {
            CatalogueAccessState::ResolutionRequired
        } else if self.catalogue_error.is_some()
            || self.sync_latch_error.is_some()
            || self.sync_check_error.is_some()
            || self.recovery_error.is_some()
        {
            CatalogueAccessState::CheckFailed
        } else if self.sync_read_only {
            CatalogueAccessState::SyncRequired
        } else if self.offline_editable {
            CatalogueAccessState::OfflineEditable
        } else {
            CatalogueAccessState::Editable
        }
    }

    fn can_edit_catalogue(&self) -> bool {
        matches!(
            self.catalogue_access_state(),
            CatalogueAccessState::Editable | CatalogueAccessState::OfflineEditable
        )
    }

    fn can_edit(&self) -> bool {
        self.can_edit_catalogue()
            && !self.pickers.pending()
            && self.worker.is_none()
            && self.settings_dialog.is_none()
            && self.create_collection.is_none()
            && self.delete_collection.is_none()
            && self.preview_removal.is_none()
            && self.source_dialog.is_none()
            && self.folder_dialog.is_none()
            && !self.preview.is_open()
    }

    fn can_open_preview(&self) -> bool {
        !self.pickers.pending()
            && self.worker.is_none()
            && self.settings_dialog.is_none()
            && self.create_collection.is_none()
            && self.delete_collection.is_none()
            && self.preview_removal.is_none()
            && self.source_dialog.is_none()
            && self.folder_dialog.is_none()
            && self.sync_dialog.is_none()
            && self.conflict_dialog.is_none()
            && self.sync_decision.is_none()
            && self.catalogue_error.is_none()
            && !self.preview.is_open()
            && !self.preview.is_loading()
    }

    fn preview_shortcut(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|input| {
            input.events.iter().any(|event| {
                matches!(event, egui::Event::Key {
                    key: egui::Key::Space,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if modifiers.is_none())
            })
        });
        if !pressed
            || !self.can_open_preview()
            || ctx.text_edit_focused()
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        // A focused control owns Space. Pointer selection can leave focus empty.
        let target = match ctx.memory(|memory| memory.focused()) {
            Some(widget) => self
                .assets
                .iter()
                .find(|asset| asset_widget_id(&asset.uid) == widget)
                .map(|asset| asset.id),
            None => self.selection.primary,
        };
        let Some(id) = target else { return };
        if self.selection.ids.len() > 1 {
            // Keep the browser selection intact, including its primary and range anchor.
            let start = if self.selection.ids.contains(&id) {
                id
            } else if let Some(primary) = self.selection.primary {
                primary
            } else {
                return;
            };
            let targets = self
                .assets
                .iter()
                .filter(|asset| self.selection.ids.contains(&asset.id))
                .map(preview::Target::from)
                .collect();
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Space));
            self.open_preview_targets(start, targets);
            return;
        }
        match self.ctx.catalog().preview(id) {
            Ok(Some(_)) => {
                ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Space));
                self.selection.focus(id);
                self.open_preview(id);
            }
            Ok(None) => {}
            Err(error) => self.status = format!("Cannot inspect preview storage: {error}"),
        }
    }

    fn open_preview(&mut self, id: i64) {
        if let Some(asset) = self.assets.iter().find(|asset| asset.id == id) {
            self.open_preview_targets(id, vec![preview::Target::from(asset)]);
        }
    }

    fn open_preview_targets(&mut self, id: i64, targets: Vec<preview::Target>) {
        if !self.can_open_preview() {
            return;
        }
        let Some((index, target)) = targets.iter().enumerate().find(|(_, t)| t.id == id) else {
            return;
        };
        self.pending_collection_toggle = None;
        let source = self.preview_fetch_source(id, &target.uid);
        self.preview.start(
            &self.path,
            self.ctx.opened_catalogue_identity(),
            targets,
            index,
            source,
        );
    }

    fn open_original(
        &mut self,
        id: i64,
        uid: String,
        target: OriginalTarget,
        egui_ctx: egui::Context,
    ) {
        let asset = OriginalAsset {
            id,
            uid,
            expected_file: self.ctx.opened_catalogue_identity(),
        };
        self.launch_original(asset, target, egui_ctx);
    }

    fn launch_original(
        &mut self,
        asset: OriginalAsset,
        target: OriginalTarget,
        egui_ctx: egui::Context,
    ) {
        if !self.can_open_preview() || self.original_open.is_some() {
            return;
        }
        if let Err(error) = worker::check_opened_file(&self.ctx, asset.expected_file) {
            self.status = error.to_string();
            return;
        }
        let catalogue = self.path.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.original_open = Some(rx);
        self.status = if matches!(target, OriginalTarget::Reveal) {
            "Locating original…".into()
        } else {
            "Opening original…".into()
        };
        let worker = std::thread::Builder::new()
            .name("original-file".into())
            .spawn(move || {
                let result = (|| -> Result<OriginalResult, String> {
                    let mut ctx = Context::open_read_only(&catalogue).map_err(|e| e.to_string())?;
                    worker::check_opened_file(&ctx, asset.expected_file)
                        .map_err(|e| e.to_string())?;
                    let mut params = Params::new();
                    params
                        .set("id", asset.id.to_string())
                        .set("uid", &asset.uid);
                    let outcome = dispatch_guarded(&mut ctx, "original", &params)
                        .map_err(|e| e.to_string())?;
                    let icatalog_engine::Outcome::Text(path) = outcome else {
                        return Err("Unexpected original file response".into());
                    };
                    let path = std::path::Path::new(&path);
                    match target {
                        OriginalTarget::Reveal => {
                            return applications::reveal(path)
                                .map(|message| OriginalResult::Status(message.into()));
                        }
                        OriginalTarget::Default => open::that_detached(path).map_err(|e| {
                            format!("Cannot open original in its default application: {e}")
                        })?,
                        OriginalTarget::Application(app) => applications::launch(&app, path)?,
                        OriginalTarget::Other => {
                            if !applications::system_chooser(path) {
                                return Ok(OriginalResult::ChooseApplication(
                                    asset,
                                    catalogue.clone(),
                                ));
                            }
                        }
                    }
                    Ok(OriginalResult::Status(
                        "Requested opening the original file.".into(),
                    ))
                })();
                let message = result.unwrap_or_else(OriginalResult::Status);
                let _ = tx.send(message);
                egui_ctx.request_repaint();
            });
        if let Err(error) = worker {
            self.original_open = None;
            self.status = format!("Cannot start original file action: {error}");
        }
    }

    fn preview_fetch_source(&mut self, id: i64, uid: &str) -> Option<preview::FetchSource> {
        if !self.replica
            || !self
                .assets
                .iter()
                .any(|asset| asset.id == id && asset.uid == uid)
        {
            return None;
        }
        let reference = match self.read_displayed(&[id], |catalog| {
            Ok((catalog.preview_mode()?, catalog.preview(id)?))
        }) {
            Ok((mode, Some(reference))) if mode == "external" => reference,
            Err(error) => {
                self.status = format!("Cannot inspect preview storage: {error}");
                return None;
            }
            _ => return None,
        };
        let url = self.sync_url.trim().to_owned();
        let disabled_reason = if !self.can_edit_catalogue() {
            Some("Preview fetching is unavailable while this catalogue is read-only or awaiting sync recovery. Cached previews remain viewable.".into())
        } else if url.is_empty() {
            Some("Set the server address in Settings before fetching previews.".into())
        } else {
            None
        };
        let remembered = self.sync_preferences.url == url;
        Some(preview::FetchSource {
            path: self.path.clone(),
            hash: reference.hash,
            url,
            token_file: remembered
                .then(|| {
                    self.sync_preferences
                        .token_file
                        .as_deref()
                        .map(PathBuf::from)
                })
                .flatten(),
            ca_file: remembered
                .then(|| self.sync_preferences.ca_file.as_deref().map(PathBuf::from))
                .flatten(),
            disabled_reason,
        })
    }

    fn set_read_only(&mut self, enabled: bool) {
        if !enabled {
            if self.sync_check_error.is_some() || self.recovery_error.is_some() {
                self.status =
                    "Sync status or recovery could not be verified; editing stays disabled.".into();
                self.sync_read_only = true;
                return;
            }
            match self.ctx.sync_required() {
                Ok(false) => {}
                Ok(true) => {
                    self.status = "Sync with the server before editing this catalogue.".into();
                    return;
                }
                Err(error) => {
                    self.sync_latch_error = Some(error.to_string());
                    self.sync_read_only = true;
                    self.status =
                        format!("Cannot verify sync requirement: {error}; editing stays disabled.");
                    return;
                }
            }
        }
        self.sync_read_only = enabled;
        if enabled {
            self.offline_editable = false;
        }
        self.set_menu_enabled(self.worker.is_none());
    }

    fn refresh_sync_latch(&mut self) {
        match self.ctx.sync_required() {
            Ok(true) => self.sync_read_only = true,
            Ok(false) => {
                self.sync_latch_error = None;
                if self.sync_check_error.is_none() && self.recovery_error.is_none() {
                    self.sync_read_only = false;
                }
            }
            Err(error) => {
                self.sync_read_only = true;
                self.sync_latch_error = Some(error.to_string());
                self.status =
                    format!("Cannot verify sync requirement: {error}; catalogue opened read-only.");
            }
        }
    }

    fn start_opening_sync_check(&mut self) {
        self.sync_check_error = None;
        self.offline_editable = false;
        let mut params = Params::new();
        params.set("url", self.sync_url.clone());
        if let Some(path) = &self.sync_preferences.token_file {
            params.set("token-file", path);
        }
        if let Some(path) = &self.sync_preferences.ca_file {
            params.set("ca-file", path);
        }
        match self.start_worker(self.path.clone(), "sync-check", params) {
            Ok(worker) => {
                self.worker = Some(worker);
                self.opening_check = true;
                self.opening_check_pending = false;
                self.status = "Checking for server changes…".into();
            }
            Err(error) => {
                self.opening_check_pending = false;
                self.sync_read_only = true;
                self.sync_check_error = Some(error.to_string());
                self.status = format!("Cannot start opening sync check: {error}");
            }
        }
    }

    fn show_conflict_resolution(&mut self) {
        if (self.recovery_conflicts.is_empty()
            && self.recovery_phase.as_deref() != Some("applying"))
            || self.conflict_dialog.is_some()
            || self.worker.is_some()
        {
            return;
        }
        let reload_page = self.recovery_phase.as_deref() != Some("applying");
        if reload_page {
            // Reopening starts a fresh review, including choices saved elsewhere.
            self.recovery_session_id = None;
        }
        let page = self.recovery_page;
        self.conflict_dialog = Some(sync_ui::ConflictDialog {
            conflicts: if reload_page {
                Vec::new()
            } else {
                self.recovery_conflicts.clone()
            },
            session_id: self.recovery_session_id.clone(),
            total_conflicts: self
                .recovery_total_conflicts
                .max(self.recovery_conflicts.len()),
            page: self.recovery_page,
            page_size: self.recovery_page_size,
            selected_conflict: 0,
            all_choices_made: !reload_page && self.recovery_all_choices_made,
            recovery_backup: self.recovery_backup.clone(),
            url: self.sync_url.clone(),
            error: None,
            token_file: self
                .sync_preferences
                .token_file
                .as_deref()
                .map(PathBuf::from),
            ca_file: self.sync_preferences.ca_file.as_deref().map(PathBuf::from),
            remember_security_files: self.sync_preferences.remember_security_files,
        });
        if reload_page {
            self.start_conflict_page(page);
        }
    }

    fn open_recovery_backup(&mut self, backup: PathBuf) {
        if self.worker.is_some() {
            return;
        }
        match Context::open_read_only(&backup) {
            Ok(ctx) => {
                self.backup_return_path = Some(self.path.clone());
                self.path = backup;
                self.ctx = ctx;
                self.apply_media_protection();
                self.textures.clear();
                self.attempted_thumbnails.clear();
                self.thumbnail_signatures.clear();
                self.thumbnail_tokens.clear();
                self.thumbnail_loader.invalidate();
                self.sync_read_only = true;
                self.sync_latch_error = None;
                self.sync_check_error = None;
                self.recovery_error = None;
                self.conflict_dialog = None;
                self.folder_sel = FolderSelection::All;
                self.selection = Default::default();
                self.collection_anchor = None;
                self.search.clear();
                self.submit_search();
                self.status = "Opened recovery backup in read-only mode.".into();
                self.set_menu_enabled(true);
            }
            Err(error) => self.status = format!("Cannot open recovery backup: {error}"),
        }
    }

    fn return_from_recovery_backup(&mut self) {
        let Some(path) = self.backup_return_path.take() else {
            return;
        };
        match worker::open_initialized_existing(&path) {
            Ok(ctx) => {
                self.path = path;
                self.ctx = ctx;
                self.apply_media_protection();
                self.textures.clear();
                self.attempted_thumbnails.clear();
                self.thumbnail_signatures.clear();
                self.thumbnail_tokens.clear();
                self.thumbnail_loader.invalidate();
                self.sync_read_only = false;
                self.sync_latch_error = None;
                self.sync_check_error = None;
                self.recovery_error = None;
                self.refresh_sync_latch();
                self.dirty = true;
                self.status = "Returned to the current catalogue.".into();
                self.queue_semantic_search();
                self.set_menu_enabled(true);
            }
            Err(error) => {
                self.backup_return_path = Some(path);
                self.status = format!("Cannot return to current catalogue: {error}");
            }
        }
    }

    fn set_menu_enabled(&self, enabled: bool) {
        let enabled = enabled
            && self.preview_removal.is_none()
            && !self.pickers.pending()
            && self.settings_dialog.is_none()
            && self.source_dialog.is_none()
            && self.folder_dialog.is_none();
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.menu {
            menu.last_scan
                .set_enabled(enabled && self.last_scan_result.is_some());
            menu.settings.set_enabled(self.can_open_settings());
            menu.new.set_enabled(enabled && self.can_switch_catalogue());
            menu.open
                .set_enabled(enabled && self.can_switch_catalogue());
            menu.close.set_enabled(
                enabled && self.can_close_catalogue() && self.catalogue_error.is_none(),
            );
            menu.import
                .set_enabled(enabled && !self.replica && self.can_edit_catalogue());
            menu.update
                .set_enabled(enabled && !self.replica && self.can_edit_catalogue());
            menu.describe.set_enabled(enabled && self.can_describe());
            menu.index_images
                .set_enabled(enabled && self.can_describe());
            let previews_enabled = enabled && self.can_manage_previews();
            menu.generate_previews.set_enabled(previews_enabled);
            menu.remove_previews.set_enabled(previews_enabled);
            menu.connect
                .set_enabled(enabled && self.catalogue_error.is_none() && !self.ctx.is_read_only());
            menu.sync
                .set_enabled(enabled && self.catalogue_error.is_none() && !self.ctx.is_read_only());
        }
        #[cfg(not(target_os = "macos"))]
        let _ = enabled;
    }

    fn record_recent(&mut self) {
        if let Err(error) = self.recent.record(&self.path) {
            if !self.status.is_empty() {
                self.status.push(' ');
            }
            self.status
                .push_str(&format!("Cannot save recent catalogues: {error}"));
        }
    }

    fn close_allowed(&mut self) -> bool {
        if self.pickers.pending() {
            self.status =
                "Finish choosing a file or cancel the native dialog before closing.".into();
            false
        } else if self.worker.is_some() || self.preview.is_fetching() {
            self.status = "A command is running; wait for it to finish before closing.".into();
            false
        } else {
            true
        }
    }

    #[cfg(target_os = "macos")]
    fn handle_mac_events(&mut self, egui_ctx: &egui::Context) {
        let Some(inbox) = &self.mac_events else {
            return;
        };
        for event in inbox.drain() {
            match event {
                fmv_macos_events::Event::Open(paths) => {
                    let count = paths.len();
                    if let Some(path) = paths.into_iter().last() {
                        self.open_finder_catalogue(path);
                        if count > 1 {
                            self.status.push_str(&format!(
                                " Finder sent {count} catalogues; only the last was opened."
                            ));
                        }
                    }
                }
                fmv_macos_events::Event::Quit => {
                    if self.close_allowed() {
                        egui_ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }
    }

    fn can_switch_catalogue(&self) -> bool {
        self.can_close_catalogue() && self.catalogue_error.is_none()
    }

    fn can_close_catalogue(&self) -> bool {
        !(self.pickers.pending()
            || self.worker.is_some()
            || self.sync_job.is_some()
            || self.recovering_snapshot
            || self.settings_dialog.is_some()
            || self.create_collection.is_some()
            || self.delete_collection.is_some()
            || self.preview_removal.is_some()
            || self.source_dialog.is_some()
            || self.folder_dialog.is_some()
            || self.sync_dialog.is_some()
            || (self.conflict_dialog.is_some() && self.catalogue_error.is_none())
            || self.original_open.is_some()
            || self.preview.is_open()
            || self.preview.is_loading()
            || !self.keyword_input.is_empty())
    }

    fn request_close_catalogue(&mut self) {
        if self.can_close_catalogue() {
            self.close_catalogue_requested = true;
        } else {
            self.status = "Finish the current command or draft, then close the catalogue.".into();
        }
    }

    #[cfg(target_os = "macos")]
    fn open_finder_catalogue(&mut self, path: PathBuf) {
        self.open_selected_catalogue(path, true, false);
    }

    fn open_selected_catalogue(&mut self, path: PathBuf, finder: bool, create: bool) {
        if !self.can_switch_catalogue() {
            self.status = "Finish the current command or draft, then open the catalogue.".into();
            return;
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
                    if finder { "Finder " } else { "" }
                );
                return;
            }
        };
        let (_, empty_receiver) = std::sync::mpsc::channel();
        let (mut next, refresh_result) =
            App::with_menu_and_refresh_result(ctx, path, None, empty_receiver);
        if let Err(error) = refresh_result {
            self.status = format!(
                "Cannot open {}catalogue: {error}",
                if finder { "Finder " } else { "" }
            );
            return;
        }
        next.workspace = std::mem::take(&mut self.workspace);
        next.appearance = std::mem::take(&mut self.appearance);
        next.description_model = self.description_model;
        next.semantic_enabled = self.semantic_enabled;
        next.protect_launch = self.protect_launch;
        next.apply_media_protection();
        next.applications = std::mem::take(&mut self.applications);
        next.recent = std::mem::take(&mut self.recent);
        next.update_check = std::mem::take(&mut self.update_check);
        next.menu = self.menu.take();
        let (_, empty_receiver) = std::sync::mpsc::channel();
        next.menu_events = std::mem::replace(&mut self.menu_events, empty_receiver);
        #[cfg(target_os = "macos")]
        let inbox = self.mac_events.take();
        *self = next;
        #[cfg(target_os = "macos")]
        {
            self.mac_events = inbox;
        }
        self.set_menu_enabled(true);
        if self.status.is_empty() {
            self.status = if create {
                "Created catalogue."
            } else if finder {
                "Opened catalogue from Finder."
            } else {
                "Opened catalogue."
            }
            .into();
        }
        self.record_recent();
    }

    fn poll_worker(&mut self) {
        if let Some(progress) = self
            .worker
            .as_ref()
            .and_then(worker::Worker::take_latest_scan_progress)
        {
            self.scan_progress = Some(progress);
        }
        if let Some(progress) = self
            .worker
            .as_ref()
            .and_then(worker::Worker::take_latest_progress)
        {
            self.sync_progress = Some(progress);
        }
        let Some(worker) = self.worker.as_mut() else {
            return;
        };
        let Some(result) = worker.poll() else {
            return;
        };
        let annotation_edit = worker.annotation_edit;
        let removing_previews = worker.removing_previews;
        self.edit_generations = worker.edit_generations();
        self.worker = None;
        if self.semantic.running {
            self.finish_semantic_search(result);
            return;
        }
        if let Some(draft) = self.pending_keyword.take() {
            if result.is_ok() && self.keyword_input == draft {
                self.keyword_input.clear();
            }
        }
        self.scan_progress = None;
        self.scan_cancel_requested = false;
        if self
            .source_dialog
            .as_ref()
            .is_some_and(source_ui::Dialog::pending)
        {
            self.finish_source_command(result);
            return;
        }
        if self
            .folder_dialog
            .as_ref()
            .is_some_and(folder_ui::Dialog::pending)
        {
            self.finish_folder_operation(result);
            return;
        }
        if self.opening_recovery {
            self.opening_recovery = false;
            self.finish_local_recovery(result);
            if self.opening_check_pending && !self.recovery_pending && self.recovery_error.is_none()
            {
                self.start_opening_sync_check();
            }
            return;
        }
        if self.recovering_snapshot {
            self.recovering_snapshot = false;
            self.finish_sync_recovery(result);
            return;
        }
        if self.opening_check {
            self.opening_check = false;
            self.finish_opening_check(result);
            return;
        }
        if let Some(page) = self.conflict_page_pending.take() {
            self.finish_conflict_page(page, result);
            return;
        }
        if self.sync_job.is_some() {
            self.finish_sync(result);
            return;
        }
        if let Some((key, field, choice)) = self.conflict_choice_pending.take() {
            match result {
                Ok(icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(
                    resolved,
                ))) => {
                    if let Some(dialog) = &mut self.conflict_dialog {
                        if let Some(conflict) = dialog
                            .conflicts
                            .iter_mut()
                            .find(|conflict| conflict.key == key)
                        {
                            if let Some(value) = conflict
                                .fields
                                .iter_mut()
                                .find(|value| value.field == field)
                            {
                                value.choice = Some(choice);
                            }
                        }
                        dialog.session_id = resolved.session_id.clone();
                        dialog.all_choices_made = resolved.all_choices_made;
                        dialog.error = None;
                    }
                    self.recovery_session_id = resolved.session_id;
                    self.recovery_all_choices_made = resolved.all_choices_made;
                }
                Ok(outcome) => {
                    if let Some(dialog) = &mut self.conflict_dialog {
                        dialog.error = Some(format!(
                            "Unexpected conflict choice result: {}",
                            outcome.render()
                        ));
                    }
                }
                Err(error) => {
                    if let Some(dialog) = &mut self.conflict_dialog {
                        dialog.error = Some(error.to_string());
                    }
                }
            }
            self.set_menu_enabled(self.worker.is_none());
            return;
        }
        if let Some(dialog) = self
            .create_collection
            .as_mut()
            .filter(|dialog| dialog.pending)
        {
            match &result {
                Ok(_) => self.create_collection = None,
                Err(error) => {
                    dialog.pending = false;
                    dialog.error = Some(error.to_string());
                    dialog.focus_name = true;
                }
            }
        }
        if let Some(dialog) = self
            .delete_collection
            .as_mut()
            .filter(|dialog| dialog.pending)
        {
            match &result {
                Ok(_) => {
                    let id = dialog.id;
                    self.delete_collection = None;
                    if let FolderSelection::Collections(ids) = &mut self.folder_sel {
                        ids.retain(|selected| *selected != id);
                        if ids.is_empty() {
                            self.folder_sel = FolderSelection::All;
                        }
                    }
                    self.collection_anchor = None;
                }
                Err(error) => {
                    dialog.pending = false;
                    dialog.error = Some(error.to_string());
                }
            }
        }
        self.set_menu_enabled(self.create_collection.is_none() && self.delete_collection.is_none());
        let finished_scan = self.scan_command.take();
        if finished_scan == Some("semantic") {
            self.queue_semantic_search();
        }
        if finished_scan == Some("previews") || removing_previews {
            // Preserve queued navigation and retry failed refreshes.
            if !self.dirty && self.try_refresh().is_err() {
                self.dirty = true;
            }
            if removing_previews {
                self.status = match result {
                    Ok(outcome) => outcome.render(),
                    Err(error) => format!("Cannot remove previews: {error}"),
                };
                return;
            }
            if self.preview.is_open() {
                self.preview.finish_generation(&self.path, result);
                return;
            }
        }
        if let Some(command) = finished_scan {
            let scan_result = match &result {
                Ok(outcome) => ScanResult::from_outcome(command, outcome),
                Err(error) => ScanResult::from_error(command, error),
            };
            if !self.window_focused {
                let title = scan_result.title.clone();
                let _ = std::thread::Builder::new()
                    .name("scan-notification".into())
                    .spawn(move || {
                        send_scan_notification(&title);
                    });
            }
            self.last_scan_result = Some(scan_result);
            self.scan_result_visible = true;
            self.scan_result_elapsed = 0.0;
            self.set_menu_enabled(true);
        }
        self.status = match result {
            Ok(_) if finished_scan.is_some() => String::new(),
            Err(_) if finished_scan.is_some() => String::new(),
            Ok(outcome) => outcome.render(),
            Err(error) => error.to_string(),
        };
        if finished_scan == Some("previews") {
            return;
        }
        self.dirty = true;
        if !annotation_edit {
            self.textures.clear();
            self.attempted_thumbnails.clear();
            self.thumbnail_signatures.clear();
            self.thumbnail_tokens.clear();
            self.thumbnail_loader.invalidate();
        }
        self.detail_for = None;
        self.multi_detail_for = None;
        self.multi_annotation = None;
    }

    fn finish_local_recovery(
        &mut self,
        result: Result<icatalog_engine::Outcome, icatalog_engine::EngineError>,
    ) {
        match result {
            Ok(icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(resolved))) => {
                self.recovery_error = None;
                self.recovery_conflicts = resolved.conflicts;
                self.recovery_backup = resolved.recovery_backup;
                self.recovery_session_id = resolved.session_id;
                self.recovery_total_conflicts = resolved.total_conflicts;
                self.recovery_page = resolved.page;
                self.recovery_page_size = resolved.page_size.max(1);
                self.recovery_all_choices_made = resolved.all_choices_made;
                self.recovery_phase = resolved.recovery_phase;
                self.recovery_pending = resolved.recovery_pending;
                if self.recovery_pending {
                    self.sync_read_only = true;
                    if !matches!(
                        self.recovery_phase.as_deref(),
                        Some("snapshot_ready" | "retry" | "applying" | "applied")
                    ) {
                        self.recovery_error =
                            Some("Unknown recovery phase; editing remains disabled.".into());
                    }
                    self.status = format!(
                        "Interrupted sync recovery needs attention{}.",
                        self.recovery_phase
                            .as_deref()
                            .map(|phase| format!(" ({phase})"))
                            .unwrap_or_default()
                    );
                    return;
                }
                if !self.recovery_conflicts.is_empty() {
                    self.sync_read_only = true;
                    self.status = "Saved conflicts need resolution before editing.".into();
                }
            }
            Ok(outcome) => {
                self.recovery_pending = false;
                self.recovery_phase = None;
                let error = format!("Unexpected recovery status: {}", outcome.render());
                self.sync_read_only = true;
                self.recovery_error = Some(error.clone());
                self.status = error;
            }
            Err(error) => {
                self.recovery_pending = false;
                self.recovery_phase = None;
                self.sync_read_only = true;
                self.recovery_error = Some(error.to_string());
                self.status = format!("Cannot read saved sync recovery: {error}");
            }
        }
    }

    fn show_scan_result(&mut self, ctx: &egui::Context) {
        let Some(result) = self.last_scan_result.as_ref() else {
            return;
        };
        if !self.scan_result_visible {
            return;
        }
        if self.window_focused && !result.needs_attention {
            self.scan_result_elapsed += ctx.input(|input| input.stable_dt);
            if self.scan_result_elapsed >= 10.0 {
                self.scan_result_visible = false;
                return;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        egui::Area::new(egui::Id::unique("scan_result"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -48.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(370.0);
                    ui.horizontal(|ui| {
                        ui.strong(&result.title);
                        if ui
                            .button("Close")
                            .on_hover_text("Dismiss scan result")
                            .clicked()
                        {
                            self.scan_result_visible = false;
                        }
                    });
                    ui.label(&result.details);
                });
            });
    }

    fn finish_opening_check(
        &mut self,
        result: Result<icatalog_engine::Outcome, icatalog_engine::EngineError>,
    ) {
        self.sync_progress = None;
        match result {
            Ok(icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Check(check))) => {
                self.sync_check_error = None;
                self.recovery_conflicts = check.conflicts.clone();
                self.recovery_backup = check.recovery_backup.clone();
                match &check.status {
                    icatalog_engine::SyncCheckStatus::Untracked => {
                        self.status = "Opening sync check needs a local replica. Use Server → Connect to Server… to create one.".into();
                    }
                    icatalog_engine::SyncCheckStatus::Unreachable(reason) => {
                        self.status =
                            format!("Opening sync check could not reach the server: {reason}");
                        self.refresh_sync_latch();
                        self.offline_editable =
                            !self.sync_read_only && self.sync_latch_error.is_none();
                    }
                    icatalog_engine::SyncCheckStatus::Reachable => {
                        if !check.conflicts.is_empty() {
                            self.set_read_only(true);
                            self.offline_editable = false;
                            self.status = format!(
                                "{} conflict group(s) are saved for resolution.",
                                check.conflicts.len()
                            );
                            return;
                        }
                        let needs_sync = check.replica && check.sync_required;
                        if needs_sync {
                            self.set_read_only(true);
                            self.offline_editable = false;
                            self.sync_decision = Some(check);
                        } else {
                            self.sync_check_error = None;
                            self.offline_editable = false;
                            self.set_read_only(false);
                            self.status = "Catalogue is up to date with the server.".into();
                        }
                    }
                }
            }
            Ok(outcome) => {
                let error = format!("Unexpected opening check result: {}", outcome.render());
                self.sync_read_only = true;
                self.sync_check_error = Some(error.clone());
                self.status = error;
            }
            Err(error) => {
                self.status = format!("Opening sync check failed: {error}");
                self.sync_read_only = true;
                self.sync_check_error = Some(error.to_string());
            }
        }
    }

    /// A Details reload may refresh the same selection or replace it entirely.
    /// Keep the draft only for the exact set of assets it was written for.
    fn bind_keyword_input(&mut self) {
        if !self.keyword_input.is_empty() {
            return;
        }
        self.keyword_for = self
            .assets
            .iter()
            .filter(|asset| self.selection.ids.contains(&asset.id))
            .map(|asset| asset.uid.clone())
            .collect::<HashSet<_>>();
    }

    fn detached_keyword(&self) -> bool {
        !self.keyword_input.is_empty()
            && (self.selection.ids.is_empty()
                || self.selection.ids.len() != self.keyword_for.len()
                || self.assets.iter().any(|asset| {
                    self.selection.ids.contains(&asset.id) && !self.keyword_for.contains(&asset.uid)
                }))
    }

    fn keyword_editor(&mut self, ui: &mut egui::Ui, hint: &'static str) -> Option<String> {
        if self.detached_keyword() {
            ui.label("A keyword draft belongs to your previous selection.");
            return None;
        }
        keyword_entry(ui, &mut self.keyword_input, hint)
    }

    fn show_detached_keyword(&mut self, ui: &mut egui::Ui) {
        if !self.detached_keyword() {
            return;
        }
        self.keyword_recovery(ui, "Unsent keyword for previous selection");
    }

    fn keyword_recovery(&mut self, ui: &mut egui::Ui, label: &str) {
        // Available even when Details is hidden or the catalogue is read-only.
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(label);
            ui.add(
                egui::TextEdit::singleline(&mut self.keyword_input.as_str()).desired_width(150.0),
            )
            .labelled_by(label.id);
            if ui.button("Copy keyword").clicked() {
                ui.ctx().copy_text(self.keyword_input.clone());
            }
            if ui
                .add_enabled(self.worker.is_none(), egui::Button::new("Discard draft"))
                .clicked()
            {
                self.keyword_input.clear();
                self.bind_keyword_input();
            }
        });
    }

    /// Lazy reads must still refer to the assets shown on this page. Check
    /// every UID in the same SQLite snapshot as the data it identifies.
    fn read_displayed<T>(
        &mut self,
        ids: &[i64],
        read: impl FnOnce(&icatalog_catalog::Catalog) -> icatalog_catalog::Result<T>,
    ) -> icatalog_engine::Result<T> {
        let catalog = self.ctx.catalog();
        let snapshot = catalog
            .connection()
            .unchecked_transaction()
            .map_err(icatalog_catalog::CatalogError::from)?;
        for &id in ids {
            let displayed = self.assets.iter().find(|asset| asset.id == id);
            let current = catalog.asset(id)?;
            if !matches!((displayed, current), (Some(a), Some(b)) if a.uid == b.uid && a.content_hash == b.content_hash)
            {
                self.stale_assets = true;
                return Err(icatalog_engine::EngineError::BadParam(
                    "the displayed asset changed. Refreshing the browser.".into(),
                ));
            }
        }
        let data = read(catalog)?;
        snapshot
            .commit()
            .map_err(icatalog_catalog::CatalogError::from)?;
        Ok(data)
    }

    /// Load the selected asset's annotation, keywords and metadata once per selection.
    fn ensure_detail(&mut self) {
        if self.selection.ids.len() > 1 {
            self.detail_for = None;
            if self.multi_detail_for.as_ref() != Some(&self.selection.ids) && self.worker.is_none()
            {
                let ids = self.selection.ordered(&self.assets);
                match self.read_displayed(&ids, |catalog| catalog.annotation_selection(&ids)) {
                    Ok(summary) => {
                        self.multi_annotation = Some(summary);
                        self.multi_detail_for = Some(self.selection.ids.clone());
                        self.bind_keyword_input();
                    }
                    Err(error) => {
                        self.multi_annotation = None;
                        self.multi_detail_for = None;
                        self.status = format!("Cannot load selected annotations: {error}");
                    }
                }
            }
            return;
        }
        self.multi_detail_for = None;
        let Some(id) = self.selection.primary else {
            self.detail_for = None;
            self.description = None;
            self.annotation = None;
            self.keywords.clear();
            self.asset_collections.clear();
            self.meta = None;
            return;
        };
        if self.detail_for == Some(id) {
            return;
        }
        if self.worker.is_some() {
            return;
        }
        let result = self.read_displayed(&[id], |catalog| {
            Ok((
                catalog.annotation(id)?,
                catalog.asset_keywords(id)?,
                catalog.asset_meta(id)?,
                catalog.asset_collection_ids(id)?,
                catalog.description(id)?,
            ))
        });
        self.detail_for = Some(id);
        match result {
            Ok((annotation, keywords, meta, collections, description)) => {
                self.description = description;
                self.annotation = annotation;
                self.keywords = keywords.into_iter().map(|k| k.name).collect();
                self.meta = meta;
                self.asset_collections = collections.into_iter().collect();
            }
            Err(error) => {
                self.annotation = None;
                self.description = None;
                self.keywords.clear();
                self.asset_collections.clear();
                self.meta = None;
                self.status = format!("Cannot load asset details: {error}");
            }
        }
        self.bind_keyword_input();
    }

    fn ensure_selection_collection_membership(&mut self, retry_failed: bool) {
        if self.worker.is_some()
            || self.settings_dialog.is_some()
            || self.create_collection.is_some()
            || (self.selection_membership_for.as_ref() == Some(&self.selection.ids)
                && (self.selection_membership_loaded || !retry_failed))
        {
            return;
        }
        // Cache failed attempts until the menu is explicitly reopened, so a
        // read error does not retry a blocked database on every frame.
        self.selection_membership_for = Some(self.selection.ids.clone());
        self.selection_membership_loaded = false;
        self.selection_collection_members.clear();
        let ids = self.selection.ordered(&self.assets);
        match self.read_displayed(&ids, |catalog| catalog.collection_memberships(&ids)) {
            Ok(memberships) => {
                for (asset_id, collection_id) in memberships {
                    self.selection_collection_members
                        .entry(collection_id)
                        .or_default()
                        .insert(asset_id);
                }
                self.selection_membership_loaded = true;
            }
            Err(error) => {
                self.status = format!("Cannot load collection membership: {error}");
            }
        }
    }

    fn select_collection(&mut self, id: i64, modifiers: egui::Modifiers) {
        let current = match &self.folder_sel {
            FolderSelection::Collections(ids) => ids.clone(),
            _ => Vec::new(),
        };
        let current_set: HashSet<i64> = current.iter().copied().collect();
        let toggle = modifiers.ctrl || modifiers.command;
        let selected = if modifiers.shift {
            let anchor = self.collection_anchor.unwrap_or(id);
            let start = self.collections.iter().position(|c| c.id == anchor);
            let end = self.collections.iter().position(|c| c.id == id);
            let range = match (start, end) {
                (Some(a), Some(b)) => self.collections.get(a.min(b)..=a.max(b)).unwrap_or(&[]),
                _ => &[],
            };
            let ids: Vec<i64> = range.iter().map(|c| c.id).collect();
            let ids = if ids.is_empty() { vec![id] } else { ids };
            if self.collection_anchor.is_none() || start.is_none() {
                self.collection_anchor = Some(id);
            }
            if toggle {
                let range_set: HashSet<i64> = ids.iter().copied().collect();
                self.collections
                    .iter()
                    .filter(|c| current_set.contains(&c.id) || range_set.contains(&c.id))
                    .map(|c| c.id)
                    .collect()
            } else {
                ids
            }
        } else if toggle {
            self.collection_anchor = Some(id);
            self.collections
                .iter()
                .filter(|c| {
                    if c.id == id {
                        !current_set.contains(&id)
                    } else {
                        current_set.contains(&c.id)
                    }
                })
                .map(|c| c.id)
                .collect()
        } else {
            self.collection_anchor = Some(id);
            if current == [id] {
                Vec::new()
            } else {
                vec![id]
            }
        };
        self.folder_sel = if selected.is_empty() {
            self.collection_anchor = None;
            FolderSelection::All
        } else {
            FolderSelection::Collections(selected)
        };
        self.dirty = true;
    }

    fn collections_panel(&mut self, ui: &mut egui::Ui) -> Option<Params> {
        let mut command = None;
        let mut describe = None;
        let mut clicked = None;
        let mut double_clicked = None;
        let mut edit_rules = None;
        let mut convert = None;
        let mut keyboard_menu = self.keyboard_collection_menu;
        let mut rename = None;
        let mut delete = None;
        let selected_ids: HashSet<i64> = match &self.folder_sel {
            FolderSelection::Collections(ids) => ids.iter().copied().collect(),
            _ => HashSet::new(),
        };
        if ui
            .add_enabled(self.can_edit(), egui::Button::new("New Collection…"))
            .clicked()
        {
            self.create_collection = Some(CreateCollectionDialog {
                focus_name: true,
                ..Default::default()
            });
            self.set_menu_enabled(false);
        }
        egui::ScrollArea::vertical()
            .id_salt("collection_list")
            .auto_shrink([false, false])
            .max_height(ui.available_height())
            .show(ui, |ui| {
                for collection in &self.collections {
                    ui.push_id(&collection.uid, |ui| {
                        let selected = selected_ids.contains(&collection.id);
                        let count = self.collection_counts.get(&collection.id).copied();
                        let row = collection_row(
                            ui,
                            &collection.name,
                            count.unwrap_or(0),
                            selected,
                            collection.rules.is_some(),
                        )
                        .response
                        .on_hover_text(format!(
                            "{} ({} {})",
                            collection.name,
                            if collection.rules.is_some() {
                                "Smart Collection"
                            } else {
                                "Collection"
                            },
                            collection.id
                        ));
                        if row.double_clicked() && self.can_edit() {
                            double_clicked = Some(collection.id);
                            if let Some(rules) = &collection.rules {
                                edit_rules = Some((
                                    collection.clone(),
                                    smart_collection::RuleInputs::from_rules(rules),
                                ));
                            } else {
                                rename = Some(collection.clone());
                            }
                        } else if row.clicked() {
                            clicked = Some((collection.id, ui.input(|input| input.modifiers)));
                        }
                        let keyboard_open = context_menu_requested(ui, &row);
                        if row.secondary_clicked() {
                            keyboard_menu = None;
                        }
                        if keyboard_open {
                            keyboard_menu = Some(row.id);
                            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&row));
                        }
                        let mut popup = egui::Popup::context_menu(&row);
                        if keyboard_menu == Some(row.id) {
                            popup = popup.anchor(&row);
                        }
                        popup.show(|ui| {
                            let enabled = self.can_edit();
                            let rename_button =
                                ui.add_enabled(enabled, egui::Button::new("Rename…"));
                            if keyboard_open {
                                rename_button.request_focus();
                            }
                            if rename_button.clicked() {
                                rename = Some(collection.clone());
                                ui.close();
                            }
                            if let Some(rules) = &collection.rules {
                                if ui
                                    .add_enabled(self.can_edit(), egui::Button::new("Edit Rules…"))
                                    .clicked()
                                {
                                    edit_rules = Some((
                                        collection.clone(),
                                        smart_collection::RuleInputs::from_rules(rules),
                                    ));
                                    ui.close();
                                }
                            }
                            if cfg!(feature = "descriptions")
                                && ui
                                    .add_enabled(
                                        self.can_describe(),
                                        egui::Button::new(descriptions::GENERATE),
                                    )
                                    .on_hover_text(self.description_model.help())
                                    .clicked()
                            {
                                let mut params = Params::new();
                                params
                                    .set("collection", collection.id.to_string())
                                    .set("collection-uid", &collection.uid);
                                describe = Some(params);
                                ui.close();
                            }
                            let to_smart = collection.rules.is_none();
                            let button = if to_smart {
                                "Convert to Smart Collection…"
                            } else {
                                "Convert to Manual Collection…"
                            };
                            let review = collection
                                .revision
                                .zip(self.collection_generation)
                                .zip(count);
                            if ui
                                .add_enabled(enabled && review.is_some(), egui::Button::new(button))
                                .clicked()
                            {
                                if let Some(((revision, generation), count)) = review {
                                    convert = Some(CreateCollectionDialog::for_conversion(
                                        collection, revision, generation, count,
                                    ));
                                }
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    enabled && collection.revision.is_some(),
                                    egui::Button::new("Delete…"),
                                )
                                .clicked()
                            {
                                delete = Some((
                                    collection.id,
                                    collection.revision,
                                    collection.uid.clone(),
                                    collection.name.clone(),
                                ));
                                ui.close();
                            }
                        });
                        if self.can_edit() && collection.rules.is_none() {
                            if row.dnd_hover_payload::<DraggedAsset>().is_some() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
                                ui.painter().rect_stroke(
                                    row.rect.expand(2.0),
                                    3.0,
                                    ui.visuals().selection.stroke,
                                    egui::StrokeKind::Outside,
                                );
                            }
                            if let Some(asset) = row.dnd_release_payload::<DraggedAsset>() {
                                let mut params =
                                    collection_params("add", collection.id, &asset.ids);
                                if let Ok(uids) = serde_json::to_string(&asset.uids) {
                                    params.set("asset-uids", uids);
                                    command = Some(params);
                                }
                            }
                        }
                    });
                }
            });
        if let Some(params) = describe {
            self.describe(params);
        }
        self.keyboard_collection_menu = keyboard_menu;
        if let Some(id) = double_clicked {
            self.pending_collection_toggle = None;
            self.folder_sel = FolderSelection::Collections(vec![id]);
            self.collection_anchor = Some(id);
            self.dirty = true;
        } else if let Some((id, modifiers)) = clicked {
            let selected_collection =
                matches!(&self.folder_sel, FolderSelection::Collections(ids) if ids == &[id]);
            if selected_collection
                && !modifiers.ctrl
                && !modifiers.command
                && !modifiers.shift
                && self.can_edit()
            {
                let delay = ui.ctx().options(|o| o.input_options.max_double_click_delay);
                let delay = if delay.is_finite() && delay > 0.0 {
                    delay
                } else {
                    0.5
                };
                self.pending_collection_toggle = Some(PendingCollectionToggle {
                    id,
                    deadline: ui.input(|i| i.time) + delay,
                });
            } else {
                self.pending_collection_toggle = None;
                self.select_collection(id, modifiers);
            }
        }
        if let Some(dialog) = convert {
            self.pending_collection_toggle = None;
            self.create_collection = Some(dialog);
            self.set_menu_enabled(false);
        }
        if let Some((collection, rules)) = edit_rules {
            self.create_collection = Some(CreateCollectionDialog {
                name: collection.name.clone(),
                smart: true,
                editing_id: Some(collection.id),
                rules,
                reviewed: Some(collection),
                ..Default::default()
            });
            self.set_menu_enabled(false);
        }
        if let Some(collection) = rename {
            self.create_collection = Some(CreateCollectionDialog {
                name: collection.name.clone(),
                rename_id: Some(collection.id),
                reviewed: Some(collection),
                focus_name: true,
                ..Default::default()
            });
            self.set_menu_enabled(false);
        }
        if let Some((id, Some(revision), uid, name)) = delete {
            self.pending_collection_toggle = None;
            self.delete_collection = Some(DeleteCollectionDialog {
                id,
                revision,
                uid,
                name,
                pending: false,
                error: None,
            });
            self.set_menu_enabled(false);
        }
        self.finish_collection_toggle(ui.ctx());
        command
    }

    fn finish_collection_toggle(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending_collection_toggle else {
            return;
        };
        if self.worker.is_some()
            || self.settings_dialog.is_some()
            || self.create_collection.is_some()
            || !matches!(&self.folder_sel, FolderSelection::Collections(ids) if ids == &[pending.id])
        {
            self.pending_collection_toggle = None;
        } else if ctx.input(|i| i.time) >= pending.deadline {
            let id = pending.id;
            self.pending_collection_toggle = None;
            self.select_collection(id, egui::Modifiers::NONE);
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(25));
        }
    }

    fn create_collection_modal(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.create_collection else {
            return;
        };
        let mut submit = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::unique("create_collection"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(12))
            .show(ctx, |ui| {
                spacing::dialog(ui);
                ui.set_width(if dialog.smart {
                    580.0
                } else if dialog.conversion.is_some() {
                    400.0
                } else {
                    300.0
                });
                cancel = dialog::header(
                    ui,
                    if dialog.conversion.is_some() {
                        if dialog.smart {
                            "Convert to Smart Collection"
                        } else {
                            "Convert to Manual Collection"
                        }
                    } else if dialog.rename_id.is_some() {
                        "Rename Collection"
                    } else if dialog.editing_id.is_some() {
                        "Edit Smart Collection"
                    } else {
                        "New Collection"
                    },
                    !dialog.pending,
                );
                ui.add_enabled_ui(!dialog.pending, |ui| {
                    let enter = dialog.show_name_or_confirmation(ui);
                    if dialog.smart {
                        if dialog.editing_id.is_some() || dialog.conversion.is_some() {
                            fieldset::show(ui, "Rules", |ui| dialog.rules.show(ui));
                        } else {
                            dialog.rules.show(ui);
                        }
                        dialog.preview.show(ui, &self.path, &dialog.rules);
                    }
                    if let Some(error) = &dialog.error {
                        ui.colored_label(egui::Color32::LIGHT_RED, error);
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let cancel_button = ui.button("Cancel");
                        if let Some(conversion) = &mut dialog.conversion {
                            if conversion.focus_cancel {
                                cancel_button.request_focus();
                                conversion.focus_cancel = false;
                            }
                        }
                        cancel |= cancel_button.clicked();
                        let valid = dialog.conversion.is_some() || !dialog.name.trim().is_empty();
                        submit = ui
                            .add_enabled(
                                valid,
                                egui::Button::new(if dialog.conversion.is_some() {
                                    "Convert"
                                } else if dialog.rename_id.is_some() {
                                    "Rename"
                                } else if dialog.editing_id.is_some() {
                                    "Save"
                                } else {
                                    "Create"
                                }),
                            )
                            .clicked()
                            || (valid && enter);
                    });
                });
                if dialog.pending {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(if dialog.conversion.is_some() {
                            "Converting Collection…"
                        } else if dialog.rename_id.is_some() {
                            "Renaming collection…"
                        } else if dialog.editing_id.is_some() {
                            "Saving collection…"
                        } else {
                            "Creating collection…"
                        });
                    });
                }
            });
        if !dialog.pending && (cancel || response.should_close()) {
            self.create_collection = None;
            self.set_menu_enabled(self.worker.is_none());
        } else if submit && !dialog.pending {
            let mut params = Params::new();
            if let Some(conversion) = &dialog.conversion {
                params = conversion.params.clone();
            } else if let Some(id) = dialog.rename_id {
                params
                    .set("action", "rename")
                    .set("id", id.to_string())
                    .set("name", dialog.name.trim());
            } else if let Some(id) = dialog.editing_id {
                params
                    .set("action", "set-rules")
                    .set("id", id.to_string())
                    .set("name", dialog.name.trim());
            } else {
                params
                    .set(
                        "action",
                        if dialog.smart {
                            "create-smart"
                        } else {
                            "create"
                        },
                    )
                    .set("name", dialog.name.trim());
            }
            if dialog.smart {
                dialog.rules.apply(&mut params);
            }
            if let Some(reviewed) = &dialog.reviewed {
                params
                    .set("expected-uid", &reviewed.uid)
                    .set("expected-name", &reviewed.name);
                if let (Some(_), Some(rules)) = (dialog.editing_id, &reviewed.rules) {
                    match rules.to_json() {
                        Ok(json) => {
                            params.set("expected-rules-json", json);
                        }
                        Err(error) => {
                            dialog.error =
                                Some(format!("Cannot verify the original rules: {error}"));
                            return;
                        }
                    }
                }
            }
            self.run_command("collection", &params);
            if let Some(dialog) = &mut self.create_collection {
                dialog.pending = self.worker.is_some();
                if !dialog.pending {
                    dialog.error = Some(self.status.clone());
                }
            }
        }
    }

    fn delete_collection_modal(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.delete_collection else {
            return;
        };
        let mut cancel = false;
        let mut confirm = false;
        let response = egui::Modal::new(egui::Id::unique("delete_collection")).show(ctx, |ui| {
            ui.set_width(340.0);
            cancel = dialog::header(ui, "Delete Collection", !dialog.pending);
            ui.label(format!(
                "Delete ‘{}’ and its Collection membership or rules?",
                dialog.name
            ));
            ui.label("The photos and other Collections will remain.");
            if let Some(error) = &dialog.error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.add_enabled_ui(!dialog.pending, |ui| {
                ui.horizontal(|ui| {
                    cancel |= ui.button("Cancel").clicked();
                    confirm = ui.button("Delete Collection").clicked();
                });
            });
            if dialog.pending {
                ui.spinner();
            }
        });
        if !dialog.pending && (cancel || response.should_close()) {
            self.delete_collection = None;
            self.set_menu_enabled(self.worker.is_none());
        } else if confirm && !dialog.pending {
            let id = dialog.id;
            let mut params = Params::new();
            params
                .set("action", "delete")
                .set("id", id.to_string())
                .set("expected-uid", &dialog.uid)
                .set("expected-revision", dialog.revision.to_string());
            self.run_command("collection", &params);
            if let Some(dialog) = &mut self.delete_collection {
                dialog.pending = self.worker.is_some();
                if !dialog.pending {
                    dialog.error = Some(self.status.clone());
                }
            }
        }
    }

    fn asset_interactions(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        id: i64,
        name: &str,
    ) -> Option<Params> {
        let can_edit = self.can_edit();
        if response.double_clicked() && response.ctx.input(|input| input.modifiers.is_none()) {
            self.open_preview(id);
        }
        let ctx = &response.ctx;
        let keyboard_open = context_menu_requested(ui, response);
        let open_menu = keyboard_open || response.secondary_clicked();
        // egui may pick the nearest widget when a press lands in a narrow gap.
        // An asset drag must start inside its cell; gaps belong to rectangle selection.
        let asset_drag = self.marquee.is_none()
            && response.drag_started_by(egui::PointerButton::Primary)
            && response.ctx.input(|i| {
                i.pointer
                    .press_origin()
                    .is_some_and(|p| response.rect.contains(p))
            });
        if response.clicked() {
            self.selection
                .click(id, &self.assets, response.ctx.input(|i| i.modifiers));
        } else if open_menu || asset_drag {
            self.selection.focus(id);
        }
        if open_menu {
            let ids = self.selection.ordered(&self.assets);
            self.asset_menu = selected_asset_uids(&self.assets, &ids)
                .and_then(|uids| serde_json::to_string(&uids).ok())
                .map(|uids| AssetMenuTarget {
                    keyboard: keyboard_open,
                    widget: response.id,
                    ids,
                    uids,
                });
        }
        if can_edit && asset_drag {
            let ids = self.selection.ordered(&self.assets);
            let Some(uids) = selected_asset_uids(&self.assets, &ids) else {
                self.status = "Selected assets changed; select them again.".into();
                return None;
            };
            response.dnd_set_drag_payload(DraggedAsset {
                move_selection: self.move_selection(&ids),
                ids,
                uids,
                name: if self.selection.ids.len() == 1 {
                    name.into()
                } else {
                    format!("{} assets", self.selection.ids.len())
                },
            });
        }
        if open_menu || response.context_menu_opened() {
            self.ensure_detail();
            self.ensure_selection_collection_membership(open_menu);
        }
        let mut command = None;
        let mut category_edit = None;
        let keyboard_menu = self
            .asset_menu
            .as_ref()
            .is_some_and(|target| target.widget == response.id && target.keyboard);
        let mut popup = egui::Popup::context_menu(response);
        if keyboard_menu {
            popup = popup.anchor(response);
            if keyboard_open {
                egui::Popup::open_id(ctx, egui::Popup::default_response_id(response));
            }
        }
        let shown = popup.show(|ui| {
            let open_original = ui
                .add_enabled(self.can_open_preview() && self.original_open.is_none(), egui::Button::new("Open original"))
                .on_hover_text("Open the original file in its default application, if accessible on this computer");
            if keyboard_open {
                if self.can_open_preview() && self.original_open.is_none() {
                    open_original.request_focus();
                } else {
                    response.request_focus();
                }
            }
            if open_original.clicked() {
                if let Some(asset) = self.assets.iter().find(|asset| asset.id == id) {
                    self.open_original(id, asset.uid.clone(), OriginalTarget::Default, ui.ctx().clone());
                }
                ui.close();
            }
            ui.add_enabled_ui(self.can_open_preview() && self.original_open.is_none(), |ui| {
                ui.menu_button("Open With", |ui| {
                    let apps = self.applications.apps().to_vec();
                    for app in apps {
                        if ui.button(&app.name).on_hover_text(app.path.display().to_string()).clicked() {
                            if let Some(asset) = self.assets.iter().find(|asset| asset.id == id) {
                                self.open_original(id, asset.uid.clone(), OriginalTarget::Application(app.path), ui.ctx().clone());
                            }
                            ui.close();
                        }
                    }
                    if ui.button("Other…").clicked() {
                        if let Some(asset) = self.assets.iter().find(|asset| asset.id == id) {
                            self.open_original(id, asset.uid.clone(), OriginalTarget::Other, ui.ctx().clone());
                        }
                        ui.close();
                    }
                });
            });
            let reveal_label = applications::REVEAL_LABEL;
            // Use one desktop's label in the shared menu snapshot. The
            // interactive tests exercise the actual label for this platform.
            #[cfg(test)]
            let reveal_label = if ui.ctx().data(|data| data.get_temp::<bool>(egui::Id::unique("file-manager-snapshot")).unwrap_or(false)) {
                applications::FILE_MANAGER_LABEL
            } else {
                reveal_label
            };
            if ui
                .add_enabled(self.can_open_preview() && self.original_open.is_none(), egui::Button::new(reveal_label))
                .on_hover_text("Show the original file in its folder")
                .clicked()
            {
                if let Some(asset) = self.assets.iter().find(|asset| asset.id == id) {
                    self.open_original(id, asset.uid.clone(), OriginalTarget::Reveal, ui.ctx().clone());
                }
                ui.close();
            }
            if ui
                .add_enabled(self.can_open_preview(), egui::Button::new("View preview"))
                .clicked()
            {
                self.open_preview(id);
                ui.close();
            }
            self.preview_actions_menu(ui, response.id);
            if ui
                .add_enabled(
                    can_edit && !self.replica && !self.workspace_blocked() && self.keyword_input.is_empty(),
                    egui::Button::new("Refresh"),
                )
                .on_hover_text("Refresh this asset’s thumbnail and metadata from the original file")
                .clicked()
            {
                if let Some(asset) = self.assets.iter().find(|asset| asset.id == id) {
                    let mut params = Params::new();
                    params.set("id", id.to_string()).set("uid", &asset.uid);
                    self.run_command("refresh", &params);
                }
                ui.close();
            }
            self.description_menu(ui, response.id);
            ui.separator();
            let ids = self.selection.ordered(&self.assets);
            let file_error = self.folder_write_error(false);
            let selection = if file_error.is_none() { self.move_selection(&ids) } else { None };
            let help = file_error.or_else(|| selection.is_none().then_some("Select catalogued originals from one imported source."));
            let clicked = folder_ui::action_button(ui, "Move to Folder…", help).clicked();
            if let Some(selection) = selection.filter(|_| clicked) {
                self.open_folder_move(selection, None);
                ui.close();
            }
            if let Some(target) = self.asset_menu.as_ref().filter(|target| target.widget == response.id) {
                ui.add_enabled_ui(can_edit && !target.ids.is_empty(), |ui| {
                    let choice = ui.menu_button("Category", |ui| {
                        if target.ids.len() > 1 {
                            ui.label(format!("{} assets selected", target.ids.len()));
                        }
                        let labels = |id: &i64| self.asset_labels.get(id).copied().unwrap_or_default();
                        let current = target.ids.first().map(labels).filter(|label| {
                            target.ids.iter().all(|id| labels(id) == *label)
                        });
                        ui.label(category::current_name(current));
                        category::palette(ui, current, 3.0)
                    }).inner.flatten();
                    if let Some(label) = choice {
                        let mut params = selection_edit_params(&target.ids, "label", &label.to_string());
                        params.set("asset-uids", &target.uids);
                        category_edit = Some(params);
                        ui.close();
                    }
                });
            }
            ui.add_enabled_ui(can_edit && self.selection_membership_loaded, |ui| {
                ui.menu_button("Collections", |ui| {
                    if ids.len() > 1 {
                        ui.label(format!("{} assets selected", ids.len()));
                    }
                    if !self.collections.iter().any(|c| c.rules.is_none()) {
                        ui.label("Create a collection in the sidebar first.");
                    }
                    egui::ScrollArea::vertical()
                        .max_height(240.0)
                        .show(ui, |ui| {
                            for collection in &self.collections {
                                if collection.rules.is_some() {
                                    continue;
                                }
                                let member_count = self
                                    .selection_collection_members
                                    .get(&collection.id)
                                    .map_or(0, HashSet::len);
                                let checked = !ids.is_empty() && member_count == ids.len();
                                let indeterminate = member_count > 0 && member_count < ids.len();
                                let mut value = checked;
                                let checkbox = ui
                                    .add(
                                        egui::Checkbox::new(&mut value, &collection.name)
                                            .indeterminate(indeterminate),
                                    )
                                    .on_hover_text(format!("Collection {}", collection.id));
                                if checkbox.gained_focus() {
                                    checkbox.scroll_to_me(None);
                                }
                                if checkbox.clicked() {
                                    let (action, target_ids) = if checked {
                                        ("remove", ids.clone())
                                    } else if indeterminate {
                                        let members =
                                            self.selection_collection_members.get(&collection.id);
                                        let missing: Vec<i64> = ids
                                            .iter()
                                            .copied()
                                            .filter(|id| {
                                                !members.is_some_and(|members| members.contains(id))
                                            })
                                            .collect();
                                        ("add", missing)
                                    } else {
                                        ("add", ids.clone())
                                    };
                                    let current_uids = selected_asset_uids(&self.assets, &ids)
                                        .and_then(|uids| serde_json::to_string(&uids).ok());
                                    if self.asset_menu.as_ref().is_some_and(|target| {
                                        target.widget == response.id && target.ids == ids
                                            && current_uids.as_ref() == Some(&target.uids)
                                    }) {
                                        command = Some(collection_params(action, collection.id, &target_ids));
                                    } else {
                                        self.status = "Selected assets changed; reopen the menu.".into();
                                    }
                                    ui.close();
                                }
                            }
                        });
                });
            });
        });
        if keyboard_menu && shown.is_some() {
            if command.is_some() {
                egui::Popup::close_id(ctx, egui::Popup::default_response_id(response));
            }
            if !response.context_menu_opened() && !ctx.input(|i| i.pointer.any_click()) {
                response.request_focus();
            }
        }
        if let Some(params) = category_edit {
            self.run_command("edit", &params);
        }
        command
    }

    fn list(&mut self, ui: &mut egui::Ui) -> Option<Params> {
        // Keep horizontal overflow discoverable in narrow windows/with Details open.
        ui.style_mut().spacing.scroll.floating = false;
        let mut command = None;
        let height = list_row::HEIGHT;
        let spacing = ui.spacing().item_spacing;
        let mut origin = None;
        let mut cell = egui::vec2(1.0, height);
        let mut rects = Vec::new();
        let mut scroll = egui::ScrollArea::both()
            .id_salt("asset_list")
            .auto_shrink([false, false]);
        if self.reset_asset_scroll {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        let output = scroll.show_rows(ui, height, self.assets.len(), |ui, rows| {
            ui.set_min_width(list_row::MIN_WIDTH);
            for index in rows {
                if let Some(asset) = self.assets.get(index).cloned() {
                    let (id, name) = (asset.id, asset.name.clone());
                    self.ensure_texture(ui.ctx(), id);
                    if self.worker.is_none() && !self.list_metadata.contains_key(&id) {
                        let metadata = self
                            .read_displayed(&[id], |catalog| list_row::Metadata::load(catalog, id));
                        let metadata = match metadata {
                            Ok(metadata) => Some(metadata),
                            Err(error) => {
                                self.status = format!("Cannot load list metadata: {error}");
                                None
                            }
                        };
                        self.list_metadata.insert(id, metadata);
                    }
                    let response = list_row::draw(
                        ui,
                        &asset,
                        self.textures.get(&id),
                        self.list_metadata.get(&id).and_then(Option::as_ref),
                        &self.dates,
                        self.selection.ids.contains(&id),
                        index,
                    );
                    rects.push(response.rect);
                    cell = response.rect.size();
                    origin.get_or_insert(
                        response.rect.min - egui::vec2(0.0, index as f32 * (height + spacing.y)),
                    );
                    if let Some(params) = self.asset_interactions(ui, &response, id, &name) {
                        command = Some(params);
                    }
                }
            }
        });
        self.reset_asset_scroll = false;
        self.handle_marquee(
            ui,
            &output,
            selection::AssetLayout {
                origin: origin.unwrap_or(output.inner_rect.min - output.state.unclamped_offset()),
                columns: 1,
                cell,
                spacing,
            },
            &rects,
        );
        command
    }

    fn ensure_texture(&mut self, ctx: &egui::Context, id: i64) {
        self.visible_thumbnails.insert(id);
        if self.worker.is_some() || self.attempted_thumbnails.contains(&id) {
            return;
        }
        if !self.thumbnail_loader.has_capacity() {
            if !self.thumbnail_loader.is_available() {
                self.attempted_thumbnails.insert(id);
                self.status =
                    format!("Cannot start thumbnail decoder; restart {APP_NAME} to retry.");
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(25));
            }
            return;
        }
        let request = self.read_displayed(&[id], |catalog| {
            Self::thumbnail_request_checked(catalog, id)
        });
        let (bytes, orientation) = match request {
            Ok(Some(request)) => request,
            Ok(None) => {
                self.attempted_thumbnails.insert(id);
                self.thumbnail_signatures.insert(id, None);
                return;
            }
            Err(error) => {
                self.status = format!("Cannot read thumbnail: {error}");
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
                return;
            }
        };
        let signature = (icatalog_media::content_hash(&bytes), orientation);
        if let Some(token) = self.thumbnail_loader.submit(id, bytes, orientation) {
            self.attempted_thumbnails.insert(id);
            self.thumbnail_signatures.insert(id, Some(signature));
            self.thumbnail_tokens.insert(id, token);
        } else if !self.thumbnail_loader.is_available() {
            self.attempted_thumbnails.insert(id);
            self.status = format!("Cannot start thumbnail decoder; restart {APP_NAME} to retry.");
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(25));
        }
    }

    #[cfg(test)]
    fn thumbnail_request(&self, id: i64) -> Option<(Vec<u8>, Option<i64>)> {
        Self::thumbnail_request_checked(self.ctx.catalog(), id)
            .ok()
            .flatten()
    }

    fn thumbnail_request_checked(
        catalog: &icatalog_catalog::Catalog,
        id: i64,
    ) -> icatalog_catalog::Result<Option<(Vec<u8>, Option<i64>)>> {
        let t = catalog.thumbnail_bounded(
            id,
            i64::from(icatalog_media::GRID_LONG_EDGE),
            thumbnail_loader::MAX_ENCODED_BYTES,
        )?;
        let Some(t) = t else { return Ok(None) };
        let orientation = if t.orientation_applied {
            None
        } else {
            catalog.asset_meta(id)?.and_then(|m| m.orientation)
        };
        Ok(Some((t.bytes, orientation)))
    }

    fn poll_thumbnails(&mut self, ctx: &egui::Context) {
        for decoded in self.thumbnail_loader.poll() {
            if self.thumbnail_tokens.get(&decoded.id) != Some(&decoded.token) {
                continue;
            }
            self.thumbnail_tokens.remove(&decoded.id);
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [decoded.width, decoded.height],
                &decoded.rgba,
            );
            self.textures.insert(
                decoded.id,
                ctx.load_texture(
                    format!("thumb-{}", decoded.id),
                    image,
                    egui::TextureOptions::LINEAR,
                ),
            );
        }
        if self.thumbnail_loader.is_pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(25));
        }
    }

    fn grid(&mut self, ui: &mut egui::Ui) -> Option<Params> {
        let mut command = None;
        let tile = 160.0;
        let height = tile + ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let cols =
            ((ui.available_width() / (tile + ui.spacing().item_spacing.x)).floor() as usize).max(1);
        let row_count = self.assets.len().div_ceil(cols);
        let spacing = ui.spacing().item_spacing;
        let mut origin = None;
        let mut rects = Vec::new();
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if self.reset_asset_scroll {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        let output = scroll.show_rows(ui, height, row_count, |ui, rows| {
            for row in rows {
                ui.horizontal(|ui| {
                    for index in row.saturating_mul(cols)
                        ..row
                            .saturating_add(1)
                            .saturating_mul(cols)
                            .min(self.assets.len())
                    {
                        let Some(asset) = self.assets.get(index) else {
                            continue;
                        };
                        let (id, name) = (asset.id, asset.name.clone());
                        let widget_id = asset_widget_id(&asset.uid);
                        self.ensure_texture(ui.ctx(), id);
                        let sense = if interaction::is_touch(ui) {
                            egui::Sense::click()
                        } else {
                            egui::Sense::click_and_drag()
                        };
                        let (_, rect) = ui.allocate_space(egui::vec2(tile, height));
                        let response = ui.interact(rect, widget_id, sense);
                        rects.push(rect);
                        origin.get_or_insert(
                            rect.min
                                - egui::vec2(
                                    (index % cols) as f32 * (tile + spacing.x),
                                    row as f32 * (height + spacing.y),
                                ),
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::Button,
                                ui.is_enabled(),
                                self.selection.ids.contains(&id),
                                &name,
                            )
                        });
                        let thumbnail = draw_tile(
                            ui,
                            rect,
                            self.textures.get(&id),
                            &name,
                            self.selection.ids.contains(&id),
                        );
                        if let Some(&label) = self.asset_labels.get(&id) {
                            category::marker(ui, thumbnail, &response, label);
                        }
                        if let Some(params) = self.asset_interactions(ui, &response, id, &name) {
                            command = Some(params);
                        }
                        response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                });
            }
        });
        self.reset_asset_scroll = false;
        self.handle_marquee(
            ui,
            &output,
            selection::AssetLayout {
                origin: origin.unwrap_or(output.inner_rect.min - output.state.unclamped_offset()),
                columns: cols,
                cell: egui::vec2(tile, height),
                spacing,
            },
            &rects,
        );
        command
    }

    fn handle_marquee(
        &mut self,
        ui: &mut egui::Ui,
        output: &egui::scroll_area::ScrollAreaOutput<()>,
        mut layout: selection::AssetLayout,
        cells: &[egui::Rect],
    ) {
        if interaction::is_touch(ui) {
            self.marquee = None;
            return;
        }
        if self.worker.is_some()
            || self.settings_dialog.is_some()
            || self.create_collection.is_some()
            || self.preview.is_open()
        {
            return;
        }
        let (pressed, down, released, pointer, modifiers) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.pointer.interact_pos(),
                i.modifiers,
            )
        });
        let mut viewport = output.inner_rect;
        let content_origin = viewport.min - output.state.unclamped_offset();
        if output.content_size.y > viewport.height() {
            // Floating scrollbars overlap inner_rect. Keep their drag surface
            // separate from rectangle selection, including while expanded.
            viewport.max.x = (viewport.max.x - ui.spacing().scroll.bar_width).max(viewport.min.x);
        }
        layout.origin -= content_origin.to_vec2();
        if pressed && !egui::Popup::is_any_open(ui.ctx()) && ui.rect_contains_pointer(viewport) {
            if let Some(pointer) = pointer.filter(|p| !cells.iter().any(|r| r.contains(*p))) {
                self.marquee = Some(selection::Marquee {
                    start: pointer - content_origin.to_vec2(),
                    base: self.selection.clone(),
                    modifiers,
                });
                // egui can assign a nearby row as the potential drag target
                // for a press in a gap. That ghost asset drag blocks wheel
                // scrolling even though rectangle selection owns the gesture.
                ui.ctx().stop_dragging();
            }
        }
        if self.marquee.is_some() && ui.input_mut(|i| i.consume_key(i.modifiers, egui::Key::Escape))
        {
            if let Some(marquee) = self.marquee.take() {
                self.selection = marquee.base;
            }
            return;
        }
        if let Some(marquee) = &self.marquee {
            if let Some(pointer) = pointer {
                let current = viewport.clamp(pointer) - content_origin.to_vec2();
                let rect = egui::Rect::from_two_pos(marquee.start, current);
                let hits = layout.hits(rect, &self.assets);
                self.selection
                    .rectangle(&marquee.base, hits, marquee.modifiers, &self.assets);
                if marquee.start.distance(current) > 3.0 {
                    let screen = rect.translate(content_origin.to_vec2()).intersect(viewport);
                    ui.painter().rect_filled(
                        screen,
                        0.0,
                        ui.visuals().selection.bg_fill.gamma_multiply(0.25),
                    );
                    ui.painter().rect_stroke(
                        screen,
                        0.0,
                        ui.visuals().selection.stroke,
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
        if released || !down {
            self.marquee = None;
        }
    }

    fn rating_shortcut(&mut self, ctx: &egui::Context) -> Option<Params> {
        let stars = ctx.input(rating::selection_shortcut)?;
        if self.selection.ids.is_empty()
            || self.workspace_blocked()
            || !self.can_edit_catalogue()
            || ctx.text_edit_focused()
            || egui::Popup::is_any_open(ctx)
        {
            return None;
        }
        // A shortcut may change membership of the active Smart Collection.
        if !self.keyword_input.is_empty() {
            self.status = "Add or clear the unfinished keyword in Details before rating.".into();
            return None;
        }
        Some(selection_edit_params(
            &self.selection.ordered(&self.assets),
            "rating",
            &stars.to_string(),
        ))
    }

    fn details_panel(&mut self, ui: &mut egui::Ui) -> Option<Params> {
        if self.selection.ids.len() > 1 {
            ui.heading(format!("{} assets selected", self.selection.ids.len()));
            let Some(summary) = self.multi_annotation else {
                ui.label("Loading annotations…");
                return None;
            };
            spacing::section(ui);
            ui.heading("Annotations");
            let mut edit = None;
            ui.horizontal_wrapped(|ui| {
                let caption = ui.label("Rating");
                let mut value = summary.rating;
                let response = rating::editor(ui, &mut value, "Rating").labelled_by(caption.id);
                if summary.rating.is_none() {
                    ui.label("Mixed");
                }
                if response.changed() {
                    let rating = value.unwrap_or(0);
                    edit = Some(selection_edit_params(
                        &self.selection.ordered(&self.assets),
                        "rating",
                        &rating.to_string(),
                    ));
                }
                if summary.rating.is_none() && ui.button("Clear rating").clicked() {
                    edit = Some(selection_edit_params(
                        &self.selection.ordered(&self.assets),
                        "rating",
                        "0",
                    ));
                }
            });
            if let Some(label) = category::editor(ui, summary.label) {
                edit = Some(selection_edit_params(
                    &self.selection.ordered(&self.assets),
                    "label",
                    &label.to_string(),
                ));
            }
            fieldset::show(ui, "Keywords", |ui| {
                ui.horizontal_wrapped(|ui| {
                    if let Some(name) = self.keyword_editor(ui, "add to selection") {
                        edit = Some(selection_edit_params(
                            &self.selection.ordered(&self.assets),
                            "keyword-exact",
                            &name,
                        ));
                    }
                });
            });
            ui.label(
                "Drag the selection onto a collection, or right-click for collection actions.",
            );
            return edit;
        }
        let Some(id) = self.selection.primary else {
            ui.centered_and_justified(|ui| ui.label("Select an asset"));
            return None;
        };
        let asset = self.assets.iter().find(|a| a.id == id).cloned()?;
        let mut edit: Option<Params> = None;
        ui.heading(&asset.name);
        if let Some(tex) = self.textures.get(&id) {
            let size = tex.size_vec2();
            let scale = (ui.available_width() / size.x.max(1.0)).min(1.0);
            ui.add(egui::Image::new(egui::load::SizedTexture::new(
                tex.id(),
                size * scale,
            )));
        } else {
            ui.label("(no thumbnail)");
        }
        self.description_details(ui, &asset);
        if let Some(query) = self
            .asset_filter
            .as_ref()
            .and_then(|q| q.text_like.as_deref())
        {
            self.semantic.displayed.explain(ui, &asset, query);
        }
        spacing::section(ui);
        middle_ellipsis::label(ui, &format!("Path: {}", asset.path));
        if let Some(src) = asset
            .folder_id
            .and_then(|fid| self.folders.iter().find(|f| f.id == fid))
            .and_then(|f| f.source_id)
            .and_then(|sid| self.sources.iter().find(|s| s.id == sid))
        {
            let (_, device) = src.device();
            ui.label(format!("Imported from: {device} · {}", src.label));
        }
        let dims = match (asset.width, asset.height) {
            (Some(w), Some(h)) => format!("{w}x{h}"),
            _ => "dimensions unknown".to_string(),
        };
        ui.label(format!(
            "Format: {}  {}",
            asset.format.as_deref().unwrap_or("?"),
            dims
        ));
        ui.label(format!("Size: {}", formatting::file_size(asset.file_size)));
        if let Some(mtime) = asset.mtime {
            ui.label(format!("Modified: {}", self.dates.modified(Some(mtime))));
        }
        if asset.missing {
            ui.colored_label(egui::Color32::RED, "missing from disk (run Update)");
        }
        if let Some(m) = &self.meta {
            spacing::section(ui);
            ui.heading("Metadata");
            if let Some(v) = &m.captured_local {
                ui.label(format!("Captured: {}", self.dates.captured(Some(v))));
            }
            let cam = match (&m.make, &m.model) {
                (Some(a), Some(b)) => format!("{a} {b}"),
                (Some(a), None) => a.clone(),
                (None, Some(b)) => b.clone(),
                _ => String::new(),
            };
            if !cam.is_empty() {
                ui.label(format!("Camera: {cam}"));
            }
            if let Some(l) = &m.lens {
                ui.label(format!("Lens: {l}"));
            }
            if m.focal_length_mm.is_some()
                || m.f_number.is_some()
                || m.exposure_s.is_some()
                || m.iso.is_some()
            {
                let mut s = String::new();
                if let Some(f) = m.focal_length_mm {
                    s.push_str(&format!("{f}mm"));
                }
                if let Some(n) = m.f_number {
                    if !s.is_empty() {
                        s.push_str("  ");
                    }
                    s.push_str(&format!("f/{n}"));
                }
                if let Some(e) = m.exposure_s {
                    if !s.is_empty() {
                        s.push_str("  ");
                    }
                    s.push_str(&formatting::exposure_time(e));
                }
                if let Some(iso) = m.iso {
                    if !s.is_empty() {
                        s.push_str("  ");
                    }
                    s.push_str(&format!("ISO{iso}"));
                }
                if !s.is_empty() {
                    ui.label(s);
                }
            }
            if let Some(d) = m.duration_ms {
                ui.label(format!("Duration: {}ms", d));
            }
            if m.gps_lat.is_some() && m.gps_lon.is_some() {
                ui.label(format!(
                    "GPS: {}, {}",
                    m.gps_lat.unwrap_or(0.0),
                    m.gps_lon.unwrap_or(0.0)
                ));
            }
        }
        spacing::section(ui);
        ui.heading("Annotations");
        let rating = self.annotation.as_ref().map(|a| a.rating).unwrap_or(0);
        let label = self.annotation.as_ref().map(|a| a.label).unwrap_or(0);
        ui.horizontal_wrapped(|ui| {
            let caption = ui.label("Rating");
            let mut value = Some(rating);
            let response = rating::editor(ui, &mut value, "Rating").labelled_by(caption.id);
            if response.changed() {
                let value = value.unwrap_or(0);
                if value != rating {
                    edit = Some(edit_params(id, "rating", &value.to_string()));
                }
            }
        });
        if let Some(label) = category::editor(ui, Some(label)) {
            edit = Some(edit_params(id, "label", &label.to_string()));
        }
        fieldset::show(ui, "Keywords", |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Some(name) = self.keyword_editor(ui, "add") {
                    edit = Some(edit_params(id, "keyword-exact", &name));
                }
                if !self.keywords.is_empty() && ui.button("Clear all").clicked() {
                    if let Some(generation) = self.folder_generation {
                        let mut params = edit_params(id, "clear-keywords", "true");
                        params.set("expected-generation", generation.to_string());
                        edit = Some(params);
                    } else {
                        self.status = "Refresh the catalogue before clearing keywords.".into();
                    }
                }
            });
            for keyword in &self.keywords {
                ui.horizontal_wrapped(|ui| {
                    ui.label(keyword);
                    if icon_button::bin(ui, &format!("Remove keyword {keyword}")).clicked() {
                        edit = Some(edit_params(id, "remove-keyword-exact", keyword));
                    }
                });
            }
        });
        edit
    }
}

fn keyword_entry(ui: &mut egui::Ui, input: &mut String, hint: &'static str) -> Option<String> {
    let response = ui.add(
        egui::TextEdit::singleline(input)
            .hint_text(hint)
            .align(egui::Align2::LEFT_CENTER)
            .return_key(None)
            .desired_width(150.0),
    );
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label("Add keyword"));
    // Handle Enter while this field owns focus, without treating a blur as a submission.
    let enter = response.enabled()
        && response.has_focus()
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let name = input.trim();
    ((ui.button("Add").clicked() || enter) && !name.is_empty()).then(|| name.to_owned())
}

/// A monochrome sparkle from the already-bundled symbol fonts.
const SMART_COLLECTION_ICON: &str = "✨";
/// A monochrome briefcase from the same bundled symbol fonts.
const MANUAL_COLLECTION_ICON: &str = "💼";

/// A single clickable row, with fixed icon/count space and a shrinking name.
fn collection_row(
    ui: &mut egui::Ui,
    name: &str,
    count: i64,
    selected: bool,
    smart: bool,
) -> egui::WidgetAtomResponse {
    let mut classes = egui::class::Classes::default();
    if selected {
        egui::class::HasClasses::add_class(&mut classes, egui::Button::CLASS_SELECTED);
    }
    // Resolve the same previous-pass style that Button uses for its name.
    let text_style = ui
        .widget_style::<egui::widget_style::ButtonStyle>(ui.next_auto_id(), &classes)
        .atom_layout
        .text_style;
    let count_text =
        ui.painter()
            .layout_no_wrap(count.to_string(), text_style.font_id, text_style.color);
    let count_id = egui::IdSalt::new("collection_count");
    let icon_id = egui::IdSalt::new("collection_icon");
    let name_atom = egui::Atom {
        id: Some(egui::IdSalt::new("collection_name")),
        ..egui::Atom::from(name)
    };
    let mut atoms = Vec::with_capacity(4);
    atoms.push(egui::Atom::custom(icon_id, egui::vec2(16.0, 16.0)));
    atoms.extend([name_atom, egui::Atom::grow()]);
    atoms.push(egui::Atom::custom(count_id, count_text.size()));
    let row = egui::Button::selectable(selected, egui::Atoms::from(atoms))
        .min_size(egui::vec2(
            ui.available_width(),
            ui.spacing().interact_size.y,
        ))
        .truncate()
        .atom_ui(ui);
    if let Some(rect) = row.rect(icon_id) {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            if smart {
                SMART_COLLECTION_ICON
            } else {
                MANUAL_COLLECTION_ICON
            },
            egui::FontId::proportional(16.0),
            text_style.color,
        );
    }
    if let Some(rect) = row.rect(count_id) {
        ui.painter().galley(rect.min, count_text, text_style.color);
    }
    // Keep the type in the accessible name, without painting the old suffix.
    row.response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            selected,
            if smart {
                format!("{name} (Smart)")
            } else {
                name.to_owned()
            },
        )
    });
    row
}

/// Paint one grid tile: a square thumbnail box with the filename below it.
/// `rect` is the full cell (image box + label); the image fits inside the
/// square, and the selection stroke surrounds the whole cell.
fn draw_tile(
    ui: &egui::Ui,
    rect: egui::Rect,
    tex: Option<&egui::TextureHandle>,
    name: &str,
    selected: bool,
) -> egui::Rect {
    ui.painter().rect_filled(
        rect,
        3.0,
        if selected {
            ui.visuals().selection.bg_fill
        } else {
            typography::tile_fill(ui.visuals())
        },
    );
    let img_rect =
        egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), rect.width())).shrink(6.0);
    ui.painter()
        .rect_filled(img_rect, 3.0, ui.visuals().extreme_bg_color);
    match tex {
        Some(tex) => {
            let size = tex.size_vec2();
            let scale =
                (img_rect.width() / size.x.max(1.0)).min(img_rect.height() / size.y.max(1.0));
            let draw_size = size * scale;
            let dest = egui::Rect::from_center_size(img_rect.center(), draw_size);
            egui::Image::new(egui::load::SizedTexture::new(tex.id(), draw_size)).paint_at(ui, dest);
        }
        None => {
            ui.painter().text(
                img_rect.center(),
                egui::Align2::CENTER_CENTER,
                "(no thumb)",
                egui::TextStyle::Small.resolve(ui.style()),
                ui.visuals().weak_text_color(),
            );
        }
    }
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 6.0, rect.top() + rect.width() + 3.0),
        egui::pos2(rect.right() - 6.0, rect.bottom()),
    );
    let clipped = ui
        .painter()
        .with_clip_rect(text_rect.intersect(ui.clip_rect()));
    clipped.text(
        text_rect.left_top(),
        egui::Align2::LEFT_TOP,
        name,
        egui::TextStyle::Body.resolve(ui.style()),
        if selected {
            ui.visuals().selection.stroke.color
        } else {
            ui.visuals().text_color()
        },
    );
    if selected {
        ui.painter().rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
            egui::StrokeKind::Inside,
        );
    }
    img_rect
}

/// Advertise context menus and handle non-pointer requests at the focused row or tile.
fn context_menu_requested(ui: &egui::Ui, response: &egui::Response) -> bool {
    let ctx = &response.ctx;
    ctx.accesskit_node_builder(response.id, |node| {
        node.set_has_popup(egui::accesskit::HasPopup::Menu);
        node.set_keyboard_shortcut("Shift+F10");
        node.add_action(egui::accesskit::Action::ShowContextMenu);
    });
    let focused = response.has_focus();
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if focused {
        ui.painter().rect_stroke(
            response.rect.intersect(ui.clip_rect()).shrink(2.0),
            3.0,
            egui::Stroke::new(2.0, ui.visuals().strong_text_color()),
            egui::StrokeKind::Inside,
        );
    }
    response.enabled()
        && ctx.memory(|m| m.allows_interaction(response.layer_id))
        && ctx.input_mut(|input| {
            input
                .has_accesskit_action_request(response.id, egui::accesskit::Action::ShowContextMenu)
                || (focused
                    && (input.consume_key(egui::Modifiers::SHIFT, egui::Key::F10)
                        || input.consume_key(egui::Modifiers::NONE, egui::Key::Menu)))
        })
}

fn asset_widget_id(uid: &str) -> egui::Id {
    egui::Id::unique(("browser_asset", uid))
}

fn selected_asset_uids(assets: &[icatalog_catalog::Asset], ids: &[i64]) -> Option<Vec<String>> {
    let by_id: HashMap<_, _> = assets.iter().map(|asset| (asset.id, &asset.uid)).collect();
    ids.iter()
        .map(|id| by_id.get(id).map(|uid| (*uid).clone()))
        .collect()
}

/// Build `edit` params for a single change to one asset.
fn edit_params(id: i64, key: &str, value: &str) -> Params {
    let mut p = Params::new();
    p.set("id", id.to_string());
    p.set(key, value.to_owned());
    p
}

fn selection_edit_params(ids: &[i64], key: &str, value: &str) -> Params {
    let mut params = Params::new();
    let assets = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    params.set("assets", assets);
    params.set(key, value.to_owned());
    params
}

fn import_params(dir: &Path) -> std::result::Result<Params, &'static str> {
    let path = dir
        .to_str()
        .ok_or("Cannot import: directory path contains non-UTF-8 bytes")?;
    let mut params = Params::new();
    params.set("path", path);
    Ok(params)
}

fn collection_params(action: &str, collection: i64, assets: &[i64]) -> Params {
    let mut params = Params::new();
    params
        .set("action", action)
        .set("id", collection.to_string());
    if assets.len() == 1 {
        if let Some(asset) = assets.first() {
            params.set("asset", asset.to_string());
        }
    } else {
        params.set(
            "assets",
            assets
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    params
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        self.workspace.flush();
        if let Some(warning) = self.workspace.warning() {
            eprintln!("{warning}");
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.window_focused = ui.ctx().input(|input| input.focused);
        self.workspace.poll_save(ui.ctx());
        self.update_workspace_menu();
        let was_picking = self.pickers.pending();
        self.dispatch_picker_answer();
        if was_picking && !self.pickers.pending() {
            // A native panel confirmation/cancellation must not also submit or
            // dismiss the underlying egui dialog when focus returns.
            ui.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            });
        }
        if self.pickers.pending() {
            ui.disable();
        }
        self.poll_worker();
        if let Some(receiver) = &self.original_open {
            match receiver.try_recv() {
                Ok(result) => {
                    self.original_open = None;
                    match result {
                        OriginalResult::Status(message) => self.status = message,
                        OriginalResult::ChooseApplication(asset, catalogue) => {
                            if self.path == catalogue
                                && self.ctx.opened_catalogue_identity() == asset.expected_file
                                && self.can_open_preview()
                            {
                                self.status.clear();
                                self.original_picker_asset = Some(asset);
                                self.pickers
                                    .ask(ui.ctx(), pickers::Intent::OtherApplication);
                            } else {
                                self.status = "Cannot choose an application after the catalogue changed or another dialog opened.".into();
                            }
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.status = "Original file action stopped unexpectedly.".into();
                    self.original_open = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some((asset, application)) = self.pending_original_app.take() {
            self.launch_original(
                asset,
                OriginalTarget::Application(application),
                ui.ctx().clone(),
            );
        }
        self.poll_thumbnails(ui.ctx());
        self.preview.poll(ui.ctx());
        #[cfg(target_os = "macos")]
        self.handle_mac_events(ui.ctx());
        // A new press either starts the second click or another interaction;
        // neither may leave a delayed deselection behind.
        if ui.input(|i| {
            i.pointer.any_pressed()
                || i.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key { pressed: true, .. } | egui::Event::MouseWheel { .. }
                    )
                })
        }) {
            self.pending_collection_toggle = None;
        }
        self.visible_thumbnails.clear();
        if self.worker.is_some() || self.preview.is_fetching() || self.pickers.pending() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
            if ui.ctx().input(|input| input.viewport().close_requested()) && !self.close_allowed() {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        if self.sync_job.is_some() || self.catalogue_error.is_some() || self.recovering_snapshot {
            // Native menu events from a busy frame must not run later, after
            // the command finishes and Close becomes available again.
            while self.menu_events.try_recv().is_ok() {}
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading(APP_NAME);
                if let Some(error) = self.catalogue_error.clone() {
                    ui.label(error);
                    if !self.keyword_input.is_empty() {
                        self.keyword_recovery(ui, "Unsent keyword");
                    }
                    if ui.button("Reopen catalogue").clicked() {
                        self.reopen_after_sync();
                    }
                    if ui.button("Close catalogue").clicked() {
                        self.request_close_catalogue();
                    }
                } else {
                    ui.spinner();
                    ui.label(if self.recovering_snapshot {
                        "Resuming interrupted sync recovery…"
                    } else {
                        "Working with the sync server…"
                    });
                    if self.opening_check || self.recovering_snapshot {
                        if let Some(progress) = self.sync_progress {
                            sync_ui::progress_widget(ui, progress);
                        }
                    }
                }
            });
            self.sync_modal(ui.ctx());
            self.sync_check_consent(ui.ctx());
            return;
        }
        // Keep a menu or preview bound to its original targets until closed.
        let reload_stale =
            self.stale_assets && !egui::Popup::is_any_open(ui.ctx()) && !self.preview.is_open();
        if (self.dirty || reload_stale) && self.worker.is_none() {
            self.dirty = false;
            self.refresh_browser(ui.ctx());
        }
        self.start_queued_search(ui.ctx());
        let ctx = ui.ctx().clone();
        self.update_check.show(&ctx);
        if self.worker.is_some()
            || self.settings_dialog.is_some()
            || self.create_collection.is_some()
            || self.folder_dialog.is_some()
            || self.preview.is_open()
        {
            egui::DragAndDrop::clear_payload(&ctx);
            if let Some(marquee) = self.marquee.take() {
                self.selection = marquee.base;
            }
        }
        self.ensure_detail();

        let mut action = None;
        let mut collection_command = None;
        // Native macOS menu clicks arrive through the handler installed in
        // `install_native_menu`; drain them before drawing.
        while let Ok(id) = self.menu_events.try_recv() {
            if id == "app.about" {
                self.update_check.open(&ctx);
                continue;
            }
            if id == "app.quit" {
                if self.close_allowed() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                continue;
            }
            if self.pickers.pending()
                || self.worker.is_some()
                || self.preview_removal.is_some()
                || self.settings_dialog.is_some()
                || self.create_collection.is_some()
                || self.source_dialog.is_some()
                || self.folder_dialog.is_some()
                || self.sync_dialog.is_some()
                || self.preview.is_open()
            {
                continue;
            }
            match id.as_str() {
                "file.new" if self.can_switch_catalogue() => {
                    self.pickers.ask(&ctx, pickers::Intent::New)
                }
                "file.open" if self.can_switch_catalogue() => {
                    self.pickers.ask(&ctx, pickers::Intent::Open)
                }
                "file.close" => self.request_close_catalogue(),
                "catalogue.import" if !self.replica && self.can_edit_catalogue() => {
                    self.pickers.ask(&ctx, pickers::Intent::Import);
                }
                "catalogue.update" if !self.replica && self.can_edit_catalogue() => {
                    action = Some(Action::Update)
                }
                "catalogue.describe" => self.describe_all(),
                semantic::MENU_ID => self.index_images(),
                preview_generation::MENU_ID => self.generate_all_previews(),
                preview_removal::MENU_ID => self.request_remove_all_previews(),
                "app.settings" => self.open_settings(),
                "server.connect" => self.open_sync_dialog(true),
                "server.sync" => self.open_sync_dialog(false),
                "catalogue.last_scan" if self.last_scan_result.is_some() => {
                    self.scan_result_visible = true;
                    self.scan_result_elapsed = 0.0;
                }
                id if id.starts_with("view.") => self.workspace_action(id),
                _ => {}
            }
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.open_settings();
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::W)) {
            self.request_close_catalogue();
        }
        self.preview_shortcut(&ctx);
        // Fallback toolbar menu when no native menu bar could be installed
        // (non-macOS today).
        if self.menu.is_none() {
            egui::Panel::top("menu").show(ui, |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        if ui
                            .add_enabled(self.can_switch_catalogue(), egui::Button::new("New…"))
                            .clicked()
                        {
                            ui.close();
                            self.pickers.ask(&ctx, pickers::Intent::New);
                        }
                        if ui
                            .add_enabled(self.can_switch_catalogue(), egui::Button::new("Open…"))
                            .clicked()
                        {
                            ui.close();
                            self.pickers.ask(&ctx, pickers::Intent::Open);
                        }
                        if ui
                            .add_enabled(self.can_close_catalogue(), egui::Button::new("Close"))
                            .clicked()
                        {
                            ui.close();
                            self.request_close_catalogue();
                        }
                        ui.separator();
                        if ui
                            .add_enabled(self.can_open_settings(), egui::Button::new("Settings…"))
                            .clicked()
                        {
                            ui.close();
                            self.open_settings();
                        }
                    });
                    ui.menu_button("Catalogue", |ui| {
                        if ui
                            .add_enabled(
                                self.can_edit() && !self.replica,
                                egui::Button::new("Import…"),
                            )
                            .clicked()
                        {
                            ui.close();
                            self.pickers.ask(&ctx, pickers::Intent::Import);
                        }
                        if ui
                            .add_enabled(
                                self.can_edit() && !self.replica,
                                egui::Button::new("Update"),
                            )
                            .clicked()
                        {
                            ui.close();
                            action = Some(Action::Update);
                        }
                        if ui
                            .add_enabled(
                                self.last_scan_result.is_some(),
                                egui::Button::new("Last scan result"),
                            )
                            .clicked()
                        {
                            self.scan_result_visible = true;
                            self.scan_result_elapsed = 0.0;
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .add_enabled(
                                self.can_manage_previews(),
                                egui::Button::new(preview_generation::ALL),
                            )
                            .on_hover_text(preview_generation::HELP)
                            .clicked()
                        {
                            ui.close();
                            self.generate_all_previews();
                        }
                        if ui
                            .add_enabled(
                                self.can_manage_previews(),
                                egui::Button::new(preview_removal::ALL),
                            )
                            .clicked()
                        {
                            ui.close();
                            self.request_remove_all_previews();
                        }
                        if cfg!(feature = "descriptions")
                            && ui
                                .add_enabled(
                                    self.can_describe(),
                                    egui::Button::new(semantic::INDEX),
                                )
                                .on_hover_text(
                                    "Use SigLIP 2 to index stored previews for local search.",
                                )
                                .clicked()
                        {
                            ui.close();
                            self.index_images();
                        }
                        if cfg!(feature = "descriptions")
                            && ui
                                .add_enabled(
                                    self.can_describe(),
                                    egui::Button::new(descriptions::ALL),
                                )
                                .on_hover_text(self.description_model.help())
                                .clicked()
                        {
                            ui.close();
                            self.describe_all();
                        }
                    });
                    ui.menu_button("Server", |ui| {
                        let available = self.worker.is_none()
                            && self.settings_dialog.is_none()
                            && self.create_collection.is_none()
                            && self.sync_dialog.is_none()
                            && !self.ctx.is_read_only();
                        if ui
                            .add_enabled(available, egui::Button::new("Connect to Server…"))
                            .clicked()
                        {
                            ui.close();
                            self.open_sync_dialog(true);
                        }
                        if ui
                            .add_enabled(available, egui::Button::new("Sync…"))
                            .clicked()
                        {
                            ui.close();
                            self.open_sync_dialog(false);
                        }
                    });
                    ui.menu_button("View", |ui| self.workspace_menu(ui));
                    ui.menu_button("Help", |ui| {
                        if ui.button("About").clicked() {
                            ui.close();
                            self.update_check.open(&ctx);
                        }
                    });
                });
            });
        }

        if self.close_catalogue_requested {
            return;
        }

        footer::show(ui, "status", |ui| {
            self.show_detached_keyword(ui);
            if let Some(warning) = self.workspace.warning() {
                ui.label(warning);
            }
            match self.catalogue_access_state() {
                CatalogueAccessState::BackupReadOnly => {
                    ui.horizontal(|ui| {
                        ui.label("Recovery backup open read-only.");
                        if ui.button("Return to current catalogue").clicked() {
                            self.return_from_recovery_backup();
                        }
                    });
                }
                CatalogueAccessState::CheckFailed => {
                    ui.horizontal(|ui| {
                        ui.label("Read-only: the sync status could not be verified.");
                        if ui
                            .add_enabled(
                                !self.sync_url.trim().is_empty() && self.worker.is_none(),
                                egui::Button::new("Retry check"),
                            )
                            .clicked()
                        {
                            self.start_opening_sync_check();
                        }
                        if ui.button("Connection settings…").clicked() {
                            self.open_connection_settings();
                        }
                    });
                    ui.collapsing("Details", |ui| {
                        for detail in [
                            self.sync_check_error.as_deref(),
                            self.recovery_error.as_deref(),
                            self.sync_latch_error.as_deref(),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            ui.label(detail);
                        }
                        if let Some(phase) = &self.recovery_phase {
                            ui.label(format!("Recovery phase: {phase}"));
                        }
                    });
                }
                CatalogueAccessState::RecoveryRequired => {
                    ui.horizontal(|ui| {
                        ui.label(format!(
                            "Read-only: an interrupted sync needs recovery{}.",
                            self.recovery_phase
                                .as_deref()
                                .map(|phase| format!(" ({phase})"))
                                .unwrap_or_default()
                        ));
                        match self.recovery_phase.as_deref() {
                            Some("snapshot_ready") => {
                                if ui
                                    .add_enabled(
                                        self.worker.is_none(),
                                        egui::Button::new("Resume interrupted sync"),
                                    )
                                    .clicked()
                                {
                                    self.start_sync_recovery();
                                }
                            }
                            Some("retry" | "applied") => {
                                if ui.button("Sync now…").clicked() {
                                    self.open_sync_dialog(false);
                                }
                            }
                            Some("applying")
                                if ui.button("Apply saved choices and sync…").clicked() =>
                            {
                                self.show_conflict_resolution();
                            }
                            Some("applying") => {}
                            _ => {}
                        }
                    });
                    if let Some(error) = self.recovery_error.clone() {
                        ui.collapsing("Details", |ui| ui.label(error));
                    }
                }
                CatalogueAccessState::ResolutionRequired => {
                    ui.horizontal(|ui| {
                        ui.label("Read-only: saved sync conflicts need choices before editing.");
                        if ui.button("Resolve conflicts…").clicked() {
                            self.show_conflict_resolution();
                        }
                        if let Some(backup) = self.recovery_backup.clone() {
                            if ui.button("Open recovery backup read-only").clicked() {
                                self.open_recovery_backup(backup);
                            }
                        }
                    });
                }
                CatalogueAccessState::SyncRequired => {
                    ui.horizontal(|ui| {
                        ui.label("Read-only: sync with the server before editing.");
                        if ui.button("Sync now…").clicked() {
                            self.open_sync_dialog(false);
                        }
                        if ui.button("Connection settings…").clicked() {
                            self.open_connection_settings();
                        }
                        if let Some(backup) = self.recovery_backup.clone() {
                            if ui.button("Open recovery backup read-only").clicked() {
                                self.open_recovery_backup(backup);
                            }
                        }
                    });
                }
                CatalogueAccessState::OfflineEditable => {
                    ui.horizontal(|ui| {
                        ui.label("The server couldn't be reached. You're editing offline.");
                        if ui
                            .add_enabled(
                                !self.sync_url.trim().is_empty() && self.worker.is_none(),
                                egui::Button::new("Retry check"),
                            )
                            .clicked()
                        {
                            self.start_opening_sync_check();
                        }
                        if ui.button("Sync…").clicked() {
                            self.open_sync_dialog(false);
                        }
                    });
                }
                CatalogueAccessState::Checking => {
                    ui.label("Checking local and server sync state…");
                }
                CatalogueAccessState::Syncing | CatalogueAccessState::Editable => {}
            }
            ui.horizontal(|ui| {
                if self.worker.is_some() {
                    ui.spinner();
                }
                let describing = self.scan_command == Some("describe");
                let indexing = self.scan_command == Some("semantic");
                if let Some(progress) = self.preview_progress() {
                    if !self.preview.is_open() && progress.show(ui) {
                        self.cancel_preview_generation();
                    }
                } else if let Some(progress) = self.scan_progress {
                    let phase = match progress.phase {
                        _ if describing => "Generating descriptions",
                        _ if indexing => "Indexing images",
                        icatalog_engine::ScanPhase::Discovering => "Finding files",
                        icatalog_engine::ScanPhase::Processing => "Processing files",
                        icatalog_engine::ScanPhase::CheckingMissing => "Checking missing files",
                    };
                    ui.label(match progress.total {
                        Some(total) => format!("{phase}: {} of {total}", progress.completed),
                        None => format!("{phase}: {}", progress.completed),
                    });
                }
                if self.scan_command != Some("previews")
                    && (self.scan_progress.is_some() || describing || indexing)
                    && ui
                        .add_enabled(
                            !self.scan_cancel_requested,
                            egui::Button::new(if describing {
                                "Cancel generation"
                            } else if indexing {
                                "Cancel indexing"
                            } else {
                                "Cancel scan"
                            }),
                        )
                        .clicked()
                    && self.worker.as_ref().is_some_and(worker::Worker::cancel)
                {
                    self.scan_cancel_requested = true;
                    self.status = if describing {
                        "Cancelling generation…"
                    } else if indexing {
                        "Cancelling indexing…"
                    } else {
                        "Cancelling scan…"
                    }
                    .into();
                }
                // A different worker owns the row until its progress and actions finish.
                let search =
                    self.semantic.has_status() && (self.worker.is_none() || self.semantic.running);
                if !search
                    && !self.status.is_empty()
                    && (!(describing || indexing)
                        || self.scan_progress.is_none()
                        || self.scan_cancel_requested)
                {
                    ui.label(&self.status);
                } else if !search && self.worker.is_none() {
                    ui.label("Ready");
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let name = self
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| self.path.display().to_string());
                    let name = egui::RichText::new(name).weak();
                    if search {
                        ui.scope(|ui| {
                            ui.set_max_width(ui.available_width() / 3.0);
                            ui.add(egui::Label::new(name).truncate())
                                .on_hover_text(self.path.display().to_string());
                        });
                    } else {
                        ui.label(name)
                            .on_hover_text(self.path.display().to_string());
                    }
                    if self.media_protected() {
                        ui.label("Originals protected")
                            .on_hover_text("File and folder changes are disabled in this app.");
                    }
                    if search {
                        // Reserve file details first. Both messages share the remaining line.
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            if !self.status.is_empty() {
                                ui.scope(|ui| {
                                    ui.set_max_width(ui.available_width() / 2.0);
                                    ui.add(egui::Label::new(&self.status).truncate())
                                        .on_hover_text(&self.status);
                                });
                                ui.separator();
                            }
                            self.semantic.show_status(ui);
                        });
                    }
                });
            });
        });

        if let Some(action) = action {
            self.run_action(action);
        }

        if let Some(id) = self.selection.primary {
            self.ensure_texture(&ctx, id);
        }
        self.ensure_detail();
        let (edit, dock_collection_command) = self.show_workspace(ui);
        collection_command = dock_collection_command.or(collection_command);
        self.textures
            .retain(|id, _| self.visible_thumbnails.contains(id));
        self.attempted_thumbnails
            .retain(|id| self.visible_thumbnails.contains(id));
        self.thumbnail_signatures
            .retain(|id, _| self.visible_thumbnails.contains(id));
        self.thumbnail_tokens
            .retain(|id, _| self.visible_thumbnails.contains(id));
        self.list_metadata
            .retain(|id, _| self.visible_thumbnails.contains(id));
        if let Some(params) = edit.or_else(|| self.rating_shortcut(&ctx)) {
            self.run_command("edit", &params);
        }
        if let Some(params) = collection_command {
            self.run_command("collection", &params);
        }
        self.settings_modal(&ctx);
        self.create_collection_modal(&ctx);
        self.delete_collection_modal(&ctx);
        self.source_modal(&ctx);
        self.folder_modal(&ctx);
        self.sync_modal(&ctx);
        self.conflict_modal(&ctx);
        self.show_preview(&ctx);
        self.preview_removal_modal(&ctx);
        self.show_scan_result(&ctx);
        self.sync_check_consent(&ctx);
        if self.pickers.pending() {
            self.set_menu_enabled(false);
        }
        self.pickers.show(&ctx, frame);
        if let Some(asset) = egui::DragAndDrop::payload::<DraggedAsset>(&ctx) {
            if let Some(pointer) = ctx.pointer_hover_pos() {
                egui::Area::new(egui::Id::unique("dragged_asset"))
                    .order(egui::Order::Tooltip)
                    .interactable(false)
                    .fixed_pos(pointer + egui::vec2(12.0, 12.0))
                    .show(&ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.set_max_width(240.0);
                            ui.add(egui::Label::new(&asset.name).truncate());
                        });
                    });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut ctx = Context::open_in_memory().unwrap();
        dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
        ctx.catalog().connection().execute_batch(
            "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<10000)
             INSERT INTO asset(uid,path,name) SELECT 'uid-'||x, '/synthetic/'||x||'.png', x||'.png' FROM n;"
        ).unwrap();
        let (_, receiver) = std::sync::mpsc::channel();
        App::with_menu(ctx, ":memory:".into(), None, receiver)
    }

    #[test]
    fn grid_only_requests_visible_thumbnails_in_large_catalogue() {
        let mut app = app();
        assert_eq!(app.asset_total, 10_000);
        assert_eq!(app.assets.len(), 512);
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 600.0),
            )),
            ..Default::default()
        };
        let mut output = context.run_ui(input.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                app.grid(ui);
            });
        });
        output.textures_delta.clear();
        let attempted = app.attempted_thumbnails.len();
        assert!(
            attempted > 0 && attempted < 100,
            "requested {attempted} of 10,000 thumbnails"
        );
        let mut output = context.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                app.grid(ui);
            });
        });
        output.textures_delta.clear();
        assert_eq!(app.attempted_thumbnails.len(), attempted);
        // Missing thumbnails are remembered rather than queried every frame.
        assert!(app.textures.is_empty());
    }

    #[test]
    fn refresh_error_preserves_previous_results_and_reports_failure() {
        let mut app = app();
        app.search = "10000.png".into();
        app.ctx
            .catalog()
            .connection()
            .execute_batch("ALTER TABLE source RENAME TO unavailable_source")
            .unwrap();
        app.refresh();
        assert_eq!(app.assets.len(), 512);
        assert_eq!(app.asset_total, 10_000);
        assert!(app.status.contains("Cannot refresh catalogue"));
        assert_eq!(app.search, "10000.png");
        app.ctx
            .catalog()
            .connection()
            .execute_batch("ALTER TABLE unavailable_source RENAME TO source")
            .unwrap();
        app.try_refresh().unwrap();
        assert_eq!(app.search, "10000.png");
        assert_eq!(app.asset_total, 10_000);
    }

    #[test]
    fn browser_pages_large_results_and_resets_after_filter_change() {
        let mut app = app();
        assert_eq!(app.asset_total, 10_000);
        assert_eq!(app.assets.first().map(|asset| asset.id), Some(1));
        app.reset_asset_scroll = false;
        app.asset_page = 1;
        app.refresh();
        assert_eq!(app.assets.first().map(|asset| asset.id), Some(513));
        assert!(app.reset_asset_scroll);
        let context = egui::Context::default();
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            app.list(ui);
        });
        output.textures_delta.clear();
        assert!(!app.reset_asset_scroll);
        app.search = "10000.png".into();
        app.submit_search();
        app.refresh();
        assert_eq!(app.asset_page, 0);
        assert_eq!(app.asset_total, 1);
        assert!(app.reset_asset_scroll);
        assert_eq!(
            app.assets.first().map(|asset| asset.name.as_str()),
            Some("10000.png")
        );
    }

    #[test]
    fn opening_invalid_catalogue_is_an_error() {
        let path =
            std::env::temp_dir().join(format!("icatalog-ui-invalid-{}.sqlite", std::process::id()));
        std::fs::write(&path, b"not a SQLite database").unwrap();
        assert!(open_catalogue(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
