//! Synthetic HEIF structures and an encoded red/blue test pattern.
#![cfg(test)]

const PRIMARY_LEN: usize = 294;
const EMBEDDED: &[u8] = include_bytes!("heif/embedded.heic");

use icatalog_media::{prepare_media, probe, read_color_info, supported_extension, xmp_packet};

fn atom(tag: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let size = u32::try_from(body.len() + 8).unwrap().to_be_bytes();
    [size.as_slice(), tag, &body].concat()
}

// Wide item IDs, a grid stored in idat, EXIF with two extents, and metadata
// associated only with a tile. The first ispe describes the tile.
fn grid() -> Vec<u8> {
    grid_with_length(8)
}

fn grid_with_length(grid_length: u32) -> Vec<u8> {
    let zero = &[0; 4];
    let wide = &[1, 0, 0, 0];
    let ftyp = atom(b"ftyp", &[b"heix", zero, b"mif1heix"]);
    let hdlr = atom(b"hdlr", &[zero, zero, b"pict", &[0; 13]]);
    let pitm = atom(b"pitm", &[wide, &65538u32.to_be_bytes()]);
    // Reuse the first of two coded images as a tile.
    let config = after(EMBEDDED, b"hvcC") - 8;
    let start = after(EMBEDDED, b"mdat");
    let mut info = vec![];
    let mut locations = vec![];
    let mut data = vec![];
    let exif = [
        6u32.to_be_bytes().as_slice(),
        b"Exif\0\0",
        b"II*\0\x08\0\0\0\x01\0",
        b"\x0f\x01\x02\0\x04\0\0\0ABC\0\0\0\0\0",
    ]
    .concat();
    for (id, kind, body) in [
        (
            65537u32,
            b"hvc1\0".as_slice(),
            &EMBEDDED[start..start + PRIMARY_LEN],
        ),
        (65539, b"Exif\0", exif.as_slice()),
        (
            65540,
            b"mime\0application/rdf+xml\0",
            b"<x:xmpmeta>tile</x:xmpmeta>",
        ),
        (65538, b"grid\0", &[0, 0, 0, 0, 1, 44, 0, 150]),
    ] {
        let id = id.to_be_bytes();
        info.extend(atom(b"infe", &[&[3, 0, 0, 0], &id, &[0; 2], kind]));
        locations.extend(id);
        let chunks = body.chunks(if kind == b"Exif\0" { 20 } else { 512 });
        locations.extend([0, 1, 0, 0, 0, chunks.len() as u8]);
        for chunk in chunks {
            locations.extend((data.len() as u32).to_be_bytes());
            let length = if kind == b"grid\0" {
                grid_length
            } else {
                chunk.len() as u32
            };
            locations.extend(length.to_be_bytes());
            data.extend(chunk);
            if kind != b"grid\0" {
                data.push(0xff);
            }
        }
    }
    let idat = atom(b"idat", &[&data]);
    let iloc = atom(
        b"iloc",
        &[&[2, 0, 0, 0, 0x44, 0], &4u32.to_be_bytes(), &locations],
    );
    let iinf = atom(b"iinf", &[wide, &4u32.to_be_bytes(), &info]);
    let reference =
        |tag, from: u32, to: u32| atom(tag, &[&from.to_be_bytes(), &[0, 1], &to.to_be_bytes()]);
    let iref = atom(
        b"iref",
        &[
            wide,
            &reference(b"dimg", 65538, 65537),
            &reference(b"cdsc", 65539, 65538),
            &reference(b"cdsc", 65540, 65537),
        ],
    );
    let ispe = |w: u32, h: u32| atom(b"ispe", &[zero, &w.to_be_bytes(), &h.to_be_bytes()]);
    let mut icc = [0u8; 132];
    icc[..4].copy_from_slice(&132u32.to_be_bytes());
    icc[16..20].copy_from_slice(b"RGB ");
    icc[36..40].copy_from_slice(b"acsp");
    let ipco = atom(
        b"ipco",
        &[
            &ispe(320, 160),
            &ispe(300, 150),
            &atom(b"irot", &[&[1]]),
            &atom(b"imir", &[&[0]]),
            &atom(b"colr", &[b"prof", &icc]),
            &EMBEDDED[config..config + 120],
        ],
    );
    let ipma = atom(
        b"ipma",
        &[
            &[1, 0, 0, 1],
            &2u32.to_be_bytes(),
            &65537u32.to_be_bytes(),
            &[2, 0, 1, 128, 6],
            &65538u32.to_be_bytes(),
            &[4, 0, 2, 128, 3, 0, 4, 0, 5],
        ],
    );
    let iprp = atom(b"iprp", &[&ipco, &ipma]);
    let meta = atom(
        b"meta",
        &[zero, &hdlr, &pitm, &iinf, &iloc, &iref, &iprp, &idat],
    );
    [ftyp, meta].concat()
}

