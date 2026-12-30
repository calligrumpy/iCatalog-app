//! Synthetic solid-colour drawings exercise the same catalogue commands for both formats.
use super::run;
use icatalog_engine::{Context, Outcome};
use std::fs;

fn svg(red: u8) -> Vec<u8> {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40">
        <rect width="80" height="40" fill="#{red:02x}3c14"/></svg>"##
    )
    .into_bytes()
}

fn cdr(red: u8) -> Vec<u8> {
    // RIFF DISP stores the clipboard format followed by a DIB, without the BMP file header.
    let mut bmp = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(320, 160, image::Rgb([red, 60, 20]))
        .write_to(&mut bmp, image::ImageFormat::Bmp)
        .unwrap();
    let dib = &bmp.get_ref()[14..];
    let size = 4 + dib.len() as u32;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((12 + size).to_le_bytes());
    bytes.extend(b"CDR9DISP");
    bytes.extend(size.to_le_bytes());
    bytes.extend(8u32.to_le_bytes());
    bytes.extend(dib);
    bytes
}

#[test]
fn svg_renders_at_each_requested_size() {
    round_trip("svg", "svg_render", svg, 1920);
}

#[test]
fn cdr_preserves_the_saved_image_resolution() {
    round_trip("cdr", "cdr_preview", cdr, 320);
}

fn round_trip(format: &str, source: &str, drawing: fn(u8) -> Vec<u8>, edge: u32) {
    let root = tempfile::tempdir().unwrap();
    let media = root.path().join("media");
    fs::create_dir(&media).unwrap();
    let path = media.join(format!("drawing.{}", format.to_ascii_uppercase()));
    let catalogue = root.path().join("test.icatalog");
    let mut ctx = Context::open(&catalogue).unwrap();
    run(&mut ctx, "init", &[]);
    fs::write(&path, drawing(40)).unwrap();
    run(&mut ctx, "import", &[("path", media.to_str().unwrap())]);
    let original = ctx.catalog().asset(1).unwrap().unwrap();
    assert_eq!(original.format.as_deref(), Some(format));
    assert_eq!((original.width, original.height), (None, None));
    let thumb = ctx.catalog().thumbnail(1, 256).unwrap().unwrap();
    assert_eq!(thumb.source, source);
    assert_eq!((thumb.width, thumb.height), (256, 128));
    run(
        &mut ctx,
        "collection",
        &[
            ("action", "create-smart"),
            ("name", "Drawings"),
            ("format", format),
        ],
    );
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), [1]);
    run(&mut ctx, "edit", &[("id", "1"), ("rating", "5")]);
    let annotation = ctx.catalog().annotation(1).unwrap().unwrap();
    run(&mut ctx, "previews", &[("action", "generate")]);
    let preview = ctx.catalog().preview(1).unwrap().unwrap();
    assert_eq!(
        (preview.width, preview.height),
        (i64::from(edge), i64::from(edge / 2))
    );

    fs::write(&path, &drawing(80)[..32]).unwrap();
    let summary = run(&mut ctx, "update", &[]).render();
    assert!(
        summary.contains("document preview unavailable"),
        "{summary}"
    );
    assert_eq!(ctx.catalog().asset(1).unwrap().unwrap(), original);
    assert_eq!(ctx.catalog().thumbnail(1, 256).unwrap().unwrap(), thumb);
    assert_eq!(ctx.catalog().preview(1).unwrap().unwrap(), preview);
    assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap(), annotation);

    fs::write(&path, drawing(120)).unwrap();
    run(&mut ctx, "update", &[]);
    let updated = ctx.catalog().asset(1).unwrap().unwrap();
    assert_eq!(updated.uid, original.uid);
    assert_ne!(updated.content_hash, original.content_hash);
    assert_ne!(
        ctx.catalog().thumbnail(1, 256).unwrap().unwrap().bytes,
        thumb.bytes
    );
    let replacement = drawing(200);
    fs::write(&path, &replacement).unwrap();
    run(&mut ctx, "refresh", &[("id", "1"), ("uid", &original.uid)]);
    let refreshed = ctx.catalog().asset(1).unwrap().unwrap();
    assert_eq!(refreshed.uid, original.uid);
    assert_ne!(refreshed.content_hash, updated.content_hash);
    assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap(), annotation);
    run(&mut ctx, "previews", &[("action", "generate")]);
    assert_ne!(
        ctx.catalog().preview(1).unwrap().unwrap().hash,
        preview.hash
    );
    assert_eq!(fs::read(&path).unwrap(), replacement);
    drop(ctx);

    fs::remove_file(path).unwrap();
    let mut reopened = Context::open_existing(&catalogue).unwrap();
    let Outcome::PreviewGeneration(counts) =
        run(&mut reopened, "previews", &[("action", "generate")])
    else {
        panic!("expected generation summary")
    };
    assert_eq!((counts.generated, counts.cached, counts.failed), (0, 1, 0));
    let Outcome::Preview(image) = run(&mut reopened, "preview", &[("id", "1")]) else {
        panic!("expected offline image")
    };
    assert_eq!((image.width, image.height), (edge, edge / 2));
    assert!(image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| p[0].abs_diff(200) < 5));
}
