#![cfg(test)]

// Keep the executable name free of "update": Windows can mistake an unmanifested
// test binary with that name for an installer and refuse a normal Cargo launch.
use icatalog_catalog::AssetQuery;
use icatalog_engine::*;
#[cfg(any(unix, windows))]
use std::path::Path;

fn metric(o: &Outcome, k: &str) -> u64 {
    match o {
        Outcome::Table { rows, .. } => rows.iter().find(|r| r[0] == k).unwrap()[1].parse().unwrap(),
        Outcome::Text(t) => panic!("{t}"),
        _ => panic!("unexpected typed outcome"),
    }
}

fn png(path: &std::path::Path, w: u32, h: u32, c: u8) {
    image::RgbImage::from_pixel(w, h, image::Rgb([c, 10, 200]))
        .save(path)
        .unwrap();
}

fn setup(name: &str) -> (Context, std::path::PathBuf) {
    let base = std::env::temp_dir().join(format!("icat-upd-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dir = base.join("scan");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    png(&dir.join("a.png"), 40, 20, 1);
    png(&dir.join("sub/b.png"), 30, 50, 90);
    let mut ctx = Context::open(base.join("cat.sqlite")).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    let mut p = Params::new();
    p.set("path", dir.to_str().unwrap());
    dispatch(&mut ctx, "import", &p).unwrap();
    (ctx, dir)
}

fn update(ctx: &mut Context, dir: Option<&std::path::Path>) -> Outcome {
    let mut p = Params::new();
    if let Some(d) = dir {
        p.set("path", d.to_str().unwrap());
    }
    dispatch(ctx, "update", &p).unwrap()
}

fn all(ctx: &Context) -> Vec<icatalog_catalog::Asset> {
    ctx.catalog().query_assets(&AssetQuery::default()).unwrap()
}

#[test]
fn default_update_rechecks_a_directory_before_adding_new_files() {
    let (mut ctx, dir) = setup("deferred-directory");
    std::fs::create_dir(dir.join("z")).unwrap();
    png(&dir.join("z/c.png"), 37, 19, 71);
    update(&mut ctx, Some(&dir));
    let before = all(&ctx);
    png(&dir.join("sub/new.png"), 15, 18, 55);
    png(&dir.join("z/c.png"), 38, 19, 71);
    let sub = dir.join("sub");
    ctx.set_scan_progress_sink(Some(std::sync::Arc::new(move |progress| {
        // The third known file is in z, after discovery in sub.
        if progress.phase == ScanPhase::Processing && progress.completed == 3 {
            std::fs::rename(&sub, sub.with_file_name("parked")).unwrap();
            std::fs::create_dir(&sub).unwrap();
            png(&sub.join("new.png"), 17, 20, 80);
        }
    })));
    assert!(matches!(
        dispatch(&mut ctx, "update", &Params::new()),
        Err(EngineError::Unsupported(_))
    ));
    assert_eq!(all(&ctx), before);
}

#[test]
fn reimport_recognises_renamed_original_before_update() {
    let (mut ctx, dir) = setup("case-reimport");
    let old = dir.join("a.png");
    let new = dir.join("A.png");
    if !new.exists() {
        return;
    }
    let before = ctx
        .catalog()
        .asset_by_path(old.to_str().unwrap())
        .unwrap()
        .unwrap();
    std::fs::rename(&old, &new).unwrap();
    png(&new, 34, 22, 9);
    let imported = dispatch(
        &mut ctx,
        "import",
        Params::new().set("path", dir.to_str().unwrap()),
    )
    .unwrap();
    assert_eq!(metric(&imported, "imported"), 0);
    assert_eq!(metric(&imported, "duplicates"), 2);
    assert_eq!(ctx.catalog().asset(before.id).unwrap().unwrap(), before);
    assert_eq!(metric(&update(&mut ctx, Some(&dir)), "changed"), 1);
    let refreshed = ctx.catalog().asset(before.id).unwrap().unwrap();
    assert_eq!(refreshed.name, "A.png");
    assert_eq!(refreshed.width, Some(34));
    assert_eq!(refreshed.uid, before.uid);
    std::fs::rename(&new, &old).unwrap();
    assert_eq!(metric(&update(&mut ctx, None), "changed"), 1);
    assert_eq!(
        ctx.catalog().asset(before.id).unwrap().unwrap().name,
        "a.png"
    );
    assert_eq!(metric(&update(&mut ctx, None), "changed"), 0);
}

#[test]
fn folded_names_alone_do_not_identify_originals_or_hard_links() {
    let (mut ctx, dir) = setup("case-distinct");
    // Unicode folding gives ß and ss the same key even on volumes that
    // permit both directory entries.
    let (first, second) = if dir.join("A.png").exists() {
        let first = dir.join("ß.png");
        png(&first, 11, 22, 9);
        update(&mut ctx, None);
        (first, dir.join("ss.png"))
    } else {
        (dir.join("a.png"), dir.join("A.png"))
    };
    if second.exists() {
        return;
    }
    let before = ctx
        .catalog()
        .asset_by_path(first.to_str().unwrap())
        .unwrap()
        .unwrap();
    std::fs::hard_link(&first, &second).unwrap();
    let result = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&result, "added"), 0);
    assert_eq!(metric(&result, "changed"), 0);
    std::fs::remove_file(&second).unwrap();
    png(&second, 10, 21, 10);
    assert_eq!(metric(&update(&mut ctx, None), "added"), 1);
    assert_eq!(ctx.catalog().asset(before.id).unwrap().unwrap(), before);
    let added = ctx
        .catalog()
        .asset_by_path(second.to_str().unwrap())
        .unwrap()
        .unwrap();
    assert_ne!(added.uid, before.uid);
}

#[test]
fn added_and_unchanged() {
    let (mut ctx, dir) = setup("add");
    let o = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&o, "unchanged"), 2);
    assert_eq!(metric(&o, "added"), 0);
    png(&dir.join("new.png"), 11, 12, 77);
    let o = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&o, "added"), 1);
    assert_eq!(all(&ctx).len(), 3);
}

