//! Media decode, metadata extraction and thumbnails (decision D8).
//! Bytes/seekable reader in, plain data out; depends on no other workspace crate.

#[cfg(all(feature = "descriptions", not(target_arch = "wasm32")))]
pub mod blip;
#[cfg(all(feature = "descriptions", not(target_arch = "wasm32")))]
pub mod caption_model;
pub mod clip;
mod color;
mod craft_documents;
mod extensions;
#[cfg(all(feature = "descriptions", not(target_arch = "wasm32")))]
pub mod florence2;
mod heif;
mod indesign;
pub mod moko;
mod prepare;
pub mod procreate;
pub mod ptg;
pub mod reb;
#[cfg(all(feature = "descriptions", not(target_arch = "wasm32")))]
pub mod siglip2;
#[cfg(all(feature = "descriptions", not(target_arch = "wasm32")))]
pub mod smolvlm;
mod zip_preview;
pub use extensions::{is_raw_extension, supported_extension};
pub use prepare::{prepare_media, prepare_media_with_orientation, PreparedMedia};
mod raw;
pub use color::{read_color_info, ColorInfo};
pub use raw::{is_raw, raw_dimensions, raw_preview};
mod xmp;
pub use xmp::{parse_xmp, read_xmp, xmp_packet, XmpData};

use std::fmt;
use std::io::{BufRead, Cursor, Read, Seek};

use exif::{In, Tag, Value};
use image::{metadata::Orientation, DynamicImage, ImageFormat, ImageReader, Limits};
use sha2::{Digest, Sha256};

/// Canonical grid thumbnail long edge, in pixels.
pub const GRID_LONG_EDGE: u32 = 256;
/// Default generator version for thumbnails and stored previews.
pub const GENERATOR_VERSION: i64 = 3;

/// Use the detected catalogue format so a decoder fix only renews affected media.
pub fn generator_version(format: Option<&str>) -> i64 {
    match format {
        Some("heic" | "avif") => 4,
        _ => GENERATOR_VERSION,
    }
}

const MAX_DIM: u32 = 1_000_000;

/// Errors from media decoding and metadata extraction.
#[derive(Debug)]
pub enum MediaError {
    Decode(String),
    Exif(String),
    Unsupported(String),
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MediaError::Decode(m) => write!(f, "decode error: {m}"),
            MediaError::Exif(m) => write!(f, "exif error: {m}"),
            MediaError::Unsupported(m) => write!(f, "unsupported: {m}"),
        }
    }
}

impl std::error::Error for MediaError {}

impl From<image::ImageError> for MediaError {
    fn from(e: image::ImageError) -> Self {
        MediaError::Decode(e.to_string())
    }
}

impl From<exif::Error> for MediaError {
    fn from(e: exif::Error) -> Self {
        MediaError::Exif(e.to_string())
    }
}

impl From<std::io::Error> for MediaError {
    fn from(e: std::io::Error) -> Self {
        MediaError::Decode(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, MediaError>;

/// Basic image geometry/format, read from the header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageInfo {
    pub format: String,
    pub width: i64,
    pub height: i64,
}

/// Normalised EXIF-derived metadata (mirrors the `asset_meta` columns).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExifData {
    pub captured_local: Option<String>,
    pub tz_offset_min: Option<i64>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub focal_length_mm: Option<f64>,
    pub f_number: Option<f64>,
    pub exposure_s: Option<f64>,
    pub iso: Option<i64>,
    pub gps_lat: Option<f64>,
    pub gps_lon: Option<f64>,
    pub orientation: Option<i64>,
}

/// A generated grid thumbnail (encoded bytes + geometry).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumbnail {
    pub format: String,
    pub width: i64,
    pub height: i64,
    pub orientation_applied: bool,
    pub bytes: Vec<u8>,
}

/// A decoded image as tightly-packed RGBA8 rows, ready for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn format_name(f: ImageFormat) -> String {
    match f {
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Png => "png",
        ImageFormat::Gif => "gif",
        ImageFormat::WebP => "webp",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        ImageFormat::Tga => "tga",
        ImageFormat::Pnm => "pnm",
        other => other.extensions_str().first().copied().unwrap_or("unknown"),
    }
    .to_owned()
}

