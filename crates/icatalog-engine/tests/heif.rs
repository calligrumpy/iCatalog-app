//! Synthetic red and blue halves, encoded as HEVC and AV1, then wrapped with XMP.
#![cfg(test)]

use icatalog_engine::{dispatch, Context, Outcome, Params};
use std::fs;

fn atom(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let payload = parts.concat();
    let size = u32::try_from(payload.len() + 8).unwrap().to_be_bytes();
    [size.as_slice(), kind, &payload].concat()
}

fn packet(rating: u8) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="{rating}"/></rdf:RDF></x:xmpmeta>"#
    )
}

fn encoded_items(codec: &[u8; 4]) -> (&'static [u8], &'static [u8]) {
    let (encoded, config_tag) = if codec == b"hvc1" {
        (include_bytes!("heif/rot.heic").as_slice(), b"hvcC")
    } else {
        (include_bytes!("heif/rot.avif").as_slice(), b"av1C")
    };
    let item = |tag| {
        let start = encoded.windows(4).position(|b| b == tag).unwrap() - 4;
        let len = u32::from_be_bytes(encoded[start..start + 4].try_into().unwrap()) as usize;
        &encoded[start..start + len]
    };
    let config = item(config_tag);
    let pixels = &item(b"mdat")[8..];
    (config, pixels)
}

fn still(brand: &[u8; 4], codec: &[u8; 4], rotation: u8, rating: u8) -> Vec<u8> {
    let v0 = &[0; 4];
    let ftyp = atom(b"ftyp", &[brand, v0, b"mif1", brand]);
    let xmp = packet(rating);
    let (config, pixels) = encoded_items(codec);
    let size = pixels.len() as u32;
    let offset = u32::try_from(ftyp.len() + 8).unwrap();
    let mdat = atom(b"mdat", &[pixels, xmp.as_bytes()]);
    let mut locations = vec![0x44, 0, 0, 2];
    for (id, start, len) in [(1u16, offset, size), (2, offset + size, xmp.len() as u32)] {
        locations.extend(id.to_be_bytes());
        locations.extend([0, 0, 0, 1]);
        locations.extend(start.to_be_bytes());
        locations.extend(len.to_be_bytes());
    }
    let iloc = atom(b"iloc", &[v0, &locations]);
    let hdlr = atom(b"hdlr", &[v0, v0, b"pict", &[0; 13]]);
    let pitm = atom(b"pitm", &[v0, &[0, 1]]);
    let primary = atom(b"infe", &[&[2, 0, 0, 0, 0, 1, 0, 0], codec, &[0]]);
    let metadata = atom(
        b"infe",
        &[&[2, 0, 0, 0, 0, 2, 0, 0], b"mime\0application/rdf+xml\0"],
    );
    let iinf = atom(b"iinf", &[v0, &[0, 2], &primary, &metadata]);
    let cdsc = atom(b"cdsc", &[&[0, 2, 0, 1, 0, 1]]);
    let iref = atom(b"iref", &[v0, &cdsc]);
    let ispe = atom(b"ispe", &[v0, &320u32.to_be_bytes(), &160u32.to_be_bytes()]);
    let irot = atom(b"irot", &[&[rotation]]);
    let ipco = atom(b"ipco", &[&ispe, &irot, config]);
    let ipma = atom(
        b"ipma",
        &[v0, &1u32.to_be_bytes(), &[0, 1, 3, 0x83, 1, 0x82]],
    );
    let iprp = atom(b"iprp", &[&ipco, &ipma]);
    let meta = atom(b"meta", &[v0, &hdlr, &pitm, &iloc, &iinf, &iref, &iprp]);
    [ftyp, mdat, meta].concat()
}

fn run(ctx: &mut Context, command: &str, values: &[(&str, &str)]) -> Outcome {
    let mut params = Params::new();
    for (key, value) in values {
        params.set(*key, *value);
    }
    dispatch(ctx, command, &params).unwrap()
}

