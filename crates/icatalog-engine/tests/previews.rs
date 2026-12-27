#![cfg(test)]

use icatalog_engine::{Context, EngineError, Outcome, Params, PreviewGeneration, ScanPhase};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

fn view(c: &mut Context, id: &str) -> icatalog_engine::Result<icatalog_engine::Outcome> {
    let mut params = Params::new();
    params.set("id", id);
    icatalog_engine::dispatch_guarded(c, "preview", &params)
}

#[test]
fn viewer_reads_oriented_pixels_without_originals_or_writes_even_when_sync_required() {
    let (root, mut c) = fixture_with_dimensions("viewer-read-only", 2400, 1200);
    c.catalog().connection().execute("INSERT INTO asset_meta(asset_id,orientation) VALUES(1,6) ON CONFLICT(asset_id) DO UPDATE SET orientation=6", []).unwrap();
    command(&mut c, "generate").unwrap();
    std::fs::remove_dir_all(root.join("media")).unwrap();
    c.set_sync_required(true).unwrap();
    for external in [false, true] {
        if external {
            command(&mut c, "external").unwrap();
        }
        let before = std::fs::read(c.path()).unwrap();
        let mut reader = Context::open_read_only(c.path()).unwrap();
        let icatalog_engine::Outcome::Preview(image) = view(&mut reader, "1").unwrap() else {
            panic!("expected preview pixels");
        };
        assert_eq!(image.asset_id, 1);
        assert_eq!(image.filename, "generated.png");
        assert_eq!((image.width, image.height), (960, 1920));
        assert_eq!(image.rgba.len(), 960 * 1920 * 4);
        assert_eq!(image.hash, c.catalog().preview(1).unwrap().unwrap().hash);
        drop(reader);
        assert_eq!(std::fs::read(c.path()).unwrap(), before);
    }
}

#[test]
fn viewer_reports_missing_and_corrupt_previews_without_repairing_or_generating() {
    let (root, mut c) = fixture("viewer-errors");
    let before = std::fs::read(c.path()).unwrap();
    let missing = view(&mut c, "1").unwrap_err();
    assert!(matches!(missing, EngineError::MissingPreview(_)));
    assert!(missing.to_string().contains("generate"));
    for id in ["", "0", "-1", "9223372036854775808", "NaN", "999"] {
        assert!(view(&mut c, id).is_err());
    }
    assert_eq!(std::fs::read(c.path()).unwrap(), before);
    command(&mut c, "external").unwrap();
    command(&mut c, "generate").unwrap();
    let reference = c.catalog().preview(1).unwrap().unwrap();
    let path = root
        .join("previews")
        .join(format!("{}.jpg", reference.hash));
    std::fs::remove_file(&path).unwrap();
    let before = std::fs::read(c.path()).unwrap();
    let missing = view(&mut c, "1").unwrap_err();
    assert!(matches!(missing, EngineError::MissingPreview(_)));
    let error = missing.to_string();
    assert!(error.contains(&reference.hash) && error.contains("--preview"));
    assert!(!path.exists());
    std::fs::write(&path, b"corrupt").unwrap();
    assert!(matches!(
        view(&mut c, "1"),
        Err(EngineError::CorruptPreview)
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"corrupt");
    assert_eq!(std::fs::read(c.path()).unwrap(), before);
}

#[test]
fn hash_valid_previews_with_invalid_headers_or_dimensions_are_rejected_then_regenerated() {
    let (_, mut c) = fixture("viewer-hostile");
    // Model a foreign/corrupt database that bypassed the writer's CHECK constraints.
    c.catalog()
        .connection()
        .execute_batch("PRAGMA ignore_check_constraints=ON")
        .unwrap();
    for (width, height, bytes) in [
        (1, 1, b"not a jpeg".to_vec()),
        (1, 1, jpeg(1921, 1)),
        (1921, 1, jpeg(1921, 1)),
        (1, 1, jpeg(2, 1)),
        (i64::MAX, 1, jpeg(2, 1)),
    ] {
        let hash = icatalog_engine::previews::hash(&bytes);
        c.catalog().store_preview_blob(&hash, Some(&bytes)).unwrap();
        c.catalog()
            .insert_metadata_raw(&icatalog_catalog::MetadataRaw {
                asset_id: 1,
                scheme: "preview_generator".into(),
                key: "jpeg".into(),
                seq: 0,
                value: format!("{}:{hash}", icatalog_media::GENERATOR_VERSION).into_bytes(),
            })
            .unwrap();
        c.catalog()
            .store_preview(&icatalog_catalog::Preview {
                asset_id: 1,
                hash,
                width,
                height,
                source_hash: c.catalog().asset(1).unwrap().unwrap().content_hash.unwrap(),
            })
            .unwrap();
        assert!(matches!(
            view(&mut c, "1"),
            Err(EngineError::InvalidPreview(_))
        ));
        assert_eq!(
            command(&mut c, "generate").unwrap(),
            Outcome::PreviewGeneration(PreviewGeneration {
                generated: 1,
                cached: 0,
                failed: 0
            })
        );
        assert!(view(&mut c, "1").is_ok());
    }
}

fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image::RgbImage::new(width, height))
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
    bytes
}

