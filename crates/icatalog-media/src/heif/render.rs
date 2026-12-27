//! Heifer applies container transforms during decoding. EXIF is handled here.
use super::{alpha, Still, MAX_CANVAS};
use crate::{MediaError, Result, Thumbnail, GRID_LONG_EDGE};
use image::{DynamicImage, RgbaImage};

const DECODE: heifer::Options = heifer::Options::new()
    .with_max_threads(1)
    .with_max_pixels(24_000_000)
    .with_max_memory_bytes(192 * 1024 * 1024)
    .with_fallback_to_coded_color(true);

impl Still<'_> {
    fn display_size(&self) -> (i64, i64) {
        if matches!(self.orientation, Some(5..=8)) {
            (self.info.height, self.info.width)
        } else {
            (self.info.width, self.info.height)
        }
    }

    fn embedded(&self) -> Option<heifer::Image<u8>> {
        if !self.has_thumbnail {
            return None;
        }
        let options = DECODE.with_max_pixels(4_000_000);
        let tile = heifer::decode_thumbnail_srgb_rgba8(self.bytes, &options).ok()??;
        // A thumbnail has its own transforms. Accept only a display aspect
        // consistent with the main item, allowing one pixel of rounding.
        let (w, h) = self.display_size();
        let (tw, th) = (i64::from(tile.width), i64::from(tile.height));
        (tw > 0 && th > 0 && tw <= w && th <= h && (tw * h - th * w).abs() <= w.max(h))
            .then_some(tile)
    }

    fn pixels(&self, edge: u32) -> Result<(heifer::Image<u8>, &'static str)> {
        // The coded sequence can constrain an inflated ispe. An unreadable
        // primary can still have a usable, independently coded thumbnail.
        let info = heifer::read_info(self.bytes);
        if let Ok(info) = &info {
            if (i64::from(info.width), i64::from(info.height)) != self.display_size() {
                return Err(MediaError::Decode(
                    "inconsistent HEIF image dimensions".into(),
                ));
            }
        }
        let saved = if edge <= GRID_LONG_EDGE {
            match self.embedded() {
                Some(tile) if tile.width.max(tile.height) >= edge => {
                    return Ok((tile, "heif_thumbnail"))
                }
                other => other,
            }
        } else {
            None
        };
        let primary = info.and_then(|info| {
            if info.has_alpha && info.width.max(info.height) > edge {
                if self.canvas_pixels > MAX_CANVAS {
                    return Err(heifer::Error::Invalid("HEIF canvas exceeds pixel limit"));
                }
                return alpha::preview(self.bytes, info, edge, &DECODE, 8_000_000);
            }
            let options = heifer::PreviewOptions::new(edge, edge)
                .with_decode_options(DECODE)
                .with_max_canvas_pixels(MAX_CANVAS);
            heifer::decode_preview_rgba8(self.bytes, &options)
        });
        match primary {
            Ok(image) => Ok((image, "rendered")),
            Err(error) => {
                let fallback = if edge <= GRID_LONG_EDGE {
                    saved
                } else {
                    self.embedded()
                };
                fallback
                    .map(|tile| (tile, "heif_thumbnail"))
                    .ok_or_else(|| MediaError::Decode(format!("HEIF image: {error}")))
            }
        }
    }

    pub(super) fn render(
        &self,
        edge: u32,
        orientation: Option<i64>,
    ) -> Result<(Thumbnail, &'static str)> {
        let (image, source) = self.pixels(edge)?;
        crate::check_dims(image.width, image.height)?;
        let rgba = RgbaImage::from_raw(image.width, image.height, image.data)
            .ok_or_else(|| MediaError::Decode("invalid HEIF pixel buffer".into()))?;
        let mut pixels = crate::prepare::white_background(DynamicImage::ImageRgba8(rgba));
        // Undo the container transform only for an explicit different catalogue
        // orientation. Mirrors are self-inverse, quarter turns reverse direction.
        let apply = if self.orientation.is_some() && self.orientation == orientation {
            Some(1)
        } else {
            let inverse = match self.orientation {
                Some(6) => Some(8),
                Some(8) => Some(6),
                other => other,
            };
            if let Some(inverse) = crate::exif_orientation(inverse) {
                pixels.apply_orientation(inverse);
            }
            orientation
        };
        Ok((crate::encode_thumbnail(pixels, edge, apply)?, source))
    }
}