#[test]
fn update_and_refresh_repair_corrupt_thumbnails_with_current_markers() {
    let (mut ctx, dir) = setup("repair-corrupt-thumbnail");
    let asset = all(&ctx).into_iter().find(|a| a.name == "a.png").unwrap();
    let original = ctx.catalog().thumbnail(asset.id, 256).unwrap().unwrap();
    let mut params = Params::new();
    params
        .set("id", asset.id.to_string())
        .set("uid", &asset.uid);
    dispatch(&mut ctx, "edit", params.clone().set("rating", "4")).unwrap();
    let annotation = ctx.catalog().annotation(asset.id).unwrap();
    for damage in [
        "bytes=X'00'",
        "bytes=substr(bytes,1,length(bytes)-2)",
        "bytes=X'FFD8FF00FFD9'",
        "bytes=zeroblob(8388609)",
        "width=width+1",
    ] {
        ctx.catalog()
            .connection()
            .execute(
                &format!("UPDATE thumbnail SET {damage} WHERE asset_id=?1"),
                [asset.id],
            )
            .unwrap();
        if damage == "width=width+1" {
            dispatch(&mut ctx, "refresh", &params).unwrap();
        } else {
            assert_eq!(metric(&update(&mut ctx, Some(&dir)), "changed"), 1);
        }
        assert_eq!(
            ctx.catalog().thumbnail(asset.id, 256).unwrap().unwrap(),
            original
        );
        assert_eq!(ctx.catalog().annotation(asset.id).unwrap(), annotation);
        assert_eq!(ctx.catalog().asset(asset.id).unwrap().unwrap(), asset);
    }
    let generation = ctx.catalog().generation().unwrap();
    assert_eq!(metric(&update(&mut ctx, Some(&dir)), "unchanged"), 2);
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
}

#[test]
fn older_generator_rebuilds_unchanged_media_without_touching_user_edits() {
    let (mut ctx, dir) = setup("generator-refresh");
    let before = all(&ctx).into_iter().find(|a| a.name == "a.png").unwrap();
    let mut edit = Params::new();
    edit.set("id", before.id.to_string());
    edit.set("rating", "4");
    edit.set("keyword-exact", "keep, exact");
    dispatch(&mut ctx, "edit", &edit).unwrap();
    let annotation = ctx.catalog().annotation(before.id).unwrap();
    let keywords = ctx.catalog().asset_keywords(before.id).unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "UPDATE thumbnail SET generator_version=0, bytes=X'00' WHERE asset_id=?1",
            [before.id],
        )
        .unwrap();
    assert_eq!(metric(&update(&mut ctx, Some(&dir)), "changed"), 1);
    let after = ctx.catalog().asset(before.id).unwrap().unwrap();
    assert_eq!(after.uid, before.uid);
    assert_eq!(after.content_hash, before.content_hash);
    assert_eq!(ctx.catalog().annotation(before.id).unwrap(), annotation);
    assert_eq!(ctx.catalog().asset_keywords(before.id).unwrap(), keywords);
    let thumbnail = ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap();
    assert_eq!(
        thumbnail.generator_version,
        icatalog_media::GENERATOR_VERSION
    );
    assert!(icatalog_media::decode_rgba(&thumbnail.bytes).is_ok());
    let generation = ctx.catalog().generation().unwrap();
    assert_eq!(metric(&update(&mut ctx, Some(&dir)), "unchanged"), 2);
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
}

#[cfg(target_os = "linux")]
#[test]
fn invalid_utf8_file_does_not_mark_an_old_lossy_path_missing() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let (mut ctx, dir) = setup("lossy-legacy-path");
    let invalid = dir.join(OsString::from_vec(b"old-\xff.png".to_vec()));
    std::fs::copy(dir.join("a.png"), &invalid).unwrap();
    let mut legacy = all(&ctx).into_iter().find(|a| a.name == "a.png").unwrap();
    legacy.uid = "legacy-lossy-uid".into();
    legacy.path = invalid.to_string_lossy().into_owned();
    legacy.name = "old-�.png".into();
    legacy.content_hash = None;
    let id = ctx.catalog().insert_asset(&legacy).unwrap();

    let outcome = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&outcome, "skipped: path is not UTF-8"), 1);
    assert!(!ctx.catalog().asset(id).unwrap().unwrap().missing);
}

#[test]
fn changed_keeps_uid_and_refreshes() {
    let (mut ctx, dir) = setup("chg");
    let before = all(&ctx).into_iter().find(|a| a.name == "a.png").unwrap();
    let t0 = ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap();
    png(&dir.join("a.png"), 100, 60, 150);
    let o = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&o, "changed"), 1);
    let after = ctx.catalog().asset(before.id).unwrap().unwrap();
    assert_eq!(after.uid, before.uid);
    assert_ne!(after.content_hash, before.content_hash);
    assert_eq!(after.width, Some(100));
    let t1 = ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap();
    assert_ne!(t0.bytes, t1.bytes);
    assert_eq!(all(&ctx).len(), 2);
}

#[test]
fn same_size_and_mtime_with_new_bytes_refreshes_hash_and_thumbnail() {
    let (mut ctx, dir) = setup("same-size-mtime");
    let path = dir.join("same.bmp");
    image::RgbImage::from_pixel(32, 24, image::Rgb([10, 20, 30]))
        .save(&path)
        .unwrap();
    assert_eq!(metric(&update(&mut ctx, Some(&dir)), "added"), 1);
    let before = ctx
        .catalog()
        .asset_by_path(path.to_str().unwrap())
        .unwrap()
        .unwrap();
    let thumbnail_before = ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap();
    let metadata = std::fs::metadata(&path).unwrap();
    let modified = metadata.modified().unwrap();

    image::RgbImage::from_pixel(32, 24, image::Rgb([200, 40, 50]))
        .save(&path)
        .unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), metadata.len());
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        modified
    );

    let outcome = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&outcome, "changed"), 1);
    let after = ctx.catalog().asset(before.id).unwrap().unwrap();
    assert_eq!(after.uid, before.uid);
    assert_eq!(after.file_size, before.file_size);
    assert_eq!(after.mtime, before.mtime);
    assert_ne!(after.content_hash, before.content_hash);
    let thumbnail_after = ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap();
    assert_ne!(thumbnail_after.bytes, thumbnail_before.bytes);
    assert_eq!(metric(&update(&mut ctx, Some(&dir)), "changed"), 0);
}