#[cfg(unix)]
#[test]
fn viewer_rejects_special_cache_entries_without_blocking() {
    const CHILD_PATH: &str = "ICATALOG_PREVIEW_SPECIAL_FILE_TEST";
    if let Some(path) = std::env::var_os(CHILD_PATH) {
        let mut context = Context::open_read_only(path).unwrap();
        let error = view(&mut context, "1").unwrap_err().to_string();
        assert!(error.contains("regular file"), "{error}");
        return;
    }
    let (root, mut context) = fixture("viewer-special-file");
    command(&mut context, "generate").unwrap();
    command(&mut context, "external").unwrap();
    let reference = context.catalog().preview(1).unwrap().unwrap();
    let cache = root
        .join("previews")
        .join(format!("{}.jpg", reference.hash));
    std::fs::remove_file(&cache).unwrap();
    for pipe in [false, true] {
        if pipe {
            assert!(std::process::Command::new("mkfifo")
                .arg(&cache)
                .status()
                .unwrap()
                .success());
        } else {
            std::os::unix::fs::symlink(root.join("missing-target"), &cache).unwrap();
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "viewer_rejects_special_cache_entries_without_blocking",
                "--nocapture",
            ])
            .env(CHILD_PATH, context.path())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("opening a special preview cache entry blocked");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::remove_file(&cache).unwrap();
    }
}
fn dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("icat-previews-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}
fn command(c: &mut Context, action: &str) -> icatalog_engine::Result<icatalog_engine::Outcome> {
    let mut p = Params::new();
    p.set("action", action);
    icatalog_engine::dispatch(c, "previews", &p)
}
fn fixture(name: &str) -> (PathBuf, Context) {
    fixture_with_dimensions(name, 64, 32)
}
fn fixture_with_dimensions(name: &str, width: u32, height: u32) -> (PathBuf, Context) {
    let root = dir(name);
    let media = root.join("media");
    std::fs::create_dir(&media).unwrap();
    image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x % 251) as u8, (y % 251) as u8, 80])
    })
    .save(media.join("generated.png"))
    .unwrap();
    let mut c = Context::open(root.join("catalogue.sqlite")).unwrap();
    icatalog_engine::dispatch(&mut c, "init", &Params::new()).unwrap();
    let mut p = Params::new();
    p.set("path", media.to_str().unwrap());
    icatalog_engine::dispatch(&mut c, "import", &p).unwrap();
    (root, c)
}

