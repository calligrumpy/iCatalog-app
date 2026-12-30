//! FreeHand MX wraps an AGD6 drawing and a separate JPEG in IPTC IIM datasets.
//! Borrow only the declared thumbnail. Placed artwork belongs to the drawing.
use crate::{MediaError, Result};
use image::DynamicImage;

const MAX_PREVIEW: usize = 256_000; // IPTC IIM 2:202, in octets
const AGD6: &[u8] = b"AGD6\xbe\xb8\xbb\xc9";

/// Read one dataset by its big-endian short or extended length, without copying.
fn dataset<'a>(input: &mut &'a [u8]) -> Option<(u8, u8, &'a [u8])> {
    let (&[0x1c, record, tag, hi, lo], mut rest) = input.split_first_chunk::<5>()? else {
        return None;
    };
    let size = u16::from_be_bytes([hi, lo]);
    let length = if size & 0x8000 == 0 {
        usize::from(size)
    } else {
        let count = usize::from(size & 0x7fff);
        if !(1..=4).contains(&count) {
            return None;
        }
        let (field, tail) = rest.split_at_checked(count)?;
        rest = tail;
        field.iter().try_fold(0usize, |n, &byte| {
            n.checked_mul(256)?.checked_add(usize::from(byte))
        })?
    };
    let (payload, tail) = rest.split_at_checked(length)?;
    *input = tail;
    Some((record, tag, payload))
}

fn saved_jpeg(mut input: &[u8]) -> Option<&[u8]> {
    // Envelope version, FreeHand format and version, and service identifier.
    if dataset(&mut input)? != (1, 0, &[0, 4])
        || dataset(&mut input)? != (1, 20, &[0, 20])
        || dataset(&mut input)? != (1, 22, &[0, 9])
        || dataset(&mut input)? != (1, 30, b"FreeHand11")
    {
        return None;
    }

    // Other envelope and application metadata (date, time, etc.) may vary.
    let mut application = false;
    for _ in 0..1024 {
        match dataset(&mut input)? {
            (1, 0 | 20 | 22 | 30, _) => return None,
            (1, _, _) if !application => {}
            (2, 0, [0, 4]) if !application => application = true,
            (2, 200, [0, 11]) if application => return jpeg_and_drawing(input),
            (2, 0 | 200..=202, _) => return None,
            (2, _, _) if application => {}
            _ => return None,
        }
    }
    None
}

fn jpeg_and_drawing(mut input: &[u8]) -> Option<&[u8]> {
    // JPEG version 1, followed by the preview itself.
    let (2, 201, [0, 1]) = dataset(&mut input)? else {
        return None;
    };
    let (2, 202, jpeg) = dataset(&mut input)? else {
        return None;
    };
    if jpeg.len() > MAX_PREVIEW
        || !jpeg.starts_with(&[0xff, 0xd8, 0xff])
        || !jpeg.ends_with(&[0xff, 0xd9])
    {
        return None;
    }
    // The observed MX file has one object packet with a matching
    // post-object byte count. Reject partial replacements even if
    // the JPEG at the front survived.
    let (7, 10, [0]) = dataset(&mut input)? else {
        return None;
    };
    let (8, 10, drawing) = dataset(&mut input)? else {
        return None;
    };
    let (9, 10, count) = dataset(&mut input)? else {
        return None;
    };
    let declared = u32::from_be_bytes(count.try_into().ok()?);
    (input.is_empty()
        && drawing.starts_with(AGD6)
        && drawing.len() > AGD6.len()
        && usize::try_from(declared).ok()? == drawing.len())
    .then_some(jpeg)
}

