#![cfg(test)]

use icatalog_catalog::AssetQuery;
use icatalog_engine::{contact_sheet_params, dispatch_guarded, Context, EngineError, Params};
use std::{
    fs,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

fn fixture() -> (tempfile::TempDir, Context) {
    let root = tempfile::tempdir().unwrap();
    let media = root.path().join("originals");
    fs::create_dir(&media).unwrap();
    image::RgbImage::from_pixel(360, 180, image::Rgb([72, 108, 130]))
        .save(media.join("picture.png"))
        .unwrap();
    let mut ctx = Context::open(root.path().join("test.icatalog")).unwrap();
    dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
    dispatch_guarded(
        &mut ctx,
        "import",
        Params::new().set("path", media.to_str().unwrap()),
    )
    .unwrap();
    (root, ctx)
}

#[test]
fn offline_preview_thumbnail_and_placeholder_are_read_only() {
    let (dir, mut ctx) = fixture();
    let root = dir.path();
    for action in ["generate", "external"] {
        dispatch_guarded(&mut ctx, "previews", Params::new().set("action", action)).unwrap();
    }
    let hash = ctx.catalog().preview(1).unwrap().unwrap().hash;
    let cache = root.join("previews").join(format!("{hash}.jpg"));
    fs::remove_file(root.join("originals/picture.png")).unwrap();
    let mut reader = Context::open_read_only(ctx.path()).unwrap();
    reader.set_media_read_only(true);
    let mut export = |file: &str, expected: &str, dimensions: Option<&str>| {
        let before = fs::read(ctx.path()).unwrap();
        let output = root.join(file);
        let result = dispatch_guarded(
            &mut reader,
            "contact-sheet",
            Params::new().set("output", output.to_str().unwrap()),
        )
        .unwrap()
        .render();
        assert!(result.contains(expected), "{result}");
        let bytes = fs::read(output).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert_eq!(text.contains("/Subtype /Image"), dimensions.is_some());
        if let Some(size) = dimensions {
            assert!(text.contains(size));
        }
        assert_eq!(fs::read(ctx.path()).unwrap(), before);
    };
    export(
        "preview.pdf",
        "1 preview, 0 thumbnails, 0 placeholders",
        Some("/Width 360 /Height 180"),
    );
    fs::write(&cache, "bad").unwrap();
    ctx.catalog().connection().execute_batch("INSERT INTO asset_meta(asset_id,orientation) VALUES(1,6) ON CONFLICT(asset_id) DO UPDATE SET orientation=6; UPDATE thumbnail SET orientation_applied=0").unwrap();
    export(
        "thumb.pdf",
        "0 previews, 1 thumbnail, 0 placeholders",
        Some("/Width 128 /Height 256"),
    );
    assert_eq!(fs::read(&cache).unwrap(), b"bad");
    fs::remove_file(&cache).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch("UPDATE thumbnail SET bytes = zeroblob(8388609)")
        .unwrap();
    export(
        "placeholder.pdf",
        "0 previews, 0 thumbnails, 1 placeholder",
        None,
    );
    assert!(!cache.exists());
}

#[test]
fn no_publication_on_cancellation_or_late_destination_collision() {
    let (dir, mut ctx) = fixture();
    let output = dir.path().join("sheet.pdf");
    let mut params = Params::new();
    params.set("output", output.to_str().unwrap());
    let flag = Arc::new(AtomicBool::new(false));
    ctx.set_cancel_flag(Some(flag.clone()));
    ctx.set_scan_progress_sink(Some(Arc::new(move |p| {
        assert_eq!(p.completed, 1);
        flag.store(true, Ordering::Relaxed);
    })));
    let before = fs::read_dir(dir.path()).unwrap().count();
    assert!(matches!(
        dispatch_guarded(&mut ctx, "contact-sheet", &params),
        Err(EngineError::Cancelled)
    ));
    assert!(!output.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), before);
    ctx.set_cancel_flag(None);
    let target = output.clone();
    ctx.set_scan_progress_sink(Some(Arc::new(move |_| {
        fs::write(&target, b"reserved").unwrap()
    })));
    assert!(matches!(
        dispatch_guarded(&mut ctx, "contact-sheet", &params),
        Err(EngineError::Io(_))
    ));
    assert_eq!(fs::read(output).unwrap(), b"reserved");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), before + 1);
}

#[test]
fn protect_offline_pdf_by_path_and_pending_moves() {
    let (dir, mut ctx) = fixture();
    let file = dir.path().join("originals/absent.PDF");
    ctx.catalog()
        .connection()
        .execute(
            "INSERT INTO asset(uid,name,path,missing) VALUES ('offline','different name',?1,1)",
            [file.to_str().unwrap()],
        )
        .unwrap();
    ctx.set_media_read_only(true);
    let error = dispatch_guarded(
        &mut ctx,
        "contact-sheet",
        Params::new().set("output", file.to_str().unwrap()),
    )
    .unwrap_err();
    assert!(error.to_string().contains("catalogued original"), "{error}");
    assert!(!file.exists());
    let journal = dir.path().join("test.icatalog.media-operation.json");
    fs::write(&journal, "pending").unwrap();
    let dest = dir.path().join("originals/destination.pdf");
    let error = dispatch_guarded(
        &mut ctx,
        "contact-sheet",
        Params::new().set("output", dest.to_str().unwrap()),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("file operation is pending"),
        "{error}"
    );
    assert_eq!(fs::read(journal).unwrap(), b"pending");
    assert!(!dest.exists());
}