#[test]
fn failed_thumbnail_write_rolls_back_asset_change_and_retry_repairs_it() {
    let (mut ctx, dir) = setup("thumbnail-write-failure");
    let before = all(&ctx).into_iter().find(|a| a.name == "a.png").unwrap();
    let thumbnail_before = ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap();
    let generation_before = ctx.catalog().catalogue().unwrap().unwrap().generation;
    ctx.catalog()
        .connection()
        .execute_batch(
            "CREATE TRIGGER fail_thumbnail_write BEFORE INSERT ON thumbnail
             BEGIN SELECT RAISE(ABORT, 'synthetic thumbnail write failure'); END;",
        )
        .unwrap();

    png(&dir.join("a.png"), 100, 60, 150);
    let mut params = Params::new();
    params.set("path", dir.to_str().unwrap());
    let result = dispatch(&mut ctx, "update", &params);
    assert!(
        result.is_err(),
        "catalogue write failures must abort update"
    );
    assert_eq!(ctx.catalog().asset(before.id).unwrap().unwrap(), before);
    assert_eq!(
        ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap(),
        thumbnail_before
    );
    assert_eq!(
        ctx.catalog().catalogue().unwrap().unwrap().generation,
        generation_before
    );
    assert!(ctx.catalog().connection().is_autocommit());

    ctx.catalog()
        .connection()
        .execute_batch("DROP TRIGGER fail_thumbnail_write")
        .unwrap();
    let outcome = dispatch(&mut ctx, "update", &params).unwrap();
    assert_eq!(metric(&outcome, "changed"), 1);
    let after = ctx.catalog().asset(before.id).unwrap().unwrap();
    let thumbnail_after = ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap();
    assert_ne!(after.content_hash, before.content_hash);
    assert_eq!((after.width, after.height), (Some(100), Some(60)));
    assert_ne!(thumbnail_after.bytes, thumbnail_before.bytes);
    assert_eq!((thumbnail_after.width, thumbnail_after.height), (100, 60));
}

#[test]
fn undecodable_replacement_keeps_old_asset_and_thumbnail_until_retry() {
    let (mut ctx, dir) = setup("undecodable-replacement");
    let before = all(&ctx).into_iter().find(|a| a.name == "a.png").unwrap();
    let thumbnail_before = ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap();
    let generation_before = ctx.catalog().catalogue().unwrap().unwrap().generation;
    let path = dir.join("a.png");
    png(&path, 100, 60, 150);
    let valid_bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &valid_bytes[..40]).unwrap();

    let outcome = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&outcome, "skipped: not a recognised image"), 1);
    assert_eq!(metric(&outcome, "changed"), 0);
    assert_eq!(ctx.catalog().asset(before.id).unwrap().unwrap(), before);
    assert_eq!(
        ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap(),
        thumbnail_before
    );
    assert_eq!(
        ctx.catalog().catalogue().unwrap().unwrap().generation,
        generation_before
    );

    std::fs::write(&path, valid_bytes).unwrap();
    let outcome = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&outcome, "changed"), 1);
    let after = ctx.catalog().asset(before.id).unwrap().unwrap();
    let thumbnail_after = ctx.catalog().thumbnail(before.id, 256).unwrap().unwrap();
    assert_ne!(after.content_hash, before.content_hash);
    assert_eq!((after.width, after.height), (Some(100), Some(60)));
    assert_ne!(thumbnail_after.bytes, thumbnail_before.bytes);
}

#[test]
fn update_repairs_a_previously_committed_stale_thumbnail() {
    let (mut ctx, dir) = setup("repair-stale-thumbnail");
    let mut asset = all(&ctx).into_iter().find(|a| a.name == "a.png").unwrap();
    let thumbnail_before = ctx.catalog().thumbnail(asset.id, 256).unwrap().unwrap();
    let path = dir.join("a.png");
    png(&path, 100, 60, 150);
    let metadata = std::fs::metadata(&path).unwrap();
    asset.file_size = Some(i64::try_from(metadata.len()).unwrap());
    asset.mtime = Some(
        i64::try_from(
            metadata
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap(),
    );
    asset.content_hash = Some(icatalog_media::content_hash(&std::fs::read(&path).unwrap()));
    asset.width = Some(100);
    asset.height = Some(60);
    // Simulate the former failure path: asset fields were committed, but the
    // previous thumbnail remained, so size/time alone appear unchanged.
    ctx.catalog().update_asset(&asset).unwrap();
    assert_ne!(
        ctx.catalog().thumbnail_derivation(asset.id, 256).unwrap(),
        Some(format!(
            "{}:{}",
            asset.file_size.unwrap(),
            asset.mtime.unwrap()
        ))
    );

    let outcome = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&outcome, "changed"), 1);
    let thumbnail_after = ctx.catalog().thumbnail(asset.id, 256).unwrap().unwrap();
    assert_ne!(thumbnail_after.bytes, thumbnail_before.bytes);
    assert_eq!((thumbnail_after.width, thumbnail_after.height), (100, 60));
    assert_eq!(
        thumbnail_after.derived_from,
        Some(format!(
            "{}:{}",
            asset.file_size.unwrap(),
            asset.mtime.unwrap()
        ))
    );
}

