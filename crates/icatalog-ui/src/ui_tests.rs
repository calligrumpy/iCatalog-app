//! Interaction and image tests drive the real eframe App through AccessKit.
use super::*;
#[path = "date_tests.rs"]
mod date_tests;
#[path = "description_tests.rs"]
mod description_tests;
#[path = "dialog_tests.rs"]
mod dialog_tests;
#[path = "folder_tests.rs"]
mod folder_tests;
#[path = "max_rating_tests.rs"]
mod max_rating_tests;
#[path = "preview_tests.rs"]
mod preview_tests;
#[path = "search_tests.rs"]
mod search_tests;
#[path = "settings_tests.rs"]
mod settings_tests;
#[path = "source_tests.rs"]
mod source_tests;
#[path = "../tests/support/mod.rs"]
mod support;
#[path = "workspace_tests.rs"]
mod workspace_tests;
use egui_kittest::{
    kittest::{By, NodeT, Queryable},
    Harness, SnapshotOptions,
};
use std::time::{Duration, Instant};
use support::bmp;

#[test]
fn about_is_available_from_help_on_home_and_in_a_catalogue() {
    let mut home = Harness::builder()
        .allow_missing_glyphs()
        .with_size([1100.0, 720.0])
        .build_eframe(|cc| {
            typography::configure(&cc.egui_ctx);
            Desktop::Home(Box::new(
                home::Home::for_test(recent::Controller::default()),
            ))
        });
    home.get_by_label("Help").click();
    home.run_steps(6);
    home.get_by_label("About").click();
    home.run_steps(6);
    let dialog = home.get_by_label(&format!("About {APP_NAME}")).rect();
    assert!(dialog.center().distance(home.ctx.content_rect().center()) < 2.0);
    let check = home.get_by_label("Check for Updates").rect();
    let close = home.get_by_label("Close").rect();
    assert!((check.center().y - close.center().y).abs() < 1.0);
    assert!(check.right() <= close.left());
    assert!(home
        .query_by_label(&format!("Version {}", env!("CARGO_PKG_VERSION")))
        .is_some());
    home.get_by_label("Close window").click();
    home.run_steps(6);
    assert!(home.query_by_label("Check for Updates").is_none());

    let fixture = Fixture::new();
    let mut app = fixture.harness([1100.0, 720.0]);
    app.get_by_label("Help").click();
    app.run_steps(6);
    app.get_by_label("About").click();
    app.run_steps(6);
    assert!(app.query_by_label("Check for Updates").is_some());
    assert!(app
        .query_by_label(&format!("Version {}", env!("CARGO_PKG_VERSION")))
        .is_some());
    app.get_by_label("Close window").click();
    app.run_steps(6);
    assert!(app.query_by_label("Check for Updates").is_none());
}

#[test]
fn scan_result_keeps_metrics_and_flags_errors() {
    let result = ScanResult::from_outcome(
        "update",
        &icatalog_engine::Outcome::Table {
            columns: vec!["metric".into(), "value".into()],
            rows: vec![
                vec!["scanned".into(), "4".into()],
                vec!["added".into(), "1".into()],
                vec!["errors".into(), "2".into()],
                vec!["skip:unsupported".into(), "1".into()],
            ],
        },
    );
    assert_eq!(result.title, "Update complete");
    assert!(result.details.contains("added: 1"));
    assert!(!result.details.contains("skip:unsupported"));
    assert!(result.needs_attention);
}

// Drive the row editor through the same accessible controls as the desktop.
fn add_smart_rule(h: &mut Harness<'_, App>, caption: &str) {
    h.get_by_label("Add Rule").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Add Rule").click();
    h.run_steps(3);
    if caption != "Format" {
        let index = h
            .get_all_by_label_contains("Field for rule 1.")
            .filter_map(|node| {
                let label = node.accesskit_node().label()?;
                label
                    .strip_prefix("Field for rule 1.")?
                    .parse::<usize>()
                    .ok()
            })
            .max()
            .unwrap();
        h.get_by_label(&format!("Field for rule 1.{index}")).click();
        h.run_steps(2);
        h.get_by_label(&format!("Use {caption}")).scroll_to_me();
        h.run_steps(5);
        h.get_by_label(&format!("Use {caption}")).click();
        h.run_steps(3);
    }
}

fn ensure_smart_rule(h: &mut Harness<'_, App>, caption: &str) {
    if h.query_by_label(caption).is_none() {
        add_smart_rule(h, caption);
    }
}

fn remove_smart_rule(h: &mut Harness<'_, App>, caption: &str) {
    let target = h.get_by_label(caption).rect();
    let index = (1..=128)
        .find(|index| {
            h.query_by_label(&format!("Remove rule 1.{index}"))
                .is_some_and(|node| (node.rect().center().y - target.center().y).abs() < 5.0)
        })
        .unwrap();
    h.get_by_label(&format!("Remove rule 1.{index}")).click();
    h.run_steps(3);
}

#[test]
fn file_open_is_available_and_guards_unsaved_keyword_drafts() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([900.0, 650.0]);
    h.get_by_label("File").click();
    settle(&mut h);
    assert!(!h.get_by_label("Open…").accesskit_node().is_disabled());
    assert!(!h.get_by_label("New…").accesskit_node().is_disabled());
    for moved in [
        "Import…",
        "Update",
        "Connect to Server…",
        "Sync…",
        preview_generation::ALL,
        preview_removal::ALL,
    ] {
        assert!(h.query_by_label(moved).is_none(), "{moved} still in File");
    }
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    h.state_mut().keyword_input = "draft".into();
    h.get_by_label("File").click();
    settle(&mut h);
    assert!(h.get_by_label("Open…").accesskit_node().is_disabled());
    assert!(h.get_by_label("New…").accesskit_node().is_disabled());
}

#[cfg(unix)]
#[test]
fn import_rejects_a_non_utf8_directory_instead_of_substituting_its_name() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let invalid = PathBuf::from(OsString::from_vec(b"photos-\xff".to_vec()));
    assert!(import_params(&invalid).unwrap_err().contains("non-UTF-8"));
    let valid = PathBuf::from("photos-�");
    assert_eq!(import_params(&valid).unwrap().get("path"), Some("photos-�"));
}

#[cfg(target_os = "macos")]
#[test]
fn finder_open_requires_an_existing_catalogue_and_preserves_a_busy_session() {
    let first = Fixture::new();
    let second = Fixture::new();
    let mut h = first.harness([900.0, 650.0]);
    let original = h.state().path.clone();
    let missing = first.dir.path().join("missing.icatalog");
    h.state_mut().open_finder_catalogue(missing.clone());
    assert_eq!(h.state().path, original);
    assert!(!missing.exists());
    assert!(h.state().status.contains("Cannot open Finder catalogue"));

    h.state_mut().create_collection = Some(CreateCollectionDialog::default());
    h.state_mut().open_finder_catalogue(second.path());
    assert_eq!(h.state().path, original);
    assert!(h
        .state()
        .status
        .contains("Finish the current command or draft"));

    h.state_mut().create_collection = None;
    h.state_mut().open_finder_catalogue(second.path());
    assert_eq!(h.state().path, second.path());
    assert!(h.state().status.contains("Opened catalogue from Finder"));
    assert_eq!(h.state().assets.len(), 3);
}

#[cfg(target_os = "macos")]
#[test]
fn finder_process_serial_argument_does_not_swallow_catalogue_paths() {
    assert!(is_finder_process_serial_number(Path::new("-psn_0_12345")));
    assert!(!is_finder_process_serial_number(Path::new(
        "-psn_library.icatalog"
    )));
    assert!(!is_finder_process_serial_number(Path::new(
        "-psn_0_12345.icatalog"
    )));
    assert!(!is_finder_process_serial_number(Path::new("-psn_0_")));
    assert!(ignore_finder_launch_argument(
        Path::new("-psn_0_12345"),
        true,
        false
    ));
    assert!(!ignore_finder_launch_argument(
        Path::new("-psn_0_12345"),
        true,
        true
    ));
    assert!(!ignore_finder_launch_argument(
        Path::new("-psn_0_12345"),
        false,
        false
    ));
}

#[cfg(target_os = "macos")]
#[test]
fn finder_reopen_of_same_path_refreshes_a_replaced_catalogue_file() {
    let first = Fixture::new();
    let second = Fixture::new();
    let path = first.path();
    let mut h = first.harness([900.0, 650.0]);
    let replacement = open_catalogue(&second.path()).unwrap();
    replacement
        .catalog()
        .connection()
        .execute("UPDATE asset SET name='Replacement.bmp' WHERE id=1", [])
        .unwrap();
    drop(replacement);
    std::fs::rename(second.path(), &path).unwrap();
    h.state_mut().open_finder_catalogue(path.clone());
    assert_eq!(h.state().path, path);
    assert!(h
        .state()
        .assets
        .iter()
        .any(|asset| asset.name == "Replacement.bmp"));
}

#[cfg(target_os = "macos")]
#[test]
fn finder_open_preserves_the_current_catalogue_when_initial_refresh_fails() {
    let current = Fixture::new();
    let damaged = Fixture::new();
    let damaged_path = damaged.path();
    let mut h = current.harness([900.0, 650.0]);
    let original = h.state().path.clone();
    let ctx = open_catalogue(&damaged_path).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch("DROP TABLE source")
        .unwrap();
    drop(ctx);
    assert!(Context::open_existing(&damaged_path).is_ok());

    h.state_mut().open_finder_catalogue(damaged_path);
    assert_eq!(h.state().path, original);
    assert_eq!(h.state().assets.len(), 3);
    assert!(h.state().status.contains("Cannot open Finder catalogue"));
}
#[path = "rating_tests.rs"]
mod rating_tests;
#[path = "rename_tests.rs"]
mod rename_tests;
#[path = "smart_tests.rs"]
mod smart_tests;
#[path = "spacing_tests.rs"]
mod spacing_tests;
#[path = "sync_tests.rs"]
mod sync_tests;

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        // Run migrations once per test binary. Each fixture initializes its own
        // catalogue identity and owns all subsequent writes, locks and sidecars.
        static EMPTY_SCHEMA: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("schema.sqlite");
            drop(icatalog_catalog::Catalog::open(&path).unwrap());
            std::fs::read(path).unwrap()
        });
        let fixture = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        let path = fixture.path();
        std::fs::write(&path, EMPTY_SCHEMA.as_slice()).unwrap();
        let ctx = open_catalogue(&path).unwrap();
        let tx = ctx.catalog().connection().unchecked_transaction().unwrap();
        tx.execute_batch(
            "INSERT INTO folder(id,name) VALUES (1,'Photos'),(2,'Other');
             INSERT INTO asset(id,uid,path,name,folder_id,width,height,format) VALUES
             (1,'red','/synthetic/Photos/Red.bmp','Red.bmp',1,64,32,'BMP'),
             (2,'blue','/synthetic/Photos/Blue.bmp','Blue.bmp',1,64,32,'BMP'),
             (3,'green','/synthetic/Other/Green.bmp','Green.bmp',2,64,32,'BMP');",
        )
        .unwrap();
        for (id, color) in [(1, [40, 50, 220]), (2, [220, 70, 40]), (3, [40, 170, 50])] {
            let thumbnail = icatalog_media::thumbnail_jpeg(&bmp(color), 256).unwrap();
            ctx.catalog()
                .insert_thumbnail(&icatalog_catalog::Thumbnail {
                    asset_id: id,
                    size_class: 256,
                    source: "synthetic".into(),
                    format: "jpeg".into(),
                    width: thumbnail.width,
                    height: thumbnail.height,
                    orientation_applied: false,
                    bytes: thumbnail.bytes,
                    derived_from: None,
                    generator_version: 1,
                })
                .unwrap();
        }
        tx.commit().unwrap();
        fixture
    }
    fn path(&self) -> PathBuf {
        self.dir.path().join("fixture.sqlite")
    }
    fn harness(&self, size: [f32; 2]) -> Harness<'static, App> {
        self.harness_with_display(size, 1.0, egui::Theme::Dark)
    }
    fn harness_with_display(
        &self,
        size: [f32; 2],
        pixels_per_point: f32,
        theme: egui::Theme,
    ) -> Harness<'static, App> {
        let path = self.path();
        Harness::builder()
            .allow_missing_glyphs()
            .with_max_steps(20)
            .with_size(size)
            .with_pixels_per_point(pixels_per_point)
            .with_theme(theme)
            .with_options(
                SnapshotOptions::default()
                    .output_path(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")),
            )
            .build_eframe(move |cc| {
                typography::configure(&cc.egui_ctx);
                interaction::configure(&cc.egui_ctx);
                let (_, receiver) = std::sync::mpsc::channel();
                let mut app = App::with_menu(open_catalogue(&path).unwrap(), path, None, receiver);
                app.dates = dates::DateFormatter::fixed(chrono::Locale::en_GB, 0);
                app
            })
    }
}

#[test]
fn fixtures_have_independent_catalogue_identities_and_contents() {
    let first = Fixture::new();
    let first_ctx = open_catalogue(&first.path()).unwrap();
    let id = first_ctx.catalog().insert_collection("First only").unwrap();

    let second = Fixture::new();
    let second_ctx = open_catalogue(&second.path()).unwrap();
    assert_ne!(
        first_ctx.catalog().catalogue().unwrap().unwrap().id,
        second_ctx.catalog().catalogue().unwrap().unwrap().id,
    );
    assert!(second_ctx.catalog().collection(id).unwrap().is_none());
}

#[test]
fn readable_text_fits_rows_at_native_display_scales_in_both_themes() {
    let fixture = Fixture::new();
    seed_list_metadata(&fixture);
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scale in [1.0, 1.5, 2.0] {
            let mut h = fixture.harness_with_display([1100.0, 720.0], scale, theme);
            h.get_by_label("List").click();
            settle(&mut h);
            assert_eq!(h.ctx.pixels_per_point(), scale);
            let row = asset_rect(&h, "Red.bmp");
            let mut previous_bottom = row.top();
            for label in [
                "Red.bmp",
                "Rating: ★★★★☆",
                "Captured: 28/02/2000 at 14:30:00",
                "Modified: 29/02/2000 at 00:00:00",
                "Size: 1.5 MiB",
            ] {
                let rect = h
                    .get(By::new().label(label).role(egui::accesskit::Role::Label))
                    .rect();
                assert!(rect.height() >= 14.0, "{theme:?} {scale}: {label}");
                assert!(rect.top() >= previous_bottom, "{label} overlaps");
                assert!(row.contains_rect(rect), "{label} clips outside row");
                previous_bottom = rect.bottom();
            }
            assert!(asset_rect(&h, "Blue.bmp").top() > row.bottom());
            h.get(
                By::new()
                    .label("Red.bmp")
                    .role(egui::accesskit::Role::Button),
            )
            .click();
            settle(&mut h);
            assert_eq!(h.state().selection.ordered(&h.state().assets), vec![1]);
            h.get_by_label("Grid").click();
            settle(&mut h);
            let tile = asset_rect(&h, "Red.bmp");
            assert!(
                tile.height() - tile.width()
                    >= h.ctx.style_of(theme).text_styles[&egui::TextStyle::Body].size
            );
        }
    }
}

fn settle(h: &mut Harness<'_, App>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    // Process queued pointer/key events before checking the worker.
    h.run_steps(3);
    while h.state().worker.is_some()
        || h.state().original_open.is_some()
        || h.state().preview.is_loading()
        || h.state().thumbnail_loader.is_pending()
        || h.state().pending_collection_toggle.is_some()
        || h.state()
            .create_collection
            .as_ref()
            .is_some_and(|d| d.smart && d.preview.is_pending())
    {
        assert!(
            Instant::now() < deadline,
            "worker timeout: {}",
            h.state().status
        );
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
    if h.state().conflict_dialog.is_some() {
        h.run_steps(2);
    } else {
        h.run();
    }
    while h.state().thumbnail_loader.is_pending() {
        assert!(Instant::now() < deadline, "thumbnail decode timeout");
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
}

#[test]
fn replica_browsing_keeps_user_edits_available_and_disables_media_import_update() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .set_replica_base(0, b"synthetic baseline")
        .unwrap();
    drop(ctx);
    let mut h = fixture.harness([1100.0, 720.0]);
    assert!(h.state().replica);
    h.get_by_label("Catalogue").click();
    settle(&mut h);
    assert!(h.get_by_label("Import…").accesskit_node().is_disabled());
    assert!(h.get_by_label("Update").accesskit_node().is_disabled());
    if cfg!(feature = "descriptions") {
        assert!(h
            .get_by_label(descriptions::ALL)
            .accesskit_node()
            .is_disabled());
    }
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    open_asset_menu(&mut h, "Red.bmp");
    assert!(h.get_by_label("Refresh").accesskit_node().is_disabled());
    if cfg!(feature = "descriptions") {
        assert!(h
            .get_by_label(descriptions::GENERATE)
            .accesskit_node()
            .is_disabled());
    }
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    h.get_by_label("Rating 5").click();
    settle(&mut h);
    h.get_by_label("New Collection…").click();
    settle(&mut h);
    h.get_by_label("Name").type_text("Replica album");
    h.get_by_label("Create").click();
    settle(&mut h);
    let reopened = open_catalogue(&fixture.path()).unwrap();
    assert_eq!(reopened.catalog().annotation(1).unwrap().unwrap().rating, 5);
    assert_eq!(
        reopened.catalog().all_collections().unwrap()[0].name,
        "Replica album"
    );
}

fn seed_folder_tree(fixture: &Fixture, device_name: &str) {
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "INSERT INTO source(id,label,identity,device_id,device_label)
             VALUES (1,'Photos','/synthetic/Photos','synthetic-device',?1)",
            [device_name],
        )
        .unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "UPDATE folder SET source_id=1 WHERE id=1;
             UPDATE folder SET source_id=1,parent_id=1 WHERE id=2;
             UPDATE asset SET folder_id=NULL WHERE id=3;",
        )
        .unwrap();
}