fn check_dims(w: u32, h: u32) -> Result<()> {
    if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM {
        return Err(MediaError::Decode(format!("invalid dimensions {w}x{h}")));
    }
    Ok(())
}

/// Read format and dimensions from the image header.
pub fn probe(bytes: &[u8]) -> Result<ImageInfo> {
    if heif::candidate(bytes) {
        return Ok(heif::read(bytes)?.info);
    }
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let format = reader
        .format()
        .ok_or_else(|| MediaError::Decode("unrecognised image format".to_owned()))?;
    let (w, h) = reader.into_dimensions()?;
    check_dims(w, h)?;
    Ok(ImageInfo {
        format: format_name(format),
        width: i64::from(w),
        height: i64::from(h),
    })
}

fn ascii(v: &Value) -> Option<String> {
    if let Value::Ascii(parts) = v {
        let s = String::from_utf8_lossy(parts.first()?).into_owned();
        let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        if !s.is_empty() {
            return Some(s.to_owned());
        }
    }
    None
}

fn rational(v: &Value, idx: usize) -> Option<f64> {
    let r = match v {
        Value::Rational(r) => r.get(idx)?.to_f64(),
        Value::SRational(r) => r.get(idx)?.to_f64(),
        _ => return None,
    };
    r.is_finite().then_some(r)
}

/// `YYYY:MM:DD HH:MM:SS` -> `YYYY-MM-DDTHH:MM:SS`.
fn exif_datetime_to_iso(s: &str) -> Option<String> {
    let b = s.trim().as_bytes();
    if b.len() != 19 {
        return None;
    }
    for (i, c) in b.iter().enumerate() {
        let ok = match i {
            4 | 7 | 13 | 16 => *c == b':',
            10 => *c == b' ',
            _ => c.is_ascii_digit(),
        };
        if !ok {
            return None;
        }
    }
    let t = s.trim();
    Some(format!(
        "{}-{}-{}T{}",
        t.get(0..4)?,
        t.get(5..7)?,
        t.get(8..10)?,
        t.get(11..19)?
    ))
}

/// `+HH:MM` / `-HH:MM` -> minutes.
fn offset_to_minutes(s: &str) -> Option<i64> {
    let s = s.trim();
    let sign = match s.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let rest = s.get(1..)?;
    let (h, m) = rest.split_once(':')?;
    let h: i64 = h.parse().ok()?;
    let m: i64 = m.parse().ok()?;
    if !(0..=14).contains(&h) || !(0..60).contains(&m) {
        return None;
    }
    Some(sign * (h * 60 + m))
}

fn gps_coord(v: &Value, reference: Option<String>, neg: char) -> Option<f64> {
    let d = rational(v, 0)?;
    let m = rational(v, 1).unwrap_or(0.0);
    let s = rational(v, 2).unwrap_or(0.0);
    let mut deg = d + m / 60.0 + s / 3600.0;
    if reference.is_some_and(|r| r.to_ascii_uppercase().starts_with(neg)) {
        deg = -deg;
    }
    deg.is_finite().then_some(deg)
}

/// Extract normalised EXIF metadata. A source without EXIF yields defaults.
pub fn read_exif<R: BufRead + Seek>(mut src: R) -> Result<ExifData> {
    let exif = match exif::Reader::new().read_from_container(&mut src) {
        Ok(e) => e,
        Err(exif::Error::NotFound(_)) => return Ok(ExifData::default()),
        Err(e) => return Err(MediaError::from(e)),
    };
    let get = |t: Tag| exif.get_field(t, In::PRIMARY).map(|f| &f.value);
    let text = |t: Tag| get(t).and_then(ascii);
    let num = |t: Tag| get(t).and_then(|v| rational(v, 0));
    let uint = |t: Tag| get(t).and_then(|v| v.get_uint(0)).map(i64::from);

    let gps_lat = get(Tag::GPSLatitude).and_then(|v| gps_coord(v, text(Tag::GPSLatitudeRef), 'S'));
    let gps_lon =
        get(Tag::GPSLongitude).and_then(|v| gps_coord(v, text(Tag::GPSLongitudeRef), 'W'));

    Ok(ExifData {
        captured_local: text(Tag::DateTimeOriginal).and_then(|s| exif_datetime_to_iso(&s)),
        tz_offset_min: text(Tag::OffsetTimeOriginal).and_then(|s| offset_to_minutes(&s)),
        make: text(Tag::Make),
        model: text(Tag::Model),
        lens: text(Tag::LensModel),
        focal_length_mm: num(Tag::FocalLength),
        f_number: num(Tag::FNumber),
        exposure_s: num(Tag::ExposureTime),
        iso: uint(Tag::PhotographicSensitivity).or_else(|| uint(Tag::ISOSpeed)),
        gps_lat,
        gps_lon,
        orientation: uint(Tag::Orientation),
    })
}