#[test]
fn touched_unchanged_file_does_not_regenerate_on_next_rescan() {
    let (mut ctx, dir) = setup("touched-unchanged-file");
    let asset = all(&ctx).into_iter().find(|a| a.name == "a.png").unwrap();
    let thumbnail_before = ctx.catalog().thumbnail(asset.id, 256).unwrap().unwrap();
    let touched_time = std::time::UNIX_EPOCH
        + std::time::Duration::from_secs(u64::try_from(asset.mtime.unwrap()).unwrap() + 5);
    std::fs::OpenOptions::new()
        .write(true)
        .open(dir.join("a.png"))
        .unwrap()
        .set_modified(touched_time)
        .unwrap();

    let first = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&first, "changed"), 0);
    let thumbnail_after = ctx.catalog().thumbnail(asset.id, 256).unwrap().unwrap();
    assert_eq!(thumbnail_after.bytes, thumbnail_before.bytes);
    assert_ne!(thumbnail_after.derived_from, thumbnail_before.derived_from);
    let generation_after_first = ctx.catalog().catalogue().unwrap().unwrap().generation;

    let second = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&second, "changed"), 0);
    assert_eq!(metric(&second, "unchanged"), 2);
    assert_eq!(
        ctx.catalog().catalogue().unwrap().unwrap().generation,
        generation_after_first
    );
    assert_eq!(
        ctx.catalog().thumbnail(asset.id, 256).unwrap().unwrap(),
        thumbnail_after
    );
}

#[test]
fn matching_hash_without_thumbnail_repairs_on_first_rescan() {
    let (mut ctx, dir) = setup("missing-thumbnail");
    let mut asset = all(&ctx).into_iter().find(|a| a.name == "a.png").unwrap();
    ctx.catalog()
        .connection()
        .execute("DELETE FROM thumbnail WHERE asset_id = ?1", [asset.id])
        .unwrap();
    asset.file_size = None;
    asset.mtime = None;
    ctx.catalog().update_asset(&asset).unwrap();

    let first = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&first, "changed"), 1);
    assert!(ctx.catalog().thumbnail(asset.id, 256).unwrap().is_some());
    let second = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&second, "changed"), 0);
}

#[test]
fn missing_then_restored() {
    let (mut ctx, dir) = setup("miss");
    let saved = std::fs::read(dir.join("sub/b.png")).unwrap();
    std::fs::remove_file(dir.join("sub/b.png")).unwrap();
    let o = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&o, "missing"), 1);
    assert_eq!(all(&ctx).iter().filter(|a| a.missing).count(), 1);
    std::fs::write(dir.join("sub/b.png"), saved).unwrap();
    let o = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&o, "missing"), 0);
    assert!(all(&ctx).iter().all(|a| !a.missing));
    assert_eq!(all(&ctx).len(), 2);
}

#[cfg(unix)]
#[test]
fn unreadable_nested_directory_does_not_mark_existing_asset_missing() {
    use std::os::unix::fs::PermissionsExt;

    let (mut ctx, dir) = setup("unreadable-nested");
    let nested = dir.join("sub");
    let asset = all(&ctx).into_iter().find(|a| a.name == "b.png").unwrap();
    let original = std::fs::metadata(&nested).unwrap().permissions();
    std::fs::set_permissions(&nested, std::fs::Permissions::from_mode(0o000)).unwrap();
    let inaccessible = std::fs::read_dir(&nested).is_err();
    let outcome = update(&mut ctx, Some(&dir));
    std::fs::set_permissions(&nested, original).unwrap();
    if inaccessible {
        assert_eq!(metric(&outcome, "missing"), 0);
        assert!(metric(&outcome, "errors") > 0);
        assert!(!ctx.catalog().asset(asset.id).unwrap().unwrap().missing);
    }
}

#[test]
fn no_path_mode() {
    let (mut ctx, dir) = setup("nopath");
    png(&dir.join("new.png"), 9, 9, 5);
    std::fs::remove_file(dir.join("a.png")).unwrap();
    let o = update(&mut ctx, None);
    assert_eq!(metric(&o, "added"), 1);
    assert_eq!(metric(&o, "missing"), 1);
    assert_eq!(all(&ctx).len(), 3);
}

#[cfg(unix)]
#[test]
fn update_rejects_a_catalogued_subdirectory_replaced_by_a_symlink() {
    use std::os::unix::fs::symlink;

    let (mut ctx, dir) = setup("linked-parent");
    let before = all(&ctx);
    let original = dir.join("sub");
    let parked = dir.with_file_name("parked");
    let external = dir.with_file_name("external");
    std::fs::rename(&original, &parked).unwrap();
    std::fs::create_dir(&external).unwrap();
    png(&external.join("b.png"), 25, 35, 99);
    png(&external.join("outside.png"), 12, 21, 4);
    symlink(&external, &original).unwrap();

    for scope in [None, Some(original.as_path()), Some(dir.as_path())] {
        let outcome = update(&mut ctx, scope);
        assert_eq!(metric(&outcome, "changed"), 0);
        assert_eq!(metric(&outcome, "added"), 0);
        assert_eq!(metric(&outcome, "missing"), 0);
        assert!(metric(&outcome, "errors") > 0);
        assert_eq!(all(&ctx), before);
    }
    std::fs::remove_file(external.join("b.png")).unwrap();
    assert_eq!(metric(&update(&mut ctx, None), "missing"), 0);
    assert_eq!(all(&ctx), before);

    std::fs::remove_file(&original).unwrap();
    std::fs::rename(&parked, &original).unwrap();
    png(&original.join("b.png"), 40, 50, 110);
    assert_eq!(metric(&update(&mut ctx, None), "changed"), 1);
}

#[cfg(unix)]
#[test]
fn update_rolls_back_if_the_scanned_mount_is_replaced() {
    use std::sync::Arc;

    let (mut ctx, dir) = setup("replaced-mount");
    let before = all(&ctx);
    png(&dir.join("a.png"), 60, 30, 110);
    let generation = ctx.catalog().generation().unwrap();
    let mount = dir.clone();
    let parked = dir.with_file_name("parked");
    ctx.set_scan_progress_sink(Some(Arc::new(move |progress| {
        if progress.phase == ScanPhase::Processing && progress.completed == 1 {
            std::fs::rename(&mount, &parked).unwrap();
            std::fs::create_dir(&mount).unwrap();
        }
    })));

    let result = dispatch(&mut ctx, "update", &Params::new());
    assert!(matches!(result, Err(EngineError::Unsupported(_))));
    assert_eq!(all(&ctx), before);
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
}