#[test]
fn native_quit_event_waits_for_a_pending_worker() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    let (menu_tx, menu_rx) = std::sync::mpsc::channel();
    h.state_mut().menu_events = menu_rx;
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    h.state_mut().worker = Some(worker::Worker::blocked_for_test(release_rx));

    menu_tx.send("app.quit".into()).unwrap();
    h.run_steps(2);
    assert!(h.state().worker.is_some());
    assert!(h.state().status.contains("wait for it to finish"));

    release_tx.send(()).unwrap();
    settle(&mut h);
    assert!(h.state_mut().close_allowed());
}

#[test]
fn distinct_devices_with_the_same_label_keep_separate_headers_and_filters() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "INSERT INTO source(id,label,identity,device_id,device_label) VALUES
             (1,'First','/synthetic/first','device-one','Shared'),
             (2,'Second','/synthetic/second','device-two','Shared');
             UPDATE folder SET source_id=1 WHERE id=1;
             UPDATE folder SET source_id=2 WHERE id=2;",
        )
        .unwrap();
    drop(ctx);

    let mut h = fixture.harness([1100.0, 720.0]);
    let headers = h
        .query_all(
            By::new()
                .label("Shared")
                .role(egui::accesskit::Role::Button),
        )
        .map(|node| node.rect().center())
        .collect::<Vec<_>>();
    assert_eq!(headers.len(), 2);

    click_position(&mut h, headers[0]);
    settle(&mut h);
    assert_eq!(
        h.state().folder_sel,
        FolderSelection::Device("device-one".into())
    );
    assert_eq!(
        h.state().assets.iter().map(|a| a.id).collect::<Vec<_>>(),
        vec![1, 2]
    );

    click_position(&mut h, headers[1]);
    settle(&mut h);
    assert_eq!(
        h.state().folder_sel,
        FolderSelection::Device("device-two".into())
    );
    assert_eq!(
        h.state().assets.iter().map(|a| a.id).collect::<Vec<_>>(),
        vec![3]
    );
}

fn click_position(h: &mut Harness<'_, App>, pos: egui::Pos2) {
    h.hover_at(pos);
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    release_at(h, pos);
}

#[test]
fn long_folder_tree_scrolls_without_hiding_collections() {
    let fixture = Fixture::new();
    seed_folder_tree(&fixture, "Demo device");
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let mut last_collection = 0;
    for index in 0..40 {
        ctx.catalog()
            .connection()
            .execute(
                "INSERT INTO folder(id,source_id,name) VALUES (?1,1,?2)",
                (100 + index, format!("Folder {index:02}")),
            )
            .unwrap();
        last_collection = ctx
            .catalog()
            .insert_collection(&format!("Collection {index:02}"))
            .unwrap();
    }
    drop(ctx);
    let mut h = fixture.harness([800.0, 600.0]);
    let all_before = h.get_by_label("All").rect();
    let new_collection = h.get_by_label("New Collection…").rect();
    assert!(new_collection.bottom() < 600.0, "{new_collection:?}");

    h.get_by_label("Folder 39").scroll_to_me();
    settle(&mut h);
    let folder = h.get_by_label("Folder 39").rect();
    assert!(folder.top() > all_before.bottom() && folder.bottom() < new_collection.top());
    h.get_by_label("Folder 39").click();
    settle(&mut h);
    assert_eq!(h.state().folder_sel, FolderSelection::Folder(139));
    assert_eq!(h.get_by_label("All").rect(), all_before);
    assert_eq!(h.get_by_label("New Collection…").rect(), new_collection);

    h.get_by_label("Collection 39").scroll_to_me();
    settle(&mut h);
    let collection = h.get_by_label("Collection 39").rect();
    assert!(collection.top() > new_collection.bottom() && collection.bottom() < 600.0);
    h.get_by_label("Collection 39").click();
    settle(&mut h);
    assert_eq!(
        h.state().folder_sel,
        FolderSelection::Collections(vec![last_collection])
    );
}

fn swipe_touch(h: &mut Harness<'_, App>, start: egui::Pos2) {
    let end = start - egui::vec2(0.0, 90.0);
    // Native integrations queue touch and emulated pointer events for one frame.
    // Harness::event would instead give every event its own frame, hiding stale
    // hit-test ownership from the preceding mouse-only frame.
    h.input_mut().events.push(egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase: egui::TouchPhase::Start,
        pos: start,
        force: None,
    });
    h.input_mut().events.push(egui::Event::PointerMoved(start));
    h.input_mut().events.push(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    for step in 1..=6 {
        let pos = start.lerp(end, step as f32 / 6.0);
        h.input_mut().events.push(egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase: egui::TouchPhase::Move,
            pos,
            force: None,
        });
        h.input_mut().events.push(egui::Event::PointerMoved(pos));
        h.run_steps(1);
        assert!(h.state().marquee.is_none(), "touch must not draw a marquee");
        assert!(!egui::DragAndDrop::has_payload_of_type::<DraggedAsset>(
            &h.ctx
        ));
    }
    h.input_mut().events.push(egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase: egui::TouchPhase::End,
        pos: end,
        force: None,
    });
    h.input_mut().events.push(egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.input_mut().events.push(egui::Event::PointerGone);
    h.run();
}

#[test]
fn touch_swipe_scrolls_asset_grid_and_list() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog().connection().execute_batch(
        "WITH RECURSIVE n(x) AS (VALUES(4) UNION ALL SELECT x+1 FROM n WHERE x<100)
         INSERT INTO asset(id,uid,path,name,folder_id) SELECT x,'touch-'||x,'/synthetic/'||x,'Touch asset '||x,1 FROM n;"
    ).unwrap();
    drop(ctx);
    for mode in ["Grid", "List"] {
        let mut h = fixture.harness([800.0, 600.0]);
        if mode == "List" {
            h.get_by_label("List").click();
            settle(&mut h);
        }
        let start = asset_rect(&h, "Blue.bmp").center();
        let before = asset_rect(&h, "Blue.bmp").top();
        let selected = h.state().selection.ids.clone();
        for _ in 0..2 {
            swipe_touch(&mut h, start);
            h.run();
        }
        assert!(
            asset_rect(&h, "Blue.bmp").top() < before - 10.0,
            "touch swipe should scroll {mode}"
        );
        assert_eq!(
            h.state().selection.ids,
            selected,
            "swiping should not select an asset in {mode}"
        );
    }
}

#[test]
fn touch_swipe_in_grid_gaps_scrolls_without_rectangle_selection() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog().connection().execute_batch(
        "WITH RECURSIVE n(x) AS (VALUES(4) UNION ALL SELECT x+1 FROM n WHERE x<100)
         INSERT INTO asset(id,uid,path,name,folder_id) SELECT x,'touch-'||x,'/synthetic/'||x,'Touch asset '||x,1 FROM n;"
    ).unwrap();
    drop(ctx);
    let mut h = fixture.harness([800.0, 600.0]);
    let rect = asset_rect(&h, "Blue.bmp");
    let start = egui::pos2(rect.center().x, rect.bottom() + 2.0);
    swipe_touch(&mut h, start);
    assert!(asset_rect(&h, "Blue.bmp").top() < rect.top() - 10.0);
    assert!(h.state().selection.ids.is_empty());
}

fn touch_start(h: &mut Harness<'_, App>, pos: egui::Pos2) {
    h.input_mut().events.extend([
        egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase: egui::TouchPhase::Start,
            pos,
            force: None,
        },
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
}

fn touch_end(h: &mut Harness<'_, App>, pos: egui::Pos2) {
    h.input_mut().events.extend([
        egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase: egui::TouchPhase::End,
            pos,
            force: None,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerGone,
    ]);
}

#[test]
fn touch_taps_select_and_mouse_dragging_still_works() {
    for mode in ["Grid", "List"] {
        for delay in [0, 1, 3] {
            let fixture = Fixture::new();
            let ctx = open_catalogue(&fixture.path()).unwrap();
            let album = ctx.catalog().insert_collection("Album").unwrap();
            let mut h = fixture.harness([800.0, 600.0]);
            h.get_by_label(mode).click();
            settle(&mut h);
            let pos = asset_rect(&h, "Blue.bmp").center();
            touch_start(&mut h, pos);
            h.run_steps(delay);
            touch_end(&mut h, pos);
            settle(&mut h);
            assert_eq!(
                h.state().selection.primary,
                Some(2),
                "{mode}, delay={delay}"
            );
            let target = h.get_by_label("Album").rect().center();
            drag_to(&mut h, "Blue.bmp", target);
            release_at(&mut h, target);
            assert_eq!(ctx.catalog().collection_assets(album).unwrap(), vec![2]);
        }
    }
}

#[test]
fn interrupted_touch_before_pointer_press_does_not_select_or_leave_input_held() {
    for lose_focus in [false, true] {
        let fixture = Fixture::new();
        let mut h = fixture.harness([800.0, 600.0]);
        settle(&mut h);
        let pos = asset_rect(&h, "Blue.bmp").center();
        touch_start(&mut h, pos);
        if lose_focus {
            touch_end(&mut h, pos);
        }
        h.run_steps(1);
        if lose_focus {
            h.input_mut().focused = false;
        } else {
            h.input_mut().events.extend([
                egui::Event::Touch {
                    device_id: egui::TouchDeviceId(1),
                    id: egui::TouchId(1),
                    phase: egui::TouchPhase::Cancel,
                    pos,
                    force: None,
                },
                egui::Event::PointerGone,
            ]);
        }
        settle(&mut h);
        assert!(h.state().selection.ids.is_empty());
        assert!(!h.ctx.input(|i| i.any_touches() || i.pointer.primary_down()));
        h.input_mut().focused = true;
        touch_start(&mut h, pos);
        touch_end(&mut h, pos);
        settle(&mut h);
        assert_eq!(h.state().selection.primary, Some(2));
    }
}

#[test]
fn mouse_drag_immediately_after_touch_release_uses_asset_drag_targets() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let mut h = fixture.harness([800.0, 600.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        let pos = asset_rect(&h, "Blue.bmp").center();
        touch_start(&mut h, pos);
        h.run_steps(2);
        touch_end(&mut h, pos);
        h.run_steps(1);
        h.input_mut().events.extend([
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        h.run_steps(1);
        h.input_mut()
            .events
            .push(egui::Event::PointerMoved(pos + egui::vec2(20.0, 0.0)));
        h.run_steps(2);
        assert!(
            egui::DragAndDrop::has_payload_of_type::<DraggedAsset>(&h.ctx),
            "{mode}"
        );
        release_at(&mut h, pos + egui::vec2(20.0, 0.0));
        assert!(!h.ctx.input(|i| i.pointer.primary_down()));
    }
}

#[test]
fn touch_swipe_scrolls_collection_rows_without_selecting_them() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    for index in 0..40 {
        ctx.catalog()
            .insert_collection(&format!("Touch collection {index:02}"))
            .unwrap();
    }
    drop(ctx);
    let mut h = fixture.harness([800.0, 600.0]);
    let initial = h.get_by_label("Touch collection 00").rect();
    let start = h.get_by_label("Touch collection 06").rect().center();
    swipe_touch(&mut h, start);
    assert!(h.get_by_label("Touch collection 00").rect().top() < initial.top() - 10.0);
    assert!(matches!(h.state().folder_sel, FolderSelection::All));
}

#[test]
fn collections_fill_their_dock_panel_and_scroll_to_later_rows() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let mut last_id = 0;
    for index in 0..40 {
        last_id = ctx
            .catalog()
            .insert_collection(&format!("Collection {index:02}"))
            .unwrap();
    }
    ctx.catalog().add_to_collection(last_id, 1).unwrap();
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for (size, scale) in [([800.0, 600.0], 1.0), ([1100.0, 900.0], 2.0)] {
            let mut h = fixture.harness_with_display(size, scale, theme);
            let button = h.get_by_label("New Collection…").rect();
            let first = h.get_by_label("Collection 00").rect();
            assert!(first.top() > button.bottom());
            assert!(
                button.top() > size[1] * 0.3,
                "separate lower-left dock panel"
            );
            assert!(h.query_by_label("3 assets").is_none());
            h.get_by_label("Collection 39").scroll_to_me();
            settle(&mut h);
            let last = h.get_by_label("Collection 39").rect();
            assert!(last.top() > button.bottom() && last.bottom() < size[1]);
            h.get_by_label("Collection 39").click();
            settle(&mut h);
            assert_eq!(
                h.state().folder_sel,
                FolderSelection::Collections(vec![last_id])
            );
            assert_eq!(h.state().assets.len(), 1);
            assert_eq!(h.state().collection_counts.get(&last_id), Some(&1));
            assert!(h.query_by_label("1 assets").is_none());
        }
    }
}

#[test]
fn recursive_folder_browsing_includes_collapsed_descendants_and_scopes_search_and_edits() {
    let fixture = Fixture::new();
    seed_folder_tree(&fixture, "Demo device");
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "INSERT INTO source(id,label,identity,device_id,device_label)
             VALUES (2,'Another source','/synthetic/another','another-device','Another device');
             UPDATE folder SET name='Trips' WHERE id=2;
             INSERT INTO folder(id,parent_id,source_id,name) VALUES
             (3,2,1,'Beach'),(4,NULL,1,'Sibling'),(5,NULL,2,'Another source'),
             (6,NULL,1,'Empty parent'),(7,6,1,'Nested'),(8,NULL,1,'Empty leaf');
             UPDATE asset SET folder_id=2 WHERE id=2;
             UPDATE asset SET folder_id=3 WHERE id=3;
             INSERT INTO asset(id,uid,folder_id,path,name) VALUES
             (4,'sibling',4,'/synthetic/sibling.bmp','Sibling.bmp'),
             (5,'another-source',5,'/synthetic/Photos/Green.bmp','Another.bmp'),
             (6,'unassigned',NULL,'/synthetic/Photos/loose.bmp','Loose.bmp'),
             (7,'nested',7,'/synthetic/nested.bmp','Nested.bmp');",
        )
        .unwrap();
    drop(ctx);
    for mode in ["Grid", "List"] {
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        let visible_ids =
            |h: &Harness<'_, App>| h.state().assets.iter().map(|a| a.id).collect::<Vec<_>>();
        let toggle_arrow = |h: &mut Harness<'_, App>, label: &str| {
            h.get_by_label(label).scroll_to_me();
            settle(h);
            let expand = format!("Expand {label}");
            let collapse = format!("Collapse {label}");
            let arrow = h
                .query_by_label(&expand)
                .unwrap_or_else(|| h.get_by_label(&collapse));
            arrow.click();
            settle(h);
        };
        h.get_by_label("Photos").scroll_to_me();
        settle(&mut h);
        h.get_by_label("Photos").click();
        settle(&mut h);
        assert!(h.query_by_label("Trips").is_none());
        assert_eq!(visible_ids(&h), vec![1, 2, 3]);
        assert!(h
            .query(
                By::new()
                    .label("Green.bmp")
                    .role(egui::accesskit::Role::Button)
            )
            .is_some());
        // Search finds a grandchild even when its entire branch is collapsed.
        h.get_by_label(search_control::SEARCH_HELP).click();
        h.get_by_label(search_control::SEARCH_HELP)
            .type_text("Green");
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        assert_eq!(visible_ids(&h), vec![3]);
        h.get(
            By::new()
                .label("Green.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        settle(&mut h);
        // Details remains visible when switching views.
        // Set explicitly: the second view sees the rating saved by the first.
        h.get_by_label("Rating 5").focus();
        h.run_steps(2);
        h.key_press(egui::Key::Num5);
        settle(&mut h);
        assert_eq!(h.state().folder_sel, FolderSelection::Folder(1));
        assert_eq!(visible_ids(&h), vec![3]);
        h.get_by_label("Clear search").click();
        settle(&mut h);
        assert_eq!(visible_ids(&h), vec![1, 2, 3]);
        // Expanding and collapsing the tree does not change results or asset selection.
        toggle_arrow(&mut h, "Photos");
        toggle_arrow(&mut h, "Trips");
        assert_eq!(visible_ids(&h), vec![1, 2, 3]);
        assert_eq!(h.state().selection.primary, Some(3));
        h.get_by_label("Trips").scroll_to_me();
        settle(&mut h);
        h.get_by_label("Trips").click();
        settle(&mut h);
        assert_eq!(visible_ids(&h), vec![2, 3]);
        h.get_by_label("Beach").scroll_to_me();
        settle(&mut h);
        h.get_by_label("Beach").click();
        settle(&mut h);
        assert_eq!(visible_ids(&h), vec![3]);
        assert_eq!(h.state().selection.primary, Some(3));
        h.get_by_label("Photos").scroll_to_me();
        settle(&mut h);
        h.get_by_label("Photos").click();
        settle(&mut h);
        toggle_arrow(&mut h, "Photos");
        assert_eq!(visible_ids(&h), vec![1, 2, 3]);
        assert_eq!(h.state().selection.primary, Some(3));
        h.get_by_label("Empty parent").scroll_to_me();
        settle(&mut h);
        h.get_by_label("Empty parent").click();
        settle(&mut h);
        assert_eq!(visible_ids(&h), vec![7]);
        h.get_by_label("Empty leaf").scroll_to_me();
        settle(&mut h);
        h.get_by_label("Empty leaf").click();
        settle(&mut h);
        assert!(h.state().assets.is_empty());
        h.get_by_label("Sibling").scroll_to_me();
        settle(&mut h);
        h.get_by_label("Sibling").click();
        settle(&mut h);
        assert_eq!(visible_ids(&h), vec![4]);
        h.get_by_label("Unassigned").click();
        settle(&mut h);
        assert_eq!(visible_ids(&h), vec![6]);
        h.get_by_label("Demo device").scroll_to_me();
        settle(&mut h);
        h.get_by_label("Demo device").click();
        settle(&mut h);
        assert_eq!(visible_ids(&h), vec![1, 2, 3, 4, 7]);
        h.get_by_label("Another device").scroll_to_me();
        settle(&mut h);
        h.get_by_label("Another device").click();
        settle(&mut h);
        assert_eq!(visible_ids(&h), vec![5]);
        h.get_by_label("All").click();
        settle(&mut h);
        assert_eq!(visible_ids(&h), vec![1, 2, 3, 4, 5, 6, 7]);
    }
    let reopened = open_catalogue(&fixture.path()).unwrap();
    assert_eq!(reopened.catalog().annotation(3).unwrap().unwrap().rating, 5);
    assert_eq!(
        reopened.catalog().asset(3).unwrap().unwrap().folder_id,
        Some(3)
    );
}

