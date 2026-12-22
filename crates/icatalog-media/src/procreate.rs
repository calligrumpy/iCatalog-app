//! Saved QuickLook PNGs in the observed Procreate/ProCraft ZIP subset.
//! No layers, video, keyed-archive objects or external paths are executed.
use crate::{MediaError, Result};
use craft_plist::Value;

const MAX_ARCHIVE: usize = 4 * 1024 * 1024;

/// Original saved PNG bytes and separate document/preview geometry.
#[derive(Debug)]
pub struct ProcreatePreview {
    pub png: Vec<u8>,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub preview_width: u32,
    pub preview_height: u32,
}

fn error(message: impl std::fmt::Display) -> MediaError {
    MediaError::Decode(format!("Procreate preview: {message}"))
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value> {
    value
        .get(key)
        .ok_or_else(|| error(format!("missing {key}")))
}

// Interpret only the three needed UID links, never recursively instantiate or
// traverse the keyed archive graph. Real documents have intentional back-links.
fn object<'a>(objects: &'a [Value], value: &Value) -> Result<&'a Value> {
    let index = value
        .as_uid()
        .and_then(|v| usize::try_from(v).ok())
        .filter(|v| *v != 0)
        .ok_or_else(|| error("invalid keyed-archive reference"))?;
    objects
        .get(index)
        .ok_or_else(|| error("keyed-archive reference out of bounds"))
}

fn canvas_dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    let archive = craft_plist::parse_binary_with_limits(
        bytes,
        craft_plist::Limits {
            max_input_bytes: MAX_ARCHIVE,
            max_objects: 100_000,
            max_nodes: 100_000,
            max_depth: 32,
            max_expanded_bytes: 8 * 1024 * 1024,
        },
    )
    .map_err(error)?;
    // The library preserves duplicate dictionary keys; reject ambiguity even in
    // currently ignored fields. This walk is bounded by the parser's node limit.
    let mut pending = vec![&archive];
    while let Some(value) = pending.pop() {
        match value {
            Value::Dict(entries) => {
                let mut names = std::collections::HashSet::new();
                for (key, value) in entries {
                    if !names.insert(key) {
                        return Err(error("duplicate plist dictionary key"));
                    }
                    pending.push(value);
                }
            }
            Value::Array(values) => pending.extend(values),
            _ => {}
        }
    }
    if field(&archive, "$archiver")?.as_str() != Some("NSKeyedArchiver")
        || field(&archive, "$version")?.as_int() != Some(100_000)
    {
        return Err(error("unsupported keyed archive"));
    }
    let objects = field(&archive, "$objects")?
        .as_array()
        .ok_or_else(|| error("invalid keyed-archive object array"))?;
    if objects.first().and_then(Value::as_str) != Some("$null") {
        return Err(error("invalid keyed-archive null object"));
    }
    let root = object(objects, field(field(&archive, "$top")?, "root")?)?;
    let class = object(objects, field(root, "$class")?)?;
    if field(class, "$classname")?.as_str() != Some("SilicaDocument")
        || !matches!(field(root, "version")?.as_int(), Some(1 | 2))
        || field(root, "SilicaDocumentArchiveUnitKey")?.as_int() != Some(0)
    {
        return Err(error("unsupported document class, version or canvas units"));
    }
    let size = object(objects, field(root, "size")?)?
        .as_str()
        .and_then(|s| s.strip_prefix('{'))
        .and_then(|s| s.strip_suffix('}'))
        .and_then(|s| s.split_once(','))
        .ok_or_else(|| error("invalid canvas size"))?;
    let dimension = |s: &str| -> Result<u32> {
        let s = s.trim();
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(error("canvas dimensions must be whole pixels"));
        }
        s.parse::<u32>()
            .ok()
            .filter(|v| (1..=1_000_000).contains(v))
            .ok_or_else(|| error("canvas dimensions exceed limits"))
    };
    let (width, height) = (dimension(size.0)?, dimension(size.1)?);
    match field(root, "orientation")?.as_int() {
        // Observed values only. QuickLook pixels already contain the display
        // orientation; this changes the canvas axes, never the saved PNG.
        Some(1) => Ok((width, height)),
        Some(4) => Ok((height, width)),
        _ => Err(error("unsupported document orientation")),
    }
}

/// Extract `QuickLook/Thumbnail.png` from an observed Procreate/ProCraft ZIP.
/// Validates ZIP checksums, bounded binary metadata and PNG header geometry.
/// Callers displaying pixels must fully decode the PNG; the adapter and tool do.
pub fn extract_preview(bytes: &[u8]) -> Result<ProcreatePreview> {
    let saved = crate::zip_preview::extract(
        bytes,
        "Document.archive",
        MAX_ARCHIVE as u64,
        "QuickLook/Thumbnail.png",
        |metadata| {
            Ok(crate::zip_preview::Geometry {
                canvas: canvas_dimensions(metadata)?,
                preview: None,
            })
        },
    )?;
    Ok(ProcreatePreview {
        png: saved.png,
        canvas_width: saved.canvas_width,
        canvas_height: saved.canvas_height,
        preview_width: saved.preview_width,
        preview_height: saved.preview_height,
    })
}