#[cfg(any(unix, windows))]
fn directory_alias(base: &Path, alias: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(base.join(target), base.join(alias)).unwrap();
    #[cfg(windows)]
    {
        // cmd.exe treats forward slashes in nested paths as option prefixes.
        // Junctions avoid the privilege required for symbolic links.
        let output = std::process::Command::new("cmd.exe")
            .args(["/D", "/C", "mklink", "/J"])
            .arg(alias.to_string_lossy().replace('/', "\\"))
            .arg(target.to_string_lossy().replace('/', "\\"))
            .current_dir(base)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "junction creation failed: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[cfg(any(unix, windows))]
fn aliased_source_fixture() -> (tempfile::TempDir, Context) {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::create_dir_all(base.join("real/nested")).unwrap();
    directory_alias(base, Path::new("alias"), Path::new("real"));
    png(&base.join("real/nested/original.png"), 25, 35, 99);
    let mut ctx = Context::open(base.join("cat.sqlite")).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    let mut params = Params::new();
    params.set("path", base.join("alias").to_str().unwrap());
    dispatch(&mut ctx, "import", &params).unwrap();
    (dir, ctx)
}

#[cfg(any(unix, windows))]
#[test]
fn update_supports_an_intentional_alias_of_the_import_root() {
    let (dir, mut ctx) = aliased_source_fixture();
    let base = dir.path();
    let real = base.join("real");
    let nested = real.join("nested");
    let original = nested.join("original.png");
    let before = all(&ctx).pop().unwrap();
    assert!(before.folder_id.is_some());
    let mut edit = Params::new();
    edit.set("id", before.id.to_string()).set("rating", "4");
    dispatch(&mut ctx, "edit", &edit).unwrap();

    for (width, scope) in [
        (40, None),
        (41, Some(real.as_path())),
        (42, Some(&nested)),
        (43, Some(base)),
    ] {
        png(&original, width, 35, 99);
        let outcome = update(&mut ctx, scope);
        assert_eq!(metric(&outcome, "changed"), 1);
        assert_eq!(metric(&outcome, "added"), 0);
        assert_eq!(metric(&outcome, "errors"), 0);
        let assets = all(&ctx);
        let [asset] = assets.as_slice() else {
            panic!("expected exactly the original asset");
        };
        assert_eq!(asset.uid, before.uid);
        assert_eq!(asset.path, before.path);
        assert_eq!(asset.folder_id, before.folder_id);
        assert_eq!(asset.width, Some(i64::from(width)));
        assert_eq!(
            ctx.catalog().annotation(asset.id).unwrap().unwrap().rating,
            4
        );
    }

    std::fs::remove_file(&original).unwrap();
    assert_eq!(metric(&update(&mut ctx, Some(&nested)), "missing"), 1);
    assert!(all(&ctx).pop().unwrap().missing);
}

#[cfg(any(unix, windows))]
#[test]
fn scoped_update_keeps_nested_aliased_source_asset_identity() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::create_dir_all(base.join("outer/inner")).unwrap();
    directory_alias(base, Path::new("alias"), Path::new("outer/inner"));
    let original = base.join("outer/inner/photo.png");
    png(&original, 25, 35, 99);
    let mut ctx = Context::open(base.join("cat.sqlite")).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    dispatch(
        &mut ctx,
        "import",
        Params::new().set("path", base.join("alias").to_str().unwrap()),
    )
    .unwrap();
    let before = all(&ctx).pop().unwrap();
    dispatch(
        &mut ctx,
        "edit",
        Params::new()
            .set("id", before.id.to_string())
            .set("rating", "4"),
    )
    .unwrap();
    dispatch(
        &mut ctx,
        "import",
        Params::new().set("path", base.join("outer").to_str().unwrap()),
    )
    .unwrap();
    png(&original, 40, 35, 100);
    let outcome = update(&mut ctx, Some(&base.join("outer")));
    assert_eq!(metric(&outcome, "changed"), 1);
    assert_eq!(metric(&outcome, "added"), 0);
    assert_eq!(metric(&outcome, "errors"), 0);
    let assets = all(&ctx);
    let [asset] = assets.as_slice() else {
        panic!("expected the existing asset without a duplicate");
    };
    assert_eq!(asset.uid, before.uid);
    assert_eq!(asset.path, before.path);
    assert_eq!(asset.folder_id, before.folder_id);
    assert_eq!(asset.width, Some(40));
    assert_eq!(
        ctx.catalog().annotation(asset.id).unwrap().unwrap().rating,
        4
    );
    std::fs::remove_file(&original).unwrap();
    let outcome = update(&mut ctx, Some(&base.join("outer")));
    assert_eq!(metric(&outcome, "missing"), 1);
    assert!(all(&ctx).pop().unwrap().missing);
    png(&original, 41, 35, 101);
    let outcome = update(&mut ctx, Some(&base.join("outer")));
    assert_eq!(metric(&outcome, "changed"), 1);
    assert_eq!(metric(&outcome, "added"), 0);
    let asset = all(&ctx).pop().unwrap();
    assert!(!asset.missing);
    assert_eq!(asset.uid, before.uid);
    assert_eq!(asset.folder_id, before.folder_id);
    assert_eq!(asset.width, Some(41));
    assert_eq!(
        ctx.catalog().annotation(asset.id).unwrap().unwrap().rating,
        4
    );
    let renamed = original.with_file_name("PHOTO.png");
    if renamed.exists() {
        std::fs::rename(&original, &renamed).unwrap();
        png(&renamed, 42, 35, 102);
        let result = update(&mut ctx, Some(&base.join("outer")));
        assert_eq!(metric(&result, "changed"), 1);
        assert_eq!(metric(&result, "added"), 0);
        let refreshed = ctx.catalog().asset(before.id).unwrap().unwrap();
        assert_eq!(refreshed.name, "PHOTO.png");
        assert_eq!(refreshed.folder_id, before.folder_id);
        assert_eq!(refreshed.uid, before.uid);
        assert_eq!(refreshed.width, Some(42));
    }
}

#[cfg(any(unix, windows))]
#[test]
fn scoped_update_keeps_explicit_existing_row_when_sources_overlap() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::create_dir_all(base.join("outer/inner")).unwrap();
    directory_alias(base, Path::new("alias"), Path::new("outer/inner"));
    let original = base.join("outer/inner/photo.png");
    png(&original, 25, 35, 99);
    let mut ctx = Context::open(base.join("cat.sqlite")).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    dispatch(
        &mut ctx,
        "import",
        Params::new().set("path", base.join("alias").to_str().unwrap()),
    )
    .unwrap();
    let nested = all(&ctx).pop().unwrap();
    png(&original, 30, 35, 98);
    dispatch(
        &mut ctx,
        "import",
        Params::new().set("path", base.join("outer").to_str().unwrap()),
    )
    .unwrap();
    let assets = all(&ctx);
    assert_eq!(assets.len(), 2);
    let outer = assets.iter().find(|a| a.id != nested.id).unwrap().clone();
    png(&original, 40, 35, 100);
    let outcome = update(&mut ctx, Some(&base.join("outer")));
    assert_eq!(metric(&outcome, "changed"), 1);
    assert_eq!(metric(&outcome, "added"), 0);
    assert_eq!(ctx.catalog().asset(nested.id).unwrap().unwrap(), nested);
    let updated = ctx.catalog().asset(outer.id).unwrap().unwrap();
    assert_eq!(updated.uid, outer.uid);
    assert_eq!(updated.folder_id, outer.folder_id);
    assert_eq!(updated.width, Some(40));
}

