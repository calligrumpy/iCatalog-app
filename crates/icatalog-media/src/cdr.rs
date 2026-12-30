//! CorelDRAW's saved drawing thumbnail (craft-cdr provenance R75–R76).
use crate::{MediaError, Result};
use image::DynamicImage;

const MAX_PREVIEW: usize = 64 * 1024 * 1024;
const MAX_CHUNKS: usize = 65_536;

// Craft can salvage a DISP even in a truncated RIFF. Require complete framing
// for replacements, and bound the DIB before Craft allocates its BMP copy.
fn check_riff(bytes: &[u8]) -> Result<()> {
    let invalid = || MediaError::Decode("invalid CorelDRAW RIFF framing".into());
    let (size, form) = bytes
        .get(4..)
        .and_then(<[u8]>::split_first_chunk::<4>)
        .ok_or_else(invalid)?;
    if u32::from_le_bytes(*size) as usize != form.len()
        || !(form.starts_with(b"CDR") || form.starts_with(b"cdr"))
    {
        return Err(invalid());
    }
    let mut chunks = form.get(4..).ok_or_else(invalid)?;
    let mut remaining = MAX_CHUNKS;
    while !chunks.is_empty() {
        if remaining == 0 {
            return Err(MediaError::Decode("too many CorelDRAW RIFF chunks".into()));
        }
        remaining -= 1;
        let (id, rest) = chunks.split_first_chunk::<4>().ok_or_else(invalid)?;
        let (size, rest) = rest.split_first_chunk::<4>().ok_or_else(invalid)?;
        let size = u32::from_le_bytes(*size) as usize;
        // Four clipboard bytes are replaced with a 14-byte BMP header.
        if id == b"DISP" && size > MAX_PREVIEW - 10 {
            return Err(MediaError::Decode(
                "CorelDRAW preview exceeds 64 MiB".into(),
            ));
        }
        let padded = size.checked_add(size & 1).ok_or_else(invalid)?;
        chunks = rest.get(padded..).ok_or_else(invalid)?;
    }
    Ok(())
}

pub(super) fn preview(bytes: &[u8]) -> Result<DynamicImage> {
    if bytes.starts_with(b"RIFF") {
        check_riff(bytes)?;
    }
    // Craft checks the drawing stream name, duplicate and overlapping ZIP
    // members, and the selected thumbnail's signature, size and CRC.
    let limits = craft_cdr::Limits {
        member: MAX_PREVIEW,
        inflated: MAX_PREVIEW,
        chunks: MAX_CHUNKS,
        ..Default::default()
    };
    let image = craft_cdr::preview(bytes, limits)
        .map_err(|e| MediaError::Decode(format!("CorelDRAW: {e}")))?
        .ok_or_else(|| MediaError::Unsupported("CorelDRAW drawing has no thumbnail".into()))?;
    crate::craft_documents::saved_image(&image.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_zip::{Compression, Writer};
    use image::{ImageFormat, Rgb, RgbImage};
    use std::io::Cursor;

    const PNG: &str = "previews/thumbnail.png";
    const BMP: &str = "metadata/thumbnails/thumbnail.bmp";

    fn raster(format: ImageFormat) -> Vec<u8> {
        let mut pixels = RgbImage::new(3, 2);
        pixels.put_pixel(0, 0, Rgb([80, 24, 255]));
        let mut out = Cursor::new(Vec::new());
        pixels.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn package(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = Writer::new();
        for (name, bytes) in entries {
            zip.add(name, bytes, Compression::Deflated).unwrap();
        }
        zip.finish().unwrap()
    }

    fn riff() -> Vec<u8> {
        let bmp = raster(ImageFormat::Bmp);
        let mut body = b"CDRBJUNK\x01\0\0\0x\0DISP".to_vec();
        body.extend(((bmp.len() - 10) as u32).to_le_bytes());
        body.extend(8u32.to_le_bytes());
        body.extend(&bmp[14..]);
        body.extend(b"JUNK\0\0\0\0");
        let mut file = b"RIFF".to_vec();
        file.extend((body.len() as u32).to_le_bytes());
        file.extend(body);
        file
    }

    #[test]
    fn reads_zip_png_bmp_and_riff_disp() {
        let png = raster(ImageFormat::Png);
        let bmp = raster(ImageFormat::Bmp);
        for bytes in [
            package(&[("content/root.dat", b"draw"), (PNG, &png)]),
            package(&[("content/riffData.cdr", b"draw"), (BMP, &bmp)]),
            riff(),
        ] {
            let decoded = preview(&bytes).unwrap().into_rgb8();
            assert_eq!(decoded.dimensions(), (3, 2));
            assert_eq!(decoded.get_pixel(0, 0), &Rgb([80, 24, 255]));
            for end in 0..bytes.len() {
                assert!(preview(&bytes[..end]).is_err(), "cut at {end}");
            }
        }
    }

    #[test]
    fn rejects_mislabelled_missing_damaged_and_oversize_previews() {
        let png = raster(ImageFormat::Png);
        let root = ("content/root.dat", b"draw".as_slice());
        let mut huge = raster(ImageFormat::Bmp);
        huge[18..22].copy_from_slice(&5000u32.to_le_bytes());
        huge[22..26].copy_from_slice(&5000u32.to_le_bytes());
        let file = package(&[root, (BMP, &huge)]);
        assert!(preview(&file)
            .unwrap_err()
            .to_string()
            .contains("pixel budget"));
        let mut damaged = riff();
        damaged[26..30].copy_from_slice(&u32::MAX.to_le_bytes());
        for bytes in [
            png.clone(),
            package(&[(PNG, &png)]),
            package(&[root, ("placed.png", &png)]),
            package(&[root, (BMP, &png)]),
            package(&[root, (PNG, &png[..16])]),
            damaged,
        ] {
            assert!(preview(&bytes).is_err());
        }
    }

    #[test]
    fn rejects_duplicate_or_overlapping_zip_members() {
        let png = raster(ImageFormat::Png);
        let alias = "previews/thumbnail.pnX";
        let mut duplicate = package(&[("content/root.dat", b"draw"), (PNG, &png), (alias, &png)]);
        // Change the second thumbnail name in both local and central records.
        for _ in 0..2 {
            let start = duplicate
                .windows(alias.len())
                .position(|n| n == alias.as_bytes())
                .unwrap();
            duplicate[start + alias.len() - 1] = b'g';
        }
        assert!(preview(&duplicate).is_err());
        let mut overlap = package(&[("content/root.dat", b"draw"), (PNG, &png)]);
        // Let the drawing member extend into the thumbnail's local header.
        let start = overlap.windows(4).position(|n| n == b"PK\x01\x02").unwrap();
        overlap[start + 20..start + 24].copy_from_slice(&64u32.to_le_bytes());
        assert!(preview(&overlap).is_err());
    }
}