#[test]
fn generation_respects_selection_identity_and_preserves_unselected_assets() {
    let (root, mut ctx) = fixture("selection");
    let first = ctx.catalog().asset(1).unwrap().unwrap();
    let mut second = first.clone();
    second.uid = "second".into();
    second.path = root.join("media/second.png").to_str().unwrap().into();
    std::fs::copy(&first.path, &second.path).unwrap();
    assert_eq!(ctx.catalog().insert_asset(&second).unwrap(), 2);
    let mut third = second.clone();
    third.uid = "third".into();
    third.path = root.join("media/third.png").to_str().unwrap().into();
    std::fs::copy(&first.path, &third.path).unwrap();
    assert_eq!(ctx.catalog().insert_asset(&third).unwrap(), 3);

    let mut params = Params::new();
    params
        .set("action", "generate")
        .set(
            "expected-catalogue-id",
            ctx.catalog().catalogue().unwrap().unwrap().id,
        )
        .set("assets", "3,2")
        .set("asset-uids", r#"["third","second"]"#);
    ctx.set_media_read_only(true);
    assert_eq!(
        icatalog_engine::dispatch_guarded(&mut ctx, "previews", &params).unwrap(),
        Outcome::PreviewGeneration(PreviewGeneration {
            generated: 2,
            cached: 0,
            failed: 0
        })
    );
    assert!(ctx.catalog().preview(1).unwrap().is_none());
    assert!(view(&mut ctx, "2").is_ok());
    assert!(view(&mut ctx, "3").is_ok());
    assert_eq!(
        command(&mut ctx, "generate").unwrap(),
        Outcome::PreviewGeneration(PreviewGeneration {
            generated: 1,
            cached: 2,
            failed: 0
        })
    );
}

#[test]
fn selected_generation_leaves_changed_originals_for_update() {
    let (root, mut ctx) = fixture("changed-original");
    let generation = ctx.catalog().generation().unwrap();
    image::RgbImage::from_pixel(16, 12, image::Rgb([10, 20, 30]))
        .save(root.join("media/generated.png"))
        .unwrap();
    let mut params = Params::new();
    params.set("action", "generate").set("assets", "1");
    assert_eq!(
        icatalog_engine::dispatch_guarded(&mut ctx, "previews", &params).unwrap(),
        Outcome::PreviewGeneration(PreviewGeneration {
            generated: 0,
            cached: 0,
            failed: 1,
        })
    );
    assert!(ctx.catalog().preview(1).unwrap().is_none());
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
}

#[test]
fn stale_or_invalid_generation_targets_never_populate_the_external_cache() {
    let (root, mut ctx) = fixture("stale-preview-selection");
    command(&mut ctx, "external").unwrap();
    let mut second = ctx.catalog().asset(1).unwrap().unwrap();
    let uids = serde_json::to_string(&[second.uid.as_str(), "second"]).unwrap();
    second.uid = "second".into();
    second.path = root.join("media/second.png").to_str().unwrap().into();
    std::fs::copy(root.join("media/generated.png"), &second.path).unwrap();
    assert_eq!(ctx.catalog().insert_asset(&second).unwrap(), 2);
    let mut params = Params::new();
    params
        .set("action", "generate")
        .set("assets", "1,2")
        .set("asset-uids", uids);
    ctx.catalog().delete_asset(2).unwrap();
    second.uid = "replacement".into();
    assert_eq!(ctx.catalog().insert_asset(&second).unwrap(), 2);
    let generation = ctx.catalog().generation().unwrap();
    let err = icatalog_engine::dispatch_guarded(&mut ctx, "previews", &params).unwrap_err();
    assert!(err.to_string().contains("selected asset changed"));
    for (key, value) in [
        ("assets", "1,9"),
        ("assets", ""),
        ("assets", "0"),
        ("asset-uids", "[]"),
        ("expected-catalogue-id", "different"),
        ("id", "1"),
    ] {
        let mut params = Params::new();
        params.set("action", "generate").set(key, value);
        assert!(icatalog_engine::dispatch_guarded(&mut ctx, "previews", &params).is_err());
    }
    let mut reader = Context::open_read_only(ctx.path()).unwrap();
    assert!(command(&mut reader, "generate").is_err());
    assert!(command(&mut reader, "status").is_ok());
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
    assert!(ctx.catalog().preview(1).unwrap().is_none());
    assert!(ctx.catalog().preview(2).unwrap().is_none());
    assert!(!root.join("previews").exists());
}

#[test]
fn cancelling_after_the_last_asset_rolls_back_generation() {
    let (_, mut ctx) = fixture("cancel-generation");
    let before = ctx.catalog().generation().unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    ctx.set_cancel_flag(Some(cancelled.clone()));
    ctx.set_scan_progress_sink(Some(Arc::new(move |progress| {
        if progress.completed == 1 {
            cancelled.store(true, Ordering::Relaxed);
        }
    })));
    assert!(matches!(
        command(&mut ctx, "generate"),
        Err(EngineError::Cancelled)
    ));
    assert_eq!(ctx.catalog().generation().unwrap(), before);
    assert!(ctx.catalog().preview(1).unwrap().is_none());
    assert!(ctx
        .catalog()
        .metadata_raw_for_asset_scheme(1, "preview_generator")
        .unwrap()
        .is_empty());
    ctx.set_scan_progress_sink(None);
    ctx.set_cancel_flag(None);
    assert!(command(&mut ctx, "generate").is_ok());
}

#[test]
fn catalogue_generation_reports_every_asset_across_pages_including_cache_hits_and_failures() {
    let (root, mut ctx) = fixture("generation-progress");
    command(&mut ctx, "generate").unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "WITH RECURSIVE ids(n) AS (SELECT 2 UNION ALL SELECT n + 1 FROM ids WHERE n < 512)
         INSERT INTO asset(uid, path, name) SELECT 'absent-' || n, ?1 || n, n || '.png' FROM ids",
            [root.join("missing-").to_str().unwrap()],
        )
        .unwrap();
    let mut last = ctx.catalog().asset(1).unwrap().unwrap();
    last.uid = "last".into();
    last.path = root.join("media/last.png").to_str().unwrap().into();
    std::fs::copy(root.join("media/generated.png"), &last.path).unwrap();
    assert_eq!(ctx.catalog().insert_asset(&last).unwrap(), 513);
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    ctx.set_scan_progress_sink(Some(Arc::new(move |progress| {
        sink.lock().unwrap().push(progress);
    })));
    assert_eq!(
        command(&mut ctx, "generate").unwrap(),
        Outcome::PreviewGeneration(PreviewGeneration {
            generated: 1,
            cached: 1,
            failed: 511
        })
    );
    assert!(ctx.catalog().preview(513).unwrap().is_some());
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 514);
    for (i, progress) in events.iter().enumerate() {
        assert_eq!(progress.phase, ScanPhase::Processing);
        assert_eq!(progress.completed, i as u64);
        assert_eq!(progress.total, Some(513));
    }
}