#[cfg(any(unix, windows))]
#[test]
fn scoped_update_finds_existing_intermediate_source_among_multiple_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::create_dir_all(base.join("outer/middle/deep")).unwrap();
    directory_alias(base, Path::new("middle_alias"), Path::new("outer/middle"));
    directory_alias(
        base,
        Path::new("deep_alias"),
        Path::new("outer/middle/deep"),
    );
    directory_alias(base, Path::new("outer_alias"), Path::new("outer"));
    let original = base.join("outer/middle/deep/photo.png");
    png(&original, 25, 35, 99);
    let mut ctx = Context::open(base.join("cat.sqlite")).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    for path in ["middle_alias", "deep_alias", "outer"] {
        dispatch(
            &mut ctx,
            "import",
            Params::new().set("path", base.join(path).to_str().unwrap()),
        )
        .unwrap();
    }
    let before = all(&ctx).pop().unwrap();
    dispatch(
        &mut ctx,
        "edit",
        Params::new()
            .set("id", before.id.to_string())
            .set("rating", "4"),
    )
    .unwrap();
    for (width, scope) in [(40, "outer"), (41, "outer_alias")] {
        png(&original, width, 35, 100);
        let outcome = update(&mut ctx, Some(&base.join(scope)));
        assert_eq!(metric(&outcome, "changed"), 1, "{outcome:?}");
        assert_eq!(metric(&outcome, "added"), 0);
        assert_eq!(metric(&outcome, "errors"), 0);
        let assets = all(&ctx);
        let [asset] = assets.as_slice() else {
            panic!("expected the intermediate source asset without a duplicate");
        };
        assert_eq!(asset.uid, before.uid);
        assert_eq!(asset.folder_id, before.folder_id);
        assert_eq!(asset.path, before.path);
        assert_eq!(asset.width, Some(i64::from(width)));
        assert_eq!(
            ctx.catalog().annotation(asset.id).unwrap().unwrap().rating,
            4
        );
    }
}

#[cfg(unix)]
#[test]
fn scoped_update_rejects_nested_alias_retargeted_during_discovery() {
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::create_dir_all(base.join("outer/inner")).unwrap();
    std::fs::create_dir(base.join("outside")).unwrap();
    directory_alias(base, Path::new("alias"), Path::new("outer/inner"));
    let original = base.join("outer/inner/photo.png");
    let replacement = base.join("outside/photo.png");
    png(&original, 25, 35, 99);
    png(&replacement, 55, 35, 55);
    let replacement_bytes = std::fs::read(&replacement).unwrap();
    let mut ctx = Context::open(base.join("cat.sqlite")).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    for path in ["alias", "outer"] {
        dispatch(
            &mut ctx,
            "import",
            Params::new().set("path", base.join(path).to_str().unwrap()),
        )
        .unwrap();
    }
    let before = all(&ctx);
    let generation = ctx.catalog().generation().unwrap();
    let alias = base.join("alias");
    let outside = base.join("outside");
    ctx.set_scan_progress_sink(Some(Arc::new(move |progress| {
        if progress.phase == ScanPhase::Discovering {
            std::fs::remove_file(&alias).unwrap();
            std::os::unix::fs::symlink(&outside, &alias).unwrap();
        }
    })));
    let result = dispatch(
        &mut ctx,
        "update",
        Params::new().set("path", base.join("outer").to_str().unwrap()),
    );
    assert!(matches!(result, Err(EngineError::Unsupported(_))));
    assert_eq!(all(&ctx), before);
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
    assert_eq!(std::fs::read(replacement).unwrap(), replacement_bytes);
}