fn after(bytes: &[u8], needle: &[u8]) -> usize {
    bytes
        .windows(needle.len())
        .position(|window| window == needle)
        .unwrap()
        + needle.len()
}

#[test]
fn grid_metadata_follows_the_primary_and_preserves_source_geometry() {
    for ext in ["HEIC", "heIF", "Avif"] {
        assert!(supported_extension(ext));
    }
    let bytes = grid();
    let info = probe(&bytes).unwrap();
    assert_eq!((info.width, info.height), (300, 150));
    assert_eq!(info.format, "heic");
    let image = prepare_media(&bytes, "avif", 0).unwrap();
    let unrotated =
        icatalog_media::prepare_media_with_orientation(&bytes, "heic", 256, Some(1)).unwrap();
    assert_eq!(
        (unrotated.thumbnail.width, unrotated.thumbnail.height),
        (256, 128)
    );
    let rgb = image::load_from_memory(&unrotated.thumbnail.bytes)
        .unwrap()
        .into_rgb8();
    assert!(rgb.get_pixel(32, 64)[0] > 200 && rgb.get_pixel(32, 64)[2] < 40);
    assert!(rgb.get_pixel(224, 64)[2] > 200 && rgb.get_pixel(224, 64)[0] < 40);
    assert_eq!(image.format, info.format);
    assert_eq!(image.metadata_errors, 0);
    assert_eq!(image.exif.make.as_deref(), Some("ABC"));
    assert_eq!(image.exif.orientation, Some(5));
    assert_eq!(image.color, read_color_info(&bytes).unwrap());
    assert_eq!(image.color.model.as_deref(), Some("RGB"));
    assert!(image.xmp_packet.is_none());
    assert!(xmp_packet(&bytes).is_none());
    assert_eq!(image.source, "rendered");
    assert!(image.thumbnail.orientation_applied);
    assert_eq!((image.thumbnail.width, image.thumbnail.height), (128, 256));
    let mut avif = bytes.clone();
    let brand = after(&avif, b"ftyp");
    let codec = after(&avif, b"hvc1") - 4;
    avif[brand..brand + 4].copy_from_slice(b"avif");
    avif[brand + 12..brand + 16].copy_from_slice(b"avif");
    avif[codec..codec + 4].copy_from_slice(b"av01");
    assert!(prepare_media(&avif, "heif", 1920).is_err());
    assert_eq!(prepare_media(&bytes, "", 64).unwrap().thumbnail.height, 64);
}

#[test]
fn zero_length_grid_ends_at_idat_even_with_trailing_file_data() {
    let mut bytes = grid_with_length(0);
    bytes.extend(atom(b"free", &[b"outside idat"]));
    let expected = prepare_media(&grid(), "heic", 256).unwrap();
    let actual = prepare_media(&bytes, "heic", 256).unwrap();
    assert_eq!(actual.thumbnail, expected.thumbnail);
    assert!(probe(&grid_with_length(9)).is_err());
}

