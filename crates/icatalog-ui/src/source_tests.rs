use super::*;
use craft_dialogs::Answer;

fn import_source(fixture: &Fixture) -> (PathBuf, Asset) {
    let root = fixture.dir.path().join("Studio");
    std::fs::create_dir(&root).unwrap();
    let media = root.join("Portrait.bmp");
    std::fs::write(&media, bmp([80, 90, 100])).unwrap();
    let mut ctx = open_catalogue(&fixture.path()).unwrap();
    let mut params = Params::new();
    params.set("path", root.to_str().unwrap());
    dispatch_guarded(&mut ctx, "import", &params).unwrap();
    let asset = ctx
        .catalog()
        .asset_by_path(media.to_str().unwrap())
        .unwrap()
        .unwrap();
    let mut edit = Params::new();
    edit.set("id", asset.id.to_string()).set("rating", "4");
    dispatch_guarded(&mut ctx, "edit", &edit).unwrap();
    let collection = ctx.catalog().insert_collection("Portraits").unwrap();
    ctx.catalog()
        .add_to_collection(collection, asset.id)
        .unwrap();
    (root, asset)
}

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.run_steps(5);
    h.get_by_label(label).click();
    settle(h);
}

fn pick(h: &mut Harness<'_, App>, answer: Answer) {
    let ctx = h.ctx.clone();
    h.state_mut().pickers.override_answer(&ctx, answer);
    click(h, "Relink…");
    assert!(!h.state().pickers.pending());
}

#[test]
fn folder_source_manager_renames_relinks_and_retains_assets_when_forgotten() {
    let fixture = Fixture::new();
    let (root, asset) = import_source(&fixture);
    let mut h = fixture.harness([800.0, 600.0]);
    h.get_by_label("Studio").scroll_to_me();
    h.run_steps(8);
    h.get_by_label("Studio").click_secondary();
    settle(&mut h);
    click(&mut h, "Manage Source…");
    assert!(h.query_by_label("Studio (local)").is_some());
    assert!(!h.state().can_close_catalogue());

    click(&mut h, "Rename…");
    h.get_by_label("Source name").type_text("Portrait Library");
    click(&mut h, "Rename");
    assert!(h.query_by_label("Portrait Library (local)").is_some());
    pick(&mut h, Answer::Cancelled);
    assert!(h.query_by_label("Review Relink").is_none());
    assert!(h.query_by_label("Portrait Library (local)").is_some());

    let moved = fixture.dir.path().join("New Studio");
    std::fs::rename(&root, &moved).unwrap();
    pick(&mut h, Answer::Paths(vec![moved.clone()]));
    assert!(h.query_by_label("Verified originals  1").is_some());
    click(&mut h, "Relink");

    let ctx = open_catalogue(&fixture.path()).unwrap();
    let stored = ctx.catalog().asset(asset.id).unwrap().unwrap();
    assert_eq!(stored.uid, asset.uid);
    assert_eq!(
        Path::new(&stored.path).canonicalize().unwrap(),
        moved.join("Portrait.bmp").canonicalize().unwrap(),
    );
    let mut params = Params::new();
    params.set("id", asset.id.to_string());
    let mut original = open_catalogue(&fixture.path()).unwrap();
    dispatch_guarded(&mut original, "original", &params).unwrap();

    click(&mut h, "Close dialog");
    click(&mut h, "Catalogue");
    click(&mut h, "Update");
    assert_eq!(ctx.catalog().all_sources().unwrap().len(), 1);
    assert_eq!(ctx.catalog().stats().unwrap().assets, 4);
    assert_eq!(
        ctx.catalog().asset(asset.id).unwrap().unwrap().uid,
        asset.uid
    );
    click(&mut h, source_ui::MANAGE);

    click(&mut h, "Forget Source…");
    click(&mut h, "Review Forget");
    click(&mut h, "Keep 1 asset in Unassigned");
    let kept = ctx.catalog().asset(asset.id).unwrap().unwrap();
    assert_eq!(kept.folder_id, None);
    assert_eq!(kept.path, stored.path);
    assert_eq!(
        ctx.catalog().annotation(asset.id).unwrap().unwrap().rating,
        4
    );
    assert!(ctx.catalog().all_sources().unwrap().is_empty());
    assert!(moved.join("Portrait.bmp").exists());
    assert!(h.query_by_label("No sources in this catalogue.").is_some());
}

