//! Desktop artwork. Only the repository SVG is accepted, never catalogue inputs.
use crate::{DecodedImage, MediaError, Result};
use resvg::{tiny_skia, usvg};

const SVG: &[u8] = include_bytes!("../../../packaging/icons/app-icon.svg");

fn invalid() -> MediaError {
    MediaError::Decode("expected a square app-icon.svg and a size from 1 to 1024".into())
}

fn render(svg: &[u8], edge: u32, mac: bool) -> Result<DecodedImage> {
    if !(1..=1024).contains(&edge) {
        return Err(invalid());
    }
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default())
        .map_err(|e| MediaError::Decode(format!("app-icon.svg: {e}")))?;
    if tree.size().width() != tree.size().height() || tree.root().children().is_empty() {
        return Err(invalid());
    }

    let pad = if mac { (edge + 5) / 10 } else { 0 };
    let inner = edge - 2 * pad;
    let scale = inner as f32 / tree.size().width();
    let transform =
        tiny_skia::Transform::from_scale(scale, scale).post_translate(pad as f32, pad as f32);
    let mut pixels = tiny_skia::Pixmap::new(edge, edge).ok_or_else(invalid)?;
    resvg::render(&tree, transform, &mut pixels.as_mut());

    // Keep the two smallest macOS sizes square. iconutil loses colour at
    // translucent edges when encoding the legacy 16 and 32 px representations.
    if mac && edge > 32 {
        let radius = inner / 5;
        let rect = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{edge}" height="{edge}"><rect x="{pad}" y="{pad}" width="{inner}" height="{inner}" rx="{radius}"/></svg>"#
        );
        let clip = usvg::Tree::from_str(&rect, &usvg::Options::default()).map_err(|_| invalid())?;
        let mut mask = tiny_skia::Pixmap::new(edge, edge).ok_or_else(invalid)?;
        resvg::render(&clip, tiny_skia::Transform::identity(), &mut mask.as_mut());
        pixels.apply_mask(&tiny_skia::Mask::from_pixmap(
            mask.as_ref(),
            tiny_skia::MaskType::Alpha,
        ));
    }
    Ok(DecodedImage {
        width: edge,
        height: edge,
        rgba: pixels.take_demultiplied(),
    })
}

/// Render the unframed artwork at the requested physical pixel size.
pub fn app_icon(edge: u32) -> Option<DecodedImage> {
    render(SVG, edge, false).ok()
}

/// The Dock and the corresponding ICNS slot use the same rendering.
#[cfg(feature = "icon-build")]
pub fn mac_png(edge: u32) -> Result<Vec<u8>> {
    use image::{ExtendedColorType, ImageEncoder};
    let pixels = render(SVG, edge, true)?;
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(
        &pixels.rgba,
        edge,
        edge,
        ExtendedColorType::Rgba8,
    )?;
    Ok(png)
}

/// Multi-resolution Windows resource shared by the executable and installer.
#[cfg(feature = "icon-build")]
pub fn windows_ico() -> Result<Vec<u8>> {
    use image::codecs::ico::{IcoEncoder, IcoFrame};
    use image::ExtendedColorType;
    let mut frames = Vec::new();
    for edge in [256, 128, 64, 48, 32, 24, 16] {
        let pixels = render(SVG, edge, false)?;
        frames.push(IcoFrame::as_png(
            &pixels.rgba,
            edge,
            edge,
            ExtendedColorType::Rgba8,
        )?);
    }
    let mut ico = Vec::new();
    IcoEncoder::new(&mut ico).encode_images(&frames)?;
    Ok(ico)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "icon-build")]
    #[test]
    fn dock_png_preserves_the_artwork_inside_the_margin() {
        let dock = image::load_from_memory(&mac_png(256).unwrap())
            .unwrap()
            .into_rgba8();
        assert_eq!(dock.dimensions(), (256, 256));
        assert_eq!(dock.get_pixel(0, 0)[3], 0);
        assert_eq!(dock.get_pixel(26, 26)[3], 0);
        let svg = app_icon(204).unwrap();
        let unframed = image::RgbaImage::from_raw(204, 204, svg.rgba).unwrap();
        assert_eq!(
            image::imageops::crop_imm(&dock, 67, 67, 122, 122).to_image(),
            image::imageops::crop_imm(&unframed, 41, 41, 122, 122).to_image(),
        );
    }

    #[cfg(feature = "icon-build")]
    #[test]
    fn all_windows_icon_sizes_match_the_svg() {
        let ico = windows_ico().unwrap();
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 7, 0]);
        for (entry, edge) in ico[6..]
            .as_chunks::<16>()
            .0
            .iter()
            .zip([256, 128, 64, 48, 32, 24, 16])
        {
            let offset = u32::from_le_bytes(entry[12..].try_into().unwrap()) as usize;
            let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let image = image::load_from_memory(&ico[offset..offset + size])
                .unwrap()
                .into_rgba8();
            assert_eq!(image.dimensions(), (edge, edge));
            assert_eq!(image.as_raw(), &app_icon(edge).unwrap().rgba);
        }
    }

    #[test]
    fn rejects_invalid_artwork_or_sizes() {
        let non_square = "<svg xmlns='http://www.w3.org/2000/svg' width='12' height='2'><rect width='12' height='2'/></svg>";
        for svg in ["", "<svg/>", non_square] {
            assert!(render(svg.as_bytes(), 256, false).is_err());
        }
        assert!(app_icon(0).is_none());
        assert!(app_icon(1025).is_none());
    }
}