pub(super) fn preview(bytes: &[u8]) -> Result<DynamicImage> {
    let jpeg = saved_jpeg(bytes).ok_or_else(|| {
        MediaError::Unsupported("FreeHand MX document lacks a supported JPEG preview".into())
    })?;
    Ok(crate::preview_reader(jpeg).decode()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const HEADER: &[u8] = b"\x1c\x01\0\0\x02\0\x04\x1c\x01\x14\0\x02\0\x14\x1c\x01\x16\0\x02\0\x09\x1c\x01\x1e\0\x0aFreeHand11";
    const JPEG_TYPE: &[u8] = b"\x1c\x02\xc8\0\x02\0\x0b\x1c\x02\xc9\0\x02\0\x01";

    fn jpeg(width: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::new(width, 2)
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    fn document(image: &[u8]) -> Vec<u8> {
        let mut bytes = HEADER.to_vec();
        bytes.extend(b"\x1c\x02\0\0\x02\0\x04");
        bytes.extend(JPEG_TYPE);
        bytes.extend(b"\x1c\x02\xca\x80\x04");
        bytes.extend((image.len() as u32).to_be_bytes());
        bytes.extend(image);
        bytes.extend(b"\x1c\x07\x0a\0\x01\0");
        // A different JPEG in the drawing must never become the preview.
        let drawing = [AGD6, &jpeg(16)].concat();
        bytes.extend(b"\x1c\x08\x0a");
        bytes.extend((drawing.len() as u16).to_be_bytes());
        bytes.extend(&drawing);
        bytes.extend(b"\x1c\x09\x0a\0\x04");
        bytes.extend((drawing.len() as u32).to_be_bytes());
        bytes
    }

    #[test]
    fn selects_only_the_framed_preview_and_requires_complete_drawing() {
        let image = jpeg(8);
        let bytes = document(&image);
        assert_eq!(saved_jpeg(&bytes), Some(image.as_slice()));
        assert_eq!(preview(&bytes).unwrap().width(), 8);
        for end in 0..bytes.len() {
            assert!(saved_jpeg(&bytes[..end]).is_none(), "cut at {end}");
        }
        for needle in [
            b"FreeHand11".as_slice(),
            JPEG_TYPE,
            b"\x1c\x02\xca",
            AGD6,
            b"\x1c\x09\x0a",
        ] {
            let mut changed = bytes.clone();
            let index = bytes
                .windows(needle.len())
                .position(|w| w == needle)
                .unwrap();
            changed[index + needle.len() - 1] ^= 1;
            assert!(saved_jpeg(&changed).is_none());
        }
        let mut mismatch = bytes;
        *mismatch.last_mut().unwrap() ^= 1;
        assert!(saved_jpeg(&mismatch).is_none());
    }

    #[test]
    fn rejects_missing_malformed_ambiguous_and_oversized_previews() {
        let mut oversized = vec![0xff; MAX_PREVIEW + 1];
        oversized[1] = 0xd8;
        *oversized.last_mut().unwrap() = 0xd9;
        assert!(saved_jpeg(&document(&oversized)).is_none());
        for bad in [vec![], vec![0xff, 0xd8, 0xff, 0xd9], jpeg(1921)] {
            assert!(preview(&document(&bad)).is_err());
        }
        let bytes = document(&jpeg(12));
        let at = HEADER.len() + 7;
        let duplicate = [&bytes[..at], JPEG_TYPE, &bytes[at..]].concat();
        assert!(saved_jpeg(&duplicate).is_none());
        let mut misplaced = bytes;
        misplaced[at + 2] = 199;
        assert!(saved_jpeg(&misplaced).is_none());
    }

    #[test]
    fn rejects_invalid_extended_lengths_and_excessive_metadata() {
        for length in [0, 5, 255] {
            assert!(dataset(&mut [0x1c, 2, 202, 0x80, length, 0, 0, 0, 0, 0].as_slice()).is_none());
        }
        assert!(dataset(&mut b"\x1c\x02\xca\x80\x04\xff\xff\xff\xff".as_slice()).is_none());
        let mut bytes = document(&jpeg(2));
        bytes.splice(HEADER.len()..HEADER.len(), b"\x1c\x01\x28\0\0".repeat(1024));
        assert!(saved_jpeg(&bytes).is_none());
    }
}