#[test]
fn source_manager_removal_requires_review_and_replicas_can_inspect() {
    let fixture = Fixture::new();
    let (root, asset) = import_source(&fixture);
    let mut h = fixture.harness([800.0, 600.0]);
    click(&mut h, source_ui::MANAGE);
    click(&mut h, "Forget Source…");
    click(&mut h, "Remove assets from catalogue");
    click(&mut h, "Review Forget");
    let ctx = open_catalogue(&fixture.path()).unwrap();
    assert!(ctx.catalog().asset(asset.id).unwrap().is_some());
    click(&mut h, "Remove 1 asset from catalogue");
    assert!(ctx.catalog().asset(asset.id).unwrap().is_none());
    assert!(root.join("Portrait.bmp").exists());

    let fixture = Fixture::new();
    import_source(&fixture);
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .set_replica_base(0, b"synthetic baseline")
        .unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    click(&mut h, source_ui::MANAGE);
    assert!(h.query_by_label("Studio (local)").is_some());
    for button in ["Rename…", "Relink…", "Forget Source…"] {
        assert!(h.get_by_label(button).accesskit_node().is_disabled());
    }
}

pub(super) fn visual_snapshots(results: &mut egui_kittest::SnapshotResults) {
    let fixture = Fixture::new();
    seed_folder_tree(&fixture, "Archive drive");
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "UPDATE source SET kind='removable',last_mount_path='/Volumes/Archive/Photos';
             UPDATE folder SET path='' WHERE id=1;
             UPDATE folder SET path='Other' WHERE id=2;",
        )
        .unwrap();
    for (suffix, theme) in [("", egui::Theme::Dark), ("-light", egui::Theme::Light)] {
        let mut h = fixture.harness_with_display([800.0, 600.0], 1.0, theme);
        // Hosted Mesa differs from the reviewed dark snapshots by two channel
        // levels at two pixels. Keep the usual tolerance for the light theme.
        let linux_threshold = if theme == egui::Theme::Dark { 1.0 } else { 0.6 };
        let options = h
            .options()
            .clone()
            .threshold(egui_kittest::OsThreshold::new(0.6).linux(linux_threshold));
        click(&mut h, source_ui::MANAGE);
        h.event(egui::Event::PointerGone);
        h.run();
        h.snapshot_options(format!("catalogue-manage-sources{suffix}"), &options);
        click(&mut h, "Forget Source…");
        click(&mut h, "Remove assets from catalogue");
        click(&mut h, "Review Forget");
        h.event(egui::Event::PointerGone);
        h.run();
        h.snapshot_options(format!("catalogue-forget-source{suffix}"), &options);
        results.extend(h.take_snapshot_results());
    }
}

#[test]
fn rename_dialog_rejects_a_replaced_source() {
    let fixture = Fixture::new();
    import_source(&fixture);
    let mut h = fixture.harness([800.0, 600.0]);
    click(&mut h, source_ui::MANAGE);
    click(&mut h, "Rename…");
    h.get_by_label("Source name").type_text("Wrong name");

    let mut other = open_catalogue(&fixture.path()).unwrap();
    other.catalog().forget_source(1, true).unwrap();
    let root = fixture.dir.path().join("Replacement");
    std::fs::create_dir(&root).unwrap();
    dispatch_guarded(
        &mut other,
        "import",
        Params::new().set("path", root.to_str().unwrap()),
    )
    .unwrap();
    assert_eq!(
        other.catalog().source(1).unwrap().unwrap().label,
        "Replacement"
    );
    click(&mut h, "Rename");
    assert_eq!(
        other.catalog().source(1).unwrap().unwrap().label,
        "Replacement"
    );
    assert!(h.query_by_label("Source name").is_some());
}