#[test]
fn reviewed_collection_ids_require_the_same_uids_even_if_the_generation_recurs() {
    let (dir, mut ctx) = fixture();
    let c = ctx.catalog();
    let id = c.insert_collection("reviewed").unwrap();
    c.add_to_collection(id, 1).unwrap();
    let generation = c.generation().unwrap();
    let filter = AssetQuery {
        collection_id: Some(id),
        ..Default::default()
    };
    let mut params =
        contact_sheet_params(&filter, generation, &c.all_collections().unwrap()).unwrap();
    let output = dir.path().join("replaced.pdf");
    params.set("output", output.to_str().unwrap());
    c.delete_collection(id).unwrap();
    assert_eq!(c.insert_collection("new").unwrap(), id);
    c.add_to_collection(id, 1).unwrap();
    c.connection()
        .execute("UPDATE catalogue SET generation=?1", [generation])
        .unwrap();
    let error = dispatch_guarded(&mut ctx, "contact-sheet", &params).unwrap_err();
    assert!(error.to_string().contains("Catalogue changed"), "{error}");
    assert_eq!(ctx.catalog().collection(id).unwrap().unwrap().name, "new");
    assert!(!output.exists());
}

#[test]
fn export_inside_a_source_respects_a_move_reservation_before_its_journal_exists() {
    let (dir, ctx) = fixture();
    let mut reader = Context::open_read_only(ctx.path()).unwrap();
    let lock = fs::File::create(dir.path().join("test.icatalog.media-operation.lock")).unwrap();
    lock.try_lock().unwrap();
    let output = dir.path().join("originals/sheet.pdf");
    let mut params = Params::new();
    params.set("output", output.to_str().unwrap());
    let error = dispatch_guarded(&mut reader, "contact-sheet", &params).unwrap_err();
    assert!(
        error.to_string().contains("reserve file operations"),
        "{error}"
    );
    assert!(!output.exists());
    drop(lock);
    dispatch_guarded(&mut reader, "contact-sheet", &params).unwrap();
    assert!(output.is_file());
}

#[cfg(unix)]
#[test]
fn export_rechecks_the_save_directory_after_rendering() {
    let (dir, mut ctx) = fixture();
    let alias = dir.path().join("alias");
    let output = alias.join("target.pdf");
    std::os::unix::fs::symlink(dir.path(), &alias).unwrap();
    let originals = dir.path().join("originals");
    ctx.set_scan_progress_sink(Some(Arc::new(move |_| {
        fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&originals, &alias).unwrap();
    })));
    let error = dispatch_guarded(
        &mut ctx,
        "contact-sheet",
        Params::new().set("output", output.to_str().unwrap()),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("output folder changed"),
        "{error}"
    );
    assert!(!output.exists());
    assert!(!dir.path().join("target.pdf").exists());
}

#[test]
fn reviewed_union_preserves_search_and_ignores_paging_without_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = Context::open_in_memory().unwrap();
    dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "INSERT INTO asset(id,uid,name,path,format) VALUES
        (1,'a','one.jpg','/prints/one.jpg','JPEG'),
        (2,'b','two.png','/prints/two.png','PNG'),
        (3,'c','three.jpg','/prints/three.jpg','JPEG'),
        (4,'d','four.jpg','/other/four.jpg','JPEG'),
        (5,'e','five.png','/prints/five.png','PNG');",
        )
        .unwrap();
    let manual = ctx.catalog().insert_collection("Two prints").unwrap();
    ctx.catalog().add_to_collection(manual, 1).unwrap();
    ctx.catalog().add_to_collection(manual, 2).unwrap();
    dispatch_guarded(
        &mut ctx,
        "collection",
        Params::new()
            .set("action", "create-smart")
            .set("name", "JPEGs")
            .set("format", "JPEG"),
    )
    .unwrap();
    let collections = ctx.catalog().all_collections().unwrap();
    let filter = AssetQuery {
        collection_ids: Some(collections.iter().map(|c| c.id).collect()),
        text_like: Some("prints".into()),
        limit: Some(1),
        offset: Some(1),
        ..Default::default()
    };
    let mut params =
        contact_sheet_params(&filter, ctx.catalog().generation().unwrap(), &collections).unwrap();
    let output = dir.path().join("union.pdf");
    params.set("output", output.to_str().unwrap());
    let result = dispatch_guarded(&mut ctx, "contact-sheet", &params)
        .unwrap()
        .render();
    assert!(result.contains("3 assets on 1 page"), "{result}");
    let bytes = fs::read(output).unwrap();
    let pdf = String::from_utf8_lossy(&bytes);
    let names = ["one.jpg", "two.png", "three.jpg", "four.jpg", "five.png"].map(|name| {
        let hex = name
            .encode_utf16()
            .map(|c| format!("{c:04X}"))
            .collect::<String>();
        pdf.find(&format!("ActualText <FEFF{hex}>"))
    });
    assert!(names[0].unwrap() < names[1].unwrap() && names[1].unwrap() < names[2].unwrap());
    assert_eq!(&names[3..], &[None, None]);
}