#[test]
fn folder_tree_icons_and_chevrons_preserve_keyboard_and_pointer_targets() {
    let fixture = Fixture::new();
    seed_folder_tree(&fixture, "Demo device");
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "INSERT INTO folder(id,source_id,name) VALUES(3,1,'Sibling leaf')",
            [],
        )
        .unwrap();
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scale in [1.0, 1.5, 2.0] {
            let mut h = fixture.harness_with_display([1100.0, 720.0], scale, theme);
            let branch = h.get_by_label("Photos").rect();
            let leaf = h.get_by_label("Sibling leaf").rect();
            assert_eq!(branch.left(), leaf.left(), "branches and leaves align");
            assert_eq!(branch.right(), leaf.right());
            let arrow = h.get_by_label("Expand Photos").rect();
            assert!(arrow.right() < branch.left());
            assert_eq!(arrow.height(), branch.height());
            assert!(h.query_by_label("Expand Sibling leaf").is_none());

            // The painted folder icon is part of the selection target.
            click_position(&mut h, egui::pos2(branch.left() + 12.0, branch.center().y));
            assert_eq!(h.state().folder_sel, FolderSelection::Folder(1));
            let ids = h.state().assets.iter().map(|a| a.id).collect::<Vec<_>>();
            for (label, key, open) in [
                ("Expand Photos", egui::Key::Enter, true),
                ("Collapse Photos", egui::Key::Space, false),
            ] {
                h.get_by_label(label).focus();
                h.run_steps(2);
                h.key_press(key);
                settle(&mut h);
                assert_eq!(h.state().expanded.contains(&1), open);
                assert_eq!(h.state().folder_sel, FolderSelection::Folder(1));
                assert_eq!(
                    h.state().assets.iter().map(|a| a.id).collect::<Vec<_>>(),
                    ids
                );
                if open {
                    assert!(h.get_by_label("Other").rect().left() > branch.left());
                }
            }
            h.get_by_label("Collapse Demo device").focus();
            h.run_steps(2);
            h.key_press(egui::Key::Space);
            settle(&mut h);
            assert!(h.query_by_label("Photos").is_none());
            assert_eq!(h.state().folder_sel, FolderSelection::Folder(1));
            h.get_by_label("Demo device").focus();
            h.run_steps(2);
            h.key_press(egui::Key::Enter);
            settle(&mut h);
            assert!(h.query_by_label("Photos").is_some());
            assert_eq!(
                h.state().folder_sel,
                FolderSelection::Device("synthetic-device".into())
            );
        }
    }
}

#[test]
fn folders_fill_sidebar_and_respond_at_the_right_edge() {
    let device_name = "A very long device name that should truncate inside the sidebar";
    let fixture = Fixture::new();
    seed_folder_tree(&fixture, device_name);
    for size in [[800.0, 600.0], [1100.0, 720.0]] {
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            for scale in [1.0, 2.0] {
                let mut h = fixture.harness_with_display(size, scale, theme);
                settle(&mut h);
                let all = h.get_by_label("All").rect();
                let unassigned = h.get_by_label("Unassigned").rect();
                let device = h.get_by_label(device_name).rect();
                let photos = h.get_by_label("Photos").rect();
                assert!(all.width() > 180.0);
                assert_eq!(all.left(), unassigned.left());
                for row in [unassigned, device, photos] {
                    assert!((row.right() - all.right()).abs() < 1.0);
                    assert_eq!(row.height(), all.height());
                }
                assert!(photos.left() > device.left());
                let right_edge = |rect: egui::Rect| egui::pos2(rect.right() - 3.0, rect.center().y);
                click_position(&mut h, right_edge(unassigned));
                assert_eq!(h.state().folder_sel, FolderSelection::Unassigned);
                assert_eq!(h.state().assets.len(), 1);
                click_position(&mut h, right_edge(all));
                assert_eq!(h.state().folder_sel, FolderSelection::All);
                assert_eq!(h.state().assets.len(), 3);
                click_position(&mut h, right_edge(device));
                assert_eq!(
                    h.state().folder_sel,
                    FolderSelection::Device("synthetic-device".into())
                );
                assert_eq!(h.state().assets.len(), 2);
                click_position(&mut h, right_edge(photos));
                assert_eq!(h.state().folder_sel, FolderSelection::Folder(1));
                // The separate arrow still expands folders without selecting them.
                h.get_by_label("Expand Photos").click();
                settle(&mut h);
                let child = h.get_by_label("Other").rect();
                assert!((child.right() - all.right()).abs() < 1.0);
                assert!(child.left() > photos.left());
                assert_eq!(h.state().folder_sel, FolderSelection::Folder(1));
                // Device arrows still collapse; clicking its name reopens it.
                h.get_by_label(&format!("Collapse {device_name}")).click();
                settle(&mut h);
                assert!(h.query_by_label("Photos").is_none());
                assert_eq!(h.state().folder_sel, FolderSelection::Folder(1));
                click_position(&mut h, right_edge(device));
                assert!(h.query_by_label("Photos").is_some());
                assert!(h.query_by_label("Other").is_some());
            }
        }
    }
}

fn double_click_collection(h: &mut Harness<'_, App>, label: &str) {
    // Separate gestures, then send two clicks at native-like frame intervals.
    h.run_steps(40);
    h.get_by_label(label).click();
    h.run_steps(2);
    h.get_by_label(label).click();
    settle(h);
}

fn double_click_harness(fixture: &Fixture) -> Harness<'static, App> {
    let path = fixture.path();
    Harness::builder()
        .allow_missing_glyphs()
        .with_size([800.0, 600.0])
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |cc| {
            typography::configure(&cc.egui_ctx);
            let (_, receiver) = std::sync::mpsc::channel();
            App::with_menu(open_catalogue(&path).unwrap(), path, None, receiver)
        })
}

fn seed_list_metadata(fixture: &Fixture) {
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "UPDATE asset SET file_size=1572864,mtime=951782400 WHERE id=1;
         INSERT INTO annotation(asset_id,rating) VALUES(1,4);
         INSERT INTO asset_meta(asset_id,captured_local,make,model,lens,focal_length_mm,f_number,exposure_s,iso) VALUES
         (1,'2000-02-28T14:30:00','Example','Camera 1','24–70 mm f/2.8',50,2.8,0.16666666666666666,12800);
         INSERT INTO metadata_raw(asset_id,scheme,key,seq,value) VALUES
         (1,'image_info','color_model',0,CAST('RGB' AS BLOB)),
         (1,'image_info','icc_profile',0,CAST('Synthetic RGB profile' AS BLOB)),
         (2,'image_info','color_model',0,CAST('CMYK' AS BLOB)),
         (3,'image_info','color_model',0,CAST('Lab' AS BLOB));",
        )
        .unwrap();
}

#[test]
fn lazy_selection_and_thumbnail_reads_reject_a_reused_asset() {
    let fixture = Fixture::new();
    seed_list_metadata(&fixture);
    let mut h = fixture.harness([1100.0, 720.0]);
    let context = open_catalogue(&fixture.path()).unwrap();
    context
        .catalog()
        .connection()
        .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
        .unwrap();
    let app = h.state_mut();
    app.selection.ids.extend([1, 2]);
    app.ensure_detail();
    assert!(app.multi_annotation.is_none());
    app.ensure_selection_collection_membership(true);
    assert!(!app.selection_membership_loaded);
    assert!(app.stale_assets);
    app.attempted_thumbnails.remove(&1);
    app.ensure_texture(&egui::Context::default(), 1);
    assert!(!app.attempted_thumbnails.contains(&1));
    settle(&mut h);
    assert!(h.state().assets.iter().any(|a| a.uid == "replacement"));
    assert!(!h.state().selection.ids.contains(&1));
    assert!(h.state().selection.ids.contains(&2));
}

#[test]
fn lazy_list_metadata_refreshes_a_reused_asset() {
    let fixture = Fixture::new();
    seed_list_metadata(&fixture);
    let mut h = fixture.harness([1100.0, 720.0]);
    let context = open_catalogue(&fixture.path()).unwrap();
    context
        .catalog()
        .connection()
        .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
        .unwrap();
    h.get_by_label("List").click();
    settle(&mut h);
    assert!(h.state().assets.iter().any(|a| a.uid == "replacement"));
}

#[test]
fn list_rows_present_metadata_columns_and_refresh_after_edit() {
    let fixture = Fixture::new();
    seed_list_metadata(&fixture);
    let mut h = fixture.harness([1100.0, 720.0]);
    h.state_mut()
        .workspace
        .set_visible(workspace::Panel::Details, false)
        .unwrap();
    h.get_by_label("List").click();
    settle(&mut h);
    let red = asset_rect(&h, "Red.bmp");
    let blue = asset_rect(&h, "Blue.bmp");
    assert!(red.height() >= 100.0);
    assert!(blue.top() > red.bottom());
    assert!(h.state().textures.contains_key(&1));
    let name = h
        .get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Label),
        )
        .rect();
    let camera = h.get_by_label("Camera: Example Camera 1").rect();
    let color = h.get_by_label("Colour: RGB").rect();
    assert!(name.left() > red.left() + 100.0);
    assert!(camera.left() > name.right());
    assert!(color.left() > camera.right());
    for label in [
        "Rating: ★★★★☆",
        "Captured: 28/02/2000 at 14:30:00",
        "Modified: 29/02/2000 at 00:00:00",
        "Size: 1.5 MiB",
        "Type: BMP",
        "Lens: 24–70 mm f/2.8",
        "Focal length: 50 mm",
        "64 × 32 px",
        "Profile: Synthetic RGB profile",
        "Colour: CMYK",
        "Colour: Lab",
        "Captured: —",
        "Profile: —",
    ] {
        assert!(
            h.query_all(By::new().label(label)).next().is_some(),
            "{label}"
        );
    }
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    h.get(
        By::new()
            .label("Details")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    h.get_by_label("Rating 5").click();
    settle(&mut h);
    assert!(h.query_by_label("Rating: ★★★★★").is_some());
    assert_eq!(
        open_catalogue(&fixture.path())
            .unwrap()
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        5
    );
    h.get(
        By::new()
            .label("Details")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    assert!(h.get_by_label("Colour: RGB").rect().right() < 1100.0);
}

#[test]
fn stored_thumbnail_orientation_supports_old_catalogues_without_double_rotation() {
    for (orientation, applied, expected) in [
        (Some(6), false, [32, 64]),
        (Some(8), false, [32, 64]),
        (Some(3), false, [64, 32]),
        (None, false, [64, 32]),
        (Some(262), false, [64, 32]),
        (Some(6), true, [32, 64]),
    ] {
        let fixture = Fixture::new();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        if let Some(orientation) = orientation {
            ctx.catalog()
                .connection()
                .execute(
                    "INSERT INTO asset_meta(asset_id,orientation) VALUES (1,?1)",
                    [orientation],
                )
                .unwrap();
        }
        if applied {
            let t = icatalog_media::thumbnail_jpeg_with_orientation(
                &bmp([40, 50, 220]),
                256,
                orientation,
            )
            .unwrap();
            let mut stored = ctx.catalog().thumbnail(1, 256).unwrap().unwrap();
            stored.bytes = t.bytes;
            stored.width = t.width;
            stored.height = t.height;
            stored.orientation_applied = t.orientation_applied;
            stored.generator_version = icatalog_media::GENERATOR_VERSION;
            ctx.catalog().insert_thumbnail(&stored).unwrap();
        }
        let before = ctx.catalog().thumbnail(1, 256).unwrap().unwrap();
        // Fixture media paths do not exist: fallback only needs SQLite data.
        let mut h = fixture.harness([1100.0, 800.0]);
        settle(&mut h);
        assert_eq!(h.state().textures.get(&1).unwrap().size(), expected);
        h.get(By::new().label("List")).click();
        h.run();
        h.get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        h.run();
        assert_eq!(h.state().selection.primary, Some(1));
        assert_eq!(h.state().textures.get(&1).unwrap().size(), expected);
        assert_eq!(ctx.catalog().thumbnail(1, 256).unwrap().unwrap(), before);
    }
}

fn drag_to(h: &mut Harness<'_, App>, name: &str, target: egui::Pos2) {
    let source = h
        .get(By::new().label(name).role(egui::accesskit::Role::Button))
        .rect()
        .center();
    h.hover_at(source);
    h.run_steps(1);
    h.drag_at(source);
    h.run_steps(1);
    h.hover_at(source + egui::vec2(12.0, 0.0));
    h.run_steps(2);
    h.hover_at(target);
    h.run_steps(2);
}

fn release_at(h: &mut Harness<'_, App>, target: egui::Pos2) {
    h.event(egui::Event::PointerButton {
        pos: target,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    settle(h);
}

fn open_asset_menu(h: &mut Harness<'_, App>, name: &str) {
    h.get(By::new().label(name).role(egui::accesskit::Role::Button))
        .click_secondary();
    h.run_steps(3);
}

fn open_category_submenu(h: &mut Harness<'_, App>) {
    h.get(By::new().label("Category").role(egui::Role::Button))
        .click();
    h.run_steps(2);
}

fn open_collection_submenu(h: &mut Harness<'_, App>) {
    h.get(
        By::new()
            .label("Collections")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    h.run_steps(2);
}

fn click_open_collection_checkbox(h: &mut Harness<'_, App>, name: &str) {
    h.get(By::new().label(name).role(egui::accesskit::Role::CheckBox))
        .click();
}

fn click_collection_checkbox(h: &mut Harness<'_, App>, name: &str) {
    open_collection_submenu(h);
    click_open_collection_checkbox(h, name);
    settle(h);
}

fn asset_rect(h: &Harness<'_, App>, name: &str) -> egui::Rect {
    h.get(By::new().label(name).role(egui::accesskit::Role::Button))
        .rect()
}

fn begin_rectangle(
    h: &mut Harness<'_, App>,
    start: egui::Pos2,
    end: egui::Pos2,
    modifiers: egui::Modifiers,
) {
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.hover_at(start);
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers,
    });
    h.run_steps(1);
    h.hover_at(end);
    h.run_steps(3);
}

#[test]
fn interaction_asset_modifier_selection_and_filter_pruning() {
    let ctrl = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Green.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(ctrl);
        settle(&mut h);
        assert_eq!(h.state().selection.ordered(&h.state().assets), vec![1, 3]);
        assert!(h.query_by_label("Rating 5").is_some());
        h.get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(ctrl);
        settle(&mut h);
        assert_eq!(h.state().selection.ordered(&h.state().assets), vec![3]);
        h.get(
            By::new()
                .label("Blue.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(egui::Modifiers {
            command: true,
            mac_cmd: true,
            ..Default::default()
        });
        settle(&mut h);
        assert_eq!(h.state().selection.ordered(&h.state().assets), vec![2, 3]);
        h.get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Green.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(shift);
        settle(&mut h);
        assert_eq!(
            h.state().selection.ordered(&h.state().assets),
            vec![1, 2, 3]
        );
        h.get(
            By::new()
                .label("Blue.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(shift);
        settle(&mut h);
        assert_eq!(h.state().selection.ordered(&h.state().assets), vec![1, 2]);
        h.get(
            By::new()
                .label("Green.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(egui::Modifiers {
            shift: true,
            ctrl: true,
            ..Default::default()
        });
        settle(&mut h);
        assert_eq!(
            h.state().selection.ordered(&h.state().assets),
            vec![1, 2, 3]
        );
        open_asset_menu(&mut h, "Blue.bmp");
        assert_eq!(h.state().selection.ids.len(), 3);
        h.key_press(egui::Key::Escape);
        settle(&mut h);
        h.get_by_label(search_control::SEARCH_HELP).click();
        h.get_by_label(search_control::SEARCH_HELP)
            .type_text("Blue");
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        assert_eq!(h.state().selection.ordered(&h.state().assets), vec![2]);
        h.get_by_label("Clear search").click();
        settle(&mut h);
        assert_eq!(h.state().selection.ordered(&h.state().assets), vec![2]);
    }
}

#[test]
fn interaction_rectangle_selection_replace_add_toggle_and_escape() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let mut h = fixture.harness([1100.0, 720.0]);
        if mode == "List" {
            h.state_mut()
                .workspace
                .set_visible(workspace::Panel::Details, false)
                .unwrap();
        }
        h.get_by_label(mode).click();
        settle(&mut h);
        let red = asset_rect(&h, "Red.bmp");
        let blue = asset_rect(&h, "Blue.bmp");
        let start = egui::pos2(blue.right() + 5.0, blue.bottom() + 1.0);
        let end = red.min + egui::vec2(3.0, 3.0);
        begin_rectangle(&mut h, start, end, egui::Modifiers::NONE);
        assert!(h.state().marquee.is_some(), "{mode}");
        assert_eq!(
            h.state().selection.ordered(&h.state().assets),
            vec![1, 2],
            "{mode}"
        );
        assert!(!egui::DragAndDrop::has_payload_of_type::<DraggedAsset>(
            &h.ctx
        ));
        release_at(&mut h, end);
        h.get(
            By::new()
                .label("Green.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        settle(&mut h);
        begin_rectangle(
            &mut h,
            start,
            end,
            egui::Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        release_at(&mut h, end);
        assert_eq!(
            h.state().selection.ordered(&h.state().assets),
            vec![1, 2, 3]
        );
        begin_rectangle(
            &mut h,
            start,
            end,
            egui::Modifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        release_at(&mut h, end);
        assert_eq!(h.state().selection.ordered(&h.state().assets), vec![3]);
        begin_rectangle(&mut h, start, end, egui::Modifiers::NONE);
        assert_eq!(h.state().selection.ordered(&h.state().assets), vec![1, 2]);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert_eq!(h.state().selection.ordered(&h.state().assets), vec![3]);
        release_at(&mut h, end);
        // A click in empty space clears the selection without changing the view.
        begin_rectangle(&mut h, start, start, egui::Modifiers::NONE);
        release_at(&mut h, start);
        assert!(h.state().selection.ids.is_empty());
        assert_eq!(h.state().assets.len(), 3);
    }
}

#[test]
fn interaction_rectangle_selection_tracks_scroll_in_content_coordinates() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog().connection().execute_batch(
        "WITH RECURSIVE n(x) AS (VALUES(4) UNION ALL SELECT x+1 FROM n WHERE x<10000)
         INSERT INTO asset(id,uid,path,name,folder_id) SELECT x,'generated-'||x,'/synthetic/'||x,'Generated '||x,1 FROM n;"
    ).unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.state_mut()
        .workspace
        .set_visible(workspace::Panel::Details, false)
        .unwrap();
    h.get_by_label("List").click();
    settle(&mut h);
    let red = asset_rect(&h, "Red.bmp");
    let blue = asset_rect(&h, "Blue.bmp");
    let start = egui::pos2(red.right() + 5.0, red.top() + 2.0);
    let end = egui::pos2(red.left() + 2.0, blue.bottom() - 2.0);
    begin_rectangle(&mut h, start, end, egui::Modifiers::NONE);
    assert_eq!(h.state().selection.ordered(&h.state().assets), vec![1, 2]);
    assert!(
        h.ctx.dragged_id().is_none(),
        "rectangle selection must not leave an asset drag active: {:?}",
        h.ctx.dragged_id()
    );
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        phase: egui::TouchPhase::Move,
        delta: egui::vec2(0.0, -1600.0),
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    assert!(
        h.state().selection.ids.len() > 10,
        "selected {}",
        h.state().selection.ids.len()
    );
    assert!(h.state().selection.ids.contains(&1));
    release_at(&mut h, end);
    assert!(h.state().textures.len() < 100);
    h.get_by_label(search_control::SEARCH_HELP).click();
    h.get_by_label(search_control::SEARCH_HELP)
        .type_text("Generated 9999");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().assets.len(), 1);
    assert!(h.state().selection.ids.is_empty());
}

#[test]
fn interaction_group_collection_drop_menu_and_atomic_failure() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        ctx.catalog().insert_collection("Album").unwrap();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Blue.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(egui::Modifiers {
            ctrl: true,
            ..Default::default()
        });
        settle(&mut h);
        let target = h.get_by_label("Album").rect().center();
        drag_to(&mut h, "Blue.bmp", target);
        assert_eq!(
            egui::DragAndDrop::payload::<DraggedAsset>(&h.ctx)
                .unwrap()
                .ids,
            vec![1, 2]
        );
        release_at(&mut h, target);
        assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![1, 2]);
        open_asset_menu(&mut h, "Red.bmp");
        click_collection_checkbox(&mut h, "Album");
        assert!(ctx.catalog().collection_assets(1).unwrap().is_empty());
        ctx.catalog().connection().execute_batch("CREATE TRIGGER reject_second BEFORE INSERT ON collection_asset WHEN NEW.asset_id=2 BEGIN SELECT RAISE(ABORT, 'batch second asset failure'); END;").unwrap();
        open_asset_menu(&mut h, "Red.bmp");
        click_collection_checkbox(&mut h, "Album");
        assert!(h.state().status.contains("batch second asset failure"));
        assert!(ctx.catalog().collection_assets(1).unwrap().is_empty());
        assert_eq!(h.state().selection.ids.len(), 2);
        ctx.catalog()
            .connection()
            .execute_batch("DROP TRIGGER reject_second")
            .unwrap();
        open_asset_menu(&mut h, "Blue.bmp");
        click_collection_checkbox(&mut h, "Album");
        h.get_by_label("Album").click();
        settle(&mut h);
        open_asset_menu(&mut h, "Red.bmp");
        click_collection_checkbox(&mut h, "Album");
        assert!(h.state().selection.ids.is_empty());
        assert!(h.state().assets.is_empty());
        assert_eq!(ctx.catalog().stats().unwrap().assets, 3);
        assert!(open_catalogue(&fixture.path())
            .unwrap()
            .catalog()
            .collection_assets(1)
            .unwrap()
            .is_empty());
    }
}