#[test]
fn generation_skips_an_unreadable_original_and_saves_other_previews() {
    let (root, mut ctx) = fixture("unreadable-original");
    let media = root.join("media");
    let bad = media.join("generated.png");
    let good = media.join("another.png");
    image::RgbImage::from_pixel(16, 12, image::Rgb([10, 20, 30]))
        .save(&good)
        .unwrap();
    let mut params = Params::new();
    params.set("path", media.to_str().unwrap());
    icatalog_engine::dispatch(&mut ctx, "import", &params).unwrap();
    let good_id = ctx
        .catalog()
        .asset_by_path(good.to_str().unwrap())
        .unwrap()
        .unwrap()
        .id;

    std::fs::remove_file(&bad).unwrap();
    std::fs::create_dir(&bad).unwrap();
    let report = command(&mut ctx, "generate").unwrap().render();
    assert!(report.contains("generated 1"), "{report}");
    assert!(
        report.contains("unavailable, changed or unsupported 1"),
        "{report}"
    );
    assert!(ctx.catalog().preview(1).unwrap().is_none());
    assert!(ctx.catalog().preview(good_id).unwrap().is_some());
}

#[cfg(unix)]
#[test]
fn generation_skips_fifo_original_without_blocking_other_previews() {
    use std::os::unix::fs::FileTypeExt;

    const CHILD_PATH: &str = "ICATALOG_GENERATE_FIFO_TEST";
    if let Some(path) = std::env::var_os(CHILD_PATH) {
        let mut context = Context::open_existing(path).unwrap();
        let report = command(&mut context, "generate").unwrap().render();
        assert!(report.contains("generated 1"), "{report}");
        assert!(
            report.contains("unavailable, changed or unsupported 1"),
            "{report}"
        );
        return;
    }

    let (root, mut context) = fixture("generate-fifo-original");
    let media = root.join("media");
    let bad = media.join("generated.png");
    let good = media.join("healthy.png");
    image::RgbImage::from_pixel(16, 12, image::Rgb([10, 20, 30]))
        .save(&good)
        .unwrap();
    let mut params = Params::new();
    params.set("path", media.to_str().unwrap());
    icatalog_engine::dispatch(&mut context, "import", &params).unwrap();
    let good_id = context
        .catalog()
        .asset_by_path(good.to_str().unwrap())
        .unwrap()
        .unwrap()
        .id;
    std::fs::remove_file(&bad).unwrap();
    assert!(std::process::Command::new("mkfifo")
        .arg(&bad)
        .status()
        .unwrap()
        .success());

    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "generation_skips_fifo_original_without_blocking_other_previews",
            "--nocapture",
        ])
        .env(CHILD_PATH, context.path())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("preview generation blocked on an original FIFO");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(context.catalog().preview(1).unwrap().is_none());
    assert!(context.catalog().preview(good_id).unwrap().is_some());
    assert!(std::fs::symlink_metadata(&bad)
        .unwrap()
        .file_type()
        .is_fifo());
}

#[test]
fn scans_skip_cache_jpegs_and_keep_importing_originals() {
    let (root, mut ctx) = fixture("scan-preview-cache");
    command(&mut ctx, "external").unwrap();
    command(&mut ctx, "generate").unwrap();
    let hash = ctx.catalog().preview(1).unwrap().unwrap().hash;
    let cache = root.join("previews").join(format!("{hash}.jpg"));
    assert!(cache.is_file());

    for (scan, embedded) in [("update", false), ("import", false), ("update", true)] {
        if embedded {
            command(&mut ctx, "embed").unwrap();
        }
        let original = root.join("previews").join(format!("{scan}-{embedded}.jpg"));
        image::RgbImage::new(
            if scan == "import" { 16 } else { 17 },
            if embedded { 13 } else { 12 },
        )
        .save(&original)
        .unwrap();
        let mut params = Params::new();
        params.set("path", root.to_str().unwrap());
        icatalog_engine::dispatch(&mut ctx, scan, &params).unwrap();
        assert!(ctx
            .catalog()
            .asset_by_path(cache.to_str().unwrap())
            .unwrap()
            .is_none());
        assert!(ctx
            .catalog()
            .asset_by_path(original.to_str().unwrap())
            .unwrap()
            .is_some());
    }
    assert_eq!(ctx.catalog().stats().unwrap().assets, 4);
}

