//! Canon CRW stores a CIFF heap after its header. Read only the fixed paths
//! observed in the EOS D60 sample, without scanning sensor data or recursing.
use super::{err, jpeg_end, jpeg_walk_budget, valid_jpeg, MAX_ENTRIES, MAX_PREVIEW};
use crate::{ExifData, Result};

pub(crate) fn matches(bytes: &[u8]) -> bool {
    bytes.starts_with(b"II") && bytes.get(6..14) == Some(b"HEAPCCDR")
}

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn root(bytes: &[u8]) -> Option<&[u8]> {
    let header = usize::try_from(word(bytes, 2)?).ok()?;
    if !matches(bytes) || header < 14 {
        return None;
    }
    bytes.get(header..)
}

// Each heap ends with its own relative directory offset. Only out-of-line
// records match these exact tags. Their data must precede the directory.
fn record(heap: &[u8], tag: u16) -> Option<&[u8]> {
    let footer = heap.len().checked_sub(4)?;
    let offset = usize::try_from(word(heap, footer)?).ok()?;
    let directory = heap.get(offset..footer)?;
    let count = usize::from(u16::from_le_bytes(directory.get(..2)?.try_into().ok()?));
    if count > MAX_ENTRIES {
        return None;
    }
    let (entries, _) = directory.get(2..)?.as_chunks::<10>();
    let entry = entries
        .get(..count)?
        .iter()
        .find(|e| e.starts_with(&tag.to_le_bytes()))?;
    let len = usize::try_from(word(entry, 2)?).ok()?;
    let start = usize::try_from(word(entry, 6)?).ok()?;
    heap.get(..offset)?.get(start..start.checked_add(len)?)
}

pub(crate) fn preview(bytes: &[u8]) -> Result<&[u8]> {
    let jpeg = root(bytes)
        .and_then(|heap| record(heap, 0x2007))
        .filter(|data| data.len() <= MAX_PREVIEW)
        .ok_or_else(|| err("missing or invalid CRW JPEG record"))?;
    let mut steps = jpeg_walk_budget(jpeg.len());
    jpeg_end(jpeg, 0, &mut steps)
        .and_then(|len| valid_jpeg(jpeg, 0, len))
        .map(|(_, data)| data)
        .ok_or_else(|| err("unusable CRW JPEG preview"))
}

fn properties(bytes: &[u8]) -> Option<&[u8]> {
    record(root(bytes)?, 0x300a)
}

pub(crate) fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let info = record(properties(bytes)?, 0x1810)?;
    let (w, h) = (word(info, 0)?, word(info, 4)?);
    crate::check_dims(w, h).ok()?;
    Some((w, h))
}

pub(crate) fn metadata(bytes: &[u8]) -> ExifData {
    let mut exif = ExifData::default();
    let Some(props) = properties(bytes) else {
        return exif;
    };
    if let Some(info) = record(props, 0x1810) {
        // Only the unrotated case has been verified.
        exif.orientation = (word(info, 12) == Some(0)).then_some(1);
    }
    if let Some(names) = record(props, 0x2807)
        .and_then(|camera| record(camera, 0x080a))
        .filter(|names| names.len() <= 256)
    {
        let mut fields = names.split(|b| *b == 0);
        let mut text = || {
            let s = std::str::from_utf8(fields.next()?).ok()?.trim();
            (!s.is_empty() && !s.chars().any(char::is_control)).then(|| s.to_owned())
        };
        exif.make = text();
        exif.model = text();
    }
    exif
}