#[test]
fn interaction_collection_checkboxes_add_remove_and_normalize_mixed_selection() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        let album = ctx.catalog().insert_collection("Album").unwrap();
        let favourites = ctx.catalog().insert_collection("Favourites").unwrap();
        ctx.catalog().add_to_collection(album, 1).unwrap();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Blue.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(egui::Modifiers {
            ctrl: true,
            ..Default::default()
        });
        settle(&mut h);

        // Right-clicking a selected asset preserves the two-asset selection.
        open_asset_menu(&mut h, "Blue.bmp");
        assert_eq!(h.state().selection.ids.len(), 2);
        click_collection_checkbox(&mut h, "Album");
        assert_eq!(ctx.catalog().collection_assets(album).unwrap(), vec![1, 2]);

        // A checked collection removes every selected asset; an unchecked one
        // adds every selected asset.
        open_asset_menu(&mut h, "Red.bmp");
        click_collection_checkbox(&mut h, "Album");
        assert!(ctx.catalog().collection_assets(album).unwrap().is_empty());
        open_asset_menu(&mut h, "Red.bmp");
        click_collection_checkbox(&mut h, "Favourites");
        assert_eq!(
            ctx.catalog().collection_assets(favourites).unwrap(),
            vec![1, 2]
        );
    }
}

#[test]
fn interaction_drag_assets_to_collections_in_grid_and_list() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        ctx.catalog().insert_collection("Favourites").unwrap();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        settle(&mut h);
        for iteration in 0..2 {
            let target = h.get_by_label("Favourites").rect().center();
            drag_to(&mut h, "Blue.bmp", target);
            assert_eq!(h.state().selection.primary, Some(2));
            assert!(egui::DragAndDrop::has_payload_of_type::<DraggedAsset>(
                &h.ctx
            ));
            assert_eq!(
                ctx.catalog().collection_assets(1).unwrap(),
                if iteration == 0 { vec![] } else { vec![2] },
                "dragging alone must not write"
            );
            release_at(&mut h, target);
            assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![2]);
        }
        // A drop elsewhere and an escaped drag must not add another member.
        let outside = h.get_by_label("All").rect().center();
        drag_to(&mut h, "Green.bmp", outside);
        release_at(&mut h, outside);
        let target = h.get_by_label("Favourites").rect().center();
        drag_to(&mut h, "Green.bmp", target);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        release_at(&mut h, target);
        let reopened = open_catalogue(&fixture.path()).unwrap();
        assert_eq!(reopened.catalog().collection_assets(1).unwrap(), vec![2]);
        assert_eq!(
            reopened.catalog().asset(2).unwrap().unwrap().folder_id,
            Some(1)
        );
    }
}

#[test]
fn collection_markers_use_bundled_glyphs_and_preserve_accessible_names() {
    for (smart, icon) in [
        (false, MANUAL_COLLECTION_ICON),
        (true, SMART_COLLECTION_ICON),
    ] {
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            for scale in [1.0, 1.5, 2.0] {
                for selected in [false, true] {
                    let name = "A long Collection name that truncates";
                    let accessible_name = if smart {
                        format!("{name} (Smart)")
                    } else {
                        name.to_owned()
                    };
                    let mut h = Harness::builder()
                        .with_size([160.0, 80.0])
                        .with_theme(theme)
                        .with_pixels_per_point(scale)
                        .build_ui_state(
                            |ui, rects| {
                                let row = collection_row(ui, name, 12_345, selected, smart);
                                *rects = Some((
                                    row.rect(egui::IdSalt::new("collection_icon")).unwrap(),
                                    row.rect(egui::IdSalt::new("collection_name")).unwrap(),
                                    row.rect(egui::IdSalt::new("collection_count")).unwrap(),
                                    row.response.rect,
                                ));
                            },
                            None::<(egui::Rect, egui::Rect, egui::Rect, egui::Rect)>,
                        );
                    h.run();
                    assert!(h.ctx.fonts_mut(
                        |fonts| fonts.has_glyphs(&egui::FontId::proportional(16.0), icon,)
                    ));
                    let (icon_rect, text, count, row) = h.state().unwrap();
                    assert!(icon_rect.right() < text.left());
                    assert!(text.right() < count.left());
                    assert!(row.contains_rect(icon_rect) && row.contains_rect(count));
                    assert_eq!(h.get_by_label(&accessible_name).rect(), row);
                    fn check_text(shape: &egui::Shape, icon: &str, saw_icon: &mut bool) {
                        match shape {
                            egui::Shape::Text(text) => {
                                assert!(!text.galley.text().contains("(Smart)"));
                                *saw_icon |= text.galley.text() == icon;
                            }
                            egui::Shape::Vec(shapes) => {
                                for shape in shapes {
                                    check_text(shape, icon, saw_icon);
                                }
                            }
                            _ => {}
                        }
                    }
                    let mut saw_icon = false;
                    for shape in &h.output().shapes {
                        check_text(&shape.shape, icon, &mut saw_icon);
                    }
                    assert!(saw_icon);
                }
            }
        }
    }
}

#[test]
fn collection_count_space_keeps_long_names_separate_from_counts() {
    for width in [160.0, 220.0] {
        for selected in [false, true] {
            for count in [0, 12_345] {
                let name = "A very long collection name that must truncate beside the count";
                let mut h = Harness::builder()
                    .allow_missing_glyphs()
                    .with_size([width, 80.0])
                    .build_ui_state(
                        |ui, rects| {
                            let row = collection_row(ui, name, count, selected, false);
                            *rects = Some((
                                row.rect(egui::IdSalt::new("collection_name")).unwrap(),
                                row.rect(egui::IdSalt::new("collection_count")).unwrap(),
                                row.response.rect,
                            ));
                        },
                        None::<(egui::Rect, egui::Rect, egui::Rect)>,
                    );
                h.run();
                let (name_rect, count_rect, row_rect) = h.state().unwrap();
                assert!(name_rect.right() < count_rect.left());
                assert!(row_rect.contains_rect(count_rect));
                assert!(row_rect.width() <= width);
                assert!(count_rect.width() > 0.0);
                // The count is in the same row without altering its accessible name.
                assert_eq!(h.get_by_label(name).rect(), row_rect);
            }
        }
    }
}

#[test]
fn interaction_collection_membership_cache_survives_redraws_and_skips_busy_reads() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let album = ctx.catalog().insert_collection("Album").unwrap();
    ctx.catalog().add_to_collection(album, 1).unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    h.get(
        By::new()
            .label("Blue.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click_modifiers(egui::Modifiers {
        ctrl: true,
        ..Default::default()
    });
    settle(&mut h);
    open_asset_menu(&mut h, "Red.bmp");
    open_collection_submenu(&mut h);
    assert_eq!(
        h.state()
            .selection_collection_members
            .get(&album)
            .unwrap()
            .len(),
        1
    );

    ctx.catalog()
        .connection()
        .execute_batch("BEGIN EXCLUSIVE")
        .unwrap();
    h.run_steps(3);
    assert!(h.state().selection_membership_loaded);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    open_asset_menu(&mut h, "Blue.bmp");
    open_collection_submenu(&mut h);
    assert!(h.state().selection_membership_loaded);

    let params = collection_params("add", album, &[2]);
    h.state_mut().run_command("collection", &params);
    h.run_steps(3);
    assert!(h.state().worker.is_some());
    assert!(!h.state().selection_membership_loaded);
    assert!(h
        .get(
            By::new()
                .label("Collections")
                .role(egui::accesskit::Role::Button)
        )
        .accesskit_node()
        .is_disabled());
    ctx.catalog().connection().execute_batch("COMMIT").unwrap();
    settle(&mut h);
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    open_asset_menu(&mut h, "Red.bmp");
    open_collection_submenu(&mut h);
    assert_eq!(
        h.state()
            .selection_collection_members
            .get(&album)
            .unwrap()
            .len(),
        2
    );
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    h.get(
        By::new()
            .label("Green.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    open_asset_menu(&mut h, "Green.bmp");
    open_collection_submenu(&mut h);
    assert!(h.state().selection_membership_loaded);
    assert!(!h.state().selection_collection_members.contains_key(&album));
}

#[test]
fn interaction_collection_membership_read_error_retries_when_menu_reopens() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let album = ctx.catalog().insert_collection("Album").unwrap();
    ctx.catalog().add_to_collection(album, 1).unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    ctx.catalog()
        .connection()
        .execute_batch("ALTER TABLE collection_asset RENAME TO unavailable_memberships")
        .unwrap();
    open_asset_menu(&mut h, "Red.bmp");
    assert!(!h.state().selection_membership_loaded);
    assert!(h
        .state()
        .status
        .contains("Cannot load collection membership"));
    ctx.catalog()
        .connection()
        .execute_batch("ALTER TABLE unavailable_memberships RENAME TO collection_asset")
        .unwrap();
    h.run_steps(3);
    assert!(
        !h.state().selection_membership_loaded,
        "an open menu must not retry reads every frame"
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    open_asset_menu(&mut h, "Red.bmp");
    open_collection_submenu(&mut h);
    assert!(h.state().selection_membership_loaded);
    assert_eq!(
        h.state()
            .selection_collection_members
            .get(&album)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn interaction_collection_rows_fill_width_and_accept_clicks_and_drops_at_right_edge() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog().insert_collection("Favourites").unwrap();
    let long_name = "A very long collection name that should truncate within the sidebar";
    ctx.catalog().insert_collection(long_name).unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    let name = h.get_by_label("Favourites").rect();
    let long = h.get_by_label(long_name).rect();
    assert!(h
        .query_by_label("Add selected asset to Favourites")
        .is_none());
    assert!(h
        .query_by_label("Remove selected asset from Favourites")
        .is_none());
    assert!(name.width() > h.get_by_label("New Collection…").rect().width());
    assert!((name.width() - long.width()).abs() < 1.0);
    assert!((name.height() - long.height()).abs() < 1.0);
    assert!((name.right() - long.right()).abs() < 1.0);
    let target = egui::pos2(name.right() - 2.0, name.center().y);
    drag_to(&mut h, "Blue.bmp", target);
    release_at(&mut h, target);
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![2]);
    let name = h.get_by_label("Favourites").rect();
    let target = egui::pos2(name.right() - 2.0, name.center().y);
    h.hover_at(target);
    h.drag_at(target);
    h.event(egui::Event::PointerButton {
        pos: target,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    settle(&mut h);
    assert_eq!(h.state().folder_sel, FolderSelection::Collections(vec![1]));
    assert_eq!(
        h.state()
            .assets
            .iter()
            .map(|asset| asset.id)
            .collect::<Vec<_>>(),
        vec![2]
    );
}

#[test]
fn interaction_selected_collection_toggles_off_and_preserves_search() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        let favourites = ctx.catalog().insert_collection("Favourites").unwrap();
        let album = ctx.catalog().insert_collection("Album").unwrap();
        ctx.catalog().add_to_collection(favourites, 1).unwrap();
        ctx.catalog().add_to_collection(album, 2).unwrap();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        h.get_by_label("Photos").click();
        settle(&mut h);
        h.get_by_label("Favourites").click();
        settle(&mut h);
        assert_eq!(h.state().assets.len(), 1);
        h.get_by_label("Favourites").click();
        settle(&mut h);
        assert_eq!(h.state().folder_sel, FolderSelection::All);
        assert_eq!(h.state().assets.len(), 3);
        h.get_by_label("Album").click();
        settle(&mut h);
        h.get_by_label("Favourites").click();
        settle(&mut h);
        assert_eq!(
            h.state().folder_sel,
            FolderSelection::Collections(vec![favourites])
        );
        assert_eq!(h.state().assets[0].id, 1);
        h.get_by_label(search_control::SEARCH_HELP).click();
        h.get_by_label(search_control::SEARCH_HELP)
            .type_text("Blue");
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        assert!(h.state().assets.is_empty());
        h.get_by_label("Favourites").click();
        settle(&mut h);
        assert_eq!(h.state().folder_sel, FolderSelection::All);
        assert_eq!(h.state().search, "Blue");
        assert_eq!(
            h.state().assets.iter().map(|a| a.id).collect::<Vec<_>>(),
            vec![2]
        );
        assert_eq!(
            ctx.catalog().collection_assets(favourites).unwrap(),
            vec![1]
        );
        assert_eq!(ctx.catalog().collection_assets(album).unwrap(), vec![2]);
    }
}

#[test]
fn search_drops_reused_collection_ids_and_range_anchors() {
    for multiple in [false, true] {
        let fixture = Fixture::new();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        let cat = ctx.catalog();
        let kept = cat.insert_collection("Keep").unwrap();
        cat.add_to_collection(kept, 3).unwrap();
        let id = cat.insert_collection("Favourites").unwrap();
        cat.add_to_collection(id, 1).unwrap();
        let mut h = fixture.harness([1100.0, 720.0]);
        if multiple {
            h.get_by_label("Keep").click();
            settle(&mut h);
        }
        h.get_by_label("Favourites")
            .click_modifiers(egui::Modifiers {
                ctrl: multiple,
                ..Default::default()
            });
        settle(&mut h);
        assert_eq!(h.state().collection_anchor, Some(id));
        assert_eq!(h.state().assets[0].id, 1);
        cat.delete_collection(id).unwrap();
        let new = cat.insert_collection("Replacement").unwrap();
        assert_eq!(id, new);
        cat.add_to_collection(new, 2).unwrap();
        h.get_by_label(search_control::SEARCH_HELP).click();
        h.get_by_label(search_control::SEARCH_HELP).type_text("bmp");
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        assert_eq!(h.state().collection_anchor, None);
        let ids: Vec<_> = h.state().assets.iter().map(|a| a.id).collect();
        if multiple {
            assert_eq!(
                h.state().folder_sel,
                FolderSelection::Collections(vec![kept])
            );
            assert_eq!(ids, [3]);
        } else {
            assert_eq!(h.state().folder_sel, FolderSelection::All);
            assert_eq!(ids, [1, 2, 3]);
        }
        h.get_by_label("Keep")
            .click_modifiers(egui::Modifiers::SHIFT);
        settle(&mut h);
        assert_eq!(
            h.state().folder_sel,
            FolderSelection::Collections(vec![kept])
        );
    }
}

#[test]
fn interaction_collections_shift_ranges_ctrl_command_toggles_and_search() {
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    let ctrl = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let command = egui::Modifiers {
        mac_cmd: true,
        command: true,
        ..Default::default()
    };
    let ctrl_shift = egui::Modifiers {
        ctrl: true,
        shift: true,
        ..Default::default()
    };
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        // Insertion order differs from displayed name order.
        let delta = ctx.catalog().insert_collection("Delta").unwrap();
        let bravo = ctx.catalog().insert_collection("Bravo").unwrap();
        let alpha = ctx.catalog().insert_collection("Alpha").unwrap();
        let charlie = ctx.catalog().insert_collection("Charlie").unwrap();
        for (collection, asset) in [(alpha, 1), (bravo, 2), (charlie, 1), (charlie, 3)] {
            ctx.catalog().add_to_collection(collection, asset).unwrap();
        }
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        let assert_view = |h: &Harness<'_, App>, collections: &[i64], assets: &[i64]| {
            assert_eq!(
                h.state().folder_sel,
                if collections.is_empty() {
                    FolderSelection::All
                } else {
                    FolderSelection::Collections(collections.to_vec())
                }
            );
            assert_eq!(
                h.state().assets.iter().map(|a| a.id).collect::<Vec<_>>(),
                assets
            );
        };
        h.get_by_label("Bravo").click_modifiers(shift);
        settle(&mut h);
        assert_view(&h, &[bravo], &[2]);
        h.get_by_label("Alpha").click();
        settle(&mut h);
        h.get_by_label("Charlie").click_modifiers(shift);
        settle(&mut h);
        assert_view(&h, &[alpha, bravo, charlie], &[1, 2, 3]);
        h.get_by_label("Bravo").click_modifiers(shift);
        settle(&mut h);
        assert_view(&h, &[alpha, bravo], &[1, 2]);
        h.get_by_label("Delta").click_modifiers(ctrl);
        settle(&mut h);
        assert_view(&h, &[alpha, bravo, delta], &[1, 2]);
        h.get_by_label("Bravo").click_modifiers(ctrl);
        settle(&mut h);
        assert_view(&h, &[alpha, delta], &[1]);
        h.get_by_label("Charlie").click_modifiers(command);
        settle(&mut h);
        assert_view(&h, &[alpha, charlie, delta], &[1, 3]);
        h.get_by_label("Bravo").click_modifiers(ctrl_shift);
        settle(&mut h);
        assert_view(&h, &[alpha, bravo, charlie, delta], &[1, 2, 3]);
        h.get_by_label(search_control::SEARCH_HELP).click();
        h.get_by_label(search_control::SEARCH_HELP)
            .type_text("Blue");
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        assert_view(&h, &[alpha, bravo, charlie, delta], &[2]);
        h.get_by_label("Bravo").click_modifiers(ctrl);
        settle(&mut h);
        assert_view(&h, &[alpha, charlie, delta], &[]);
        assert_eq!(h.state().search, "Blue");
        h.get_by_label("Clear search").click();
        settle(&mut h);
        h.get_by_label("Bravo").click();
        settle(&mut h);
        assert_view(&h, &[bravo], &[2]);
        h.get_by_label("Bravo").click();
        settle(&mut h);
        assert_view(&h, &[], &[1, 2, 3]);
        h.get_by_label("Delta").click_modifiers(shift);
        settle(&mut h);
        assert_view(&h, &[delta], &[]);
        h.get_by_label("Delta").click_modifiers(ctrl);
        settle(&mut h);
        assert_view(&h, &[], &[1, 2, 3]);
        // Folder browsing resets the previous collection range anchor.
        h.get_by_label("Alpha").click();
        settle(&mut h);
        h.get_by_label("Photos").click();
        settle(&mut h);
        h.get_by_label("Charlie").click_modifiers(shift);
        settle(&mut h);
        assert_view(&h, &[charlie], &[1, 3]);
        h.get_by_label("Alpha").click_modifiers(shift);
        settle(&mut h);
        assert_view(&h, &[alpha, bravo, charlie], &[1, 2, 3]);
        let target = h.get_by_label("Alpha").rect().center();
        drag_to(&mut h, "Blue.bmp", target);
        release_at(&mut h, target);
        assert_view(&h, &[alpha, bravo, charlie], &[1, 2, 3]);
        assert_eq!(ctx.catalog().collection_assets(alpha).unwrap(), vec![1, 2]);
        assert_eq!(ctx.catalog().collection_assets(bravo).unwrap(), vec![2]);
        assert_eq!(
            ctx.catalog().collection_assets(charlie).unwrap(),
            vec![1, 3]
        );
        assert!(ctx.catalog().collection_assets(delta).unwrap().is_empty());
    }
}