#[cfg(unix)]
#[test]
fn scan_skips_verified_cache_from_an_earlier_catalogue_alias() {
    let (root, ctx) = fixture("scan-preview-alias");
    let catalogue = ctx.path().to_path_buf();
    drop(ctx);
    let alias_dir = root.join("alias");
    std::fs::create_dir(&alias_dir).unwrap();
    let alias = alias_dir.join("catalogue.sqlite");
    std::os::unix::fs::symlink(&catalogue, &alias).unwrap();
    let mut ctx = Context::open_existing(&alias).unwrap();
    command(&mut ctx, "external").unwrap();
    command(&mut ctx, "generate").unwrap();
    let name = format!("{}.jpg", ctx.catalog().preview(1).unwrap().unwrap().hash);
    let cache = alias_dir.join("previews").join(&name);
    assert!(cache.is_file());
    drop(ctx);

    let other = root.join("album/previews");
    std::fs::create_dir_all(&other).unwrap();
    let original = other.join(&name);
    image::RgbImage::new(16, 13).save(&original).unwrap();
    let mut ctx = Context::open_existing(catalogue).unwrap();
    let mut params = Params::new();
    params.set("path", root.to_str().unwrap());
    icatalog_engine::dispatch(&mut ctx, "update", &params).unwrap();
    assert_eq!(ctx.catalog().stats().unwrap().assets, 2);
    assert!(ctx
        .catalog()
        .asset_by_path(cache.to_str().unwrap())
        .unwrap()
        .is_none());
    assert!(ctx
        .catalog()
        .asset_by_path(original.to_str().unwrap())
        .unwrap()
        .is_some());
}
#[test]
fn generated_oriented_previews_convert_and_remain_portable_without_original_media() {
    let (root, mut c) = fixture_with_dimensions("portable", 2400, 1200);
    c.catalog()
        .connection()
        .execute("INSERT INTO asset_meta(asset_id,orientation) VALUES(1,6) ON CONFLICT(asset_id) DO UPDATE SET orientation=6", [])
        .unwrap();
    assert!(command(&mut c, "generate")
        .unwrap()
        .render()
        .contains("generated 1"));
    let p = c.catalog().preview(1).unwrap().unwrap();
    assert_eq!((p.width, p.height), (960, 1920));
    let bytes = icatalog_engine::previews::read(c.catalog(), c.path(), &p.hash)
        .unwrap()
        .unwrap();
    assert_eq!(icatalog_engine::previews::hash(&bytes), p.hash);
    assert!(command(&mut c, "generate")
        .unwrap()
        .render()
        .contains("cached 1"));
    command(&mut c, "external").unwrap();
    assert!(c.catalog().preview_bytes(&p.hash).unwrap().is_none());
    assert!(root
        .join("previews")
        .join(format!("{}.jpg", p.hash))
        .exists());
    command(&mut c, "embed").unwrap();
    assert_eq!(
        c.catalog().preview_bytes(&p.hash).unwrap(),
        Some(bytes.clone())
    );
    std::fs::remove_dir_all(root.join("media")).unwrap();
    let portable = root.join("portable");
    std::fs::create_dir(&portable).unwrap();
    let target = portable.join("moved.sqlite");
    std::fs::copy(c.path(), &target).unwrap();
    let moved = Context::open(target).unwrap();
    assert_eq!(
        icatalog_engine::previews::read(moved.catalog(), moved.path(), &p.hash).unwrap(),
        Some(bytes)
    );
}

#[test]
fn previews_rebuild_when_generator_marker_is_missing_old_or_for_another_blob() {
    let (_, mut c) = fixture("generator-refresh");
    command(&mut c, "generate").unwrap();
    let asset = c.catalog().asset(1).unwrap().unwrap();
    for marker in [None, Some("0:old"), Some("3:wrong-blob")] {
        c.catalog()
            .delete_metadata_raw_for_asset_scheme(1, "preview_generator")
            .unwrap();
        if let Some(marker) = marker {
            c.catalog()
                .insert_metadata_raw(&icatalog_catalog::MetadataRaw {
                    asset_id: 1,
                    scheme: "preview_generator".into(),
                    key: "jpeg".into(),
                    seq: 0,
                    value: marker.as_bytes().to_vec(),
                })
                .unwrap();
        }
        assert!(command(&mut c, "generate")
            .unwrap()
            .render()
            .contains("generated 1"));
        assert_eq!(c.catalog().asset(1).unwrap().unwrap(), asset);
        let generation = c.catalog().generation().unwrap();
        assert!(command(&mut c, "generate")
            .unwrap()
            .render()
            .contains("cached 1"));
        assert_eq!(c.catalog().generation().unwrap(), generation);
    }
}
#[test]
fn missing_or_corrupt_external_bytes_abort_conversion_without_losing_references() {
    let (root, mut c) = fixture("failure");
    command(&mut c, "external").unwrap();
    command(&mut c, "generate").unwrap();
    let p = c.catalog().preview(1).unwrap().unwrap();
    let disk = root.join("previews").join(format!("{}.jpg", p.hash));
    std::fs::write(&disk, b"corrupt").unwrap();
    assert!(command(&mut c, "embed").is_err());
    assert_eq!(c.catalog().preview_mode().unwrap(), "external");
    assert_eq!(c.catalog().preview(1).unwrap(), Some(p.clone()));
    assert!(icatalog_engine::previews::read(c.catalog(), c.path(), &p.hash).is_err());
    for h in ["../outside", "", "ab", &"a".repeat(65)] {
        assert!(icatalog_engine::previews::read(c.catalog(), c.path(), h).is_err());
    }
}

