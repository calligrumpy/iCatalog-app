#![cfg(test)]

use icatalog_catalog::AssetQuery;
use icatalog_engine::*;

fn metric(o: Outcome, k: &str) -> u64 {
    match o {
        Outcome::Table { rows, .. } => rows.iter().find(|r| r[0] == k).unwrap()[1].parse().unwrap(),
        Outcome::Text(t) => panic!("{t}"),
        _ => panic!("unexpected typed outcome"),
    }
}

fn png(path: &std::path::Path, w: u32, h: u32, c: u8) {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([c, 10, 200]));
    img.save(path).unwrap();
}

fn setup(name: &str) -> (Context, std::path::PathBuf, std::path::PathBuf) {
    let base = std::env::temp_dir().join(format!("icat-imp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("sub")).unwrap();
    png(&base.join("a.png"), 40, 20, 1);
    png(&base.join("b.PNG"), 30, 50, 90);
    std::fs::write(base.join("c.txt"), b"hi").unwrap();
    png(&base.join("sub/d.png"), 17, 9, 200);
    let mut ctx = Context::open(base.join("cat.sqlite")).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    let dir = base.join("scan");
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["a.png", "b.PNG", "c.txt"] {
        std::fs::rename(base.join(f), dir.join(f)).unwrap();
    }
    std::fs::rename(base.join("sub"), dir.join("sub")).unwrap();
    (ctx, base, dir)
}

fn run(ctx: &mut Context, dir: &std::path::Path, rec: Option<&str>) -> Result<Outcome> {
    let mut p = Params::new();
    p.set("path", dir.to_str().unwrap());
    if let Some(r) = rec {
        p.set("recursive", r);
    }
    dispatch(ctx, "import", &p)
}

#[test]
fn import_dedupe_thumbs() {
    let (mut ctx, base, dir) = setup("a");
    let o = run(&mut ctx, &dir, None).unwrap();
    assert_eq!(metric(o, "imported"), 3);
    let assets = ctx.catalog().query_assets(&AssetQuery::default()).unwrap();
    assert_eq!(assets.len(), 3);
    assert!(assets.iter().all(|a| !a.name.ends_with(".txt")));
    let t = ctx
        .catalog()
        .thumbnail(assets[0].id, i64::from(icatalog_media::GRID_LONG_EDGE))
        .unwrap()
        .unwrap();
    assert_eq!(t.format, "jpeg");
    assert!(!t.orientation_applied);
    let o = run(&mut ctx, &dir, None).unwrap();
    assert_eq!(metric(o, "imported"), 0);
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn explicit_reimport_recovers_detached_matching_assets_and_preserves_source_label() {
    let (mut ctx, base, dir) = setup("reattach-source");
    let path = dir.join("a.png").to_str().unwrap().to_owned();
    let mut params = Params::new();
    params.set("path", dir.to_str().unwrap());
    params.set("kind", "removable");
    dispatch(&mut ctx, "import", &params).unwrap();
    let source = ctx.catalog().all_sources().unwrap().remove(0);
    ctx.catalog().rename_source(source.id, "Archive").unwrap();
    run(&mut ctx, &dir, None).unwrap();
    let saved = ctx.catalog().source(source.id).unwrap().unwrap();
    assert_eq!(saved.label, "Archive");
    assert_eq!(saved.kind, "removable");

    let assets = ctx.catalog().source_assets_after(source.id, None).unwrap();
    let old = ctx.catalog().asset_by_path(&path).unwrap().unwrap();
    ctx.catalog().forget_source(source.id, false).unwrap();
    png(&dir.join("a.png"), 40, 20, 73);
    let reimport = run(&mut ctx, &dir, None).unwrap();
    assert_eq!(metric(reimport, "imported"), 0);
    let source = ctx.catalog().all_sources().unwrap().remove(0);
    assert_eq!(ctx.catalog().source_counts(source.id).unwrap().1, 2);
    let changed = ctx.catalog().asset(old.id).unwrap().unwrap();
    assert!(changed.folder_id.is_none());
    assert_eq!(changed.content_hash, old.content_hash);

    png(&dir.join("a.png"), 40, 20, 1);
    run(&mut ctx, &dir, None).unwrap();
    let reattached = ctx.catalog().source_assets_after(source.id, None).unwrap();
    assert_eq!(
        reattached
            .iter()
            .map(|a| (&a.uid, a.id))
            .collect::<Vec<_>>(),
        assets.iter().map(|a| (&a.uid, a.id)).collect::<Vec<_>>()
    );
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn update_leaves_detached_assets_unassigned_even_inside_another_source() {
    let (mut ctx, base, dir) = setup("update-detached-source");
    let leaf = dir.join("sub");
    let file = leaf.join("d.png");
    run(&mut ctx, &leaf, None).unwrap();
    let nested = ctx.catalog().all_sources().unwrap().remove(0);
    run(&mut ctx, &dir, None).unwrap();
    let old = ctx
        .catalog()
        .asset_by_path(file.to_str().unwrap())
        .unwrap()
        .unwrap();
    ctx.catalog().forget_source(nested.id, false).unwrap();
    dispatch(&mut ctx, "update", &Params::new()).unwrap();
    let current = ctx.catalog().asset(old.id).unwrap().unwrap();
    assert_eq!(current.folder_id, None);

    png(&file, 21, 15, 81);
    let updated = dispatch(&mut ctx, "update", &Params::new()).unwrap();
    assert_eq!(metric(updated, "changed"), 1);
    let changed = ctx.catalog().asset(old.id).unwrap().unwrap();
    assert_eq!(changed.folder_id, None);
    assert_ne!(changed.content_hash, old.content_hash);

    run(&mut ctx, &leaf, None).unwrap();
    let relinked = ctx.catalog().asset(old.id).unwrap().unwrap();
    assert_eq!(relinked.uid, old.uid);
    let folder = ctx
        .catalog()
        .folder(relinked.folder_id.unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(folder.path.as_deref(), Some(""));
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn bmp_and_gif_import_and_update_without_exif_errors() {
    let (mut ctx, base, dir) = setup("non-exif-containers");
    png(&dir.join("photo.bmp"), 19, 13, 23);
    png(&dir.join("animation.gif"), 15, 11, 47);

    let imported = run(&mut ctx, &dir, None).unwrap();
    assert_eq!(metric(imported.clone(), "imported"), 5);
    assert_eq!(metric(imported, "errors"), 0);

    png(&dir.join("photo.bmp"), 21, 14, 91);
    png(&dir.join("animation.gif"), 16, 12, 113);
    let mut update = Params::new();
    update.set("path", dir.to_str().unwrap());
    let updated = dispatch(&mut ctx, "update", &update).unwrap();
    assert_eq!(metric(updated.clone(), "changed"), 2);
    assert_eq!(metric(updated, "errors"), 0);
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn non_recursive_and_dupes() {
    let (mut ctx, base, dir) = setup("b");
    let o = run(&mut ctx, &dir, Some("false")).unwrap();
    assert_eq!(metric(o, "imported"), 2);
    let o = run(&mut ctx, &dir, None).unwrap();
    assert_eq!(metric(o, "duplicates"), 2);
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn invalid_recursive_value_leaves_import_unstarted() {
    let (mut ctx, base, dir) = setup("invalid-recursive");
    for value in ["fals", "", "TRUE"] {
        assert!(matches!(
            run(&mut ctx, &dir, Some(value)),
            Err(EngineError::BadParam(_))
        ));
        assert!(ctx.catalog().all_sources().unwrap().is_empty());
        assert!(ctx.catalog().all_folders().unwrap().is_empty());
        assert!(ctx
            .catalog()
            .query_assets(&AssetQuery::default())
            .unwrap()
            .is_empty());
    }
    assert_eq!(
        metric(run(&mut ctx, &dir, Some("no")).unwrap(), "imported"),
        2
    );
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn import_after_update_uses_current_hash_and_never_duplicates_a_path() {
    let (mut ctx, base, dir) = setup("changed-content-dedupe");
    run(&mut ctx, &dir, None).unwrap();
    let first = ctx
        .catalog()
        .asset_by_path(dir.join("a.png").to_str().unwrap())
        .unwrap()
        .unwrap();
    let original = std::fs::read(dir.join("a.png")).unwrap();
    png(&dir.join("a.png"), 42, 20, 3);
    let mut update = Params::new();
    update.set("path", dir.to_str().unwrap());
    dispatch(&mut ctx, "update", &update).unwrap();
    let changed = ctx.catalog().asset(first.id).unwrap().unwrap();
    assert_eq!(changed.uid, first.uid);
    assert_ne!(changed.content_hash, first.content_hash);

    let second = base.join("second");
    std::fs::create_dir(&second).unwrap();
    std::fs::write(second.join("original.png"), original).unwrap();
    assert_eq!(metric(run(&mut ctx, &second, None).unwrap(), "imported"), 1);
    let restored = ctx
        .catalog()
        .asset_by_path(second.join("original.png").to_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(restored.content_hash, first.content_hash);
    assert_ne!(restored.uid, first.uid);

    assert_eq!(metric(run(&mut ctx, &dir, None).unwrap(), "imported"), 0);
    let assets = ctx.catalog().query_assets(&AssetQuery::default()).unwrap();
    assert_eq!(assets.iter().filter(|a| a.path == changed.path).count(), 1);
    assert_eq!(assets.len(), 4);
}

#[cfg(target_os = "linux")]
#[test]
fn invalid_utf8_filenames_are_reported_instead_of_collapsing_to_one_path() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let (mut ctx, _, dir) = setup("invalid-paths");
    let source = dir.join("a.png");
    let first = dir.join(OsString::from_vec(b"bad-\xff.png".to_vec()));
    let second = dir.join(OsString::from_vec(b"bad-\xfe.png".to_vec()));
    std::fs::copy(&source, &first).unwrap();
    png(&second, 43, 21, 9);

    let outcome = run(&mut ctx, &dir, None).unwrap();
    assert_eq!(metric(outcome.clone(), "skipped: path is not UTF-8"), 2);
    assert_eq!(metric(outcome, "imported"), 3);
    assert_eq!(
        ctx.catalog()
            .query_assets(&AssetQuery::default())
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn skip_reasons_reported() {
    let (mut ctx, base, dir) = setup("d");
    let big = dir.join("huge.tif");
    let f = std::fs::File::create(&big).unwrap();
    f.set_len(512 * 1024 * 1024 + 1).unwrap();
    drop(f);
    std::fs::write(dir.join("fake.tif"), b"not a tiff").unwrap();
    let o = run(&mut ctx, &dir, Some("false")).unwrap();
    assert_eq!(metric(o.clone(), "imported"), 2);
    assert_eq!(metric(o.clone(), "skipped"), 3);
    assert_eq!(metric(o.clone(), "skipped: unsupported file type"), 1);
    assert_eq!(metric(o.clone(), "skipped: larger than 512 MiB"), 1);
    assert_eq!(metric(o.clone(), "skipped: not a recognised image"), 1);
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn import_builds_source_and_folder_tree() {
    let (mut ctx, base, dir) = setup("folders");
    run(&mut ctx, &dir, None).unwrap();
    let sources = ctx.catalog().all_sources().unwrap();
    assert_eq!(sources.len(), 1);
    let s = &sources[0];
    assert_eq!(s.kind, "local");
    assert_eq!(s.label, "scan");
    assert_eq!(
        s.identity,
        std::path::absolute(&dir).unwrap().to_string_lossy()
    );
    assert_eq!(s.last_mount_path.as_deref(), Some(s.identity.as_str()));
    #[cfg(not(windows))]
    assert_eq!(s.device_label.as_deref(), Some("This Mac"));

    let folders = ctx.catalog().all_folders().unwrap();
    assert_eq!(folders.len(), 2, "root + sub");
    let root = folders.iter().find(|f| f.parent_id.is_none()).unwrap();
    assert_eq!(root.source_id, Some(s.id));
    assert_eq!(root.path.as_deref(), Some(""));
    assert_eq!(root.name, "scan");
    let sub = ctx
        .catalog()
        .folder_by_source_path(s.id, "sub")
        .unwrap()
        .unwrap();
    assert_eq!(sub.parent_id, Some(root.id));
    assert_eq!(sub.name, "sub");

    let assets = ctx.catalog().query_assets(&AssetQuery::default()).unwrap();
    let in_folder = |fid: i64| assets.iter().filter(|a| a.folder_id == Some(fid)).count();
    assert_eq!(in_folder(root.id), 2, "a.png + b.PNG");
    assert_eq!(in_folder(sub.id), 1, "sub/d.png");

    // Re-importing the same root reuses the source and its folders.
    run(&mut ctx, &dir, None).unwrap();
    assert_eq!(ctx.catalog().all_sources().unwrap().len(), 1);
    assert_eq!(ctx.catalog().all_folders().unwrap().len(), 2);
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn import_kind_is_declared_and_validated() {
    let (mut ctx, base, dir) = setup("kind");
    let mut p = Params::new();
    p.set("path", dir.to_str().unwrap());
    p.set("kind", "optical");
    dispatch(&mut ctx, "import", &p).unwrap();
    assert_eq!(ctx.catalog().all_sources().unwrap()[0].kind, "optical");

    let mut p = Params::new();
    p.set("path", dir.to_str().unwrap());
    p.set("kind", "floppy");
    assert!(matches!(
        dispatch(&mut ctx, "import", &p),
        Err(EngineError::BadParam(_))
    ));
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn bad_params() {
    let (mut ctx, base, dir) = setup("c");
    assert!(matches!(
        dispatch(&mut ctx, "import", &Params::new()),
        Err(EngineError::BadParam(_))
    ));
    assert!(run(&mut ctx, &dir.join("missing"), None).is_err());
    assert!(run(&mut ctx, &dir.join("a.png"), None).is_err());
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn fatal_database_error_rolls_back_entire_import() {
    let (mut ctx, base, dir) = setup("rollback");
    ctx.catalog()
        .connection()
        .execute_batch(
            "CREATE TRIGGER fail_second_asset BEFORE INSERT ON asset
         WHEN (SELECT COUNT(*) FROM asset) >= 1
         BEGIN SELECT RAISE(ABORT, 'synthetic database failure'); END;",
        )
        .unwrap();
    assert!(run(&mut ctx, &dir, None).is_err());
    let stats = ctx.catalog().stats().unwrap();
    assert_eq!(stats.assets, 0);
    assert_eq!(stats.thumbnails, 0);
    assert_eq!(stats.folders, 0);
    assert!(ctx.catalog().all_sources().unwrap().is_empty());
    ctx.catalog()
        .connection()
        .execute_batch("DROP TRIGGER fail_second_asset")
        .unwrap();
    assert_eq!(metric(run(&mut ctx, &dir, None).unwrap(), "imported"), 3);
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn cancelled_import_rolls_back_source_folders_and_assets_after_file_progress() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    };
    let (mut ctx, base, dir) = setup("cancelled-import");
    let cancelled = Arc::new(AtomicBool::new(false));
    let observed = Arc::new(Mutex::new(Vec::new()));
    ctx.set_cancel_flag(Some(cancelled.clone()));
    let observed_sink = observed.clone();
    ctx.set_scan_progress_sink(Some(Arc::new(move |p| {
        observed_sink.lock().unwrap().push(p);
        if p.phase == ScanPhase::Processing && p.completed == 1 {
            cancelled.store(true, Ordering::Relaxed);
        }
    })));
    let result = run(&mut ctx, &dir, None);
    assert!(matches!(result, Err(EngineError::Cancelled)));
    assert!(ctx.catalog().all_sources().unwrap().is_empty());
    assert!(ctx
        .catalog()
        .query_assets(&AssetQuery::default())
        .unwrap()
        .is_empty());
    assert!(ctx.catalog().connection().is_autocommit());
    let events = observed.lock().unwrap();
    assert!(events.iter().any(|p| p.phase == ScanPhase::Discovering));
    assert!(events
        .iter()
        .any(|p| p.phase == ScanPhase::Processing && p.completed == 1 && p.total == Some(4)));
    drop(events);
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[cfg(unix)]
#[test]
fn import_rechecks_discovered_files_and_detached_parents() {
    use std::os::unix::fs::symlink;
    let (mut ctx, base, dir) = setup("discovery-links");
    let first = dir.join("a.png");
    let nested = dir.join("sub");
    let detached = nested.join("d.png");
    run(&mut ctx, &nested, None).unwrap();
    let source = ctx.catalog().all_sources().unwrap().remove(0);
    ctx.catalog().forget_source(source.id, false).unwrap();
    let recorded = ctx
        .catalog()
        .asset_by_path(detached.to_str().unwrap())
        .unwrap()
        .unwrap();
    let outside = base.join("outside.png");
    png(&outside, 77, 10, 8);
    let original_bytes = std::fs::read(&outside).unwrap();
    let moved = base.join("moved");
    let other = outside.clone();
    ctx.set_scan_progress_sink(Some(std::sync::Arc::new(move |event| {
        if event.phase == ScanPhase::Processing && event.completed == 0 {
            std::fs::rename(&first, first.with_extension("saved")).unwrap();
            symlink(&other, &first).unwrap();
            std::fs::rename(&nested, &moved).unwrap();
            symlink(&moved, &nested).unwrap();
        }
    })));
    let outcome = run(&mut ctx, &dir, None).unwrap();
    assert_eq!(metric(outcome.clone(), "errors"), 2);
    assert_eq!(metric(outcome, "imported"), 1);
    assert_eq!(ctx.catalog().asset(recorded.id).unwrap(), Some(recorded));
    assert!(ctx
        .catalog()
        .asset_by_path(dir.join("a.png").to_str().unwrap())
        .unwrap()
        .is_none());
    assert_eq!(std::fs::read(outside).unwrap(), original_bytes);
}

#[cfg(unix)]
#[test]
fn import_rolls_back_when_the_selected_root_changes() {
    let (mut ctx, base, dir) = setup("import-replaced-root");
    let mount = dir.clone();
    ctx.set_scan_progress_sink(Some(std::sync::Arc::new(move |event| {
        if event.phase == ScanPhase::Processing && event.completed == 1 {
            std::fs::rename(&mount, base.join("parked")).unwrap();
            std::fs::create_dir(&mount).unwrap();
        }
    })));
    assert!(matches!(
        run(&mut ctx, &dir, None),
        Err(EngineError::Unsupported(_))
    ));
    assert_eq!(ctx.catalog().stats().unwrap().assets, 0);
    assert!(ctx.catalog().all_sources().unwrap().is_empty());
}