#[test]
fn refresh_menu_updates_only_the_clicked_asset_in_grid_and_list() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let context = open_catalogue(&fixture.path()).unwrap();
        let catalogue = context.catalog();
        let red = fixture.dir.path().join("Red.bmp");
        let blue = fixture.dir.path().join("Blue.bmp");
        let replacement = bmp([30, 100, 230]);
        std::fs::write(&red, bmp([200, 70, 60])).unwrap();
        std::fs::write(&blue, &replacement).unwrap();
        for (id, path) in [(1, red), (2, blue)] {
            let mut asset = catalogue.asset(id).unwrap().unwrap();
            asset.path = path.to_str().unwrap().to_owned();
            catalogue.update_asset(&asset).unwrap();
        }
        let prior = catalogue.asset(1).unwrap().unwrap();
        let old_thumbnail = catalogue.thumbnail(2, 256).unwrap().unwrap().bytes;
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Blue.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(egui::Modifiers {
            ctrl: true,
            ..Default::default()
        });
        settle(&mut h);
        open_asset_menu(&mut h, "Blue.bmp");
        assert_eq!(h.state().selection.ids.len(), 2);
        h.get_by_label("Refresh").click();
        settle(&mut h);
        let refreshed = catalogue.asset(2).unwrap().unwrap();
        let hash = icatalog_media::content_hash(&replacement);
        assert_eq!(refreshed.content_hash.as_deref(), Some(hash.as_str()));
        assert_ne!(
            catalogue.thumbnail(2, 256).unwrap().unwrap().bytes,
            old_thumbnail
        );
        assert_eq!(catalogue.asset(1).unwrap().unwrap(), prior);
        assert_eq!(h.state().selection.ids.len(), 2);
        assert!(h.state().assets.iter().any(|asset| {
            asset.id == 2 && asset.content_hash.as_deref() == Some(hash.as_str())
        }));
    }
}

#[test]
fn refresh_is_disabled_while_a_keyword_draft_exists() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    open_asset_menu(&mut h, "Red.bmp");
    h.state_mut().keyword_input = "unfinished keyword".into();
    h.run_steps(2);
    assert!(h.get_by_label("Refresh").accesskit_node().is_disabled());
    assert_eq!(h.state().keyword_input, "unfinished keyword");
}

#[test]
fn refresh_does_not_reselect_a_replacement_asset() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    assert_eq!(h.state().selection.primary, Some(1));
    let context = open_catalogue(&fixture.path()).unwrap();
    context
        .catalog()
        .connection()
        .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
        .unwrap();
    h.state_mut().try_refresh().unwrap();
    assert!(h.state().selection.ids.is_empty());
    assert_eq!(h.state().selection.primary, None);
    assert!(!h.state().textures.contains_key(&1));
    assert!(!h.state().attempted_thumbnails.contains(&1));
    assert_eq!(h.state().detail_for, None);
    assert!(context.catalog().annotation(1).unwrap().is_none());
}

#[test]
fn clear_all_requires_the_visible_keywords_to_be_current() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let cat = ctx.catalog();
    let add = |name| {
        cat.add_asset_keyword(1, cat.ensure_keyword(name, None).unwrap())
            .unwrap()
    };
    add("First");
    let mut h = fixture.harness([1100.0, 850.0]);
    h.get(By::new().label("Red.bmp").role(egui::Role::Button))
        .click();
    settle(&mut h);
    assert_eq!(h.state().keywords, ["First"]);
    add("Second");
    h.get_by_label(search_control::SEARCH_HELP).click();
    h.get_by_label(search_control::SEARCH_HELP).type_text("Red");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().assets.len(), 1);
    assert_eq!(h.state().keywords, ["First", "Second"]);
    h.get_by_label("Add keyword").click();
    h.get_by_label("Add keyword").type_text("draft");
    add("Third");
    h.get_by_label("Clear all").click();
    settle(&mut h);
    assert!(h.state().status.contains("catalogue changed"));
    assert_eq!(h.state().keywords, ["First", "Second", "Third"]);
    assert_eq!(cat.asset_keywords(1).unwrap().len(), 3);
    assert_eq!(h.state().keyword_input, "draft");
    h.get_by_label("Clear all").click();
    settle(&mut h);
    assert!(cat.asset_keywords(1).unwrap().is_empty());
    assert_eq!(h.state().keyword_input, "draft");
}

#[test]
fn keyword_bin_removes_only_its_exact_keyword() {
    for (theme, scale) in [(egui::Theme::Dark, 1.0), (egui::Theme::Light, 2.0)] {
        let fixture = Fixture::new();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        let cat = ctx.catalog();
        for name in ["one", "one, two"] {
            cat.add_asset_keyword(1, cat.ensure_keyword(name, None).unwrap())
                .unwrap();
        }
        let mut h = fixture.harness_with_display([1100.0, 850.0], scale, theme);
        h.get(By::new().label("Red.bmp").role(egui::Role::Button))
            .click();
        settle(&mut h);
        h.get_by_label("Add keyword").click();
        h.get_by_label("Add keyword").type_text("draft");
        settle(&mut h);
        let bin = h.get(
            By::new()
                .label("Remove keyword one, two")
                .role(egui::Role::Button),
        );
        let target = bin.rect();
        let label = h.get_by_label("one, two").rect();
        assert_eq!(target.size(), egui::Vec2::splat(24.0));
        let frame = h
            .output()
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if target.contains_rect(r.rect) => Some(r.rect),
                _ => None,
            })
            .unwrap();
        assert_eq!(frame.size(), egui::Vec2::splat(18.0));
        assert!((frame.center().y - label.center().y).abs() < 1.0);
        assert!(frame.height() <= label.height() * 1.3);
        if theme == egui::Theme::Dark {
            bin.click();
        } else {
            bin.focus();
            h.run_steps(2);
            h.key_press(egui::Key::Enter);
        }
        settle(&mut h);
        assert_eq!(h.state().keywords, ["one"]);
        assert_eq!(h.state().keyword_input, "draft");
        assert!(h.query_by_label("Remove keyword one").is_some());
        assert!(h.query_by_label("Remove keyword one, two").is_none());
        let remaining = cat.asset_keywords(1).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].name, "one");
    }
}

#[test]
fn enter_adds_one_keyword_to_the_selected_assets() {
    for multiple in [false, true] {
        let fixture = Fixture::new();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get(By::new().label("Red.bmp").role(egui::Role::Button))
            .click();
        settle(&mut h);
        if multiple {
            h.get(By::new().label("Blue.bmp").role(egui::Role::Button))
                .click_modifiers(egui::Modifiers::CTRL);
            settle(&mut h);
        }
        h.get_by_label("Add keyword").click();
        h.get_by_label("Add keyword").type_text("  ");
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        assert_eq!(h.state().keyword_input, "  ");
        assert!(h.get_by_label("Add keyword").is_focused());
        h.get_by_label("Add keyword").type_text("one, two  ");
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        assert!(h.state().keyword_input.is_empty(), "{}", h.state().status);
        let context = open_catalogue(&fixture.path()).unwrap();
        for id in 1..=3 {
            let names = context.catalog().asset_keywords(id).unwrap();
            if id == 1 || (multiple && id == 2) {
                assert_eq!(names.len(), 1);
                assert_eq!(names[0].name, "one, two");
            } else {
                assert!(names.is_empty());
            }
        }
    }
}

#[test]
fn rejected_keyword_can_be_recovered_after_the_last_asset_disappears() {
    for (theme, scale) in [
        (egui::Theme::Dark, 1.0),
        (egui::Theme::Light, 1.5),
        (egui::Theme::Dark, 2.0),
    ] {
        let fixture = Fixture::new();
        let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
        h.get(By::new().label("Red.bmp").role(egui::Role::Button))
            .click();
        settle(&mut h);
        h.get_by_label("Add keyword").scroll_to_me();
        settle(&mut h);
        h.get_by_label("Add keyword").click();
        h.get_by_label("Add keyword").type_text("retained draft");
        let context = open_catalogue(&fixture.path()).unwrap();
        context
            .catalog()
            .connection()
            .execute("DELETE FROM asset", [])
            .unwrap();
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        assert!(h.state().assets.is_empty());
        assert_eq!(h.state().keyword_input, "retained draft");
        assert_eq!(
            h.get_by_label("Unsent keyword for previous selection")
                .value()
                .as_deref(),
            Some("retained draft")
        );
        assert!(!h.state().can_close_catalogue());
        assert!(h.query_by_label("Add").is_none());
        assert!(h
            .ctx
            .viewport_rect()
            .contains_rect(h.get_by_label("Copy keyword").rect()));
        h.get_by_label("Discard draft").focus();
        h.run_steps(2);
        h.key_press(egui::Key::Space);
        settle(&mut h);
        assert!(h.state().keyword_input.is_empty());
        assert!(h.state().can_close_catalogue());
    }
}

#[test]
fn rejected_keyword_edit_preserves_the_draft() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    h.get_by_label("Add keyword").click();
    h.get_by_label("Add keyword")
        .type_text("unfinished keyword");
    let context = open_catalogue(&fixture.path()).unwrap();
    context
        .catalog()
        .connection()
        .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
        .unwrap();
    h.get_by_label("Add").click();
    settle(&mut h);
    assert_eq!(h.state().keyword_input, "unfinished keyword");
    assert!(context.catalog().asset_keywords(1).unwrap().is_empty());
    assert!(h.state().status.contains("selected asset changed"));
}

#[test]
fn rating_edit_refuses_a_reused_asset_id() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    let context = open_catalogue(&fixture.path()).unwrap();
    context
        .catalog()
        .connection()
        .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
        .unwrap();
    h.get_by_label("Rating 5").click();
    settle(&mut h);
    assert!(context.catalog().annotation(1).unwrap().is_none());
    assert!(
        h.state().status.contains("selected asset changed"),
        "{}",
        h.state().status
    );
}

#[test]
fn refresh_menu_refuses_a_reused_asset_id() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    open_asset_menu(&mut h, "Red.bmp");

    let context = open_catalogue(&fixture.path()).unwrap();
    let path = fixture.dir.path().join("Replacement.bmp");
    std::fs::write(&path, bmp([100, 180, 40])).unwrap();
    context
        .catalog()
        .connection()
        .execute(
            "UPDATE asset SET uid='replacement', path=?1, name='Replacement.bmp' WHERE id=1",
            [path.to_str().unwrap()],
        )
        .unwrap();
    let replacement = context.catalog().asset(1).unwrap().unwrap();
    h.get_by_label("Refresh").click();
    settle(&mut h);
    assert_eq!(context.catalog().asset(1).unwrap().unwrap(), replacement);
    assert!(h.state().status.contains("different asset"));
}

#[test]
fn original_file_actions_report_the_clicked_missing_file_in_grid_and_list() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let missing = fixture.dir.path().join("missing.bmp");
        assert!(!missing.exists());
        open_catalogue(&fixture.path())
            .unwrap()
            .catalog()
            .connection()
            .execute(
                "UPDATE asset SET path=?1 WHERE id=1",
                [missing.to_str().unwrap()],
            )
            .unwrap();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        for item in ["Open original", applications::REVEAL_LABEL] {
            h.get(
                By::new()
                    .label("Blue.bmp")
                    .role(egui::accesskit::Role::Button),
            )
            .click();
            settle(&mut h);
            open_asset_menu(&mut h, "Red.bmp");
            h.get_by_label(item).click();
            settle(&mut h);
            assert!(
                h.state().status.contains("Cannot access original file")
                    && h.state().status.contains("missing.bmp"),
                "{}",
                h.state().status
            );
        }
    }
}