#[test]
fn generate_repairs_corrupt_cached_preview_from_valid_media() {
    let (root, mut c) = fixture("repair-corrupt");
    command(&mut c, "external").unwrap();
    command(&mut c, "generate").unwrap();
    let preview = c.catalog().preview(1).unwrap().unwrap();
    let disk = root.join("previews").join(format!("{}.jpg", preview.hash));
    std::fs::write(&disk, b"corrupt").unwrap();
    assert!(command(&mut c, "generate")
        .unwrap()
        .render()
        .contains("generated 1"));
    assert_eq!(c.catalog().preview(1).unwrap(), Some(preview.clone()));
    assert!(
        icatalog_engine::previews::read(c.catalog(), c.path(), &preview.hash)
            .unwrap()
            .is_some()
    );
}
#[test]
fn changed_media_invalidates_preview_and_replica_generation_is_rejected() {
    let (_, mut c) = fixture("invalidation");
    command(&mut c, "generate").unwrap();
    assert!(c.catalog().preview(1).unwrap().is_some());
    c.catalog()
        .connection()
        .execute("UPDATE asset SET content_hash='changed' WHERE id=1", [])
        .unwrap();
    assert!(c.catalog().preview(1).unwrap().is_none());
    c.catalog().set_replica_base(0, b"test").unwrap();
    assert!(command(&mut c, "generate").is_err());
    assert!(command(&mut c, "external").is_err());
    assert!(command(&mut c, "status").is_ok());
}

#[test]
fn removal_preserves_shared_bytes_until_last_owner_and_only_removes_preview_metadata() {
    let (root, mut ctx) = fixture("remove-shared");
    let first = ctx.catalog().asset(1).unwrap().unwrap();
    let mut second = first.clone();
    second.uid = "second".into();
    second.path = root.join("media/second.png").to_str().unwrap().into();
    std::fs::copy(&first.path, &second.path).unwrap();
    assert_eq!(ctx.catalog().insert_asset(&second).unwrap(), 2);
    let thumbnail = ctx.catalog().thumbnail(1, 256).unwrap().unwrap();
    let other = icatalog_catalog::MetadataRaw {
        asset_id: 1,
        scheme: "other".into(),
        key: "jpeg".into(),
        seq: 0,
        value: vec![7],
    };
    ctx.catalog().insert_metadata_raw(&other).unwrap();
    command(&mut ctx, "generate").unwrap();
    let hash = ctx.catalog().preview(1).unwrap().unwrap().hash;
    assert_eq!(ctx.catalog().preview(2).unwrap().unwrap().hash, hash);
    let mut selection = Params::new();
    selection
        .set("action", "remove")
        .set("assets", "1")
        .set("asset-uids", serde_json::to_string(&[&first.uid]).unwrap())
        .set(
            "expected-catalogue-id",
            ctx.catalog().catalogue().unwrap().unwrap().id,
        )
        .set(
            "expected-generation",
            ctx.catalog().generation().unwrap().unwrap().to_string(),
        );
    ctx.set_media_read_only(true);
    let result = icatalog_engine::dispatch_guarded(&mut ctx, "previews", &selection).unwrap();
    assert_eq!(result.render(), "Removed 1 preview.");
    assert!(ctx.catalog().preview(1).unwrap().is_none());
    assert!(ctx
        .catalog()
        .metadata_raw_for_asset_scheme(1, "preview_generator")
        .unwrap()
        .is_empty());
    assert_eq!(
        ctx.catalog()
            .metadata_raw_for_asset_scheme(1, "other")
            .unwrap(),
        vec![other]
    );
    assert_eq!(ctx.catalog().thumbnail(1, 256).unwrap(), Some(thumbnail));
    assert_eq!(ctx.catalog().asset(1).unwrap(), Some(first));
    assert_eq!(
        ctx.catalog()
            .metadata_raw_for_asset_scheme(2, "preview_generator")
            .unwrap()
            .len(),
        1
    );
    let mut all = Params::new();
    all.set("action", "remove").set("all", "true");
    for shared in [true, false] {
        if !shared {
            let result = icatalog_engine::dispatch_guarded(&mut ctx, "previews", &all).unwrap();
            assert_eq!(result.render(), "Removed 1 preview.");
        }
        let snapshot = root.join(format!("snapshot-{shared}.sqlite"));
        ctx.catalog()
            .connection()
            .execute("VACUUM INTO ?1", [snapshot.to_str().unwrap()])
            .unwrap();
        let mut copy = Context::open_read_only(&snapshot).unwrap();
        for db in [&mut ctx, &mut copy] {
            assert_eq!(db.catalog().has_preview_blob(&hash).unwrap(), shared);
            assert_eq!(db.catalog().preview(2).unwrap().is_some(), shared);
            assert_eq!(view(db, "2").is_ok(), shared);
        }
    }
    let generation = ctx.catalog().generation().unwrap();
    assert_eq!(
        icatalog_engine::dispatch_guarded(&mut ctx, "previews", &all)
            .unwrap()
            .render(),
        "Removed 0 previews."
    );
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
    assert!(command(&mut ctx, "generate")
        .unwrap()
        .render()
        .contains("generated 2"));
}