#[test]
fn malformed_optional_exif_does_not_discard_a_good_still() {
    let mut bytes = grid();
    let start = after(&bytes, b"Exif\0\0II") - 12;
    bytes[start..start + 4].fill(255);
    let image = prepare_media(&bytes, "heic", 256).unwrap();
    assert_eq!(image.metadata_errors, 1);
    assert!(image.exif.make.is_none());
    assert_eq!(image.exif.orientation, Some(5));
}

#[test]
fn rejects_truncation_invalid_extents_and_misdirected_associations() {
    let bytes = grid();
    for end in 0..bytes.len() {
        assert!(probe(&bytes[..end]).is_err());
    }
    for (needle, offset, value) in [
        (b"ftyp".as_slice(), 0, b"avis".as_slice()),
        (b"pitm", 4, &0u32.to_be_bytes()),
        (b"iloc", 20, &u32::MAX.to_be_bytes()),
        (b"iloc", 4, &[0x84]),
        (b"dimg", 6, &65538u32.to_be_bytes()),
        (b"ipma", 22, &[127]),
        (b"idat", bytes.len() - after(&bytes, b"idat") - 6, &[3]),
        (b"irot", 0, &[4]),
        (b"meta", 0, &[255]),
    ] {
        let mut changed = bytes.clone();
        let start = after(&bytes, needle) + offset;
        changed[start..start + value.len()].copy_from_slice(value);
        assert!(probe(&changed).is_err(), "{needle:?}");
    }
    assert!(prepare_media(b"anything", "heic", 256).is_err());
    assert!(probe(&[bytes.clone(), atom(b"moov", &[])].concat()).is_err());
    assert!(probe(
        &[
            bytes,
            1u32.to_be_bytes().to_vec(),
            b"free".to_vec(),
            u64::MAX.to_be_bytes().to_vec()
        ]
        .concat()
    )
    .is_err());
}

#[test]
fn coincidental_ftyp_in_a_jpeg_comment_keeps_the_raster_path() {
    let image = image::RgbImage::new(12, 8);
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
        .encode_image(&image)
        .unwrap();
    let mut file = vec![0xff, 0xd8, 0xff, 0xfe, 0x66, 0x74, b'y', b'p'];
    file.extend(vec![0; 0x6670]);
    file.extend_from_slice(&jpeg[2..]);
    assert_eq!(&file[4..8], b"ftyp");
    assert_eq!(probe(&file).unwrap().format, "jpeg");
    assert_eq!(
        read_color_info(&file).unwrap().model.as_deref(),
        Some("RGB")
    );
    for ext in ["jpg", "heic", "heif", "avif"] {
        let prepared = prepare_media(&file, ext, 256).unwrap();
        assert_eq!(prepared.format, "jpeg");
    }
}

#[test]
fn embedded_grid_and_larger_primary_preview_are_distinct() {
    let grid = prepare_media(EMBEDDED, "HEIF", 256).unwrap();
    assert_eq!(grid.source, "heif_thumbnail");
    assert_eq!((grid.thumbnail.width, grid.thumbnail.height), (256, 128));
    let full = prepare_media(EMBEDDED, "HEIC", 1920).unwrap();
    assert_eq!(full.source, "rendered");
    assert_eq!((full.thumbnail.width, full.thumbnail.height), (320, 160));
    let rotated =
        icatalog_media::prepare_media_with_orientation(EMBEDDED, "heic", 256, Some(6)).unwrap();
    assert_eq!(
        (rotated.thumbnail.width, rotated.thumbnail.height),
        (128, 256)
    );
    let mut corrupt = EMBEDDED.to_vec();
    let start = after(EMBEDDED, b"mdat");
    corrupt[start..start + 12].fill(255);
    let fallback = prepare_media(&corrupt, "heic", 1920).unwrap();
    assert_eq!(fallback.thumbnail, grid.thumbnail);
    corrupt[start + PRIMARY_LEN..].fill(255);
    assert!(prepare_media(&corrupt, "heic", 256).is_err());
}

// Lossless alternating transparent black and opaque white columns. A white
// background must give white at every scale, including the stored preview.
const ALPHA: &[u8] = include_bytes!("heif/alpha.avif");