fn assert_red_above_blue(jpeg: &[u8], width: u32, height: u32) {
    let image = icatalog_media::decode_rgba(jpeg).unwrap();
    assert_eq!((image.width, image.height), (width, height));
    let channel = |y: u32, c: usize| image.rgba[((y * width + width / 2) * 4) as usize + c];
    assert!(channel(height / 4, 0) > 200 && channel(height / 4, 2) < 40);
    assert!(channel(3 * height / 4, 0) < 40 && channel(3 * height / 4, 2) > 200);
}

#[test]
fn imported_photo_and_preview_retain_pixels_orientation_and_user_edits() {
    for (name, brand, codec) in [
        ("one.HEIC", b"heic", b"hvc1"),
        ("one.heif", b"heic", b"hvc1"),
        ("two.avif", b"avif", b"av01"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let media = root.path().join("media");
        fs::create_dir(&media).unwrap();
        let path = media.join(name);
        fs::write(&path, still(brand, codec, 3, 3)).unwrap();
        let database = root.path().join("test.icatalog");
        let mut ctx = Context::open(&database).unwrap();
        run(&mut ctx, "init", &[]);
        run(&mut ctx, "import", &[("path", media.to_str().unwrap())]);
        drop(ctx);

        let mut ctx = Context::open(&database).unwrap();
        let asset = ctx.catalog().asset(1).unwrap().unwrap();
        assert_eq!(
            asset.format.as_deref(),
            Some(std::str::from_utf8(brand).unwrap())
        );
        assert_eq!((asset.width, asset.height), (Some(320), Some(160)));
        let meta = ctx.catalog().asset_meta(1).unwrap().unwrap();
        assert_eq!(meta.orientation, Some(6));
        let thumb = ctx.catalog().thumbnail(1, 256).unwrap().unwrap();
        assert_eq!(thumb.source, "rendered");
        assert_red_above_blue(&thumb.bytes, 128, 256);
        assert!(thumb.orientation_applied);
        assert!(icatalog_media::valid_grid_jpeg(
            &thumb.bytes,
            thumb.width,
            thumb.height
        ));
        assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap().rating, 3);
        let Outcome::PreviewGeneration(counts) =
            run(&mut ctx, "previews", &[("action", "generate")])
        else {
            panic!("expected generation summary")
        };
        assert_eq!((counts.generated, counts.cached, counts.failed), (1, 0, 0));
        let preview = ctx.catalog().preview(1).unwrap().unwrap();
        let jpeg = ctx.catalog().preview_bytes(&preview.hash).unwrap().unwrap();
        assert_red_above_blue(&jpeg, 160, 320);
        // Replace an early metadata-only build's cached label on Update.
        let mut label = thumb.clone();
        label.source = "heif_placeholder".into();
        ctx.catalog().insert_thumbnail(&label).unwrap();
        run(&mut ctx, "update", &[]);
        assert_eq!(ctx.catalog().thumbnail(1, 256).unwrap().unwrap(), thumb);

        run(&mut ctx, "edit", &[("id", "1"), ("rating", "5")]);
        if codec == b"hvc1" {
            let mut inflated = still(brand, codec, 3, 3);
            let width = inflated.windows(4).position(|b| b == b"ispe").unwrap() + 8;
            inflated[width..width + 4].copy_from_slice(&16000u32.to_be_bytes());
            inflated[width + 4..width + 8].copy_from_slice(&8000u32.to_be_bytes());
            fs::write(&path, inflated).unwrap();
            run(&mut ctx, "update", &[]);
            assert_eq!(ctx.catalog().asset(1).unwrap().unwrap(), asset);
        }
        let replacement = still(brand, codec, 0, 2);
        let mut corrupt = replacement.clone();
        let start = corrupt.windows(4).position(|b| b == b"mdat").unwrap() + 4;
        corrupt[start..start + 12].fill(0xff);
        fs::write(&path, &corrupt).unwrap();
        let Outcome::Table { rows, .. } = run(&mut ctx, "update", &[]) else {
            panic!("expected update summary")
        };
        assert!(rows
            .iter()
            .any(|row| row.as_slice() == ["skipped: not a recognised image", "1"]));
        assert_eq!(ctx.catalog().asset(1).unwrap().unwrap(), asset);
        assert_eq!(ctx.catalog().preview(1).unwrap().unwrap(), preview);
        assert_eq!(ctx.catalog().asset_meta(1).unwrap().unwrap(), meta);
        assert_eq!(ctx.catalog().thumbnail(1, 256).unwrap().unwrap(), thumb);
        assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap().rating, 5);

        fs::write(&path, &replacement).unwrap();
        run(&mut ctx, "update", &[]);
        let changed = ctx.catalog().asset(1).unwrap().unwrap();
        assert_eq!(changed.uid, asset.uid);
        let changed_thumb = ctx.catalog().thumbnail(1, 256).unwrap().unwrap();
        assert_eq!((changed_thumb.width, changed_thumb.height), (256, 128));
        assert_ne!(changed_thumb.bytes, thumb.bytes);
        assert_ne!(changed.content_hash, asset.content_hash);
        let raw = ctx
            .catalog()
            .metadata_raw_for_asset_scheme(1, "xmp_packet")
            .unwrap();
        assert_eq!(raw.len(), 1);
        assert_eq!(raw[0].value, packet(2).as_bytes());
        assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap().rating, 5);
        assert_eq!(fs::read(&path).unwrap(), replacement);

        // Single-asset Refresh uses the same metadata path as a folder rescan.
        fs::write(&path, still(brand, codec, 1, 1)).unwrap();
        run(&mut ctx, "refresh", &[("id", "1"), ("uid", &asset.uid)]);
        assert_eq!(
            ctx.catalog().asset_meta(1).unwrap().unwrap().orientation,
            Some(8)
        );
        assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap().rating, 5);
    }
}

