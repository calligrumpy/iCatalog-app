//! Static SVG catalogue renditions. The desktop icon has a separate trusted input path.
use crate::{MediaError, Result};
use image::{DynamicImage, RgbaImage};
use resvg::{tiny_skia, usvg};
use std::sync::{Arc, OnceLock};
use usvg::roxmltree::{Document, Node};

const MAX_BYTES: usize = 8 << 20;
const MAX_DEPTH: usize = 24;
const MAX_NODES: u32 = 50_000;
const SVG_NS: &str = "http://www.w3.org/2000/svg";

pub(super) struct Rendered {
    pub pixels: DynamicImage,
    pub dimensions: Option<(u32, u32)>,
}

fn unsupported(reason: &str) -> MediaError {
    MediaError::Unsupported(format!("SVG: {reason}"))
}

// Reuse the same in-memory font database on the desktop and headless servers.
// Neither relative paths nor data URLs may open an image or a nested document.
fn options() -> usvg::Options<'static> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_font_data(include_bytes!("../../../assets/fonts/Inter-Variable.ttf").to_vec());
        db.load_font_data(
            include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf").to_vec(),
        );
        db.set_serif_family("Inter");
        db.set_sans_serif_family("Inter");
        db.set_monospace_family("JetBrains Mono");
        Arc::new(db)
    });
    usvg::Options {
        fontdb: Arc::clone(fonts),
        font_family: "Inter".into(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    }
}

fn document(bytes: &[u8]) -> Result<Document<'_>> {
    if bytes.len() > MAX_BYTES {
        return Err(unsupported("source exceeds 8 MiB"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| unsupported("expected plain UTF-8"))?;
    if text.contains("<!ENTITY") {
        return Err(unsupported("entity declarations"));
    }
    let limits = craft_svg::preflight::Limits {
        bytes: MAX_BYTES,
        depth: MAX_DEPTH,
        xml_nodes: MAX_NODES,
        attributes: 128,
        attribute_work: 4_000_000,
        refuse_entity_markup: true,
        ..Default::default()
    };
    let xml = craft_svg::preflight::parse_text(text, &limits)
        .map_err(|e| MediaError::Decode(format!("SVG: {e}")))?;
    let root = xml.root_element().tag_name();
    if root.name() != "svg" || !matches!(root.namespace(), None | Some(SVG_NS)) {
        return Err(unsupported("expected SVG root"));
    }
    check_elements(&xml)?;
    Ok(xml)
}

// Limit work before usvg expands references and matches CSS against every element.
// Only leaf geometry can be reused, so references cannot recursively instantiate trees.
fn check_elements(xml: &Document<'_>) -> Result<()> {
    let mut ids = std::collections::HashMap::new();
    let mut uses = Vec::new();
    let mut css = 0usize;
    let mut text = 0usize;
    let mut stops = 0usize;
    let mut gradients = 0usize;
    let mut clips = 0usize;
    let mut longest_style = 0usize;
    for node in xml.descendants() {
        if node.is_text() {
            let len = node.text().unwrap_or_default().len();
            if node
                .parent_element()
                .is_some_and(|p| p.has_tag_name("style"))
            {
                // Keep clipping explicit so a rule cannot add a recursive clip to a definition.
                if node.text().is_some_and(|s| s.contains("clip-path")) {
                    return Err(unsupported("stylesheet clipping"));
                }
                css = css.saturating_add(len);
            } else if node.ancestors().any(|p| p.has_tag_name("text")) {
                text = text.saturating_add(len);
            }
            continue;
        }
        if !node.is_element() {
            continue;
        }
        if let Some(id) = node.attribute("id") {
            if ids.insert(id, node).is_some() {
                return Err(unsupported("duplicate element ID"));
            }
        }
        match node.tag_name().name() {
            "image" | "script" | "foreignObject" | "filter" | "pattern" | "mask" | "marker"
            | "animate" | "animateMotion" | "animateTransform" | "set" | "tref" => {
                return Err(unsupported(node.tag_name().name()));
            }
            "clipPath" => {
                clips += 1;
                // usvg follows clip links recursively during conversion, before the layer check.
                if node.descendants().any(|child| {
                    child.has_tag_name("use")
                        || child.attributes().any(|a| {
                            a.name() == "clip-path"
                                || (a.name() == "style" && a.value().contains("clip-path"))
                        })
                }) {
                    return Err(unsupported("nested clip paths"));
                }
            }
            "linearGradient" | "radialGradient" => gradients += 1,
            "stop" => stops += 1,
            "use" => uses.push(node),
            _ => {}
        }
        for attr in node.attributes() {
            match attr.name() {
                "href" if !attr.value().starts_with('#') => {
                    return Err(unsupported("external or embedded resource"));
                }
                // Object-relative clips rebuild their geometry for every reference.
                "clipPathUnits" if attr.value() != "userSpaceOnUse" => {
                    return Err(unsupported("object-relative clipping"));
                }
                "style" | "stroke-dasharray" | "font-family" => {
                    longest_style = longest_style.max(attr.value().len());
                }
                _ => {}
            }
        }
    }
    let nodes = xml.descendants().count().saturating_add(uses.len());
    // Inherited styles can allocate a dash vector or font list on every
    // descendant, including text spans, before a render tree is available.
    let instances = nodes.saturating_add(text);
    if clips > 256
        || gradients > 1024
        || text > 32_768
        || css > 32_768
        || css.saturating_add(longest_style).saturating_mul(instances) > 16 << 20
        || stops.saturating_mul(instances) > 2_000_000
    {
        return Err(unsupported(
            "text, stylesheet or definitions exceed preview budget",
        ));
    }
    let mut remaining = MAX_BYTES;
    for node in uses {
        let mut links = node.attributes().filter(|a| a.name() == "href");
        let target = links
            .next()
            .and_then(|a| a.value().strip_prefix('#'))
            .and_then(|id| ids.get(id))
            .ok_or_else(|| unsupported("missing shape reference"))?;
        if links.next().is_some()
            || target.has_children()
            || !matches!(
                target.tag_name().name(),
                "path" | "rect" | "ellipse" | "circle" | "line" | "polyline" | "polygon"
            )
        {
            return Err(unsupported("only simple shape references are supported"));
        }
        remaining = remaining
            .checked_sub(target.range().len())
            .ok_or_else(|| unsupported("repeated shapes exceed preview budget"))?;
    }
    Ok(())
}

// A viewBox describes coordinates. Only explicit whole pixel lengths describe a pixel canvas.
fn dimensions(root: Node<'_, '_>) -> Option<(u32, u32)> {
    let pixels = |name| {
        let value = root.attribute(name)?.trim();
        let n: u32 = value.strip_suffix("px").unwrap_or(value).parse().ok()?;
        (1..=1_000_000).contains(&n).then_some(n)
    };
    Some((pixels("width")?, pixels("height")?))
}

// Opacity and clipping allocate intermediate layers even when the final image is small.
// Charge isolated groups for their transformed bounds, plus clip bitmap and alpha mask.
fn check_layers(
    group: &usvg::Group,
    transform: tiny_skia::Transform,
    budget: &mut f64,
    depth: usize,
) -> Result<()> {
    if depth > MAX_DEPTH * 2 {
        return Err(unsupported("too many nested layers"));
    }
    let transform = transform.pre_concat(group.transform());
    if group.should_isolate() {
        let bounds = group
            .layer_bounding_box()
            .transform(transform)
            .ok_or_else(|| unsupported("invalid layer geometry"))?;
        let bytes = if group.clip_path().is_some() {
            9.0
        } else {
            4.0
        };
        *budget -= bytes
            * (f64::from(bounds.width()).ceil() + 4.0)
            * (f64::from(bounds.height()).ceil() + 4.0);
        if !budget.is_finite() || *budget < 0.0 {
            return Err(unsupported("layers exceed preview budget"));
        }
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(child) => check_layers(child, transform, budget, depth + 1)?,
            usvg::Node::Text(text) => check_layers(text.flattened(), transform, budget, depth + 1)?,
            usvg::Node::Path(_) => {}
            usvg::Node::Image(_) => return Err(unsupported("embedded image")),
        }
    }
    Ok(())
}

