//! Synthetic solid-colour drawings exercise the same catalogue commands for vector formats.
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
    round_trip("svg", "svg_render", svg, (256, 128), (1920, 960));
}

#[test]
fn cdr_preserves_the_saved_image_resolution() {
    round_trip("cdr", "cdr_preview", cdr, (256, 128), (320, 160));
}

fn freehand(red: u8) -> Vec<u8> {
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(112, 112, image::Rgb([red, 60, 20]))
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    let mut file = Vec::new();
    for (record, tag, payload) in [
        (1, 0, b"\0\x04".as_slice()),
        (1, 20, b"\0\x14"),
        (1, 22, b"\0\x09"),
        (1, 30, b"FreeHand11"),
        (1, 40, b"12000000"),
        (1, 70, b"20261230"),
        (2, 0, b"\0\x04"),
        (2, 200, b"\0\x0b"),
        (2, 201, b"\0\x01"),
        (2, 202, jpeg.get_ref()),
        (7, 10, b"\0"),
        (8, 10, b"AGD6\xbe\xb8\xbb\xc9synthetic"),
        (9, 10, b"\0\0\0\x11"),
    ] {
        file.extend([0x1c, record, tag]);
        if record == 8 || tag == 202 {
            file.extend([0x80, 4]);
            file.extend((payload.len() as u32).to_be_bytes());
        } else {
            file.extend((payload.len() as u16).to_be_bytes());
        }
        file.extend(payload);
    }
    file
}

#[test]
fn freehand_uses_the_small_saved_jpeg_at_both_sizes() {
    round_trip("fh11", "freehand_iptc", freehand, (112, 112), (112, 112));
}

fn round_trip(
    format: &str,
    source: &str,
    drawing: fn(u8) -> Vec<u8>,
    grid: (i64, i64),
    size: (u32, u32),
) {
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
    assert_eq!((thumb.width, thumb.height), grid);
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
        (size.0.into(), size.1.into())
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
    assert_eq!((image.width, image.height), size);
    assert!(image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| p[0].abs_diff(200) < 5));
}
