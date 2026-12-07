#![allow(clippy::unwrap_used)]

use icatalog_engine::{dispatch, Context, Params};
use std::fs;
use std::path::Path;

fn image(path: &Path, width: u32, red: u8) {
    image::RgbImage::from_pixel(width, 8, image::Rgb([red, 20, 10]))
        .save(path)
        .unwrap();
}

#[test]
fn refresh_targets_the_id_and_preserves_annotation_and_membership() {
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("images");
    fs::create_dir(&media).unwrap();
    let path = media.join("picture.png");
    image(&path, 8, 50);
    let mut ctx = Context::open_in_memory().unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    dispatch(
        &mut ctx,
        "import",
        Params::new().set("path", media.to_str().unwrap()),
    )
    .unwrap();
    let original = ctx.catalog().asset(1).unwrap().unwrap();
    // Older catalogues can associate more than one row with the same path.
    let mut duplicate = original.clone();
    duplicate.uid = "another-asset-at-the-same-path".into();
    let id = ctx.catalog().insert_asset(&duplicate).unwrap();
    dispatch(
        &mut ctx,
        "edit",
        Params::new().set("id", id.to_string()).set("rating", "4"),
    )
    .unwrap();
    let collection = ctx.catalog().insert_collection("Keep").unwrap();
    ctx.catalog().add_to_collection(collection, id).unwrap();
    image(&path, 28, 200);
    image(&media.join("unrelated.png"), 8, 130);

    let mut refresh = Params::new();
    refresh.set("id", id.to_string()).set("uid", &original.uid);
    assert!(dispatch(&mut ctx, "refresh", &refresh)
        .unwrap_err()
        .to_string()
        .contains("different asset"));
    assert_eq!(ctx.catalog().asset(id).unwrap().unwrap().width, Some(8));
    refresh.set("uid", &duplicate.uid);
    let result = dispatch(&mut ctx, "refresh", &refresh).unwrap();
    assert!(result.render().contains("Refreshed picture.png"));
    let refreshed = ctx.catalog().asset(id).unwrap().unwrap();
    assert_eq!(refreshed.uid, duplicate.uid);
    assert_eq!(refreshed.folder_id, duplicate.folder_id);
    assert_eq!(refreshed.width, Some(28));
    assert_ne!(refreshed.content_hash, duplicate.content_hash);
    let thumbnail = ctx
        .catalog()
        .thumbnail(id, i64::from(icatalog_media::GRID_LONG_EDGE))
        .unwrap()
        .unwrap();
    assert_eq!(thumbnail.width, 28);
    assert_eq!(ctx.catalog().annotation(id).unwrap().unwrap().rating, 4);
    assert_eq!(ctx.catalog().collection_assets(collection).unwrap(), [id]);
    assert_eq!(ctx.catalog().asset(original.id).unwrap(), Some(original));
    assert_eq!(ctx.catalog().stats().unwrap().assets, 2);
}

#[test]
fn refresh_keeps_last_good_data_on_decode_error_and_distinguishes_offline_from_missing() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("images");
    fs::create_dir(&source).unwrap();
    let path = source.join("picture.png");
    image(&path, 8, 50);
    let mut ctx = Context::open_in_memory().unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    dispatch(
        &mut ctx,
        "import",
        Params::new().set("path", source.to_str().unwrap()),
    )
    .unwrap();
    let mut params = Params::new();
    params.set("id", "1");
    let original = ctx.catalog().asset(1).unwrap().unwrap();

    fs::write(&path, b"damaged replacement").unwrap();
    assert!(dispatch(&mut ctx, "refresh", &params)
        .unwrap_err()
        .to_string()
        .contains("not a recognised image"));
    assert_eq!(ctx.catalog().asset(1).unwrap(), Some(original.clone()));

    let offline = dir.path().join("offline");
    fs::rename(&source, &offline).unwrap();
    assert!(dispatch(&mut ctx, "refresh", &params)
        .unwrap_err()
        .to_string()
        .contains("offline"));
    assert_eq!(ctx.catalog().asset(1).unwrap(), Some(original));
    fs::rename(&offline, &source).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(dispatch(&mut ctx, "refresh", &params)
        .unwrap()
        .render()
        .contains("missing"));
    assert!(ctx.catalog().asset(1).unwrap().unwrap().missing);
    image(&path, 8, 50);
    dispatch(&mut ctx, "refresh", &params).unwrap();
    assert!(!ctx.catalog().asset(1).unwrap().unwrap().missing);
}

#[cfg(unix)]
#[test]
fn refresh_refuses_an_original_replaced_by_a_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("images");
    fs::create_dir(&source).unwrap();
    let path = source.join("picture.png");
    image(&path, 8, 50);
    let mut ctx = Context::open_in_memory().unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    dispatch(
        &mut ctx,
        "import",
        Params::new().set("path", source.to_str().unwrap()),
    )
    .unwrap();
    let original = ctx.catalog().asset(1).unwrap().unwrap();
    let outside = dir.path().join("replacement.png");
    image(&outside, 16, 100);
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(outside, path).unwrap();
    assert!(dispatch(&mut ctx, "refresh", Params::new().set("id", "1")).is_err());
    assert_eq!(ctx.catalog().asset(1).unwrap(), Some(original));
}
