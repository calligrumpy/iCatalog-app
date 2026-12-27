//! Shared framing and saved-image limits for ZIP-based painting documents.
use crate::{MediaError, Result};

const MAX_PNG: u64 = 64 * 1024 * 1024;
const MAX_ENTRIES: u64 = 10_000;

/// Original saved PNG bytes and separate document/preview geometry.
#[derive(Debug)]
pub struct SavedPng {
    pub png: Vec<u8>,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub preview_width: u32,
    pub preview_height: u32,
}

fn error(message: impl std::fmt::Display) -> MediaError {
    MediaError::Decode(format!("ZIP preview: {message}"))
}

pub(crate) struct Geometry {
    pub canvas: (u32, u32),
    pub preview: Option<(u32, u32)>,
}

/// Read only the two fixed entries selected by the format adapter. Validate
/// metadata before spending the larger PNG decompression budget.
pub(crate) fn extract(
    bytes: &[u8],
    metadata_name: &str,
    metadata_limit: u64,
    png_name: &str,
    parse: impl FnOnce(&[u8]) -> Result<Geometry>,
) -> Result<SavedPng> {
    if bytes.len() > 512 * 1024 * 1024 {
        return Err(error("source exceeds 512 MiB limit"));
    }
    craft_zip::preflight::preflight(
        bytes,
        craft_zip::preflight::Limits {
            max_entries: MAX_ENTRIES,
            max_central_directory_bytes: 8 * 1024 * 1024,
            max_name_bytes: 1024,
        },
    )
    .map_err(error)?;
    let mut archive = craft_zip::Archive::open(
        bytes,
        craft_zip::Limits {
            max_entries: MAX_ENTRIES,
            max_total_bytes: MAX_PNG + metadata_limit,
        },
    )
    .map_err(error)?;
    if archive.has_duplicate_names() || archive.has_overlapping_files().map_err(error)? {
        return Err(error("duplicate or overlapping ZIP entries"));
    }
    let metadata = archive
        .read(metadata_name, metadata_limit)
        .map_err(error)?
        .ok_or_else(|| error(format!("missing {metadata_name}")))?;
    let geometry = parse(&metadata)?;
    let (canvas_width, canvas_height) = geometry.canvas;
    crate::check_dims(canvas_width, canvas_height)?;
    let png = archive
        .read(png_name, MAX_PNG)
        .map_err(error)?
        .ok_or_else(|| error(format!("missing saved {png_name}")))?;
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(error(format!("{png_name} is not PNG data")));
    }
    let info = crate::probe(&png)?;
    let preview_width = u32::try_from(info.width).map_err(error)?;
    let preview_height = u32::try_from(info.height).map_err(error)?;
    if geometry
        .preview
        .is_some_and(|size| size != (preview_width, preview_height))
    {
        return Err(error("saved PNG dimensions disagree with manifest"));
    }
    if u64::from(preview_width) * u64::from(preview_height) > 24_000_000
        || preview_width > canvas_width
        || preview_height > canvas_height
    {
        return Err(error(
            "saved PNG dimensions exceed preview or canvas limits",
        ));
    }
    // Allow one pixel of rounding in a reduced rendition, never a different canvas shape.
    let aspect_error = (u64::from(preview_width) * u64::from(canvas_height))
        .abs_diff(u64::from(preview_height) * u64::from(canvas_width));
    if aspect_error > u64::from(canvas_width.max(canvas_height)) {
        return Err(error("saved PNG aspect ratio disagrees with canvas"));
    }
    Ok(SavedPng {
        png,
        canvas_width,
        canvas_height,
        preview_width,
        preview_height,
    })
}