/// Decode `bytes` and produce a JPEG grid thumbnail with the given long edge.
pub fn thumbnail_jpeg(bytes: &[u8], long_edge: u32) -> Result<Thumbnail> {
    thumbnail_jpeg_with_orientation(bytes, long_edge, None)
}

fn exif_orientation(value: Option<i64>) -> Option<Orientation> {
    value
        .and_then(|v| u8::try_from(v).ok())
        .and_then(Orientation::from_exif)
}

/// Generate a JPEG thumbnail with the asset's EXIF orientation (1–8) applied.
/// Missing or invalid orientation leaves pixels unchanged. Geometry describes
/// the resulting pixels; source dimensions and metadata remain unchanged.
pub fn thumbnail_jpeg_with_orientation(
    bytes: &[u8],
    long_edge: u32,
    orientation: Option<i64>,
) -> Result<Thumbnail> {
    encode_thumbnail(decode_image(bytes)?, long_edge, orientation)
}

fn thumbnail_size(w: u32, h: u32, long_edge: u32) -> (u32, u32) {
    let long_edge = if long_edge == 0 {
        GRID_LONG_EDGE
    } else {
        long_edge
    };
    let long = w.max(h).max(1);
    let target = long_edge.min(long);
    let scale = |d: u32| -> u32 {
        let v = (u64::from(d) * u64::from(target) + u64::from(long) / 2) / u64::from(long);
        u32::try_from(v).unwrap_or(target).max(1)
    };
    (scale(w), scale(h))
}

fn encode_thumbnail(
    img: DynamicImage,
    long_edge: u32,
    orientation: Option<i64>,
) -> Result<Thumbnail> {
    let (tw, th) = thumbnail_size(img.width(), img.height(), long_edge);
    let rgb = image::DynamicImage::ImageRgb8(img.to_rgb8());
    let small = image::imageops::resize(&rgb, tw, th, image::imageops::FilterType::Triangle);
    // Transform the small pixels rather than allocating a rotated full-size image.
    let mut small = DynamicImage::ImageRgba8(small);
    let orientation = exif_orientation(orientation);
    if let Some(orientation) = orientation {
        small.apply_orientation(orientation);
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80).encode_image(&small)?;
    Ok(Thumbnail {
        format: "jpeg".to_owned(),
        width: i64::from(small.width()),
        height: i64::from(small.height()),
        orientation_applied: orientation.is_some(),
        bytes: out,
    })
}

/// Decode `bytes` to RGBA8 for display, bounded by [`Limits`].
pub fn decode_rgba(bytes: &[u8]) -> Result<DecodedImage> {
    decode_rgba_with_orientation(bytes, None)
}

#[cfg(feature = "app-icon")]
pub mod icons;
#[cfg(feature = "app-icon")]
pub use icons::app_icon;

fn preview_reader(bytes: &[u8]) -> ImageReader<Cursor<&[u8]>> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
    let mut limits = Limits::default();
    limits.max_image_width = Some(1920);
    limits.max_image_height = Some(1920);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    reader
}

fn check_preview_dimensions(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 || width > 1920 || height > 1920 {
        return Err(MediaError::Decode(
            "invalid stored preview dimensions".into(),
        ));
    }
    Ok(())
}

/// Validate a stored JPEG preview header without decoding its pixels.
pub fn preview_dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    let (width, height) = preview_reader(bytes).into_dimensions()?;
    check_preview_dimensions(width, height)?;
    Ok((width, height))
}

/// Decode an already oriented stored JPEG preview, bounded before pixel allocation.
/// Catalogue previews have a maximum long edge of 1920 pixels.
pub fn decode_preview_rgba(bytes: &[u8]) -> Result<DecodedImage> {
    let img = preview_reader(bytes).decode()?;
    let (width, height) = (img.width(), img.height());
    check_preview_dimensions(width, height)?;
    Ok(DecodedImage {
        width,
        height,
        rgba: img.to_rgba8().into_raw(),
    })
}