#[test]
fn metadata_without_decodable_pixels_is_skipped() {
    let root = tempfile::tempdir().unwrap();
    let mut ctx = Context::open(root.path().join("test.icatalog")).unwrap();
    run(&mut ctx, "init", &[]);
    for (name, brand, codec) in [
        ("broken.heic", b"heic", b"hvc1"),
        ("broken.avif", b"avif", b"av01"),
    ] {
        let mut bytes = still(brand, codec, 3, 4);
        let start = bytes.windows(4).position(|b| b == b"mdat").unwrap() + 4;
        bytes[start..start + 12].fill(0xff);
        assert!(icatalog_media::probe(&bytes).is_ok());
        fs::write(root.path().join(name), bytes).unwrap();
    }
    let Outcome::Table { rows, .. } = run(
        &mut ctx,
        "import",
        &[("path", root.path().to_str().unwrap())],
    ) else {
        panic!()
    };
    assert!(rows
        .iter()
        .any(|row| row.as_slice() == ["skipped: not a recognised image", "2"]));
    assert_eq!(ctx.catalog().count_assets(&Default::default()).unwrap(), 0);
}

// Same coded red/blue image inside a compact box. Unlike iloc-based EXIF,
// compact EXIF begins directly with TIFF. Give it a Make and an XMP rating.
fn compact(brand: &[u8; 4], codec: &[u8; 4]) -> Vec<u8> {
    let (config, pixels) = encoded_items(codec);
    let config = &config[8..];
    let exif = b"II*\0\x08\0\0\0\x01\0\x0f\x01\x02\0\x04\0\0\0ABC\0\0\0\0\0";
    let xmp = packet(4);
    let mut header = Vec::new();
    let mut pos = 0usize;
    let mut write = |value: usize, width: u32| {
        for bit in (0..width).rev() {
            if pos.is_multiple_of(8) {
                header.push(0u8);
            }
            header[pos / 8] |= (((value >> bit) & 1) as u8) << (7 - pos % 8);
            pos += 1;
        }
    };
    write(8, 8); // version 0, full range
    write(0b01101101, 8); // EXIF, XMP, 4:2:0, orientation 6
    write(1, 1);
    write(319, 15);
    write(159, 15);
    write(0, 3); // chroma position, 8-bit
    write(0b010, 3); // small metadata, large config, small image data
    write(config.len(), 12);
    write(pixels.len() - 1, 15);
    write(0, 1); // uncompressed metadata
    write(exif.len() - 1, 10);
    write(xmp.len() - 1, 10);
    [
        atom(b"ftyp", &[b"mif3", brand]),
        atom(b"mini", &[&header, config, pixels, exif, xmp.as_bytes()]),
    ]
    .concat()
}

