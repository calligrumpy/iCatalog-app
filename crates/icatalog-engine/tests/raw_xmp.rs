#![cfg(test)]

use icatalog_catalog::AssetQuery;
use icatalog_engine::*;

const XMP: &str = r#"<?xpacket begin=""?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/">
<xmp:Rating>3</xmp:Rating><xmp:Label>Red</xmp:Label>
<dc:subject><rdf:Bag><rdf:li>cat</rdf:li><rdf:li>dog</rdf:li></rdf:Bag></dc:subject>
<dc:description><rdf:Alt><rdf:li xml:lang="x-default">Hello</rdf:li></rdf:Alt></dc:description>
</rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#;

fn jpeg(w: u32, h: u32, seed: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([seed, 10, 200]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut out)
        .encode(img.as_raw(), w, h, image::ExtendedColorType::Rgb8)
        .unwrap();
    out
}

/// JPEG with an APP1 XMP segment inserted after SOI.
fn jpeg_xmp(seed: u8) -> Vec<u8> {
    jpeg_with_xmp(seed, XMP)
}

fn jpeg_with_xmp(seed: u8, xmp: &str) -> Vec<u8> {
    let j = jpeg(24, 16, seed);
    let mut payload = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
    payload.extend_from_slice(xmp.as_bytes());
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(&j[2..]);
    out
}

/// Little-endian TIFF: IFD with preview (0x0201/0x0202) and optional XMP (700).
fn dng(preview: Option<&[u8]>, xmp: Option<&str>) -> Vec<u8> {
    let mut entries: Vec<(u16, u16, u32, u32)> = Vec::new();
    let n = u32::from(preview.is_some()) * 2 + u32::from(xmp.is_some()) + 1;
    let sub_off = 8 + 2 + 12 * n + 4;
    // SubIFD: full-resolution image 6048x4024 (NewSubfileType 0).
    let mut data: Vec<u8> = Vec::new();
    data.extend_from_slice(&3u16.to_le_bytes());
    for (tag, val) in [(254u16, 0u32), (256, 6048), (257, 4024)] {
        data.extend_from_slice(&tag.to_le_bytes());
        data.extend_from_slice(&4u16.to_le_bytes());
        data.extend_from_slice(&1u32.to_le_bytes());
        data.extend_from_slice(&val.to_le_bytes());
    }
    data.extend_from_slice(&0u32.to_le_bytes());
    entries.push((0x014A, 4, 1, sub_off));
    let mut data_off = sub_off + data.len() as u32;
    if let Some(p) = preview {
        entries.push((0x0201, 4, 1, data_off));
        entries.push((0x0202, 4, 1, p.len() as u32));
        data.extend_from_slice(p);
        data_off += p.len() as u32;
    }
    if let Some(x) = xmp {
        entries.push((700, 1, x.len() as u32, data_off));
        data.extend_from_slice(x.as_bytes());
    }
    entries.sort_by_key(|e| e.0);
    let mut out = b"II*\0".to_vec();
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (tag, ty, count, val) in entries {
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&ty.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&val.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&data);
    out
}

