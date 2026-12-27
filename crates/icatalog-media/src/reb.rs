//! Saved `.reb` canvas PNGs, based on the supplied format-8 sample.
//! See `docs/reb-format.md`. No layer rendering, external paths or file writes.
use crate::{MediaError, Result};

const MAX_XML: usize = 1024 * 1024;

/// Original saved PNG bytes and separate document/preview geometry.
#[derive(Debug)]
pub struct RebPreview {
    pub png: Vec<u8>,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub preview_width: u32,
    pub preview_height: u32,
}

fn error(message: impl std::fmt::Display) -> MediaError {
    MediaError::Decode(format!("REB preview: {message}"))
}

fn dimension(canvas: &craft_xml::El, name: &str) -> Result<u32> {
    let value = canvas
        .attr(name)
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && (1.0..=1_000_000.0).contains(v) && v.fract() == 0.0)
        .ok_or_else(|| error("canvas dimensions must be positive whole pixels within limits"))?;
    Ok(value as u32)
}

fn canvas_dimensions(xml: &[u8]) -> Result<(u32, u32)> {
    let options = craft_xml::Options {
        doctype: craft_xml::Doctype::Reject,
        unknown_entity: craft_xml::UnknownEntity::Error,
        limits: craft_xml::Limits {
            max_input: MAX_XML,
            max_depth: 32,
            max_nodes: 20_000,
            max_elements: 10_000,
            max_attrs: 128,
            max_attrs_total: 40_000,
        },
        ..craft_xml::Options::default().strict()
    };
    let root = options
        .parse(xml)
        .map_err(|_| error("invalid or oversized artwork.xml"))?;
    // Reject ambiguity rather than trusting the first of repeated attributes.
    for element in std::iter::once(&root).chain(root.descendants()) {
        let mut names = std::collections::HashSet::new();
        for (name, _) in &element.attrs {
            if !names.insert(name) || name == "xmlns" || name.starts_with("xmlns:") {
                return Err(error("duplicate attributes or unsupported XML namespaces"));
            }
        }
    }
    if root.name != "aquarelle_artwork" || root.attr("file_format_version") != Some("8") {
        return Err(error(
            "unsupported artwork root or file format version (expected 8)",
        ));
    }
    let mut canvases = root.children("canvas");
    let canvas = canvases.next().ok_or_else(|| error("missing canvas"))?;
    if canvases.next().is_some() || canvas.attr("units") != Some("1") {
        return Err(error("ambiguous canvas or unsupported units"));
    }
    if canvas
        .attr("safe_boundary")
        .is_some_and(|value| value != "0")
    {
        return Err(error("unsupported canvas boundary"));
    }
    Ok((dimension(canvas, "width")?, dimension(canvas, "height")?))
}

/// Extract the one root `canvas.png` from an observed format-8 ZIP document.
/// Validates ZIP structure/checksums, XML and PNG header dimensions. Callers
/// displaying pixels must also fully decode the PNG (the media adapter does).
pub fn extract_preview(bytes: &[u8]) -> Result<RebPreview> {
    let saved = crate::zip_preview::extract(
        bytes,
        "artwork.xml",
        MAX_XML as u64,
        "canvas.png",
        |metadata| {
            Ok(crate::zip_preview::Geometry {
                canvas: canvas_dimensions(metadata)?,
                preview: None,
            })
        },
    )?;
    Ok(RebPreview {
        png: saved.png,
        canvas_width: saved.canvas_width,
        canvas_height: saved.canvas_height,
        preview_width: saved.preview_width,
        preview_height: saved.preview_height,
    })
}