#[test]
fn open_with_menu_targets_clicked_asset_in_grid_and_list() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let catalogue = open_catalogue(&fixture.path()).unwrap();
        catalogue
            .catalog()
            .connection()
            .execute(
                "UPDATE asset SET path=?1 WHERE id=2",
                [fixture.dir.path().join("Blue.bmp").to_str().unwrap()],
            )
            .unwrap();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.state_mut()
            .applications
            .add("Test editor".into(), fixture.dir.path().join("editor"))
            .unwrap();
        h.get_by_label(mode).click();
        settle(&mut h);
        open_asset_menu(&mut h, "Blue.bmp");
        h.get(
            By::new()
                .label("Open With")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        h.run_steps(2);
        assert!(h.query_by_label("Other…").is_some());
        h.get_by_label("Test editor").click();
        settle(&mut h);
        assert!(
            h.state().status.contains("Blue.bmp"),
            "{}",
            h.state().status
        );
    }
}

fn navigate_to(h: &mut Harness<'_, App>, key: egui::Key, label: &str, role: egui::Role) {
    for _ in 0..100 {
        if h.query(By::new().label(label).role(role))
            .is_some_and(|node| node.is_focused())
        {
            return;
        }
        h.key_press(key);
        h.run_steps(3);
    }
    panic!("{key:?} did not reach {label}");
}

#[test]
fn keyboard_collection_membership_from_grid_and_list_returns_focus_to_the_asset() {
    use egui::{Key, Role};
    for mode in [ViewMode::Grid, ViewMode::List] {
        let fixture = Fixture::new();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        let album = ctx.catalog().insert_collection("Album").unwrap();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.state_mut().view_mode = mode;
        settle(&mut h);
        navigate_to(&mut h, Key::Tab, "Blue.bmp", Role::Button);
        h.key_press(Key::Enter);
        settle(&mut h);
        assert_eq!(h.state().selection.primary, Some(2));
        navigate_to(&mut h, Key::Tab, "Rating 4", Role::Button);
        h.key_press(Key::Num4);
        settle(&mut h);
        assert_eq!(ctx.catalog().annotation(2).unwrap().unwrap().rating, 4);
        navigate_to(&mut h, Key::Tab, "Blue.bmp", Role::Button);
        for expected in [vec![2], vec![]] {
            h.key_press_modifiers(egui::Modifiers::SHIFT, Key::F10);
            h.run_steps(4);
            navigate_to(&mut h, Key::ArrowDown, "Collections", Role::Button);
            h.key_press(Key::ArrowRight);
            h.run_steps(4);
            assert!(h
                .get(By::new().label("Album").role(Role::CheckBox))
                .is_focused());
            h.key_press(Key::Space);
            settle(&mut h);
            assert_eq!(ctx.catalog().collection_assets(album).unwrap(), expected);
            assert!(h
                .get(By::new().label("Blue.bmp").role(Role::Button))
                .is_focused());
        }
        h.key_press(Key::Menu);
        h.run_steps(4);
        assert!(h.query_by_label("Open original").is_some());
        h.key_press(Key::Escape);
        settle(&mut h);
        assert!(h.query_by_label("Open original").is_none());
        assert!(h
            .get(By::new().label("Blue.bmp").role(Role::Button))
            .is_focused());
    }
}

#[test]
fn keyboard_removal_from_the_current_collection_keeps_focus_in_the_browser() {
    use egui::{Key, Role};
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    for i in 0..18 {
        ctx.catalog()
            .insert_collection(&format!("Album {i:02}"))
            .unwrap();
    }
    let album = ctx.catalog().insert_collection("Trips").unwrap();
    for id in [1, 2] {
        ctx.catalog().add_to_collection(album, id).unwrap();
    }
    let mut h = fixture.harness([1100.0, 720.0]);
    h.state_mut()
        .select_collection(album, egui::Modifiers::NONE);
    settle(&mut h);
    navigate_to(&mut h, Key::Tab, "Red.bmp", Role::Button);
    for remaining in [vec![2], vec![]] {
        h.key_press(Key::Menu);
        h.run_steps(4);
        navigate_to(&mut h, Key::ArrowDown, "Collections", Role::Button);
        h.key_press(Key::ArrowRight);
        h.run_steps(4);
        let first = h
            .get(By::new().label("Album 00").role(Role::CheckBox))
            .rect();
        navigate_to(&mut h, Key::ArrowDown, "Trips", Role::CheckBox);
        h.run_steps(20);
        let last = h.get(By::new().label("Trips").role(Role::CheckBox)).rect();
        assert!(
            last.center().y <= first.top() + 240.0,
            "last album should scroll into view"
        );
        h.key_press(Key::Space);
        settle(&mut h);
        assert_eq!(ctx.catalog().collection_assets(album).unwrap(), remaining);
        if remaining.is_empty() {
            assert!(h.get_by_label(search_control::SEARCH_HELP).is_focused());
        } else {
            assert!(h
                .get(By::new().label("Blue.bmp").role(Role::Button))
                .is_focused());
        }
    }
}

#[test]
fn assistive_context_menu_targets_the_requested_asset_and_rejects_a_replacement() {
    use egui::{accesskit, Key, Role};
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let album = ctx.catalog().insert_collection("Album").unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    let asset = h.get(By::new().label("Blue.bmp").role(Role::Button));
    assert!(asset
        .accesskit_node()
        .data()
        .supports_action(accesskit::Action::ShowContextMenu));
    let (target_node, target_tree) = asset.accesskit_node().locate();
    h.event(egui::Event::AccessKitActionRequest(
        accesskit::ActionRequest {
            action: accesskit::Action::ShowContextMenu,
            target_node,
            target_tree,
            data: None,
        },
    ));
    h.run_steps(4);
    assert_eq!(h.state().selection.primary, Some(2));
    navigate_to(&mut h, Key::ArrowDown, "Collections", Role::Button);
    h.key_press(Key::ArrowRight);
    h.run_steps(4);
    assert!(h
        .get(By::new().label("Album").role(Role::CheckBox))
        .is_focused());
    ctx.catalog().connection().execute_batch(
        "DELETE FROM asset WHERE id=2;
         INSERT INTO asset(id,uid,path,name) VALUES(2,'replacement','/synthetic/New.bmp','New.bmp');"
    ).unwrap();
    h.key_press(Key::Space);
    settle(&mut h);
    assert!(
        h.state().status.contains("selected asset changed"),
        "{}",
        h.state().status
    );
    assert!(ctx.catalog().collection_assets(album).unwrap().is_empty());
}

#[test]
fn interaction_context_menu_targets_clicked_asset_and_removes_from_active_collection() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        ctx.catalog().insert_collection("Favourites").unwrap();
        ctx.catalog().insert_collection("Album").unwrap();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
        settle(&mut h);
        h.get(
            By::new()
                .label("Blue.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_secondary();
        settle(&mut h);
        assert_eq!(h.state().selection.primary, Some(2));
        click_collection_checkbox(&mut h, "Favourites");
        assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![2]);
        h.get(
            By::new()
                .label("Blue.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_secondary();
        settle(&mut h);
        click_collection_checkbox(&mut h, "Album");
        h.get_by_label("Favourites").click();
        settle(&mut h);
        h.get_by_label("Album").click_modifiers(egui::Modifiers {
            ctrl: true,
            ..Default::default()
        });
        settle(&mut h);
        h.get(
            By::new()
                .label("Blue.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_secondary();
        settle(&mut h);
        click_collection_checkbox(&mut h, "Favourites");
        assert_eq!(
            h.state().assets.iter().map(|a| a.id).collect::<Vec<_>>(),
            vec![2]
        );
        assert_eq!(h.state().selection.primary, Some(2));
        h.get_by_label("Album").click_modifiers(egui::Modifiers {
            ctrl: true,
            ..Default::default()
        });
        settle(&mut h);
        assert!(h.state().assets.is_empty());
        assert!(h.state().selection.primary.is_none());
        assert!(ctx.catalog().collection_assets(1).unwrap().is_empty());
        assert_eq!(ctx.catalog().collection_assets(2).unwrap(), vec![2]);
        assert_eq!(ctx.catalog().stats().unwrap().assets, 3);
    }
}

#[test]
fn interaction_collection_drag_and_context_menu_report_failure() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog().insert_collection("Album").unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    open_asset_menu(&mut h, "Red.bmp");
    click_collection_checkbox(&mut h, "Album");
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![1]);
    ctx.catalog()
        .connection()
        .execute_batch(
            "CREATE TRIGGER reject_drop BEFORE INSERT ON collection_asset
         BEGIN SELECT RAISE(ABORT, 'synthetic drop failure'); END;",
        )
        .unwrap();
    let target = h.get_by_label("Album").rect().center();
    drag_to(&mut h, "Blue.bmp", target);
    release_at(&mut h, target);
    assert!(h.state().status.contains("synthetic drop failure"));
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![1]);
}

#[test]
fn interaction_edit_search_and_reopen() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get_by_label("Photos").click();
    settle(&mut h);
    assert_eq!(h.state().assets.len(), 2);
    h.get_by_label(search_control::SEARCH_HELP).click();
    h.get_by_label(search_control::SEARCH_HELP).type_text("Red");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().assets.len(), 1);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    assert_eq!(h.state().selection.primary, Some(1));
    h.get_by_label("Rating 5").click();
    settle(&mut h);
    for name in icatalog_catalog::CATEGORY_NAMES.iter().skip(1) {
        assert!(h.query_by_label(&format!("Category {name}")).is_some());
    }
    h.get_by_label("Category Teal").click();
    settle(&mut h);
    h.get_by_label("Add keyword").click();
    h.get_by_label("Add keyword").type_text("Favourite");
    h.run_steps(2);
    h.get_by_label("Add").click();
    settle(&mut h);
    let reopened = open_catalogue(&fixture.path()).unwrap();
    let annotation = reopened.catalog().annotation(1).unwrap().unwrap();
    assert_eq!(annotation.rating, 5);
    assert_eq!(annotation.label, 8);
    assert_eq!(
        h.get(By::new().label("Red.bmp").role(egui::Role::Button))
            .accesskit_node()
            .description()
            .as_deref(),
        Some("Category Teal")
    );
    assert_eq!(
        reopened.catalog().asset_keywords(1).unwrap()[0].name,
        "Favourite"
    );
    h.get_by_label("Clear search").click();
    settle(&mut h);
    assert_eq!(h.state().assets.len(), 2);
    h.get_by_label("List").click();
    settle(&mut h);
    assert_eq!(h.state().view_mode, ViewMode::List);
    assert_eq!(
        h.get(By::new().label("Red.bmp").role(egui::Role::Button))
            .accesskit_node()
            .description()
            .as_deref(),
        Some("Category Teal")
    );
}

#[test]
fn interaction_collections_create_add_search_remove_and_reopen() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get_by_label("New Collection…").click();
    settle(&mut h);
    assert!(h.get_by_label("Create").accesskit_node().is_disabled());
    h.get_by_label("Name").type_text("Favourites");
    h.run_steps(2);
    h.get_by_label("Create").click();
    settle(&mut h);
    assert!(h.state().create_collection.is_none());
    assert_eq!(h.state().collections.len(), 1);
    assert_eq!(h.state().collection_counts.get(&1), Some(&0));
    h.get_by_label("Favourites").click();
    settle(&mut h);
    assert!(h.state().assets.is_empty());
    assert!(h
        .query_by_label("Add selected asset to Favourites")
        .is_none());
    h.get_by_label("All").click();
    settle(&mut h);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    open_asset_menu(&mut h, "Red.bmp");
    click_collection_checkbox(&mut h, "Favourites");
    assert_eq!(h.state().selection.primary, Some(1));
    assert_eq!(h.state().collection_counts.get(&1), Some(&1));
    h.get_by_label("Favourites").click();
    settle(&mut h);
    assert_eq!(
        h.state()
            .assets
            .iter()
            .map(|asset| asset.id)
            .collect::<Vec<_>>(),
        vec![1]
    );
    h.get_by_label(search_control::SEARCH_HELP).click();
    h.get_by_label(search_control::SEARCH_HELP)
        .type_text("Blue");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert!(h.state().assets.is_empty());
    h.get_by_label("Clear search").click();
    settle(&mut h);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    let reopened = open_catalogue(&fixture.path()).unwrap();
    assert_eq!(reopened.catalog().collection_assets(1).unwrap(), vec![1]);
    assert_eq!(
        reopened.catalog().asset(1).unwrap().unwrap().folder_id,
        Some(1)
    );
    open_asset_menu(&mut h, "Red.bmp");
    click_collection_checkbox(&mut h, "Favourites");
    assert!(h.state().assets.is_empty());
    assert!(h.state().selection.primary.is_none());
    assert!(reopened.catalog().collection_assets(1).unwrap().is_empty());
    assert_eq!(h.state().collection_counts.get(&1), Some(&0));
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get_by_label("Favourites").click();
    settle(&mut h);
    assert!(h.state().assets.is_empty());
    assert_eq!(h.state().collections.len(), 1);
}

#[test]
fn interaction_collection_write_failure_preserves_membership_and_recovers() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let album = ctx.catalog().insert_collection("Album").unwrap();
    ctx.catalog().add_to_collection(album, 1).unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    ctx.catalog()
        .connection()
        .execute_batch(
            "CREATE TRIGGER reject_removal BEFORE DELETE ON collection_asset
         BEGIN SELECT RAISE(ABORT, 'synthetic membership failure'); END;",
        )
        .unwrap();
    open_asset_menu(&mut h, "Red.bmp");
    click_collection_checkbox(&mut h, "Album");
    assert!(h.state().status.contains("synthetic membership failure"));
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![1]);
    open_asset_menu(&mut h, "Red.bmp");
    h.get(
        By::new()
            .label("Collections")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    h.run_steps(2);
    assert!(!h
        .get(
            By::new()
                .label("Album")
                .role(egui::accesskit::Role::CheckBox)
        )
        .accesskit_node()
        .is_disabled());
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    ctx.catalog()
        .connection()
        .execute_batch("DROP TRIGGER reject_removal")
        .unwrap();
    open_asset_menu(&mut h, "Red.bmp");
    click_collection_checkbox(&mut h, "Album");
    assert!(ctx.catalog().collection_assets(1).unwrap().is_empty());
}

#[test]
fn interaction_create_collection_modal_cancel_escape_and_backdrop_do_not_write() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    for dismissal in ["cancel", "escape", "backdrop"] {
        h.get_by_label("New Collection…").click();
        settle(&mut h);
        assert!(h
            .state()
            .create_collection
            .as_ref()
            .unwrap()
            .name
            .is_empty());
        // The input takes focus automatically when the modal opens.
        h.get_by_label("Name").type_text("Discard me");
        h.run_steps(2);
        assert!(h
            .get_by_label("New Collection…")
            .accesskit_node()
            .is_disabled());
        match dismissal {
            "cancel" => h.get_by_label("Cancel").click(),
            "escape" => h.key_press(egui::Key::Escape),
            _ => h
                .get(
                    By::new()
                        .label("Green.bmp")
                        .role(egui::accesskit::Role::Button),
                )
                .click(),
        }
        settle(&mut h);
        assert!(h.state().create_collection.is_none());
        assert!(h.state().worker.is_none());
        assert!(h.state().collections.is_empty());
        assert_eq!(
            h.state().selection.primary,
            Some(1),
            "backdrop must block asset selection"
        );
    }
    assert!(open_catalogue(&fixture.path())
        .unwrap()
        .catalog()
        .all_collections()
        .unwrap()
        .is_empty());
}

#[test]
fn interaction_create_collection_modal_failure_retry_and_busy_controls() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "CREATE TRIGGER reject_collection BEFORE INSERT ON collection
         BEGIN SELECT RAISE(ABORT, 'synthetic creation failure'); END;",
        )
        .unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get_by_label("New Collection…").click();
    settle(&mut h);
    h.get_by_label("Name").type_text("Retry album");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    let dialog = h.state().create_collection.as_ref().unwrap();
    assert_eq!(dialog.name, "Retry album");
    assert!(dialog
        .error
        .as_ref()
        .unwrap()
        .contains("synthetic creation failure"));
    assert!(!dialog.pending);
    assert!(ctx.catalog().all_collections().unwrap().is_empty());
    ctx.catalog()
        .connection()
        .execute_batch("DROP TRIGGER reject_collection; BEGIN EXCLUSIVE")
        .unwrap();
    h.get_by_label("Create").click();
    h.run_steps(3);
    assert!(h.state().create_collection.as_ref().unwrap().pending);
    assert!(h.get_by_label("Create").accesskit_node().is_disabled());
    assert!(h.get_by_label("Cancel").accesskit_node().is_disabled());
    assert!(h
        .get_by_label("Close dialog")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Close dialog").click();
    h.run_steps(2);
    assert!(h.state().create_collection.as_ref().unwrap().pending);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().create_collection.is_some());
    ctx.catalog().connection().execute_batch("COMMIT").unwrap();
    settle(&mut h);
    assert!(h.state().create_collection.is_none());
    let collections = ctx.catalog().all_collections().unwrap();
    assert_eq!(collections.len(), 1);
    assert_eq!(collections[0].name, "Retry album");
}