#[test]
fn removal_rejects_changed_catalogue_generation_reused_asset_and_unsafe_modes() {
    let (root, mut ctx) = fixture("remove-stale");
    command(&mut ctx, "external").unwrap();
    command(&mut ctx, "generate").unwrap();
    let mut original = ctx.catalog().asset(1).unwrap().unwrap();
    let preview = ctx.catalog().preview(1).unwrap().unwrap();
    let cache = root.join("previews").join(format!("{}.jpg", preview.hash));
    let bytes = std::fs::read(&cache).unwrap();
    let mut selected = Params::new();
    selected.set("action", "remove").set("assets", "1").set(
        "asset-uids",
        serde_json::to_string(&[&original.uid]).unwrap(),
    );
    let mut stale = Params::new();
    stale.set("action", "remove").set("all", "true").set(
        "expected-generation",
        ctx.catalog().generation().unwrap().unwrap().to_string(),
    );
    ctx.catalog().delete_asset(1).unwrap();
    original.uid = "replacement".into();
    assert_eq!(ctx.catalog().insert_asset(&original).unwrap(), 1);
    command(&mut ctx, "generate").unwrap();
    let mut all = Params::new();
    all.set("action", "remove").set("all", "true");
    let mut wrong_catalogue = all.clone();
    wrong_catalogue.set("expected-catalogue-id", "different");
    let before = ctx.catalog().generation().unwrap();
    for params in [selected, stale, wrong_catalogue] {
        assert!(icatalog_engine::dispatch_guarded(&mut ctx, "previews", &params).is_err());
    }
    let mut reader = Context::open_read_only(ctx.path()).unwrap();
    assert!(icatalog_engine::dispatch_guarded(&mut reader, "previews", &all).is_err());
    assert_eq!(ctx.catalog().generation().unwrap(), before);
    assert_eq!(ctx.catalog().preview(1).unwrap(), Some(preview));
    let mut copy = Context::open_existing(ctx.path()).unwrap();
    copy.catalog().set_replica_base(0, b"test").unwrap();
    assert!(icatalog_engine::dispatch_guarded(&mut ctx, "previews", &all).is_err());
    assert!(view(&mut copy, "1").is_ok());
    copy.catalog()
        .connection()
        .execute("DELETE FROM replica_base", [])
        .unwrap();
    std::fs::remove_file(&original.path).unwrap();
    let result = icatalog_engine::dispatch_guarded(&mut ctx, "previews", &all).unwrap();
    assert_eq!(result.render(), "Removed 1 preview.");
    assert!(ctx.catalog().preview(1).unwrap().is_none());
    assert_eq!(ctx.catalog().preview_mode().unwrap(), "external");
    assert_eq!(std::fs::read(cache).unwrap(), bytes);
}

#[test]
fn removal_rolls_back_references_and_metadata_when_pruning_fails() {
    let (_, mut ctx) = fixture("remove-rollback");
    command(&mut ctx, "generate").unwrap();
    let before = ctx.catalog().generation().unwrap();
    let metadata = ctx.catalog().metadata_raw_for_asset(1).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "CREATE TEMP TRIGGER reject_prune BEFORE DELETE ON preview_blob
         BEGIN SELECT RAISE(ABORT, 'cannot prune'); END;",
        )
        .unwrap();
    let mut params = Params::new();
    params.set("action", "remove").set("assets", "1");
    let error = icatalog_engine::dispatch_guarded(&mut ctx, "previews", &params).unwrap_err();
    assert!(error.to_string().contains("cannot prune"));
    assert_eq!(ctx.catalog().generation().unwrap(), before);
    assert_eq!(ctx.catalog().metadata_raw_for_asset(1).unwrap(), metadata);
    assert!(view(&mut ctx, "1").is_ok());
}