/// Decode display pixels, applying an unapplied asset EXIF orientation (1–8).
/// Pass `None` when the stored thumbnail already has orientation applied.
pub fn decode_rgba_with_orientation(
    bytes: &[u8],
    orientation: Option<i64>,
) -> Result<DecodedImage> {
    let mut img = decode_image(bytes)?;
    if let Some(orientation) = exif_orientation(orientation) {
        img.apply_orientation(orientation);
    }
    let rgba = img.to_rgba8();
    Ok(DecodedImage {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

/// Check a generated grid JPEG before reusing it. Check the end marker too,
/// since a tolerant decoder can return pixels for a truncated image.
pub fn valid_grid_jpeg(bytes: &[u8], width: i64, height: i64) -> bool {
    let edge = i64::from(GRID_LONG_EDGE);
    (1..=edge).contains(&width)
        && (1..=edge).contains(&height)
        && bytes.starts_with(&[0xff, 0xd8, 0xff])
        && bytes.ends_with(&[0xff, 0xd9])
        && decode_thumbnail_rgba_with_orientation(bytes, None)
            .is_ok_and(|img| (i64::from(img.width), i64::from(img.height)) == (width, height))
}

/// Decode a stored grid thumbnail with limits applied before pixel allocation.
/// This is narrower than the general source-media decoder used by import.
pub fn decode_thumbnail_rgba_with_orientation(
    bytes: &[u8],
    orientation: Option<i64>,
) -> Result<DecodedImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let mut img = reader.decode()?;
    if img.width() == 0 || img.height() == 0 || img.width() > 1024 || img.height() > 1024 {
        return Err(MediaError::Decode(
            "invalid stored thumbnail dimensions".into(),
        ));
    }
    if let Some(orientation) = exif_orientation(orientation) {
        img.apply_orientation(orientation);
    }
    let rgba = img.to_rgba8();
    Ok(DecodedImage {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

fn decode_image(bytes: &[u8]) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(50_000);
    limits.max_image_height = Some(50_000);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode()?;
    let (w, h) = (img.width(), img.height());
    check_dims(w, h)?;
    Ok(img)
}

/// SHA-256 of `bytes` as `sha256:<lowercase hex>`.
pub fn content_hash(bytes: &[u8]) -> String {
    format_content_hash(&Sha256::digest(bytes))
}

/// SHA-256 of a reader without retaining its bytes; also returns bytes read.
/// Callers can wrap the reader in `take` to enforce their own size limit.
pub fn content_hash_reader(mut reader: impl Read) -> std::io::Result<(String, u64)> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut count = 0u64;
    loop {
        let n = match reader.read(&mut buffer) {
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if n == 0 {
            break;
        }
        count = count
            .checked_add(u64::try_from(n).map_err(std::io::Error::other)?)
            .ok_or_else(|| std::io::Error::other("content length exceeds u64"))?;
        let chunk = buffer
            .get(..n)
            .ok_or_else(|| std::io::Error::other("reader returned an oversized chunk"))?;
        hasher.update(chunk);
    }
    Ok((format_content_hash(&hasher.finalize()), count))
}

fn format_content_hash(digest: &[u8]) -> String {
    let mut s = String::from("sha256:");
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageEncoder, RgbaImage};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 7, 255])
        });
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8)
            .unwrap();
        out
    }

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 7, 255])
        }))
        .to_rgb8();
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut out)
            .encode_image(&img)
            .unwrap();
        out
    }

    #[test]
    fn probe_png_and_jpeg() {
        let p = probe(&png(8, 4)).unwrap();
        assert_eq!((p.format.as_str(), p.width, p.height), ("png", 8, 4));
        let j = probe(&jpeg(8, 4)).unwrap();
        assert_eq!((j.format.as_str(), j.width, j.height), ("jpeg", 8, 4));
    }

    #[test]
    fn streamed_content_hash_matches_in_memory_hash() {
        let bytes = vec![0x5a; 200_000];
        let (hash, count) = content_hash_reader(Cursor::new(&bytes)).unwrap();
        assert_eq!(count, bytes.len() as u64);
        assert_eq!(hash, content_hash(&bytes));
        let (limited, count) = content_hash_reader(Cursor::new(&bytes).take(17)).unwrap();
        assert_eq!(count, 17);
        assert_eq!(limited, content_hash(&bytes[..17]));
    }

    #[test]
    fn probe_garbage_is_decode_error() {
        assert!(matches!(probe(b"not an image"), Err(MediaError::Decode(_))));
    }

    #[test]
    fn thumbnail_resizes_and_keeps_aspect() {
        let t = thumbnail_jpeg(&jpeg(1000, 400), 256).unwrap();
        assert_eq!(t.format, "jpeg");
        assert!(!t.bytes.is_empty());
        assert!(!t.orientation_applied);
        let back = image::load_from_memory(&t.bytes).unwrap();
        assert_eq!(i64::from(back.width()), t.width);
        assert!(t.width <= 256 && t.height > 0 && t.width > 0);
        assert!((t.height - 102).abs() <= 1);
    }

    #[test]
    fn thumbnail_zero_edge_uses_default() {
        let t = thumbnail_jpeg(&png(1000, 400), 0).unwrap();
        assert_eq!(t.width, i64::from(GRID_LONG_EDGE));
    }

    #[test]
    fn thumbnail_does_not_upscale_and_rejects_garbage() {
        let t = thumbnail_jpeg(&png(8, 4), 256).unwrap();
        assert_eq!((t.width, t.height), (8, 4));
        assert!(thumbnail_jpeg(b"junk", 256).is_err());
    }

    #[test]
    fn decode_rgba_geometry_and_garbage() {
        let d = decode_rgba(&png(8, 4)).unwrap();
        assert_eq!((d.width, d.height), (8, 4));
        assert_eq!(d.rgba.len(), 8 * 4 * 4);
        assert!(decode_rgba(b"not an image").is_err());
    }

    /// Six distinct grey blocks: A B C / D E F. Large blocks survive JPEG loss.
    fn orientation_fixture() -> Vec<u8> {
        let img = image::RgbImage::from_fn(96, 64, |x, y| {
            image::Rgb([20 + ((y / 32) * 3 + x / 32) as u8 * 40; 3])
        });
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(img.as_raw(), 96, 64, image::ExtendedColorType::Rgb8)
            .unwrap();
        out
    }

    #[test]
    fn all_exif_orientations_transform_display_and_thumbnail_pixels() {
        let bytes = orientation_fixture();
        // Expected block order in display coordinates, independent of image's
        // transform implementation. Orientations 5–8 swap the axes.
        for (orientation, order) in [
            (1, [0, 1, 2, 3, 4, 5]),
            (2, [2, 1, 0, 5, 4, 3]),
            (3, [5, 4, 3, 2, 1, 0]),
            (4, [3, 4, 5, 0, 1, 2]),
            (5, [0, 3, 1, 4, 2, 5]),
            (6, [3, 0, 4, 1, 5, 2]),
            (7, [5, 2, 4, 1, 3, 0]),
            (8, [2, 5, 1, 4, 0, 3]),
        ] {
            let (cols, rows) = if orientation < 5 { (3, 2) } else { (2, 3) };
            let display = decode_rgba_with_orientation(&bytes, Some(orientation)).unwrap();
            assert_eq!((display.width, display.height), (cols * 32, rows * 32));
            let thumb = thumbnail_jpeg_with_orientation(&bytes, 48, Some(orientation)).unwrap();
            assert!(thumb.orientation_applied);
            assert_eq!(
                (thumb.width, thumb.height),
                (i64::from(cols * 16), i64::from(rows * 16))
            );
            // Encoded geometry must match the stored dimensions, and decoding
            // already oriented bytes must not apply a second transformation.
            let decoded = decode_rgba(&thumb.bytes).unwrap();
            assert_eq!(
                (i64::from(decoded.width), i64::from(decoded.height)),
                (thumb.width, thumb.height)
            );
            for (index, block) in order.into_iter().enumerate() {
                let index = index as u32;
                let expected = 20 + block * 40;
                for (pixels, edge, tolerance) in [(&display, 32, 0), (&decoded, 16, 5)] {
                    let x = (index % cols) * edge + edge / 2;
                    let y = (index / cols) * edge + edge / 2;
                    let offset = ((y * pixels.width + x) * 4) as usize;
                    assert!(
                        (i32::from(pixels.rgba[offset]) - expected).abs() <= tolerance,
                        "orientation {orientation}, block {index}"
                    );
                }
            }
        }
    }

    #[test]
    fn missing_and_hostile_orientations_leave_pixels_unchanged() {
        let bytes = orientation_fixture();
        let display = decode_rgba(&bytes).unwrap();
        let thumb = thumbnail_jpeg(&bytes, 48).unwrap();
        for orientation in [
            None,
            Some(i64::MIN),
            Some(-1),
            Some(0),
            Some(9),
            Some(262),
            Some(i64::MAX),
        ] {
            assert_eq!(
                decode_rgba_with_orientation(&bytes, orientation).unwrap(),
                display
            );
            assert_eq!(
                thumbnail_jpeg_with_orientation(&bytes, 48, orientation).unwrap(),
                thumb
            );
        }
        assert!(!thumb.orientation_applied);
        assert!(thumbnail_jpeg_with_orientation(b"junk", 256, Some(6)).is_err());
        assert!(decode_rgba_with_orientation(b"junk", Some(6)).is_err());
        let small = thumbnail_jpeg_with_orientation(&png(8, 4), 0, Some(6)).unwrap();
        assert_eq!((small.width, small.height), (4, 8));
    }

    #[test]
    fn hash_is_stable_and_formatted() {
        let a = content_hash(b"abc");
        assert_eq!(a, content_hash(b"abc"));
        assert_ne!(a, content_hash(b"abd"));
        assert!(a.starts_with("sha256:"));
        assert_eq!(a.len(), 71);
        assert_eq!(
            a,
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn exif_absent_is_default() {
        let d = read_exif(Cursor::new(jpeg(8, 4))).unwrap();
        assert_eq!(d, ExifData::default());
    }

    #[test]
    fn exif_hand_built_tiff() {
        let mut t: Vec<u8> = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
        t.extend_from_slice(&2u16.to_le_bytes());
        // Make, ASCII, count 6, offset 38
        t.extend_from_slice(&0x010Fu16.to_le_bytes());
        t.extend_from_slice(&2u16.to_le_bytes());
        t.extend_from_slice(&6u32.to_le_bytes());
        t.extend_from_slice(&38u32.to_le_bytes());
        // ExifIFD pointer -> 44
        t.extend_from_slice(&0x8769u16.to_le_bytes());
        t.extend_from_slice(&4u16.to_le_bytes());
        t.extend_from_slice(&1u32.to_le_bytes());
        t.extend_from_slice(&44u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(b"Canon\0");
        t.extend_from_slice(&1u16.to_le_bytes());
        // DateTimeOriginal, ASCII, count 20, offset 62
        t.extend_from_slice(&0x9003u16.to_le_bytes());
        t.extend_from_slice(&2u16.to_le_bytes());
        t.extend_from_slice(&20u32.to_le_bytes());
        t.extend_from_slice(&62u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());
        t.extend_from_slice(b"2020:02:03 04:05:06\0");
        let d = read_exif(Cursor::new(t)).unwrap();
        assert_eq!(d.make.as_deref(), Some("Canon"));
        assert_eq!(d.captured_local.as_deref(), Some("2020-02-03T04:05:06"));
    }

    #[test]
    fn helper_parsing() {
        assert_eq!(offset_to_minutes("+05:30"), Some(330));
        assert_eq!(offset_to_minutes("-08:00"), Some(-480));
        assert_eq!(offset_to_minutes("bogus"), None);
        assert_eq!(exif_datetime_to_iso("bad"), None);
        assert_eq!(exif_datetime_to_iso("é:::::::::::::::::"), None);
    }

    #[test]
    fn stored_thumbnail_rejects_compressed_oversized_geometry_before_decode() {
        let small = png(16, 8);
        let decoded = decode_thumbnail_rgba_with_orientation(&small, Some(6)).unwrap();
        assert_eq!((decoded.width, decoded.height), (8, 16));
        let wide = png(1025, 1);
        assert!(decode_thumbnail_rgba_with_orientation(&wide, None).is_err());
    }
}
