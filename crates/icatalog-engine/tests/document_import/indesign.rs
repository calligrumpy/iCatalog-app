//! Generated InDesign database pages with public-domain solid-colour JPEGs.
use super::run;
use base64::{engine::general_purpose::STANDARD, Engine};
use icatalog_engine::{Context, Outcome};
use icatalog_media::prepare_media;
use std::io::Cursor;

fn image(value: u8, width: u32) -> String {
    let mut bytes = Cursor::new(Vec::new());
    image::RgbImage::from_pixel(width, 160, image::Rgb([value, 60, 20]))
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap();
    STANDARD
        .encode(bytes.into_inner())
        .chars()
        .enumerate()
        .fold(String::new(), |mut out, (i, c)| {
            if i % 76 == 0 {
                out.push_str("&#xA;");
            }
            out.push(c);
            out
        })
}

fn object(file: &mut Vec<u8>, payload: &[u8]) {
    let mut fields = vec![0; 8];
    fields.extend((payload.len() as u32).to_le_bytes());
    fields.extend([0xff; 4]);
    file.extend(0xde393979_5188_4b6c_8e63_eef8aee0dd38u128.to_be_bytes());
    file.extend(&fields);
    file.extend(payload);
    file.extend(0xfdcedb70_f786_4b4f_a4d3_c728b3417106u128.to_be_bytes());
    file.extend(fields);
}

fn document(properties: &str, big: bool) -> Vec<u8> {
    let mut bytes = vec![0; 3 * 4096];
    for (i, page) in bytes
        .as_chunks_mut::<4096>()
        .0
        .iter_mut()
        .take(2)
        .enumerate()
    {
        page[..16].copy_from_slice(&0x0606edf5_d81d_46e5_bd31_efe7fe74b71du128.to_be_bytes());
        page[16..24].copy_from_slice(b"DOCUMENT");
        page[24] = if big { 2 } else { 1 };
        page[264..272].copy_from_slice(&(i as u64 + 1).to_le_bytes());
        page[280..284].copy_from_slice(&(2 + i as u32).to_le_bytes());
    }
    object(&mut bytes, b"junk<?xpacket ?>");
    let xml = format!(
        r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
        <x:xmpmeta xmlns:x="adobe:ns:meta/">
        <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
        <rdf:Description rdf:about="" xmlns:xap="http://ns.adobe.com/xap/1.0/"
          xmlns:xmpGImg="http://ns.adobe.com/xap/1.0/g/img/">
        {properties}
        </rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#
    );
    let len = xml.len() as u32;
    let mut payload = if big {
        len.to_be_bytes()
    } else {
        len.to_le_bytes()
    }
    .to_vec();
    payload.extend(xml.as_bytes());
    object(&mut bytes, &payload);
    bytes.resize(bytes.len().next_multiple_of(4096), 0);
    bytes
}

fn thumbnails(encoded: &str) -> String {
    format!(
        r#"<xap:Thumbnails><rdf:Alt><rdf:li rdf:parseType="Resource">
    <xmpGImg:format>JPEG</xmpGImg:format><xmpGImg:image>{encoded}</xmpGImg:image>
    </rdf:li></rdf:Alt></xap:Thumbnails>"#
    )
}

#[test]
fn indesign_prefers_first_saved_page_and_uses_jpeg_geometry() {
    // InDesign 20.3 can record a square bounding box for a landscape JPEG.
    let properties = format!(
        r#"<xap:PageInfo><rdf:Seq>
        <rdf:li rdf:parseType="Resource"><xmpGImg:width>512</xmpGImg:width>
        <xmpGImg:height>512</xmpGImg:height><xmpGImg:image>{}</xmpGImg:image></rdf:li>
        <rdf:li xmpGImg:image="{}"/></rdf:Seq></xap:PageInfo>"#,
        image(80, 512),
        image(200, 600)
    );
    let mut bytes = document(&properties, false);
    bytes[4096 + 24] = 2; // wrong byte order flag, independently valid length
    let prepared = prepare_media(&bytes, "indd", 1920).unwrap();
    assert_eq!(
        (prepared.thumbnail.width, prepared.thumbnail.height),
        (512, 160)
    );
    let id = bytes.windows(6).position(|s| s == b"W5M0Mp").unwrap();
    bytes[id] = b'X';
    assert!(prepare_media(&bytes, "indd", 256).is_err());
}

