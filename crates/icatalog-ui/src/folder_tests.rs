use super::*;

fn import_original(fixture: &Fixture) -> (PathBuf, Asset) {
    let root = fixture.dir.path().join("Studio");
    std::fs::create_dir(&root).unwrap();
    let original = root.join("Portrait.bmp");
    std::fs::write(&original, bmp([80, 90, 100])).unwrap();
    std::fs::write(root.join("Landscape.bmp"), bmp([20, 40, 60])).unwrap();
    let mut ctx = open_catalogue(&fixture.path()).unwrap();
    let mut params = Params::new();
    params.set("path", root.to_str().unwrap());
    dispatch_guarded(&mut ctx, "import", &params).unwrap();
    let asset = ctx
        .catalog()
        .asset_by_path(original.to_str().unwrap())
        .unwrap()
        .unwrap();
    (root, asset)
}

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.run_steps(5);
    h.get_by_label(label).click();
    settle(h);
}

fn folder_menu(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run_steps(6);
    h.get_by_label(label).click_secondary();
    settle(h);
}

#[test]
fn search_keeps_a_renamed_source_label_but_drops_a_changed_root() {
    let fixture = Fixture::new();
    let (_, asset) = import_original(&fixture);
    let mut h = fixture.harness([1100.0, 720.0]);
    click(&mut h, "Studio");
    let other = open_catalogue(&fixture.path()).unwrap();
    let folder = other
        .catalog()
        .folder(asset.folder_id.unwrap())
        .unwrap()
        .unwrap();
    let source = folder.source_id.unwrap();
    other.catalog().rename_source(source, "Portraits").unwrap();
    h.get_by_label(search_control::SEARCH_HELP).click();
    h.get_by_label(search_control::SEARCH_HELP).type_text("bmp");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().folder_sel, FolderSelection::Folder(folder.id));
    let moved = fixture.dir.path().join("Elsewhere");
    other
        .catalog()
        .relink_source(source, moved.to_str().unwrap(), "now")
        .unwrap();
    h.get_by_label(search_control::SEARCH_HELP).click();
    h.get_by_label(search_control::SEARCH_HELP).type_text("x");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().folder_sel, FolderSelection::All);
}

#[test]
fn folder_actions_create_rename_and_confirm_a_drag_to_move_originals() {
    let fixture = Fixture::new();
    let (root, asset) = import_original(&fixture);
    let mut h = fixture.harness([1100.0, 720.0]);
    folder_menu(&mut h, "Studio");
    click(&mut h, "New Subfolder…");
    h.get_by_label("Folder name").type_text("Staging");
    click(&mut h, "Create");
    assert!(root.join("Staging").is_dir(), "{}", h.state().status);

    folder_menu(&mut h, "Staging");
    click(&mut h, "Rename Folder…");
    h.get_by_label("Folder name").click();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_label("Folder name").type_text("Finished");
    click(&mut h, "Rename");
    assert!(root.join("Finished").is_dir(), "{}", h.state().status);

    h.get_by_label("Portrait.bmp").click();
    settle(&mut h);
    h.get_by_label("Landscape.bmp")
        .click_modifiers(egui::Modifiers {
            ctrl: true,
            ..Default::default()
        });
    settle(&mut h);
    let target = h.get_by_label("Finished").rect().center();
    drag_to(&mut h, "Portrait.bmp", target);
    release_at(&mut h, target);
    assert!(root.join("Portrait.bmp").is_file());
    assert!(h.query_by_label("Move 2 original files").is_some());
    assert!(!h.state().can_close_catalogue());
    click(&mut h, "Move");
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let moved = root.join("Finished/Portrait.bmp");
    assert!(moved.is_file(), "{}", h.state().status);
    assert!(!root.join("Portrait.bmp").exists());
    assert!(root.join("Finished/Landscape.bmp").is_file());
    assert!(!root.join("Landscape.bmp").exists());
    let current = ctx.catalog().asset(asset.id).unwrap().unwrap();
    assert_eq!(current.uid, asset.uid);
    assert_eq!(
        Path::new(&current.path).canonicalize().unwrap(),
        moved.canonicalize().unwrap()
    );
}