pub(super) fn render(bytes: &[u8], edge: u32) -> Result<Rendered> {
    let xml = document(bytes)?;
    let dimensions = dimensions(xml.root_element());
    let tree = usvg::Tree::from_xmltree(&xml, &options())
        .map_err(|e| MediaError::Decode(format!("SVG: {e}")))?;
    if tree.clip_paths().iter().any(|clip| {
        clip.clip_path().is_some()
            || clip
                .root()
                .children()
                .iter()
                .any(|c| matches!(c, usvg::Node::Group(_)))
    }) {
        return Err(unsupported("nested clip paths"));
    }
    let size = tree.size();
    let longest = size.width().max(size.height());
    let scale = edge as f32 / longest;
    if !(1..=1920).contains(&edge)
        || !scale.is_finite()
        || !(0.001..=1_000_000.0).contains(&longest)
    {
        return Err(unsupported("invalid viewport"));
    }
    let fit = |length: f32| (length * scale).round().clamp(1.0, edge as f32) as u32;
    let (w, h) = (fit(size.width()), fit(size.height()));
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    let mut budget = 192.0 * 1024.0 * 1024.0;
    check_layers(tree.root(), transform, &mut budget, 0)?;
    let mut pixmap =
        tiny_skia::Pixmap::new(w, h).ok_or_else(|| unsupported("invalid image size"))?;
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    if !pixmap.pixels().iter().any(|p| p.alpha() != 0) {
        return Err(unsupported("no visible artwork"));
    }
    let pixels = RgbaImage::from_raw(w, h, pixmap.take_demultiplied())
        .ok_or_else(|| unsupported("invalid image buffer"))?;
    Ok(Rendered {
        pixels: DynamicImage::ImageRgba8(pixels),
        dimensions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare_media;

    #[test]
    fn renders_gradient_transforms_local_shapes_and_alpha_on_white() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="100px" height="50">
          <defs>
            <linearGradient id="g"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient>
            <path id="p" d="M0 0h80v50H0Z"/>
          </defs>
          <g transform="translate(10 0)" opacity="0.5"><use href="#p" fill="url(#g)"/></g>
        </svg>"##;
        let media = prepare_media(svg, "SVG", 200).unwrap();
        assert_eq!((media.width, media.height), (Some(100), Some(50)));
        assert_eq!((media.thumbnail.width, media.thumbnail.height), (200, 100));
        let pixels = crate::decode_image(&media.thumbnail.bytes)
            .unwrap()
            .into_rgb8();
        let [r, g, b] = pixels.get_pixel(40, 50).0;
        assert!(r > 220 && g.abs_diff(127) < 8 && b < 160);
        assert!(pixels.get_pixel(155, 50)[2] > 220);
        assert!(pixels.get_pixel(5, 50).0.iter().all(|c| *c >= 248));
    }

    #[test]
    fn renders_text_using_bundled_fonts_and_simple_clip_paths() {
        for family in ["monospace", "sans-serif", "Unknown Font"] {
            let svg = format!(
                r#"<svg viewBox="0 0 160 80">
              <style>.label {{fill:purple}}</style>
              <clipPath id="left"><rect width="80" height="80"/></clipPath>
              <text class="label" x="4" y="56" font-size="42" font-family="{family}" clip-path="url(#left)">Sample</text>
            </svg>"#
            );
            let rendered = render(svg.as_bytes(), 160).unwrap();
            assert_eq!(rendered.dimensions, None);
            let pixels = rendered.pixels.into_rgba8();
            assert!(pixels
                .enumerate_pixels()
                .any(|(x, _, p)| x < 80 && p[3] > 128 && p[0] > 100));
            assert!(pixels
                .enumerate_pixels()
                .all(|(x, _, p)| x < 80 || p[3] == 0));
        }
    }

    #[test]
    fn rejects_unsupported_content_even_alongside_valid_artwork() {
        for content in [
            "<script/>",
            "<image href='local.png'/>",
            "<image href='https://example.invalid/x'/>",
            "<image href='data:image/svg+xml;base64,PHN2Zy8+'/>",
            "<foreignObject/>",
            "<filter/>",
            "<pattern/>",
            "<animate/>",
            "<use id='x' href='#x'/>",
            "<clipPath id='x' clip-path='url(#x)'/>",
            "<g id='x'><use href='#x'/></g>",
            "<use href='#missing'/>",
        ] {
            let svg = format!(
                "<svg width='10' height='10'><rect width='10' height='10'/>{content}</svg>"
            );
            assert!(render(svg.as_bytes(), 256).is_err(), "{content}");
        }
    }

    #[test]
    fn limits_repeated_geometry_and_styles_before_conversion() {
        let clip = r#"<svg><clipPath id="c" clipPathUnits="objectBoundingBox">
            <circle r="0.5"/></clipPath><g clip-path="url(#c)">
            <rect width="8" height="8"/></g><circle r="8" clip-path="url(#c)"/></svg>"#;
        assert!(document(clip.as_bytes()).is_err());
        for attr in ["stroke-dasharray", "style", "font-family"] {
            let value = "1 2 ".repeat(2048);
            let paths = "<path d='M0 0h1'/>".repeat(2100);
            let svg = format!("<svg><g stroke='black' {attr}='{value}'>{paths}</g></svg>");
            assert!(document(svg.as_bytes()).is_err());
        }
    }

    #[test]
    fn rejects_empty_invalid_and_over_budget_drawings() {
        for data in [
            b"<svg/>".as_slice(),
            b"<svg><path",
            b"\x1f\x8b",
            b"not SVG",
            b"<html><svg><circle r='4'/></svg></html>",
            b"<!DOCTYPE svg [<!ENTITY x 'abc'>]><svg><text>&x;</text></svg>",
            b"<svg width='0' height='80'><circle r='10'/></svg>",
            b"<svg width='1e10' height='20'><circle r='10'/></svg>",
            b"<svg viewBox='0 0 4 4'><rect width='4' height='4' opacity='0'/></svg>",
            b"<svg viewBox='0 0 1 1'><g opacity='.5'><rect width='500' height='500'/></g></svg>",
        ] {
            assert!(render(data, 256).is_err(), "{data:?}");
        }
        assert!(document(&vec![b' '; MAX_BYTES + 1]).is_err());
        let deep = format!("<svg>{}{}</svg>", "<g>".repeat(30), "</g>".repeat(30));
        let large = format!("<svg><text>{}</text></svg>", "a".repeat(33_000));
        let wide = format!("<svg>{}</svg>", "<g/>".repeat(MAX_NODES as usize));
        for svg in [deep, large, wide] {
            assert!(document(svg.as_bytes()).is_err());
        }
    }
}