#[test]
fn conversion_removes_only_unreferenced_embedded_preview_blobs() {
    let (_, mut c) = fixture("prune-orphan");
    command(&mut c, "generate").unwrap();
    let old = c.catalog().preview(1).unwrap().unwrap();
    let bytes = c.catalog().preview_bytes(&old.hash).unwrap().unwrap();
    c.catalog()
        .connection()
        .execute("UPDATE asset SET content_hash='changed' WHERE id=1", [])
        .unwrap();
    assert!(c.catalog().preview(1).unwrap().is_none());
    assert_eq!(c.catalog().preview_bytes(&old.hash).unwrap(), Some(bytes));

    command(&mut c, "external").unwrap();
    let count: i64 = c
        .catalog()
        .connection()
        .query_row(
            "SELECT count(*) FROM preview_blob WHERE hash=?1",
            [&old.hash],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn shared_preview_blob_survives_until_the_last_reference_is_invalidated() {
    let (_, mut c) = fixture("shared-preview");
    command(&mut c, "generate").unwrap();
    let preview = c.catalog().preview(1).unwrap().unwrap();
    let mut second = c.catalog().asset(1).unwrap().unwrap();
    second.uid = "second-preview-owner".into();
    second.path = "second-preview-owner.png".into();
    let second_id = c.catalog().insert_asset(&second).unwrap();
    c.catalog()
        .store_preview(&icatalog_catalog::Preview {
            asset_id: second_id,
            ..preview.clone()
        })
        .unwrap();
    c.catalog()
        .connection()
        .execute(
            "UPDATE asset SET content_hash='first-changed' WHERE id=1",
            [],
        )
        .unwrap();

    command(&mut c, "external").unwrap();
    assert!(c.catalog().preview(second_id).unwrap().is_some());
    let remaining: i64 = c
        .catalog()
        .connection()
        .query_row(
            "SELECT count(*) FROM preview_blob WHERE hash=?1",
            [&preview.hash],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 1);

    c.catalog()
        .connection()
        .execute(
            "UPDATE asset SET content_hash='second-changed' WHERE id=?1",
            [second_id],
        )
        .unwrap();
    command(&mut c, "external").unwrap();
    let remaining: i64 = c
        .catalog()
        .connection()
        .query_row(
            "SELECT count(*) FROM preview_blob WHERE hash=?1",
            [&preview.hash],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0);
}

#[cfg(unix)]
#[test]
fn external_conversion_preserves_an_original_imported_through_an_alias() {
    let (root, mut ctx) = fixture("review-alias");
    command(&mut ctx, "generate").unwrap();
    let name = format!("{}.jpg", ctx.catalog().preview(1).unwrap().unwrap().hash);
    let other = root.join("other");
    std::fs::create_dir_all(other.join("previews")).unwrap();
    let alias = root.join("alias");
    std::os::unix::fs::symlink(&other, &alias).unwrap();
    let original = alias.join("previews").join(name);
    image::RgbImage::new(16, 13).save(&original).unwrap();
    let before = std::fs::read(&original).unwrap();
    let mut p = Params::new();
    p.set("path", alias.join("previews").to_str().unwrap());
    icatalog_engine::dispatch(&mut ctx, "import", &p).unwrap();
    assert!(ctx
        .catalog()
        .asset_by_path(original.to_str().unwrap())
        .unwrap()
        .is_some());
    let source = ctx.path().to_path_buf();
    drop(ctx);
    let copy = other.join("copy.icatalog");
    for action in ["external", "generate"] {
        if action == "generate" {
            // An existing external reference also permits cache repair.
            command(&mut Context::open_existing(&source).unwrap(), "external").unwrap();
        }
        std::fs::copy(&source, &copy).unwrap();
        let mut ctx = Context::open_existing(&copy).unwrap();
        ctx.set_media_read_only(true);
        let result = command(&mut ctx, action);
        assert!(std::fs::read(&original).unwrap() == before);
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("catalogued original"));
        // A missing original may have a different case spelling and display name.
        let mut asset = ctx
            .catalog()
            .asset_by_path(original.to_str().unwrap())
            .unwrap()
            .unwrap();
        asset.name = "different display name".into();
        asset.path = original.with_extension("JPG").to_str().unwrap().to_owned();
        ctx.catalog().update_asset(&asset).unwrap();
        let moved = other.join("saved.jpg");
        std::fs::rename(&original, &moved).unwrap();
        let result = command(&mut ctx, action);
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("catalogued original"));
        assert!(!original.exists());
        std::fs::rename(moved, &original).unwrap();
    }
}

#[test]
fn ambiguous_paths_never_select_originals_or_generate_previews() {
    let (root, mut ctx) = fixture("ambiguous-path");
    command(&mut ctx, "external").unwrap();
    let mut params = Params::new();
    params.set("id", "1");
    let original = ctx.catalog().asset(1).unwrap().unwrap();
    for change in [
        "UPDATE asset SET path_raw=X'FF' WHERE id=1",
        "UPDATE asset SET content_hash=NULL WHERE id=1",
        "UPDATE asset SET path_raw=NULL,path='relative.png' WHERE id=1",
    ] {
        ctx.catalog().connection().execute(change, []).unwrap();
        let before = ctx.catalog().asset(1).unwrap();
        for action in ["original", "refresh"] {
            assert!(icatalog_engine::dispatch(&mut ctx, action, &params).is_err());
        }
        assert_eq!(
            command(&mut ctx, "generate").unwrap(),
            Outcome::PreviewGeneration(PreviewGeneration {
                failed: 1,
                ..Default::default()
            })
        );
        assert_eq!(ctx.catalog().asset(1).unwrap(), before);
        assert!(ctx.catalog().preview(1).unwrap().is_none());
        assert!(!root.join("previews").exists());
    }
    ctx.catalog()
        .connection()
        .execute("UPDATE asset SET path=?1 WHERE id=1", [&original.path])
        .unwrap();
    assert_eq!(
        command(&mut ctx, "generate").unwrap(),
        Outcome::PreviewGeneration(PreviewGeneration {
            failed: 1,
            ..Default::default()
        })
    );
    icatalog_engine::dispatch(&mut ctx, "refresh", &params).unwrap();
    assert_eq!(
        ctx.catalog().asset(1).unwrap().unwrap().content_hash,
        original.content_hash
    );
    assert_eq!(
        command(&mut ctx, "generate").unwrap(),
        Outcome::PreviewGeneration(PreviewGeneration {
            generated: 1,
            ..Default::default()
        })
    );
}