#[test]
fn protected_desktop_disables_original_moves_across_catalogues() {
    let fixture = Fixture::new();
    let (root, _) = import_original(&fixture);
    let mut h = fixture.harness([1100.0, 720.0]);
    let settings = fixture.dir.path().join("settings.json");
    h.state_mut().appearance = appearance::Controller::load(settings.clone());
    h.state_mut().open_settings();
    settle(&mut h);
    click(&mut h, "Protect originals");
    click(&mut h, "Close dialog");
    assert!(appearance::Controller::load(settings).protect_originals());
    assert!(h.query_by_label("Originals protected").is_some());
    assert!(h.state().ctx.media_read_only());
    assert!(h.state().can_edit());
    folder_menu(&mut h, "Studio");
    assert!(h
        .get_by_label("New Subfolder…")
        .accesskit_node()
        .is_disabled());
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    h.get(
        By::new()
            .label("Portrait.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .scroll_to_me();
    h.run_steps(6);
    open_asset_menu(&mut h, "Portrait.bmp");
    assert!(h
        .get_by_label("Move to Folder…")
        .accesskit_node()
        .is_disabled());
    assert!(!h.get_by_label("Refresh").accesskit_node().is_disabled());
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(root.join("Portrait.bmp").is_file());

    let next = fixture.dir.path().join("next.icatalog");
    drop(open_catalogue(&next).unwrap());
    h.state_mut().open_selected_catalogue(next, false, false);
    settle(&mut h);
    assert!(h.state().ctx.media_read_only());
    assert!(h.query_by_label("Originals protected").is_some());
    h.state_mut().protect_launch = true;
    h.state_mut().open_settings();
    settle(&mut h);
    assert!(h
        .get_by_label("Protect originals")
        .accesskit_node()
        .is_disabled());
}

#[test]
fn desktop_launch_flag_is_independent_of_document_path() {
    for args in [
        vec!["--read-only-media", "archive.icatalog"],
        vec!["archive.icatalog", "--read-only-media"],
    ] {
        let (path, enabled) = desktop_args(args.into_iter().map(Into::into)).unwrap();
        assert_eq!(path, Some(PathBuf::from("archive.icatalog")));
        assert!(enabled);
    }
    let (path, enabled) = desktop_args(["--", "--read-only-media"].map(Into::into)).unwrap();
    assert_eq!(path, Some(PathBuf::from("--read-only-media")));
    assert!(!enabled);
}

#[test]
fn failed_move_offers_explicit_recovery_and_protection_blocks_resume() {
    let fixture = Fixture::new();
    let (root, asset) = import_original(&fixture);
    let mut ctx = open_catalogue(&fixture.path()).unwrap();
    let mut create = Params::new();
    create
        .set("action", "create")
        .set("parent", asset.folder_id.unwrap().to_string())
        .set("name", "Destination");
    dispatch_guarded(&mut ctx, "folder", &create).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch("CREATE TRIGGER reject_asset_path BEFORE UPDATE OF path ON asset BEGIN SELECT RAISE(ABORT, 'simulated catalogue write failure'); END;")
        .unwrap();

    let mut h = fixture.harness([1100.0, 720.0]);
    click(&mut h, "List");
    h.get(
        By::new()
            .label("Portrait.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .scroll_to_me();
    h.run_steps(6);
    open_asset_menu(&mut h, "Portrait.bmp");
    click(&mut h, "Move to Folder…");
    h.get(
        By::new()
            .label("Destination folder")
            .role(egui::accesskit::Role::ComboBox),
    )
    .click();
    settle(&mut h);
    let destination = root.join("Destination");
    click(&mut h, destination.to_str().unwrap());
    click(&mut h, "Move");
    assert!(h.state().media_operation_pending);
    assert!(root.join("Portrait.bmp").is_file());
    assert!(!destination.join("Portrait.bmp").exists());
    assert!(h.state().folder_dialog.is_some());
    click(&mut h, "Close dialog");

    ctx.catalog()
        .connection()
        .execute_batch("DROP TRIGGER reject_asset_path")
        .unwrap();
    h.state_mut().open_settings();
    settle(&mut h);
    click(&mut h, "Protect originals");
    click(&mut h, "Close dialog");
    click(&mut h, "Recover File Operation…");
    assert!(h.get_by_label("Recover").accesskit_node().is_disabled());
    assert!(h
        .get_by_label("Cancel Pending Operation")
        .accesskit_node()
        .is_disabled());
    click(&mut h, "Close");
    assert!(h.state().media_operation_pending);

    h.state_mut().open_settings();
    settle(&mut h);
    click(&mut h, "Protect originals");
    click(&mut h, "Close dialog");
    click(&mut h, "Recover File Operation…");
    click(&mut h, "Recover");
    assert!(!h.state().media_operation_pending, "{}", h.state().status);
    let current = ctx.catalog().asset(asset.id).unwrap().unwrap();
    assert_eq!(current.uid, asset.uid);
    assert_eq!(
        Path::new(&current.path).canonicalize().unwrap(),
        destination.join("Portrait.bmp").canonicalize().unwrap()
    );
}

#[test]
fn subfolder_confirmation_refuses_a_relocated_source() {
    let fixture = Fixture::new();
    let (root, _) = import_original(&fixture);
    let mut h = fixture.harness([1100.0, 720.0]);
    folder_menu(&mut h, "Studio");
    click(&mut h, "New Subfolder…");
    h.get_by_label("Folder name").type_text("Staging");

    let elsewhere = fixture.dir.path().join("Elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "UPDATE source SET last_mount_path = ?1 WHERE label = 'Studio'",
            [elsewhere.to_str().unwrap()],
        )
        .unwrap();

    click(&mut h, "Create");
    assert!(h.state().folder_dialog.is_some());
    assert!(!root.join("Staging").exists());
    assert!(!elsewhere.join("Staging").exists());
}

#[test]
fn recovery_dialog_keeps_the_id_of_the_operation_it_displayed() {
    let fixture = Fixture::new();
    let (root, asset) = import_original(&fixture);
    let mut other = open_catalogue(&fixture.path()).unwrap();
    other.catalog().connection().execute_batch(
        "CREATE TRIGGER interrupt_create BEFORE INSERT ON folder BEGIN SELECT RAISE(ABORT, 'interrupted'); END;"
    ).unwrap();
    let mut create = Params::new();
    create
        .set("action", "create")
        .set("parent", asset.folder_id.unwrap().to_string())
        .set("name", "Staging");
    assert!(dispatch_guarded(&mut other, "folder", &create).is_err());

    let mut h = fixture.harness([1100.0, 720.0]);
    click(&mut h, "Recover File Operation…");
    // Replace the journal with a second request for exactly the displayed path.
    let icatalog_engine::Outcome::Table { rows, .. } =
        dispatch_guarded(&mut other, "folder", Params::new().set("action", "pending")).unwrap()
    else {
        panic!("expected pending table")
    };
    dispatch_guarded(
        &mut other,
        "folder",
        Params::new()
            .set("action", "cancel")
            .set("operation", &rows[0][2]),
    )
    .unwrap();
    assert!(dispatch_guarded(&mut other, "folder", &create).is_err());
    other
        .catalog()
        .connection()
        .execute_batch("DROP TRIGGER interrupt_create")
        .unwrap();
    let journal = fixture.path().with_added_extension("media-operation.json");
    let before = std::fs::read(&journal).unwrap();
    for action in ["Recover", "Cancel Pending Operation"] {
        click(&mut h, action);
        assert!(h.state().folder_dialog.is_some());
        assert_eq!(std::fs::read(&journal).unwrap(), before);
        assert!(!root.join("Staging").exists());
    }
    click(&mut h, "Close");
    click(&mut h, "Recover File Operation…");
    click(&mut h, "Cancel Pending Operation");
    assert!(!journal.exists());
    assert!(!root.join("Staging").exists());
    assert!(h.state().folder_dialog.is_none());
}

fn replace_studio(fixture: &Fixture, asset: &Asset) -> Asset {
    let mut ctx = open_catalogue(&fixture.path()).unwrap();
    let folder = ctx
        .catalog()
        .folder(asset.folder_id.unwrap())
        .unwrap()
        .unwrap();
    ctx.catalog()
        .forget_source(folder.source_id.unwrap(), true)
        .unwrap();
    let root = fixture.dir.path().join("Holiday");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("Beach.bmp"), bmp([40, 50, 60])).unwrap();
    std::fs::write(root.join("Sea.bmp"), bmp([50, 60, 70])).unwrap();
    dispatch_guarded(
        &mut ctx,
        "import",
        Params::new().set("path", root.to_str().unwrap()),
    )
    .unwrap();
    let new = ctx.catalog().asset(asset.id).unwrap().unwrap();
    assert_ne!(new.uid, asset.uid);
    assert_eq!(new.folder_id, asset.folder_id);
    dispatch_guarded(
        &mut ctx,
        "edit",
        Params::new()
            .set("id", asset.id.to_string())
            .set("keyword-exact", "holiday"),
    )
    .unwrap();
    new
}

#[test]
fn details_reuse() {
    let fixture = Fixture::new();
    let (_, asset) = import_original(&fixture);
    let mut h = fixture.harness([1100.0, 720.0]);
    let replacement = replace_studio(&fixture, &asset);
    click(&mut h, "Portrait.bmp");
    let displays_old = h.state().assets.iter().any(|a| a.uid == asset.uid);
    assert!(
        !(displays_old && h.state().keywords.iter().any(|k| k == "holiday")),
        "Showing {} keywords {:?} on Portrait.bmp",
        replacement.name,
        h.state().keywords
    );
}

#[test]
fn folder_reuse() {
    let fixture = Fixture::new();
    let (_, asset) = import_original(&fixture);
    let mut h = fixture.harness([1100.0, 720.0]);
    click(&mut h, "Studio");
    assert_eq!(
        h.state().folder_sel,
        FolderSelection::Folder(asset.folder_id.unwrap())
    );
    replace_studio(&fixture, &asset);
    h.get_by_label(search_control::SEARCH_HELP).click();
    h.get_by_label(search_control::SEARCH_HELP).type_text("bmp");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(
        h.state().folder_sel,
        FolderSelection::All,
        "{:?}",
        h.state().assets.iter().map(|a| &a.name).collect::<Vec<_>>()
    );
}