#[test]
#[ignore = "GPU image comparisons: task ui:visual"]
fn visual_snapshots() {
    let mut home_recent = recent::Controller::default();
    for path in [
        "/Pictures/Studio.icatalog",
        "/Volumes/Archive/Family.icatalog",
        "/Pictures/Library.icatalog",
    ] {
        home_recent.record(Path::new(path)).unwrap();
    }
    let mut home = Harness::builder()
        .allow_missing_glyphs()
        .with_size([1100.0, 720.0])
        .with_theme(egui::Theme::Dark)
        .with_options(
            SnapshotOptions::default()
                .output_path(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")),
        )
        .build_eframe(move |cc| {
            typography::configure(&cc.egui_ctx);
            Desktop::Home(Box::new(home::Home::for_test(home_recent)))
        });
    home.run();
    home.snapshot("catalogue-home");
    let recent_row = home.get_by_label("Library.icatalog /Pictures").rect();
    home.hover_at(recent_row.center());
    home.run_steps(2);
    home.snapshot("catalogue-home-recent-hover");
    let home_results = home.take_snapshot_results();
    let mut light_recent = recent::Controller::default();
    light_recent
        .record(Path::new("/Pictures/Library.icatalog"))
        .unwrap();
    let mut light_home = Harness::builder()
        .allow_missing_glyphs()
        .with_size([1100.0, 720.0])
        .with_theme(egui::Theme::Light)
        .with_options(
            SnapshotOptions::default()
                .output_path(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")),
        )
        .build_eframe(move |cc| {
            typography::configure(&cc.egui_ctx);
            Desktop::Home(Box::new(home::Home::for_test(light_recent)))
        });
    light_home.run();
    let light_row = light_home.get_by_label("Library.icatalog /Pictures").rect();
    light_home.hover_at(light_row.center());
    light_home.run_steps(2);
    light_home.snapshot("catalogue-home-recent-hover-light");
    let light_home_results = light_home.take_snapshot_results();

    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    // Hosted Mesa and local Metal differ by at most two channel levels at
    // thumbnail edges and antialiased glyphs in these reviewed snapshots.
    // Keep zero failed pixels and the normal tolerance on other snapshots.
    let linux_pixel_rounding_options = h
        .options()
        .clone()
        .threshold(egui_kittest::OsThreshold::new(0.6).linux(1.0));
    let linux_glyph_rounding_options = h
        .options()
        .clone()
        .threshold(egui_kittest::OsThreshold::new(0.6).linux(3.0));
    h.run();
    h.snapshot("catalogue-grid");
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    h.event(egui::Event::PointerGone);
    h.run();
    h.snapshot("catalogue-details");
    h.get_by_label("List").click();
    settle(&mut h);
    h.event(egui::Event::PointerGone);
    h.run();
    h.snapshot("catalogue-list");
    let mut narrow = fixture.harness([800.0, 600.0]);
    narrow.run();
    narrow.snapshot_options("catalogue-narrow", &linux_pixel_rounding_options);
    let mut results = h.take_snapshot_results();
    results.extend(home_results);
    results.extend(light_home_results);
    for (name, theme, size) in [
        ("catalogue-search", egui::Theme::Dark, [800.0, 600.0]),
        (
            "catalogue-search-light",
            egui::Theme::Light,
            [1100.0, 720.0],
        ),
    ] {
        let mut search = fixture.harness_with_display(size, 1.0, theme);
        search.get_by_label(search_control::SEARCH_HELP).click();
        search
            .get_by_label(search_control::SEARCH_HELP)
            .type_text("a long folder/path with text to scroll");
        settle(&mut search);
        search.event(egui::Event::PointerGone);
        search.run();
        if name == "catalogue-search" {
            search.snapshot_options(name, &linux_pixel_rounding_options);
        } else {
            search.snapshot(name);
        }
        results.extend(search.take_snapshot_results());
    }

    results.extend(narrow.take_snapshot_results());
    let expanded_fixture = Fixture::new();
    let expanded_ctx = open_catalogue(&expanded_fixture.path()).unwrap();
    for index in 0..40 {
        let id = expanded_ctx
            .catalog()
            .insert_collection(&format!("Collection {index:02}"))
            .unwrap();
        if index == 39 {
            expanded_ctx.catalog().add_to_collection(id, 1).unwrap();
        }
    }
    let mut expanded = expanded_fixture.harness([800.0, 600.0]);
    settle(&mut expanded);
    expanded.event(egui::Event::PointerGone);
    expanded.run();
    expanded.snapshot_options(
        "catalogue-collections-expanded",
        &linux_glyph_rounding_options,
    );
    results.extend(expanded.take_snapshot_results());
    expanded.get_by_label("Collection 39").scroll_to_me();
    settle(&mut expanded);
    expanded.event(egui::Event::PointerGone);
    expanded.run();
    expanded.snapshot_options(
        "catalogue-collections-scrolled",
        &linux_glyph_rounding_options,
    );
    results.extend(expanded.take_snapshot_results());
    let folders_fixture = Fixture::new();
    let device_name = "A very long device name that should truncate inside the sidebar";
    seed_folder_tree(&folders_fixture, device_name);
    for (name, theme) in [
        ("catalogue-folders", egui::Theme::Dark),
        ("catalogue-folders-light", egui::Theme::Light),
    ] {
        let mut folders = folders_fixture.harness_with_display([800.0, 600.0], 1.0, theme);
        folders.get_by_label(device_name).click();
        settle(&mut folders);
        folders.state_mut().expanded.insert(1);
        folders.event(egui::Event::PointerGone);
        folders.run();
        folders.snapshot(name);
        results.extend(folders.take_snapshot_results());
    }
    source_tests::visual_snapshots(&mut results);
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let id = ctx.catalog().insert_collection("Favourites").unwrap();
    ctx.catalog().add_to_collection(id, 1).unwrap();
    ctx.catalog().add_to_collection(id, 2).unwrap();
    let album = ctx.catalog().insert_collection("Album").unwrap();
    ctx.catalog().add_to_collection(album, 1).unwrap();
    let mut collections = fixture.harness([1100.0, 720.0]);
    collections.get_by_label("Favourites").click();
    settle(&mut collections);
    collections
        .get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
    settle(&mut collections);
    collections.event(egui::Event::PointerGone);
    collections.run();
    collections.snapshot("catalogue-collections");
    results.extend(collections.take_snapshot_results());
    let mut collections_light =
        fixture.harness_with_display([800.0, 600.0], 1.0, egui::Theme::Light);
    collections_light.event(egui::Event::PointerGone);
    collections_light.run();
    collections_light
        .snapshot_options("catalogue-collections-light", &linux_pixel_rounding_options);
    results.extend(collections_light.take_snapshot_results());
    collections_light
        .get_by_label("Favourites")
        .click_secondary();
    settle(&mut collections_light);
    collections_light
        .get_by_label("Convert to Smart Collection…")
        .click();
    settle(&mut collections_light);
    ensure_smart_rule(&mut collections_light, "Format");
    collections_light.get_by_label("Format").click();
    collections_light.run_steps(2);
    collections_light.get_by_label("Format").type_text("BMP");
    settle(&mut collections_light);
    collections_light.event(egui::Event::PointerGone);
    collections_light.run();
    collections_light.snapshot("catalogue-convert-smart");
    results.extend(collections_light.take_snapshot_results());
    collections.get_by_label("New Collection…").click();
    settle(&mut collections);
    collections.get_by_label("Name").type_text("Summer holiday");
    collections.event(egui::Event::PointerGone);
    collections.run();
    collections.snapshot("catalogue-create-collection");
    results.extend(collections.take_snapshot_results());
    collections.get_by_label("Smart Collection").click();
    settle(&mut collections);
    collections.run_steps(10); // Let the taller modal finish moving to its centre.
    ensure_smart_rule(&mut collections, "Format");
    collections.get_by_label("Format").click();
    collections.run_steps(2);
    collections.get_by_label("Format").type_text("JPEG");
    settle(&mut collections);
    collections.event(egui::Event::PointerGone);
    collections.run();
    collections.snapshot("catalogue-create-smart");
    results.extend(collections.take_snapshot_results());
    collections.get_by_label("Cancel").click();
    settle(&mut collections);
    collections
        .get(
            By::new()
                .label("Blue.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(egui::Modifiers {
            ctrl: true,
            ..Default::default()
        });
    settle(&mut collections);
    collections.ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique("file-manager-snapshot"), true);
    });
    collections
        .get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_secondary();
    settle(&mut collections);
    collections
        .get(
            By::new()
                .label("Collections")
                .role(egui::accesskit::Role::Button),
        )
        .click();
    collections.run_steps(2);
    collections.event(egui::Event::PointerGone);
    collections.run();
    collections.snapshot("catalogue-collection-menu");
    results.extend(collections.take_snapshot_results());
    collections.key_press(egui::Key::Escape);
    settle(&mut collections);
    open_asset_menu(&mut collections, "Red.bmp");
    open_category_submenu(&mut collections);
    collections.event(egui::Event::PointerGone);
    collections.run();
    collections.snapshot("catalogue-category-menu");
    results.extend(collections.take_snapshot_results());
    collections.key_press(egui::Key::Escape);
    settle(&mut collections);
    let target = collections.get_by_label("Favourites").rect().center();
    drag_to(&mut collections, "Blue.bmp", target);
    collections.snapshot("catalogue-collection-drop");
    results.extend(collections.take_snapshot_results());
    collections.key_press(egui::Key::Escape);
    release_at(&mut collections, target);
    let portfolio = ctx.catalog().insert_collection("Portfolio").unwrap();
    ctx.catalog().add_to_collection(portfolio, 1).unwrap();
    ctx.catalog().add_to_collection(portfolio, 3).unwrap();
    let mut multiple = fixture.harness([1100.0, 720.0]);
    multiple.get_by_label("Favourites").click();
    settle(&mut multiple);
    multiple
        .get_by_label("Portfolio")
        .click_modifiers(egui::Modifiers {
            ctrl: true,
            ..Default::default()
        });
    settle(&mut multiple);
    multiple.event(egui::Event::PointerGone);
    multiple.run();
    multiple.snapshot("catalogue-collections-multiple");
    results.extend(multiple.take_snapshot_results());
    let mut assets = fixture.harness([1100.0, 720.0]);
    assets
        .get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
    settle(&mut assets);
    assets
        .get(
            By::new()
                .label("Green.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click_modifiers(egui::Modifiers {
            shift: true,
            ..Default::default()
        });
    settle(&mut assets);
    assets.event(egui::Event::PointerGone);
    assets.run();
    assets.snapshot("catalogue-assets-multiple");
    results.extend(assets.take_snapshot_results());
    assets.get_by_label("List").click();
    settle(&mut assets);
    assets.event(egui::Event::PointerGone);
    assets.run();
    assets.snapshot("catalogue-assets-list");
    results.extend(assets.take_snapshot_results());
    assets.get_by_label("Grid").click();
    settle(&mut assets);
    let red = asset_rect(&assets, "Red.bmp");
    let blue = asset_rect(&assets, "Blue.bmp");
    let start = egui::pos2(blue.right() + 5.0, blue.bottom() + 1.0);
    let end = red.min + egui::vec2(3.0, 3.0);
    begin_rectangle(&mut assets, start, end, egui::Modifiers::NONE);
    assets.snapshot("catalogue-assets-rectangle");
    results.extend(assets.take_snapshot_results());
    release_at(&mut assets, end);

    let long_name = "A very long collection name that must leave room for its count";
    let long = ctx.catalog().insert_collection(long_name).unwrap();
    for asset in [1, 2, 3] {
        ctx.catalog().add_to_collection(long, asset).unwrap();
    }
    ctx.catalog()
        .insert_collection("An empty collection with another long name")
        .unwrap();
    let mut counts = fixture.harness([800.0, 600.0]);
    counts.get_by_label(long_name).click();
    settle(&mut counts);
    counts.event(egui::Event::PointerGone);
    counts.run();
    counts.snapshot_options("catalogue-collection-counts", &linux_pixel_rounding_options);
    results.extend(counts.take_snapshot_results());

    let rich_fixture = Fixture::new();
    seed_list_metadata(&rich_fixture);
    let path_fixture = Fixture::new();
    let path_ctx = open_catalogue(&path_fixture.path()).unwrap();
    path_ctx
        .catalog()
        .connection()
        .execute(
            "UPDATE asset SET path=?1 WHERE id=1",
            ["/synthetic/Photos/a long folder name/旅行の写真/another long folder/Red.bmp"],
        )
        .unwrap();
    path_ctx
        .catalog()
        .connection()
        .execute("INSERT INTO annotation(asset_id,label) VALUES(1,8)", [])
        .unwrap();
    let catalog = path_ctx.catalog();
    for name in ["Checkerboard", "Red"] {
        let keyword = catalog.ensure_keyword(name, None).unwrap();
        catalog.add_asset_keyword(1, keyword).unwrap();
    }
    for (name, theme) in [
        ("catalogue-inspector-path", egui::Theme::Dark),
        ("catalogue-inspector-path-light", egui::Theme::Light),
    ] {
        let mut inspector = path_fixture.harness_with_display([800.0, 600.0], 1.0, theme);
        inspector
            .get(
                By::new()
                    .label("Red.bmp")
                    .role(egui::accesskit::Role::Button),
            )
            .click();
        settle(&mut inspector);
        inspector.event(egui::Event::PointerGone);
        inspector.run();
        inspector.snapshot_options(name, &linux_pixel_rounding_options);
        results.extend(inspector.take_snapshot_results());
    }
    for (name, theme, scroll) in [
        ("catalogue-inspector-metadata", egui::Theme::Dark, false),
        (
            "catalogue-inspector-scrolled-light",
            egui::Theme::Light,
            true,
        ),
    ] {
        let size = if scroll {
            [800.0, 480.0]
        } else {
            [800.0, 600.0]
        };
        let mut inspector = rich_fixture.harness_with_display(size, 1.0, theme);
        inspector
            .get(
                By::new()
                    .label("Red.bmp")
                    .role(egui::accesskit::Role::Button),
            )
            .click();
        settle(&mut inspector);
        if scroll {
            inspector.get_by_label("Add").scroll_to_me();
            settle(&mut inspector);
        }
        inspector.event(egui::Event::PointerGone);
        inspector.run();
        let options = if scroll {
            &linux_glyph_rounding_options
        } else {
            &linux_pixel_rounding_options
        };
        inspector.snapshot_options(name, options);
        results.extend(inspector.take_snapshot_results());
    }
    let mut rich = rich_fixture.harness([1100.0, 720.0]);
    rich.get_by_label("List").click();
    settle(&mut rich);
    rich.event(egui::Event::PointerGone);
    rich.run();
    // Run 46077916213: reviewed Linux images differ by at most 2/255 per
    // channel; isolated text-edge pixels need YIQ 3.0 (zero failures).
    rich.snapshot_options("catalogue-list-metadata", &linux_glyph_rounding_options);
    results.extend(rich.take_snapshot_results());
    let mut rich_narrow = rich_fixture.harness([800.0, 600.0]);
    rich_narrow.get_by_label("List").click();
    settle(&mut rich_narrow);
    rich_narrow.event(egui::Event::PointerGone);
    rich_narrow.run();
    rich_narrow.snapshot_options("catalogue-list-narrow", &linux_glyph_rounding_options);
    results.extend(rich_narrow.take_snapshot_results());
    for (name, scale, theme) in [
        ("catalogue-list-light", 1.0, egui::Theme::Light),
        ("catalogue-list-retina", 2.0, egui::Theme::Dark),
    ] {
        let mut display = rich_fixture.harness_with_display([1100.0, 720.0], scale, theme);
        display.get_by_label("List").click();
        settle(&mut display);
        display.event(egui::Event::PointerGone);
        display.run();
        display.snapshot_options(name, &linux_glyph_rounding_options);
        results.extend(display.take_snapshot_results());
    }
    let smart_fixture = Fixture::new();
    seed_list_metadata(&smart_fixture);
    let smart_ctx = open_catalogue(&smart_fixture.path()).unwrap();
    let id = smart_ctx
        .catalog()
        .insert_collection("Highly rated")
        .unwrap();
    smart_ctx
        .catalog()
        .set_smart_rules(
            id,
            &icatalog_catalog::SmartRules {
                min_rating: Some(4),
                max_rating: Some(5),
                ..Default::default()
            },
        )
        .unwrap();
    let mut smart = smart_fixture.harness([1100.0, 720.0]);
    smart.get_by_label("Highly rated (Smart)").click();
    settle(&mut smart);
    smart.event(egui::Event::PointerGone);
    smart.run();
    smart.snapshot("catalogue-smart");
    results.extend(smart.take_snapshot_results());
    smart.get_by_label("Highly rated (Smart)").click_secondary();
    settle(&mut smart);
    smart.get_by_label("Edit Rules…").click();
    settle(&mut smart);
    smart.run_steps(10);
    smart.event(egui::Event::PointerGone);
    smart.run();
    smart.snapshot("catalogue-smart-rules");
    results.extend(smart.take_snapshot_results());
    let mut rules_light =
        smart_fixture.harness_with_display([800.0, 600.0], 1.0, egui::Theme::Light);
    rules_light.event(egui::Event::PointerGone);
    rules_light.run();
    rules_light.snapshot_options("catalogue-smart-light", &linux_pixel_rounding_options);
    results.extend(rules_light.take_snapshot_results());
    rules_light
        .get_by_label("Highly rated (Smart)")
        .click_secondary();
    settle(&mut rules_light);
    rules_light.get_by_label("Edit Rules…").click();
    settle(&mut rules_light);
    rules_light.event(egui::Event::PointerGone);
    rules_light.run();
    rules_light.snapshot("catalogue-smart-rules-light");
    results.extend(rules_light.take_snapshot_results());
    let mut preview = smart_fixture.harness([800.0, 600.0]);
    preview
        .get_by_label("Highly rated (Smart)")
        .click_secondary();
    settle(&mut preview);
    preview.get_by_label("Edit Rules…").click();
    settle(&mut preview);
    ensure_smart_rule(&mut preview, "Camera Contains");
    preview.get_by_label("Camera Contains").click();
    preview.run_steps(2);
    preview.get_by_label("Camera Contains").type_text("Sony");
    settle(&mut preview);
    preview.event(egui::Event::PointerGone);
    preview.run();
    preview.snapshot_options(
        "catalogue-smart-preview-empty",
        &linux_pixel_rounding_options,
    );
    results.extend(preview.take_snapshot_results());
    smart.get_by_label("Cancel").click();
    settle(&mut smart);
    smart.get_by_label("Highly rated (Smart)").click_secondary();
    settle(&mut smart);
    smart.event(egui::Event::PointerGone);
    smart.run();
    smart.snapshot("catalogue-rename-menu");
    results.extend(smart.take_snapshot_results());
    smart.get_by_label("Rename…").click();
    settle(&mut smart);
    smart.event(egui::Event::PointerGone);
    smart.run();
    smart.snapshot("catalogue-rename-collection");
    results.extend(smart.take_snapshot_results());

    let mut manual = smart_fixture.harness([800.0, 600.0]);
    manual
        .get_by_label("Highly rated (Smart)")
        .click_secondary();
    settle(&mut manual);
    manual.get_by_label("Convert to Manual Collection…").click();
    settle(&mut manual);
    manual.event(egui::Event::PointerGone);
    manual.run();
    manual.snapshot("catalogue-convert-manual");
    results.extend(manual.take_snapshot_results());

    let grouped_fixture = Fixture::new();
    let grouped_ctx = open_catalogue(&grouped_fixture.path()).unwrap();
    let grouped_id = grouped_ctx
        .catalog()
        .insert_collection("Paintings")
        .unwrap();
    let grouped_rules = icatalog_catalog::SmartRules::from_json(r#"{"all":[{"any":[{"field":"format","value":"PTG, REB, CLIP"},{"field":"keyword","value":"painting"}]},{"field":"min-rating","value":4}]}"#).unwrap();
    grouped_ctx
        .catalog()
        .set_smart_rules(grouped_id, &grouped_rules)
        .unwrap();
    for (name, theme) in [
        ("catalogue-smart-grouped", egui::Theme::Dark),
        ("catalogue-smart-grouped-light", egui::Theme::Light),
    ] {
        let mut grouped = grouped_fixture.harness_with_display([800.0, 600.0], 1.0, theme);
        grouped.get_by_label("Paintings (Smart)").click_secondary();
        settle(&mut grouped);
        grouped.get_by_label("Edit Rules…").click();
        settle(&mut grouped);
        grouped.event(egui::Event::PointerGone);
        grouped.run();
        grouped.snapshot(name);
        results.extend(grouped.take_snapshot_results());
    }

    let sync_fixture = Fixture::new();
    let mut sync = sync_fixture.harness([800.0, 600.0]);
    sync.state_mut().open_sync_dialog(true);
    {
        let d = sync.state_mut().sync_dialog.as_mut().unwrap();
        d.url = "http://nas:8080".into();
        d.destination = Some("Library.sqlite".into());
    }
    settle(&mut sync);
    sync.snapshot_options("catalogue-connect", &linux_pixel_rounding_options);
    results.extend(sync.take_snapshot_results());
    sync.get_by_label("Cancel").click();
    settle(&mut sync);
    sync.state_mut().open_sync_dialog(false);
    settle(&mut sync);
    sync.snapshot_options("catalogue-sync-first", &linux_pixel_rounding_options);
    results.extend(sync.take_snapshot_results());
    sync.get_by_label("Cancel").click();
    settle(&mut sync);
    sync.state_mut().replica = true;
    sync.state_mut().sync_url = "http://nas:8080".into();
    sync.state_mut().open_sync_dialog(false);
    sync.state_mut().sync_dialog.as_mut().unwrap().result = Some(
        "conflicting user edits preserved in backup; local copy resynced at generation 42\nbackup: /catalogues/Library.rejected-20261031T120000Z.sqlite (your local edits before the resync)\nconflict: asset:example-photo\nuser-edit upload: 128 bytes\nsnapshot: 2097152 bytes".into());
    settle(&mut sync);
    sync.snapshot_options("catalogue-sync-conflict", &linux_glyph_rounding_options);
    results.extend(sync.take_snapshot_results());
    let mut light = sync_fixture.harness_with_display([800.0, 600.0], 1.0, egui::Theme::Light);
    light.state_mut().replica = true;
    light.state_mut().sync_url = "http://nas:8080".into();
    light.state_mut().open_sync_dialog(false);
    settle(&mut light);
    light.snapshot("catalogue-sync-light");
    results.extend(light.take_snapshot_results());

    let mut security = sync_fixture.harness([800.0, 600.0]);
    security.state_mut().open_sync_dialog(false);
    {
        let d = security.state_mut().sync_dialog.as_mut().unwrap();
        d.url = "https://nas:8443".into();
        d.token_file = Some("/security/icatalog-token.txt".into());
        d.ca_file = Some("/security/nas-ca.pem".into());
        d.error = Some(
            "The server refused these credentials. Choose the correct token file and retry.".into(),
        );
    }
    settle(&mut security);
    security.get_by_label("Security settings").click();
    settle(&mut security);
    security.event(egui::Event::PointerGone);
    security.run();
    security.snapshot("catalogue-sync-security");
    results.extend(security.take_snapshot_results());
    let standard_snapshot_options = h.options().clone();
    for (suffix, theme) in [("dark", egui::Theme::Dark), ("light", egui::Theme::Light)] {
        let mut settings = sync_fixture.harness_with_display([800.0, 600.0], 1.0, theme);
        settings.state_mut().open_settings();
        settle(&mut settings);
        settings.event(egui::Event::PointerGone);
        settings.run();
        let snapshot_options = if theme == egui::Theme::Dark {
            &linux_pixel_rounding_options
        } else {
            &standard_snapshot_options
        };
        settings.snapshot_options(
            format!("catalogue-settings-appearance-{suffix}"),
            snapshot_options,
        );
        results.extend(settings.take_snapshot_results());
        settings.get_by_label("Sync — current catalogue").click();
        settle(&mut settings);
        // Stable synthetic display path; no settings save occurs in this fixture.
        settings.state_mut().path = PathBuf::from("/catalogues/Library.icatalog");
        let dialog = settings.state_mut().settings_dialog.as_mut().unwrap();
        dialog.url = "https://nas:8443".into();
        dialog.token_file = Some("/security/icatalog-token.txt".into());
        dialog.ca_file = Some("/security/nas-ca.pem".into());
        dialog.remember_security_files = true;
        dialog.check_on_open = true;
        settings.event(egui::Event::PointerGone);
        settings.run();
        let snapshot_options = if theme == egui::Theme::Dark {
            &linux_pixel_rounding_options
        } else {
            &standard_snapshot_options
        };
        settings.snapshot_options(
            format!("catalogue-settings-sync-{suffix}"),
            snapshot_options,
        );
        results.extend(settings.take_snapshot_results());
        settings.get_by_label("Applications").click();
        settings
            .state_mut()
            .applications
            .add(
                "Image Editor".into(),
                if cfg!(windows) {
                    PathBuf::from(r"C:\Applications\Image Editor.exe")
                } else {
                    PathBuf::from("/Applications/Image Editor.app")
                },
            )
            .unwrap();
        settle(&mut settings);
        settings.event(egui::Event::PointerGone);
        settings.run();
        let snapshot_options = if theme == egui::Theme::Dark {
            &linux_pixel_rounding_options
        } else {
            &standard_snapshot_options
        };
        settings.snapshot_options(
            format!("catalogue-settings-applications-{suffix}"),
            snapshot_options,
        );
        results.extend(settings.take_snapshot_results());
        settings.get_by_label("Edit Image Editor").click();
        settle(&mut settings);
        settings.event(egui::Event::PointerGone);
        settings.run();
        let snapshot_options = if theme == egui::Theme::Dark {
            &linux_pixel_rounding_options
        } else {
            &standard_snapshot_options
        };
        settings.snapshot_options(
            format!("catalogue-settings-applications-edit-{suffix}"),
            snapshot_options,
        );
        results.extend(settings.take_snapshot_results());
    }
    let mut docked = rich_fixture.harness([1100.0, 720.0]);
    docked
        .get(
            By::new()
                .label("Red.bmp")
                .role(egui::accesskit::Role::Button),
        )
        .click();
    settle(&mut docked);
    docked
        .state_mut()
        .workspace
        .apply_all(vec![
            craft_ui::docking::Action::Move {
                panel: workspace::Panel::Collections,
                anchor: workspace::Panel::Folders,
                placement: craft_ui::docking::Placement::Tab { before: None },
            },
            craft_ui::docking::Action::Float {
                panel: workspace::Panel::Details,
                rect: [740.0, 100.0, 320.0, 500.0],
            },
        ])
        .unwrap();
    settle(&mut docked);
    docked.event(egui::Event::PointerGone);
    docked.run();
    docked.snapshot("catalogue-workspace-floating-tabs");
    results.extend(docked.take_snapshot_results());
    for panel in workspace::Panel::AUXILIARY {
        docked
            .state_mut()
            .workspace
            .set_visible(panel, false)
            .unwrap();
    }
    settle(&mut docked);
    docked.event(egui::Event::PointerGone);
    docked.run();
    docked.snapshot("catalogue-workspace-browser-only");
    results.extend(docked.take_snapshot_results());
    preview_tests::visual_snapshots(&mut results);
}