#[test]
fn compact_and_misnamed_stills_import_update_and_generate_real_previews() {
    let mut jpeg = Vec::new();
    let pixels = image::RgbImage::from_pixel(16, 8, image::Rgb([32, 180, 64]));
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
        .encode_image(&pixels)
        .unwrap();
    for (name, brand, codec) in [
        ("compact.heic", b"heic", b"hvc1"),
        ("compact.jpg", b"avif", b"av01"),
    ] {
        let bytes = compact(brand, codec);
        let info = icatalog_media::probe(&bytes).unwrap();
        assert_eq!(info.format.as_bytes(), brand);
        assert_eq!(icatalog_media::xmp_packet(&bytes).unwrap(), packet(4));
        let root = tempfile::tempdir().unwrap();
        let media = root.path().join("images");
        fs::create_dir(&media).unwrap();
        let path = media.join(name);
        fs::write(&path, &bytes).unwrap();
        let mut ctx = Context::open(root.path().join("test.icatalog")).unwrap();
        run(&mut ctx, "init", &[]);
        run(&mut ctx, "import", &[("path", media.to_str().unwrap())]);
        let asset = ctx.catalog().asset(1).unwrap().unwrap();
        assert_eq!(asset.format.as_deref(), Some(info.format.as_str()));
        assert_eq!((asset.width, asset.height), (Some(320), Some(160)));
        let meta = ctx.catalog().asset_meta(1).unwrap().unwrap();
        assert_eq!(meta.make.as_deref(), Some("ABC"));
        assert_eq!(meta.orientation, Some(6));
        assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap().rating, 4);
        let thumb = ctx.catalog().thumbnail(1, 256).unwrap().unwrap();
        assert_red_above_blue(&thumb.bytes, 128, 256);
        run(&mut ctx, "previews", &[("action", "generate")]);
        let preview = ctx.catalog().preview(1).unwrap().unwrap();
        assert_red_above_blue(
            &ctx.catalog().preview_bytes(&preview.hash).unwrap().unwrap(),
            160,
            320,
        );

        fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        run(&mut ctx, "update", &[]);
        assert_eq!(ctx.catalog().asset(1).unwrap().unwrap(), asset);
        assert_eq!(ctx.catalog().thumbnail(1, 256).unwrap().unwrap(), thumb);
        assert_eq!(ctx.catalog().preview(1).unwrap().unwrap(), preview);
        fs::write(&path, &jpeg).unwrap();
        run(&mut ctx, "update", &[]);
        let changed = ctx.catalog().asset(1).unwrap().unwrap();
        assert_eq!(changed.uid, asset.uid);
        assert_eq!(changed.format.as_deref(), Some("jpeg"));
        assert_eq!((changed.width, changed.height), (Some(16), Some(8)));
        assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap().rating, 4);
        assert_eq!(
            ctx.catalog().asset_meta(1).unwrap().unwrap().orientation,
            None
        );
        run(&mut ctx, "previews", &[("action", "generate")]);
        let new_preview = ctx.catalog().preview(1).unwrap().unwrap();
        assert_eq!((new_preview.width, new_preview.height), (16, 8));
    }
}