#[test]
fn composite_before_resizing_transparent_stills() {
    for (edge, height) in [(256, 2), (1920, 16)] {
        let image = prepare_media(ALPHA, "avif", edge).unwrap();
        let rgb = image::load_from_memory(&image.thumbnail.bytes)
            .unwrap()
            .into_rgb8();
        assert_eq!(rgb.dimensions(), (edge, height));
        assert!(rgb.as_raw().iter().all(|v| *v >= 253));
    }
}

#[test]
fn alpha_requires_local_media_extents() {
    // This fixture has two version-0 iloc entries with 32-bit base, offset
    // and length fields. Move only the second (alpha) item out of mdat.
    let second = after(ALPHA, b"iloc") + 8 + 18;
    assert_eq!(&ALPHA[second..second + 4], &[0, 2, 0, 0]);
    let mut external = ALPHA.to_vec();
    external[second + 3] = 1;
    let mut free = ALPHA.to_vec();
    let base = second + 4;
    let split = u32::from_be_bytes(free[base..base + 4].try_into().unwrap()) as usize;
    let mdat = after(&free, b"mdat") - 8;
    free[mdat..mdat + 4].copy_from_slice(&((split - mdat) as u32).to_be_bytes());
    free[base..base + 4].copy_from_slice(&((split + 8) as u32).to_be_bytes());
    let tail = free.split_off(split);
    free.extend(atom(b"free", &[&tail]));
    for invalid in [external, free] {
        assert!(probe(&invalid).is_err());
        assert!(prepare_media(&invalid, "avif", 256).is_err());
        assert!(prepare_media(&invalid, "avif", 1920).is_err());
    }
}

#[test]
fn zero_offset_exif_with_app1_prefix_preserves_camera_metadata() {
    let mut bytes = grid();
    let offset = after(&bytes, b"Exif\0\0II") - 12;
    bytes[offset..offset + 4].fill(0);
    let image = prepare_media(&bytes, "heic", 256).unwrap();
    assert_eq!(image.exif.make.as_deref(), Some("ABC"));
    assert_eq!(image.metadata_errors, 0);
}

#[test]
fn tiled_alpha_is_composited_and_validated_per_tile() {
    // Each tile has its own alpha item. Alternate transparent columns with
    // red on the left and blue on the right, giving pink and pale blue.
    let bytes = include_bytes!("heif/alpha-grid.avif");
    let image = prepare_media(bytes, "avif", 128).unwrap();
    let rgb = image::load_from_memory(&image.thumbnail.bytes)
        .unwrap()
        .into_rgb8();
    assert_eq!(rgb.dimensions(), (128, 64));
    let pink = rgb.get_pixel(32, 16).0;
    let blue = rgb.get_pixel(96, 16).0;
    assert!(
        pink[0] > 250 && pink[1].abs_diff(128) < 5 && pink[2].abs_diff(128) < 5,
        "{pink:?}"
    );
    assert!(
        blue[2] > 250 && blue[1].abs_diff(128) < 5 && blue[0].abs_diff(128) < 5,
        "{blue:?}"
    );

    // Mark the last tile's mask external in the version-1 iloc table.
    let mut external = bytes.to_vec();
    let last = after(bytes, b"iloc") + 8 + 4 * 20;
    assert_eq!(&bytes[last..last + 6], &[0, 5, 0, 0, 0, 0]);
    external[last + 5] = 1;
    assert!(prepare_media(&external, "avif", 128).is_err());
}

#[test]
fn prediction_images_also_require_local_extents() {
    let mut bytes = EMBEDDED.to_vec();
    let end = after(&bytes, b"thmb");
    // Make item 2 a prediction input to the primary instead of a thumbnail.
    bytes[end - 4..end + 6].copy_from_slice(b"pred\0\x01\0\x01\0\x02");
    assert!(probe(&bytes).is_ok());
    let second = after(&bytes, b"iloc") + 8 + 18;
    assert_eq!(&bytes[second..second + 4], &[0, 2, 0, 0]);
    bytes[second + 3] = 1;
    assert!(probe(&bytes).is_err());
}