#[test]
fn indesign_uses_active_master_and_document_images_only() {
    let valid = image(80, 320);
    let pages = format!(
        r#"<xap:PageInfo><rdf:Seq><rdf:li xmpGImg:image="{valid}"/></rdf:Seq></xap:PageInfo>"#
    );
    let bytes = document(&(thumbnails("invalid") + &pages), true);
    let prepared = prepare_media(&bytes, "INDT", 1920).unwrap();
    assert_eq!(prepared.format, "indt");
    assert_eq!(prepared.thumbnail.width, 320);
    let mut older = bytes.clone();
    older[264..272].copy_from_slice(&3u64.to_le_bytes());
    assert!(prepare_media(&older, "indd", 256).is_err());
    let mut broken = bytes.clone();
    for offset in [
        0,
        4096,
        4096 + 280,
        3 * 4096 + 24,
        3 * 4096 + 32 + 16,
        3 * 4096 + 80 + 32,
    ] {
        broken[offset] ^= 0xff;
        assert!(
            prepare_media(&broken, "indd", 256).is_err(),
            "offset {offset}"
        );
        broken[offset] ^= 0xff;
    }
    for properties in [
        thumbnails("invalid"),
        thumbnails(&image(60, 1921)),
        format!("<linked>{}</linked>", thumbnails(&valid)),
        format!(r#"<xmpGImg:image>{valid}</xmpGImg:image>"#),
        thumbnails(&valid).replace("xap:Thumbnails", "xmpGImg:Thumbnails"),
    ] {
        assert!(prepare_media(&document(&properties, false), "indd", 256).is_err());
    }
    assert!(prepare_media(&bytes[..3 * 4096 + 200], "indd", 256).is_err());
}

#[test]
fn indesign_import_update_and_offline_preview() {
    let root = tempfile::tempdir().unwrap();
    let media = root.path().join("media");
    std::fs::create_dir(&media).unwrap();
    let source = media.join("cover.INDD");
    let catalogue = root.path().join("test.icatalog");
    let mut context = Context::open(&catalogue).unwrap();
    run(&mut context, "init", &[]);
    std::fs::write(&source, document(&thumbnails(&image(80, 320)), false)).unwrap();
    run(&mut context, "import", &[("path", media.to_str().unwrap())]);
    let original = context.catalog().asset(1).unwrap().unwrap();
    assert_eq!(original.format.as_deref(), Some("indd"));
    assert_eq!((original.width, original.height), (None, None));
    let thumbnail = context.catalog().thumbnail(1, 256).unwrap().unwrap();
    assert_eq!(thumbnail.source, "indesign_xmp");
    assert_eq!((thumbnail.width, thumbnail.height), (256, 128));
    run(&mut context, "edit", &[("id", "1"), ("rating", "5")]);
    let annotation = context.catalog().annotation(1).unwrap();
    run(&mut context, "previews", &[("action", "generate")]);
    let preview = context.catalog().preview(1).unwrap().unwrap();
    assert_eq!((preview.width, preview.height), (320, 160));

    std::fs::write(&source, document("", false)).unwrap();
    let summary = run(&mut context, "update", &[]).render();
    assert!(
        summary.contains("document preview unavailable"),
        "{summary}"
    );
    assert_eq!(context.catalog().asset(1).unwrap().unwrap(), original);
    assert_eq!(
        context.catalog().thumbnail(1, 256).unwrap().unwrap(),
        thumbnail
    );
    assert_eq!(context.catalog().preview(1).unwrap().unwrap(), preview);

    std::fs::write(&source, document(&thumbnails(&image(200, 480)), true)).unwrap();
    run(&mut context, "update", &[]);
    run(&mut context, "previews", &[("action", "generate")]);
    let changed = context.catalog().asset(1).unwrap().unwrap();
    assert_eq!(changed.uid, original.uid);
    assert_ne!(changed.content_hash, original.content_hash);
    assert_eq!(context.catalog().annotation(1).unwrap(), annotation);
    drop(context);
    std::fs::remove_file(source).unwrap();
    let mut reopened = Context::open_existing(&catalogue).unwrap();
    let Outcome::Preview(image) = run(&mut reopened, "preview", &[("id", "1")]) else {
        panic!("missing stored preview");
    };
    assert_eq!((image.width, image.height), (480, 160));
    assert!(image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| p[0].abs_diff(200) < 5));
}