#[test]
fn update_and_generate_renew_only_old_heif_renditions_once() {
    let root = tempfile::tempdir().unwrap();
    let media = root.path().join("media");
    fs::create_dir(&media).unwrap();
    fs::write(media.join("one.heif"), compact(b"heic", b"hvc1")).unwrap();
    fs::write(media.join("two.jpg"), compact(b"avif", b"av01")).unwrap();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
        .encode_image(&image::RgbImage::new(16, 8))
        .unwrap();
    fs::write(media.join("three.avif"), jpeg).unwrap();
    let mut ctx = Context::open(root.path().join("test.icatalog")).unwrap();
    run(&mut ctx, "init", &[]);
    run(&mut ctx, "import", &[("path", media.to_str().unwrap())]);
    run(&mut ctx, "previews", &[("action", "generate")]);

    let assets = ctx.catalog().query_assets(&Default::default()).unwrap();
    assert_eq!(assets.len(), 3);
    for asset in &assets {
        let id = asset.id;
        let mut thumb = ctx.catalog().thumbnail(id, 256).unwrap().unwrap();
        if asset.format.as_deref() == Some("jpeg") {
            assert_eq!(thumb.generator_version, 3);
            continue;
        }
        // Simulate the last generator's still-valid JPEGs and missing EXIF.
        run(
            &mut ctx,
            "edit",
            &[("id", &id.to_string()), ("rating", "5")],
        );
        let mut meta = ctx.catalog().asset_meta(id).unwrap().unwrap();
        meta.make = None;
        ctx.catalog().upsert_asset_meta(&meta).unwrap();
        thumb.generator_version = 3;
        ctx.catalog().insert_thumbnail(&thumb).unwrap();
        let preview = ctx.catalog().preview(id).unwrap().unwrap();
        ctx.catalog()
            .insert_metadata_raw(&icatalog_catalog::MetadataRaw {
                asset_id: id,
                scheme: "preview_generator".into(),
                key: "jpeg".into(),
                seq: 0,
                value: format!("3:{}", preview.hash).into_bytes(),
            })
            .unwrap();
    }

    for (changed, cached) in [(2, 1), (0, 3)] {
        let Outcome::Table { rows, .. } = run(&mut ctx, "update", &[]) else {
            panic!("expected update summary")
        };
        assert!(rows.contains(&vec!["changed".into(), changed.to_string()]));
        let Outcome::PreviewGeneration(counts) =
            run(&mut ctx, "previews", &[("action", "generate")])
        else {
            panic!("expected generation summary")
        };
        assert_eq!(
            (counts.generated, counts.cached, counts.failed),
            (changed, cached, 0)
        );
    }
    for asset in assets {
        if asset.format.as_deref() != Some("jpeg") {
            let meta = ctx.catalog().asset_meta(asset.id).unwrap().unwrap();
            assert_eq!(meta.make.as_deref(), Some("ABC"));
            assert_eq!(
                ctx.catalog().annotation(asset.id).unwrap().unwrap().rating,
                5
            );
        }
    }
}

#[test]
fn rejects_ambiguous_and_incomplete_compact_containers() {
    let bytes = compact(b"avif", b"av01");
    for end in 0..bytes.len() {
        assert!(icatalog_media::probe(&bytes[..end]).is_err());
    }
    for extra in [b"mini", b"meta", b"moov", b"ftyp"] {
        let mut changed = bytes.clone();
        changed.extend(atom(extra, &[]));
        assert!(icatalog_media::prepare_media(&changed, "avif", 256).is_err());
    }
    let mut changed = bytes.clone();
    changed[12..16].copy_from_slice(b"avis");
    assert!(icatalog_media::probe(&changed).is_err());
    let mut short = bytes.clone();
    short.truncate(26);
    short[16..20].copy_from_slice(&10u32.to_be_bytes());
    assert!(icatalog_media::probe(&short).is_err());
}

#[test]
fn file_extents_with_zero_or_omitted_length_reach_eof_only_inside_mdat() {
    for file in [
        include_bytes!("heif/rot.heic").as_slice(),
        include_bytes!("heif/rot.avif").as_slice(),
    ] {
        let expected = icatalog_media::prepare_media(file, "jpg", 256).unwrap();
        for omit in [false, true] {
            let mut bytes = file.to_vec();
            let body = bytes.windows(4).position(|v| v == b"iloc").unwrap() + 4;
            let length = body + 22;
            if omit {
                bytes[body + 4] &= 0xf0;
                bytes.drain(length..length + 4);
                // Shorten iloc, its meta parent and the absolute base offset.
                for start in [
                    body - 8,
                    bytes.windows(4).position(|v| v == b"meta").unwrap() - 4,
                    body + 12,
                ] {
                    let n = u32::from_be_bytes(bytes[start..start + 4].try_into().unwrap());
                    bytes[start..start + 4].copy_from_slice(&(n - 4).to_be_bytes());
                }
            } else {
                bytes[length..length + 4].fill(0);
            }
            let actual = icatalog_media::prepare_media(&bytes, "jpg", 256).unwrap();
            assert_eq!(actual.thumbnail, expected.thumbnail);
            bytes.extend(atom(b"free", &[b"outside media"]));
            assert!(icatalog_media::probe(&bytes).is_err());
        }
    }
}