#[cfg(unix)]
#[test]
fn scoped_update_rejects_nested_root_replaced_at_same_path() {
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::create_dir_all(base.join("outer/inner")).unwrap();
    directory_alias(base, Path::new("alias"), Path::new("outer/inner"));
    png(&base.join("outer/inner/photo.png"), 25, 35, 99);
    let mut ctx = Context::open(base.join("cat.sqlite")).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    for path in ["alias", "outer"] {
        dispatch(
            &mut ctx,
            "import",
            Params::new().set("path", base.join(path).to_str().unwrap()),
        )
        .unwrap();
    }
    let before = all(&ctx);
    let generation = ctx.catalog().generation().unwrap();
    let mount = base.join("outer/inner");
    let parked = base.join("parked");
    ctx.set_scan_progress_sink(Some(Arc::new(move |progress| {
        if progress.phase == ScanPhase::Discovering {
            std::fs::rename(&mount, &parked).unwrap();
            std::fs::create_dir(&mount).unwrap();
            png(&mount.join("photo.png"), 55, 35, 55);
        }
    })));
    let result = dispatch(
        &mut ctx,
        "update",
        Params::new().set("path", base.join("outer").to_str().unwrap()),
    );
    assert!(matches!(result, Err(EngineError::Unsupported(_))));
    assert_eq!(all(&ctx), before);
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
    assert!(base.join("parked/photo.png").is_file());
}

#[cfg(any(unix, windows))]
#[test]
fn scoped_update_does_not_follow_links_inside_nested_aliased_source() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::create_dir_all(base.join("outer/inner/sub")).unwrap();
    directory_alias(base, Path::new("alias"), Path::new("outer/inner"));
    let original = base.join("outer/inner/sub/photo.png");
    png(&original, 25, 35, 99);
    let mut ctx = Context::open(base.join("cat.sqlite")).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    for path in [base.join("alias"), base.join("outer")] {
        dispatch(
            &mut ctx,
            "import",
            Params::new().set("path", path.to_str().unwrap()),
        )
        .unwrap();
    }
    let before = all(&ctx);
    std::fs::rename(base.join("outer/inner/sub"), base.join("parked")).unwrap();
    std::fs::create_dir(base.join("outside")).unwrap();
    png(&base.join("outside/photo.png"), 60, 35, 22);
    directory_alias(base, Path::new("outer/inner/sub"), Path::new("outside"));
    let outcome = update(&mut ctx, Some(&base.join("outer")));
    assert_eq!(metric(&outcome, "changed"), 0);
    assert_eq!(metric(&outcome, "added"), 0);
    assert_eq!(metric(&outcome, "missing"), 0);
    assert!(metric(&outcome, "errors") > 0);
    assert_eq!(all(&ctx), before);
}

#[cfg(any(unix, windows))]
#[test]
fn scoped_update_checks_nested_links_beneath_an_aliased_import_root() {
    let (dir, mut ctx) = aliased_source_fixture();
    let base = dir.path();
    let real = base.join("real");
    let nested = real.join("nested");
    let before = all(&ctx);
    std::fs::rename(&nested, base.join("parked")).unwrap();
    let outside = base.join("outside");
    std::fs::create_dir(&outside).unwrap();
    png(&outside.join("original.png"), 55, 22, 37);
    png(&outside.join("unassigned.png"), 45, 35, 23);
    directory_alias(
        base,
        &Path::new("real").join("nested"),
        Path::new("outside"),
    );

    for scope in [nested.as_path(), real.as_path(), &base.join("alias/nested")] {
        let outcome = update(&mut ctx, Some(scope));
        assert_eq!(metric(&outcome, "added"), 0);
        assert_eq!(metric(&outcome, "changed"), 0);
        assert_eq!(metric(&outcome, "missing"), 0);
        assert!(metric(&outcome, "errors") > 0);
        assert_eq!(all(&ctx), before);
    }

    #[cfg(unix)]
    std::fs::remove_file(&nested).unwrap();
    #[cfg(windows)]
    std::fs::remove_dir(&nested).unwrap();
    std::fs::rename(base.join("parked"), &nested).unwrap();
    png(&nested.join("original.png"), 44, 35, 99);
    assert_eq!(metric(&update(&mut ctx, Some(&nested)), "changed"), 1);
}

#[test]
fn offline_source_is_not_marked_missing() {
    let (mut ctx, dir) = setup("offline");
    let parked = dir.with_file_name("scan-offline");
    std::fs::rename(&dir, &parked).unwrap();
    let o = update(&mut ctx, None);
    assert_eq!(metric(&o, "offline"), 2);
    assert_eq!(metric(&o, "missing"), 0);
    assert!(all(&ctx).iter().all(|a| !a.missing));
    std::fs::rename(&parked, &dir).unwrap();
    let o = update(&mut ctx, None);
    assert_eq!(metric(&o, "offline"), 0);
    assert_eq!(metric(&o, "missing"), 0);
}

#[test]
fn update_files_new_assets_into_source_folders() {
    let (mut ctx, dir) = setup("newfolders");
    std::fs::create_dir_all(dir.join("newdir")).unwrap();
    png(&dir.join("newdir/c.png"), 12, 12, 3);
    update(&mut ctx, Some(&dir));
    let sources = ctx.catalog().all_sources().unwrap();
    let sub = ctx
        .catalog()
        .folder_by_source_path(sources[0].id, "newdir")
        .unwrap()
        .unwrap();
    let a = all(&ctx).into_iter().find(|a| a.name == "c.png").unwrap();
    assert_eq!(a.folder_id, Some(sub.id));
}