#[test]
fn interaction_busy_controls_and_failed_edit_recover() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    let lock = open_catalogue(&fixture.path()).unwrap();
    lock.catalog()
        .connection()
        .execute_batch("BEGIN EXCLUSIVE")
        .unwrap();
    h.get_by_label("Rating 5").click();
    h.run_steps(3);
    assert!(h.state().worker.is_some());
    assert!(h.get_by_label("Rating 4").accesskit_node().is_disabled());
    // Disabled clicks and shortcuts must not enqueue a second edit.
    h.get_by_label("Rating 4").click();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num3);
    h.run_steps(2);
    lock.catalog().connection().execute_batch("COMMIT").unwrap();
    settle(&mut h);
    assert_eq!(lock.catalog().annotation(1).unwrap().unwrap().rating, 5);
    assert!(!h.get_by_label("Rating 4").accesskit_node().is_disabled());
    lock.catalog().connection().execute_batch(
        "CREATE TRIGGER reject_annotation BEFORE UPDATE ON annotation BEGIN SELECT RAISE(ABORT, 'test write failure'); END;"
    ).unwrap();
    h.get_by_label("Rating 4").click();
    settle(&mut h);
    assert!(h.state().status.contains("test write failure"));
    assert_eq!(h.state().annotation.as_ref().unwrap().rating, 5);
    assert!(!h.get_by_label("Rating 4").accesskit_node().is_disabled());
}

#[test]
fn oversized_stored_thumbnail_is_skipped_before_decode() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let mut thumbnail = ctx.catalog().thumbnail(1, 256).unwrap().unwrap();
    thumbnail.bytes = vec![0; super::thumbnail_loader::MAX_ENCODED_BYTES + 1];
    ctx.catalog().insert_thumbnail(&thumbnail).unwrap();
    drop(ctx);
    let h = fixture.harness([800.0, 600.0]);
    assert!(h.state().thumbnail_request(1).is_none());
}

#[test]
fn interaction_scroll_keeps_thumbnail_cache_bounded() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog().connection().execute_batch(
        "WITH RECURSIVE n(x) AS (VALUES(4) UNION ALL SELECT x+1 FROM n WHERE x<10000)
         INSERT INTO asset(id,uid,path,name,folder_id) SELECT x,'generated-'||x,'/synthetic/'||x,'Generated '||x,1 FROM n;
         INSERT INTO thumbnail(asset_id,size_class,source,format,width,height,orientation_applied,bytes,generator_version)
         SELECT asset.id,256,'synthetic','jpeg',64,32,0,t.bytes,1 FROM asset CROSS JOIN thumbnail t WHERE asset.id>3 AND t.asset_id=1;"
    ).unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    h.event(egui::Event::PointerMoved(egui::pos2(500.0, 400.0)));
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        phase: egui::TouchPhase::Move,
        delta: egui::vec2(0.0, -2400.0),
        modifiers: egui::Modifiers::NONE,
    });
    settle(&mut h);
    assert!(h.state().visible_thumbnails.iter().any(|id| *id > 30));
    assert!(h.state().textures.len() < 100);
    assert!(
        h.state().textures.contains_key(&1),
        "selection stays cached after scrolling away"
    );
    let mut visible: Vec<i64> = h
        .state()
        .visible_thumbnails
        .iter()
        .copied()
        .filter(|id| *id > 3)
        .collect();
    visible.sort_unstable();
    let target = *visible.get(visible.len() / 2).unwrap();
    let name = h
        .state()
        .assets
        .iter()
        .find(|a| a.id == target)
        .unwrap()
        .name
        .clone();
    h.get(By::new().label(&name).role(egui::accesskit::Role::Button))
        .click_modifiers(egui::Modifiers {
            shift: true,
            ..Default::default()
        });
    settle(&mut h);
    assert_eq!(
        h.state().selection.ids.len(),
        usize::try_from(target).unwrap()
    );
    assert!(
        h.state().textures.len() < 100,
        "offscreen range selection must not decode all selected thumbnails"
    );
}

#[test]
fn original_actions_refuse_a_reused_asset_id() {
    for item in ["Open original", applications::REVEAL_LABEL] {
        let fixture = Fixture::new();
        let mut h = fixture.harness([1100.0, 720.0]);
        open_asset_menu(&mut h, "Red.bmp");
        let context = open_catalogue(&fixture.path()).unwrap();
        context
            .catalog()
            .connection()
            .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
            .unwrap();
        h.get_by_label(item).click();
        settle(&mut h);
        assert!(
            h.state().status.contains("different asset"),
            "{}",
            h.state().status
        );
    }
}

#[test]
#[cfg(unix)]
fn application_picker_cannot_follow_a_reopened_copy() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.original_picker_asset = Some(OriginalAsset {
        id: 1,
        uid: "red".into(),
        expected_file: app.ctx.opened_catalogue_identity(),
    });
    app.pickers.override_answer(
        &ctx,
        craft_dialogs::Answer::Paths(vec!["/nonexistent/editor".into()]),
    );
    app.pickers.ask(&ctx, pickers::Intent::OtherApplication);
    let copy = fixture.dir.path().join("copy.icatalog");
    std::fs::copy(fixture.path(), &copy).unwrap();
    std::fs::rename(&copy, fixture.path()).unwrap();
    app.ctx = open_catalogue(&fixture.path()).unwrap();
    settle(&mut h);
    assert!(h.state().original_picker_asset.is_none());
    assert!(h.state().pending_original_app.is_none());
    assert!(
        h.state().status.contains("catalogue changed"),
        "{}",
        h.state().status
    );
}

#[test]
fn open_with_and_picker_result_keep_the_original_asset_uid() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    let uid = h
        .state()
        .assets
        .iter()
        .find(|asset| asset.id == 1)
        .unwrap()
        .uid
        .clone();
    let context = open_catalogue(&fixture.path()).unwrap();
    context
        .catalog()
        .connection()
        .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
        .unwrap();
    for target in [
        OriginalTarget::Other,
        OriginalTarget::Application("/nonexistent/editor".into()),
    ] {
        let ctx = h.ctx.clone();
        h.state_mut().open_original(1, uid.clone(), target, ctx);
        settle(&mut h);
        assert!(
            h.state().status.contains("different asset"),
            "{}",
            h.state().status
        );
    }
    let asset = OriginalAsset {
        id: 1,
        uid,
        expected_file: h.state().ctx.opened_catalogue_identity(),
    };
    h.state_mut().pending_original_app = Some((asset, "/nonexistent/editor".into()));
    settle(&mut h);
    assert!(
        h.state().status.contains("different asset"),
        "{}",
        h.state().status
    );
}

#[cfg(unix)]
#[test]
fn delete_collection_refuses_a_replacement_copy() {
    let fixture = Fixture::new();
    let original = open_catalogue(&fixture.path()).unwrap();
    let album = original.catalog().insert_collection("Album").unwrap();
    original.catalog().add_to_collection(album, 1).unwrap();
    let mut h = double_click_harness(&fixture);
    h.get_by_label("Album").click_secondary();
    settle(&mut h);
    h.get_by_label("Delete…").click();
    settle(&mut h);
    let copy = fixture.dir.path().join("new.icatalog");
    std::fs::copy(fixture.path(), &copy).unwrap();
    std::fs::rename(&copy, fixture.path()).unwrap();
    h.get(
        By::new()
            .label("Delete Collection")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    let after = open_catalogue(&fixture.path()).unwrap();
    assert_eq!(after.catalog().collection_assets(album).unwrap(), vec![1]);
    assert_eq!(
        original.catalog().collection_assets(album).unwrap(),
        vec![1]
    );
    assert!(h
        .state()
        .delete_collection
        .as_ref()
        .unwrap()
        .error
        .as_deref()
        .unwrap()
        .contains("catalogue changed"));
}

#[cfg(unix)]
#[test]
fn open_original_rechecks_copy() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    open_asset_menu(&mut h, "Red.bmp");
    let copy = fixture.dir.path().join("copy.icatalog");
    std::fs::copy(fixture.path(), &copy).unwrap();
    let sentinel = fixture.dir.path().join("missing-from-copy.bmp");
    let replacement = open_catalogue(&copy).unwrap();
    replacement
        .catalog()
        .connection()
        .execute(
            "UPDATE asset SET path=?1 WHERE id=1",
            [sentinel.to_str().unwrap()],
        )
        .unwrap();
    drop(replacement);
    std::fs::rename(&copy, fixture.path()).unwrap();
    h.get_by_label("Open original").click();
    settle(&mut h);
    assert!(
        !h.state().status.contains("missing-from-copy"),
        "{}",
        h.state().status
    );
    assert!(
        h.state().status.contains("catalogue changed"),
        "{}",
        h.state().status
    );
}

#[test]
fn new_with_media_journal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.icatalog");
    let journal = path.with_added_extension("media-operation.json");
    std::fs::write(&journal, b"old operation").unwrap();
    assert!(create_new_catalogue(&path).is_err());
    assert!(!path.exists());
    assert_eq!(std::fs::read(journal).unwrap(), b"old operation");
}