fn setup(name: &str) -> (Context, std::path::PathBuf, std::path::PathBuf) {
    let base = std::env::temp_dir().join(format!("icat-rawx-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dir = base.join("scan");
    std::fs::create_dir_all(&dir).unwrap();
    let mut ctx = Context::open(base.join("cat.sqlite")).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    (ctx, dir, base)
}

fn go(ctx: &mut Context, cmd: &str, dir: &std::path::Path) -> Outcome {
    let mut p = Params::new();
    p.set("path", dir.to_str().unwrap());
    dispatch(ctx, cmd, &p).unwrap()
}

fn metric(o: &Outcome, k: &str) -> u64 {
    match o {
        Outcome::Table { rows, .. } => rows
            .iter()
            .find(|r| r[0] == k)
            .map(|r| r[1].parse().unwrap())
            .unwrap_or(0),
        Outcome::Text(t) => panic!("{t}"),
        _ => panic!("unexpected typed outcome"),
    }
}

fn only_asset(ctx: &Context) -> i64 {
    let v = ctx.catalog().query_assets(&AssetQuery::default()).unwrap();
    assert_eq!(v.len(), 1);
    v[0].id
}

fn kws(ctx: &Context, id: i64) -> Vec<String> {
    let mut v: Vec<String> = ctx
        .catalog()
        .asset_keywords(id)
        .unwrap()
        .into_iter()
        .map(|k| k.name)
        .collect();
    v.sort();
    v
}

fn xmp_rows(ctx: &Context, id: i64) -> usize {
    ctx.catalog()
        .metadata_raw_for_asset(id)
        .unwrap()
        .iter()
        .filter(|m| m.scheme == "xmp_packet")
        .count()
}

fn assert_sidecar(ctx: &Context, id: i64, packet: Option<&str>) {
    let rows = ctx
        .catalog()
        .metadata_raw_for_asset_scheme(id, "xmp_sidecar")
        .unwrap();
    assert_eq!(rows.len(), usize::from(packet.is_some()));
    if let Some(xml) = packet {
        assert_eq!((rows[0].key.as_str(), rows[0].seq), ("raw", 0));
        assert_eq!(rows[0].value, xml.as_bytes());
    }
}

#[test]
fn sidecars_seed_raw_and_jpeg_by_filename_then_stem_without_becoming_assets() {
    let (mut ctx, dir, base) = setup("sidecar-seed");
    let raw = dng(Some(&jpeg(32, 24, 5)), Some(XMP));
    std::fs::write(dir.join("a.1.dng"), &raw).unwrap();
    std::fs::write(dir.join("a.1.jpg"), jpeg(24, 16, 7)).unwrap();
    let shared = XMP.replace("Hello", "Shared").replace("Red", "Grey");
    let specific = r#"<rdf:Description xmp:Rating="0">
        <dc:subject><rdf:Bag><rdf:li>owl</rdf:li></rdf:Bag></dc:subject>
        </rdf:Description>"#;
    std::fs::write(dir.join("a.1.XMP"), &shared).unwrap();
    std::fs::write(dir.join("a.1.dng.XmP"), specific).unwrap();
    std::fs::write(dir.join("orphan.xmp"), "invalid").unwrap();
    let out = go(&mut ctx, "import", &dir);
    assert_eq!(metric(&out, "scanned"), 2);
    assert_eq!(metric(&out, "imported"), 2);
    assert_eq!(metric(&out, "errors"), 0);
    let assets = ctx.catalog().query_assets(&AssetQuery::default()).unwrap();
    let id = |name: &str| assets.iter().find(|a| a.name == name).unwrap().id;
    let dng_id = id("a.1.dng");
    assert_sidecar(&ctx, dng_id, Some(specific));
    assert_eq!(xmp_rows(&ctx, dng_id), 1);
    let a = ctx.catalog().annotation(dng_id).unwrap().unwrap();
    assert_eq!((a.rating, a.label), (0, 1));
    assert_eq!(a.caption.as_deref(), Some("Hello"));
    assert_eq!(kws(&ctx, dng_id), ["owl"]);
    let jpg_id = id("a.1.jpg");
    assert_sidecar(&ctx, jpg_id, Some(&shared));
    let a = ctx.catalog().annotation(jpg_id).unwrap().unwrap();
    assert_eq!((a.rating, a.label), (3, 10));
    assert_eq!(a.caption.as_deref(), Some("Shared"));
    assert_eq!(kws(&ctx, jpg_id), ["cat", "dog"]);

    // Deduplication uses the original bytes alone.
    std::fs::write(dir.join("copy.dng"), raw).unwrap();
    std::fs::write(dir.join("copy.xmp"), XMP).unwrap();
    assert_eq!(metric(&go(&mut ctx, "import", &dir), "duplicates"), 3);
    assert_sidecar(&ctx, dng_id, Some(specific));
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
#[cfg(unix)]
fn long_original_name_still_finds_stem_sidecar() {
    let (mut ctx, dir, base) = setup("sidecar-long");
    let stem = "a".repeat(249);
    std::fs::write(dir.join(format!("{stem}.jpg")), jpeg(24, 16, 7)).unwrap();
    std::fs::write(dir.join(format!("{stem}.xmp")), XMP).unwrap();
    let out = go(&mut ctx, "import", &dir);
    assert_eq!(metric(&out, "errors"), 0);
    assert_sidecar(&ctx, only_asset(&ctx), Some(XMP));
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn sidecar_only_changes_refresh_raw_bytes_and_keep_edits_and_thumbnail() {
    let (mut ctx, dir, base) = setup("sidecar-refresh");
    std::fs::write(dir.join("a.jpg"), jpeg_xmp(7)).unwrap();
    go(&mut ctx, "import", &dir);
    let id = only_asset(&ctx);
    let thumbnail = ctx.catalog().thumbnail(id, 256).unwrap().unwrap();
    let mut edit = Params::new();
    edit.set("id", id.to_string())
        .set("rating", "0")
        .set("label", "2")
        .set("clear-keywords", "true");
    dispatch(&mut ctx, "edit", &edit).unwrap();
    let edited = ctx.catalog().annotation(id).unwrap().unwrap();

    let path = dir.join("a.xmp");
    std::fs::write(&path, XMP).unwrap();
    assert_eq!(metric(&go(&mut ctx, "update", &dir), "changed"), 1);
    assert_sidecar(&ctx, id, Some(XMP));
    let changed = XMP.replace("Hello", "World");
    std::fs::write(&path, &changed).unwrap();
    let mut p = Params::new();
    p.set("id", id.to_string());
    let refresh = |ctx: &mut Context| dispatch(ctx, "refresh", &p).unwrap().render();
    assert!(refresh(&mut ctx).contains("Refreshed"));
    assert_sidecar(&ctx, id, Some(&changed));
    let generation = ctx.catalog().generation().unwrap();
    assert!(refresh(&mut ctx).contains("up to date"));
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
    std::fs::remove_file(path).unwrap();
    assert_eq!(metric(&go(&mut ctx, "update", &dir), "changed"), 1);
    assert_sidecar(&ctx, id, None);
    assert_eq!(xmp_rows(&ctx, id), 1);
    assert_eq!(ctx.catalog().annotation(id).unwrap().unwrap(), edited);
    assert!(kws(&ctx, id).is_empty());
    assert_eq!(
        ctx.catalog().thumbnail(id, 256).unwrap().unwrap(),
        thumbnail
    );
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn invalid_sidecars_use_embedded_seed_and_preserve_last_good_packet() {
    let (mut ctx, dir, base) = setup("sidecar-invalid");
    std::fs::write(dir.join("a.jpg"), jpeg_xmp(7)).unwrap();
    let path = dir.join("a.jpg.xmp");
    std::fs::write(&path, r#"<rdf:Description xmp:Rating="5">"#).unwrap();
    std::fs::write(dir.join("a.xmp"), XMP.replace(">3<", ">1<")).unwrap();
    assert_eq!(metric(&go(&mut ctx, "import", &dir), "errors"), 1);
    let id = only_asset(&ctx);
    assert_sidecar(&ctx, id, None);
    assert_eq!(ctx.catalog().annotation(id).unwrap().unwrap().rating, 3);
    // A later valid packet can accompany a changed image without reseeding.
    std::fs::write(dir.join("a.jpg"), jpeg(16, 24, 9)).unwrap();
    let valid = XMP.replace(">3<", ">5<");
    std::fs::write(&path, &valid).unwrap();
    assert_eq!(metric(&go(&mut ctx, "update", &dir), "changed"), 1);
    assert_eq!(xmp_rows(&ctx, id), 0);
    assert_eq!(ctx.catalog().annotation(id).unwrap().unwrap().rating, 3);
    assert_sidecar(&ctx, id, Some(&valid));
    std::fs::File::create(&path)
        .unwrap()
        .set_len(icatalog_media::MAX_XMP_SIDECAR_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(metric(&go(&mut ctx, "update", &dir), "errors"), 1);
    assert_sidecar(&ctx, id, Some(&valid));
    #[cfg(unix)]
    {
        std::fs::remove_file(&path).unwrap();
        let outside = base.join("outside.xmp");
        std::fs::write(&outside, XMP.replace("Hello", "Outside")).unwrap();
        std::os::unix::fs::symlink(outside, &path).unwrap();
        assert_eq!(metric(&go(&mut ctx, "update", &dir), "errors"), 1);
        assert_sidecar(&ctx, id, Some(&valid));
        std::fs::remove_file(&path).unwrap();
        assert!(std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success());
        assert_eq!(metric(&go(&mut ctx, "update", &dir), "errors"), 1);
        assert_sidecar(&ctx, id, Some(&valid));
    }
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn sidecar_write_failure_rolls_back_import() {
    let (mut ctx, dir, base) = setup("sidecar-rollback");
    std::fs::write(dir.join("a.jpg"), jpeg_xmp(7)).unwrap();
    std::fs::write(dir.join("a.xmp"), XMP).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "CREATE TEMP TRIGGER reject_sidecar BEFORE INSERT ON metadata_raw
             WHEN NEW.scheme = 'xmp_sidecar'
             BEGIN SELECT RAISE(ABORT, 'synthetic sidecar write failure'); END;",
        )
        .unwrap();
    let generation = ctx.catalog().generation().unwrap();
    let mut p = Params::new();
    p.set("path", dir.to_str().unwrap());
    assert!(dispatch(&mut ctx, "import", &p).is_err());
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
    assert!(ctx
        .catalog()
        .query_assets(&AssetQuery::default())
        .unwrap()
        .is_empty());
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn smart_rating_uses_imported_xmp_and_combines_with_other_rules() {
    let (mut ctx, dir, base) = setup("smart-rating");
    std::fs::write(dir.join("red_xmp.jpg"), jpeg_xmp(7)).unwrap();
    go(&mut ctx, "import", &dir);
    let id = only_asset(&ctx);
    assert_eq!(ctx.catalog().annotation(id).unwrap().unwrap().rating, 3);
    let mut params = Params::new();
    params
        .set("action", "create-smart")
        .set("name", "Rated")
        .set("min-rating", "3");
    dispatch(&mut ctx, "collection", &params).unwrap();
    let collection = ctx.catalog().all_collections().unwrap().remove(0).id;
    let query = AssetQuery {
        collection_id: Some(collection),
        ..Default::default()
    };
    assert_eq!(ctx.catalog().query_assets(&query).unwrap().len(), 1);
    assert_eq!(
        ctx.catalog().collection_assets(collection).unwrap(),
        vec![id]
    );
    // A minimum above the imported rating excludes it.
    let mut params = Params::new();
    params
        .set("action", "set-rules")
        .set("id", collection.to_string())
        .set("min-rating", "4");
    dispatch(&mut ctx, "collection", &params).unwrap();
    assert!(ctx.catalog().query_assets(&query).unwrap().is_empty());
    // Meeting the rating does not bypass a camera rule when EXIF is absent.
    params.set("min-rating", "3").set("camera", "Sony");
    dispatch(&mut ctx, "collection", &params).unwrap();
    assert!(ctx.catalog().query_assets(&query).unwrap().is_empty());
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn raw_preview_and_xmp_seeded() {
    let (mut ctx, dir, base) = setup("raw");
    std::fs::write(dir.join("a.dng"), dng(Some(&jpeg(32, 24, 5)), Some(XMP))).unwrap();
    let o = go(&mut ctx, "import", &dir);
    assert_eq!(metric(&o, "imported"), 1);
    let id = only_asset(&ctx);
    let t = ctx
        .catalog()
        .thumbnail(id, i64::from(icatalog_media::GRID_LONG_EDGE))
        .unwrap()
        .unwrap();
    assert_eq!(t.source, "raw_preview");
    let asset = ctx.catalog().query_assets(&AssetQuery::default()).unwrap();
    assert_eq!(asset[0].format.as_deref(), Some("dng"));
    assert_eq!((asset[0].width, asset[0].height), (Some(6048), Some(4024)));
    assert_eq!(xmp_rows(&ctx, id), 1);
    let a = ctx.catalog().annotation(id).unwrap().unwrap();
    assert_eq!(a.rating, 3);
    assert_eq!(a.label, 1); // Red maps to label 1
    assert_eq!(a.caption.as_deref(), Some("Hello"));
    assert_eq!(kws(&ctx, id), ["cat", "dog"]);
    let mut params = Params::new();
    params.set("action", "generate");
    let result = dispatch(&mut ctx, "previews", &params).unwrap();
    assert!(result.render().contains("generated 1"));
    let preview = ctx.catalog().preview(id).unwrap().unwrap();
    assert_eq!((preview.width, preview.height), (32, 24));
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn cr3_update_and_generate_replace_cached_v3_thumbnails_without_losing_edits() {
    let (mut ctx, dir, base) = setup("cr3-cache");
    let path = dir.join("camera.CR3");
    let bx = |kind: &[u8; 4], data: &[u8]| {
        let mut bytes = ((data.len() + 8) as u32).to_be_bytes().to_vec();
        bytes.extend(kind);
        bytes.extend(data);
        bytes
    };
    let small = jpeg(16, 12, 5);
    let mut bytes = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
    bytes.extend(bx(b"moov", &bx(b"THMB", &small)));
    bytes.extend(bx(b"mdat", &jpeg(384, 256, 42)));
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(metric(&go(&mut ctx, "import", &dir), "imported"), 1);
    let id = only_asset(&ctx);
    let asset = ctx.catalog().asset(id).unwrap().unwrap();
    let mut edit = Params::new();
    edit.set("id", id.to_string()).set("rating", "4");
    dispatch(&mut ctx, "edit", &edit).unwrap();

    // Version 3 stored the small THMB for both sizes. Both JPEGs and
    // source fingerprints are valid, so only the generator is stale.
    let mut old = ctx.catalog().thumbnail(id, 256).unwrap().unwrap();
    old.generator_version = 3;
    old.bytes = small;
    (old.width, old.height) = (16, 12);
    ctx.catalog().insert_thumbnail(&old).unwrap();
    let hash = icatalog_engine::previews::hash(&old.bytes);
    ctx.catalog()
        .store_preview_blob(&hash, Some(&old.bytes))
        .unwrap();
    ctx.catalog()
        .store_preview(&icatalog_catalog::Preview {
            asset_id: id,
            hash: hash.clone(),
            width: old.width,
            height: old.height,
            source_hash: asset.content_hash.clone().unwrap(),
        })
        .unwrap();
    ctx.catalog()
        .insert_metadata_raw(&icatalog_catalog::MetadataRaw {
            asset_id: id,
            scheme: "preview_generator".into(),
            key: "jpeg".into(),
            seq: 0,
            value: format!("3:{hash}").into_bytes(),
        })
        .unwrap();

    assert_eq!(metric(&go(&mut ctx, "update", &dir), "changed"), 1);
    let grid = ctx.catalog().thumbnail(id, 256).unwrap().unwrap();
    assert_eq!(grid.generator_version, 4);
    assert_eq!((grid.width, grid.height), (256, 171));
    let mut params = Params::new();
    params.set("action", "generate");
    let generate = |ctx: &mut Context| dispatch(ctx, "previews", &params).unwrap().render();
    assert!(generate(&mut ctx).contains("generated 1"));
    let preview = ctx.catalog().preview(id).unwrap().unwrap();
    assert_eq!((preview.width, preview.height), (384, 256));
    assert_eq!(metric(&go(&mut ctx, "update", &dir), "unchanged"), 1);
    assert!(generate(&mut ctx).contains("cached 1"));

    std::fs::write(&path, &bytes[..24]).unwrap();
    assert_eq!(metric(&go(&mut ctx, "update", &dir), "skipped"), 1);
    assert_eq!(ctx.catalog().thumbnail(id, 256).unwrap().unwrap(), grid);
    assert_eq!(ctx.catalog().preview(id).unwrap().unwrap(), preview);
    assert_eq!(ctx.catalog().asset(id).unwrap().unwrap(), asset);
    assert_eq!(ctx.catalog().annotation(id).unwrap().unwrap().rating, 4);
    drop(ctx);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn raw_unknown_dimensions_are_null_never_preview() {
    let (mut ctx, dir, base) = setup("rafdim");
    // RAF: raw_dimensions() is None, but an embedded JPEG preview is found.
    let mut f = b"FUJIFILMCCD-RAW ".to_vec();
    f.extend_from_slice(&[0u8; 40]);
    f.extend_from_slice(&jpeg(32, 24, 5));
    f.extend_from_slice(&[0u8; 10]);
    std::fs::write(dir.join("a.raf"), &f).unwrap();
    let o = go(&mut ctx, "import", &dir);
    assert_eq!(metric(&o, "imported"), 1);
    let id = only_asset(&ctx);
    let asset = ctx.catalog().query_assets(&AssetQuery::default()).unwrap();
    assert_eq!(asset[0].format.as_deref(), Some("raf"));
    assert_eq!(asset[0].width, None);
    assert_eq!(asset[0].height, None);
    let t = ctx
        .catalog()
        .thumbnail(id, i64::from(icatalog_media::GRID_LONG_EDGE))
        .unwrap()
        .unwrap();
    assert_eq!(t.source, "raw_preview");
    assert!(t.width > 0 && t.height > 0);
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn jpeg_xmp_stored_and_seeded() {
    let (mut ctx, dir, base) = setup("jpg");
    let xmp = XMP.replace(">Red<", ">Grey<");
    std::fs::write(dir.join("a.jpg"), jpeg_with_xmp(7, &xmp)).unwrap();
    go(&mut ctx, "import", &dir);
    let id = only_asset(&ctx);
    let t = ctx
        .catalog()
        .thumbnail(id, i64::from(icatalog_media::GRID_LONG_EDGE))
        .unwrap()
        .unwrap();
    assert_eq!(t.source, "rendered");
    let asset = ctx.catalog().query_assets(&AssetQuery::default()).unwrap();
    assert_eq!(asset[0].format.as_deref(), Some("jpeg"));
    assert_eq!((asset[0].width, asset[0].height), (Some(24), Some(16)));
    assert_eq!(xmp_rows(&ctx, id), 1);
    let annotation = ctx.catalog().annotation(id).unwrap().unwrap();
    assert_eq!((annotation.rating, annotation.label), (3, 10));
    assert_eq!(kws(&ctx, id), ["cat", "dog"]);
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn reimport_is_idempotent() {
    let (mut ctx, dir, base) = setup("dup");
    std::fs::write(dir.join("a.jpg"), jpeg_xmp(7)).unwrap();
    go(&mut ctx, "import", &dir);
    let id = only_asset(&ctx);
    let mut p = Params::new();
    p.set("id", id.to_string());
    p.set("rating", "5");
    dispatch(&mut ctx, "edit", &p).unwrap();
    let o = go(&mut ctx, "import", &dir);
    assert_eq!(metric(&o, "duplicates"), 1);
    assert_eq!(xmp_rows(&ctx, id), 1);
    assert_eq!(ctx.catalog().annotation(id).unwrap().unwrap().rating, 5);
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn edit_survives_update() {
    let (mut ctx, dir, base) = setup("upd");
    let f = dir.join("a.dng");
    std::fs::write(&f, dng(Some(&jpeg(32, 24, 5)), Some(XMP))).unwrap();
    go(&mut ctx, "import", &dir);
    let id = only_asset(&ctx);
    let mut p = Params::new();
    p.set("id", id.to_string());
    p.set("rating", "4");
    p.set("keyword", "foo");
    dispatch(&mut ctx, "edit", &p).unwrap();
    // Change the file so update takes the Changed path.
    std::fs::write(&f, dng(Some(&jpeg(40, 30, 99)), Some(XMP))).unwrap();
    go(&mut ctx, "update", &dir);
    assert_eq!(ctx.catalog().annotation(id).unwrap().unwrap().rating, 4);
    assert!(kws(&ctx, id).contains(&"foo".to_string()));
    assert_eq!(xmp_rows(&ctx, id), 1);
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn changed_media_without_xmp_clears_old_packet_but_keeps_user_edits() {
    for (tag, filename, original, replacement) in [
        ("jpeg-lost-xmp", "a.jpg", jpeg_xmp(7), jpeg(24, 16, 99)),
        (
            "raw-lost-xmp",
            "a.dng",
            dng(Some(&jpeg(32, 24, 5)), Some(XMP)),
            dng(Some(&jpeg(40, 30, 99)), None),
        ),
    ] {
        let (mut ctx, dir, base) = setup(tag);
        let file = dir.join(filename);
        std::fs::write(&file, original).unwrap();
        go(&mut ctx, "import", &dir);
        let id = only_asset(&ctx);
        assert_eq!(xmp_rows(&ctx, id), 1);
        let mut p = Params::new();
        p.set("id", id.to_string())
            .set("rating", "4")
            .set("keyword", "foo");
        dispatch(&mut ctx, "edit", &p).unwrap();

        std::fs::write(&file, replacement).unwrap();
        let outcome = go(&mut ctx, "update", &dir);
        assert_eq!(metric(&outcome, "changed"), 1);
        assert_eq!(xmp_rows(&ctx, id), 0);
        assert_eq!(ctx.catalog().annotation(id).unwrap().unwrap().rating, 4);
        assert!(kws(&ctx, id).contains(&"foo".to_string()));
        drop(ctx);
        let _ = std::fs::remove_dir_all(base);
    }
}

#[test]
fn raw_without_preview_skipped() {
    let (mut ctx, dir, base) = setup("nop");
    std::fs::write(dir.join("a.dng"), dng(None, Some(XMP))).unwrap();
    let o = go(&mut ctx, "import", &dir);
    assert_eq!(metric(&o, "imported"), 0);
    assert_eq!(
        metric(
            &o,
            "skipped: RAW file with no usable preview or supported conversion"
        ),
        1
    );
    assert!(ctx
        .catalog()
        .query_assets(&AssetQuery::default())
        .unwrap()
        .is_empty());
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn plain_tiff_uses_rendered_path() {
    let (mut ctx, dir, base) = setup("tif");
    let img = image::RgbImage::from_pixel(20, 10, image::Rgb([1, 2, 3]));
    let mut cur = std::io::Cursor::new(Vec::new());
    image::ImageEncoder::write_image(
        image::codecs::tiff::TiffEncoder::new(&mut cur),
        img.as_raw(),
        20,
        10,
        image::ExtendedColorType::Rgb8,
    )
    .unwrap();
    let out = cur.into_inner();
    std::fs::write(dir.join("a.tif"), &out).unwrap();
    let o = go(&mut ctx, "import", &dir);
    assert_eq!(metric(&o, "imported"), 1);
    let id = only_asset(&ctx);
    let t = ctx
        .catalog()
        .thumbnail(id, i64::from(icatalog_media::GRID_LONG_EDGE))
        .unwrap()
        .unwrap();
    assert_eq!(t.source, "rendered");
    assert!(icatalog_media::is_raw(&out));
    let mut params = Params::new();
    params.set("action", "generate");
    let result = dispatch(&mut ctx, "previews", &params).unwrap();
    assert!(result.render().contains("generated 1"));
    let preview = ctx.catalog().preview(id).unwrap().unwrap();
    assert_eq!((preview.width, preview.height), (20, 10));
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn hostile_raw_never_panics() {
    let (mut ctx, dir, base) = setup("bad");
    let good = dng(Some(&jpeg(32, 24, 5)), Some(XMP));
    for (i, n) in [0usize, 3, 4, 9, 20, 40, good.len() / 2].iter().enumerate() {
        std::fs::write(dir.join(format!("t{i}.dng")), &good[..*n]).unwrap();
    }
    std::fs::write(dir.join("g.cr3"), b"II*\0\xff\xff\xff\xffgarbage").unwrap();
    std::fs::write(dir.join("h.nef"), vec![0xAB; 5000]).unwrap();
    let mut p = Params::new();
    p.set("path", dir.to_str().unwrap());
    let _ = dispatch(&mut ctx, "import", &p);
    // Catalogue remains usable.
    dispatch(&mut ctx, "list", &Params::new()).unwrap();
    drop(ctx);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn xmp_namespaces() {
    let (mut ctx, dir, _base) = setup("namespaces");
    let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:other="urn:example:other" xmlns:xmp="http://ns.adobe.com/xap/1.0/">
<other:Rating>1</other:Rating><xmp:Rating>3</xmp:Rating>
</rdf:Description></rdf:RDF></x:xmpmeta>"#;
    std::fs::write(dir.join("a.jpg"), jpeg_with_xmp(7, packet)).unwrap();
    go(&mut ctx, "import", &dir);
    let id = only_asset(&ctx);
    assert_eq!(xmp_rows(&ctx, id), 1);
    assert_eq!(ctx.catalog().annotation(id).unwrap().unwrap().rating, 3);
}