#[test]
fn ambiguous_legacy_path_cannot_select_a_scan_root_or_match_a_discovery() {
    let (mut ctx, dir) = setup("ambiguous-legacy-path");
    let mut asset = all(&ctx).into_iter().find(|a| a.name == "b.png").unwrap();
    let thumbnail = ctx.catalog().thumbnail(asset.id, 256).unwrap();
    asset.path_raw = Some(vec![0xff]);
    asset.folder_id = None;
    ctx.catalog().update_asset(&asset).unwrap();

    // Even a matching hash cannot reattach a detached row by its display text.
    let mut params = Params::new();
    params.set("path", dir.to_str().unwrap());
    let import = dispatch(&mut ctx, "import", &params).unwrap();
    assert_eq!(
        ctx.catalog().asset(asset.id).unwrap().as_ref(),
        Some(&asset)
    );
    assert_eq!(metric(&import, "skipped: ambiguous catalogue path"), 1);

    png(&dir.join("sub/b.png"), 20, 10, 9);
    png(&dir.join("sub/new.png"), 11, 12, 77);
    assert_eq!(metric(&update(&mut ctx, None), "added"), 0);
    let scoped = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&scoped, "added"), 1);
    assert_eq!(metric(&scoped, "skipped: ambiguous catalogue path"), 1);
    std::fs::remove_file(dir.join("sub/b.png")).unwrap();
    assert_eq!(metric(&update(&mut ctx, Some(&dir)), "missing"), 0);
    assert_eq!(
        ctx.catalog().asset(asset.id).unwrap().as_ref(),
        Some(&asset)
    );
    assert_eq!(ctx.catalog().thumbnail(asset.id, 256).unwrap(), thumbnail);
}

#[test]
fn skip_reasons_reported() {
    let (mut ctx, dir) = setup("skip");
    std::fs::write(dir.join("notes.txt"), b"hi").unwrap();
    let o = update(&mut ctx, Some(&dir));
    assert_eq!(metric(&o, "skipped"), 1);
    assert_eq!(metric(&o, "skipped: unsupported file type"), 1);
    assert_eq!(all(&ctx).len(), 2);
}

#[test]
fn adversarial_params() {
    let (mut ctx, dir) = setup("adv");
    for (k, v) in [
        ("path", "/nonexistent/zzz"),
        ("path", dir.join("a.png").to_str().unwrap()),
    ] {
        let mut p = Params::new();
        p.set(k, v);
        assert!(dispatch(&mut ctx, "update", &p).is_err());
    }
    let mut p = Params::new();
    p.set("recursive", "banana");
    assert!(dispatch(&mut ctx, "update", &p).is_err());
}

#[test]
fn cancelled_update_rolls_back_changed_assets_after_file_progress() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let (mut ctx, dir) = setup("cancelled-update");
    let before = all(&ctx);
    png(&dir.join("a.png"), 42, 22, 51);
    png(&dir.join("sub/b.png"), 32, 52, 91);
    let cancelled = Arc::new(AtomicBool::new(false));
    ctx.set_cancel_flag(Some(cancelled.clone()));
    ctx.set_scan_progress_sink(Some(Arc::new(move |p| {
        if p.phase == ScanPhase::Processing && p.completed == 1 {
            cancelled.store(true, Ordering::Relaxed);
        }
    })));
    let mut params = Params::new();
    params.set("path", dir.to_str().unwrap());
    assert!(matches!(
        dispatch(&mut ctx, "update", &params),
        Err(EngineError::Cancelled)
    ));
    assert_eq!(all(&ctx), before);
    assert!(ctx.catalog().connection().is_autocommit());
}

#[test]
fn rescan_previous_bytes() {
    let (mut ctx, dir) = setup("old-copy");
    std::fs::copy(dir.join("sub/b.png"), dir.join("backup.png")).unwrap();
    png(&dir.join("sub/b.png"), 33, 22, 72);
    let first = update(&mut ctx, Some(&dir));
    let second = update(&mut ctx, Some(&dir));
    assert_eq!((metric(&first, "added"), metric(&second, "added")), (1, 0));
    assert_eq!(all(&ctx).len(), 3);
}

#[test]
fn rescan_new_bytes() {
    let (mut ctx, dir) = setup("new-copy");
    png(&dir.join("sub/b.png"), 33, 22, 72);
    std::fs::copy(dir.join("sub/b.png"), dir.join("backup.png")).unwrap();
    let first = update(&mut ctx, None);
    let assets = all(&ctx);
    assert_eq!(assets.len(), 2, "{first:?} {assets:?}");
    assert_eq!(metric(&first, "added"), 0);
}

#[test]
fn rescan_case_rename() {
    let (mut ctx, dir) = setup("case-change");
    let old = dir.join("a.png");
    let new = dir.join("A.png");
    if !new.exists() {
        eprintln!("Case sensitive filesystem, skipped");
        return;
    }
    let before = ctx
        .catalog()
        .asset_by_path(old.to_str().unwrap())
        .unwrap()
        .unwrap();
    dispatch(
        &mut ctx,
        "edit",
        Params::new()
            .set("id", before.id.to_string())
            .set("rating", "4"),
    )
    .unwrap();
    std::fs::rename(&old, &new).unwrap();
    png(&new, 37, 12, 42);
    let first = update(&mut ctx, None);
    let second = update(&mut ctx, None);
    let rows = all(&ctx);
    assert_eq!(rows.len(), 2, "{first:?} {second:?} {rows:?}");
    let edited = ctx
        .catalog()
        .asset_by_path(new.to_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(edited.uid, before.uid);
    assert_eq!(
        ctx.catalog().annotation(edited.id).unwrap().unwrap().rating,
        4
    );
}

#[test]
fn pre_epoch_mtime() {
    let (mut ctx, dir) = setup("old-time");
    let p = dir.join("a.png");
    let before = std::time::UNIX_EPOCH - std::time::Duration::from_secs(86400);
    let file = std::fs::File::options().write(true).open(&p).unwrap();
    if file.set_modified(before).is_err() || file.metadata().unwrap().modified().unwrap() != before
    {
        eprintln!("Pre-epoch timestamp not supported, skipped");
        return;
    }
    drop(file);
    update(&mut ctx, None);
    let row = ctx
        .catalog()
        .asset_by_path(p.to_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(row.mtime, Some(-86400));
    let thumbnail = ctx.catalog().thumbnail(row.id, 256).unwrap().unwrap();
    assert_eq!(
        thumbnail.derived_from,
        Some(format!("{}:-86400", row.file_size.unwrap()))
    );
    assert_eq!(metric(&update(&mut ctx, None), "changed"), 0);
}
