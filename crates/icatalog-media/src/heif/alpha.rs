//! Heifer's preview filter averages straight RGB separately from alpha.
//! Composite each sample over white first, carrying one output row across
//! region boundaries so tiled images need no full-size RGBA canvas.
use heifer::{Error, Image, ImageInfo, Options, Region};

const BAD_SIZE: Error = Error::Invalid("inconsistent HEIF alpha image dimensions");

#[derive(Clone, Copy, Default)]
struct Average {
    rgb: [u64; 3],
    weight: u64,
}

impl Average {
    fn add(&mut self, [r, g, b, a]: [u8; 4]) {
        // Keep the factor of 255 until the final division. Even a 1x1
        // rendition sums at most 64 million samples of at most 255².
        let alpha = u64::from(a);
        for (sum, channel) in self.rgb.iter_mut().zip([r, g, b]) {
            *sum += u64::from(channel) * alpha + 255 * (255 - alpha);
        }
        self.weight += 255;
    }

    fn finish(self, out: &mut Vec<u8>) -> Result<(), Error> {
        for sum in self.rgb {
            let value = (sum + self.weight / 2)
                .checked_div(self.weight)
                .ok_or(BAD_SIZE)?;
            out.push(u8::try_from(value).map_err(|_| BAD_SIZE)?);
        }
        out.push(255);
        Ok(())
    }
}

pub(super) fn preview(
    bytes: &[u8],
    info: ImageInfo,
    edge: u32,
    options: &Options,
    strip_pixels: u32,
) -> Result<Image<u8>, Error> {
    let (w, h) = (info.width, info.height);
    if w == 0 || h == 0 {
        return Err(BAD_SIZE);
    }
    let (tw, th) = crate::thumbnail_size(w, h, edge);
    let width = usize::try_from(w).map_err(|_| BAD_SIZE)?;
    let out_width = usize::try_from(tw).map_err(|_| BAD_SIZE)?;
    let out_len = usize::try_from(u64::from(tw) * u64::from(th) * 4).map_err(|_| BAD_SIZE)?;
    let tiled = &info.item_type.0 == b"grid";
    let rows = if tiled { (strip_pixels / w).max(1) } else { h };
    // Source dimensions are checked against the container and the caller
    // caps the output at 1920 per side. Never round a region independently.
    let mut sums = vec![Average::default(); out_width];
    let mut out = Vec::with_capacity(out_len);
    let dest = |n: u32| u64::from(n) * u64::from(th) / u64::from(h);
    let mut y = 0;
    while y < h {
        let count = rows.min(h - y);
        let image = if tiled {
            heifer::decode_region_srgb_rgba8(bytes, Region::new(0, y, w, count), options)?
        } else {
            heifer::decode_srgb_rgba8(bytes, options)?
        };
        if (image.width, image.height) != (w, count) {
            return Err(BAD_SIZE);
        }
        let pixels = image::RgbaImage::from_raw(w, count, image.data).ok_or(BAD_SIZE)?;
        for row in pixels.rows() {
            for (x, pixel) in row.enumerate() {
                let index = x.checked_mul(out_width).ok_or(BAD_SIZE)? / width;
                sums.get_mut(index).ok_or(BAD_SIZE)?.add(pixel.0);
            }
            y += 1;
            if dest(y) != dest(y - 1) {
                for sum in &mut sums {
                    std::mem::take(sum).finish(&mut out)?;
                }
            }
        }
    }
    Ok(Image::new(tw, th, 8, false, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_rows_span_strip_boundaries() {
        let bytes = include_bytes!("../../tests/heif/alpha-grid.avif");
        let info = heifer::read_info(bytes).unwrap();
        let options = Options::new().with_max_threads(1);
        let render = |rows| preview(bytes, info, 81, &options, info.width * rows).unwrap();
        let whole = render(info.height);
        let strips = render(37);
        assert_eq!((strips.width, strips.height), (81, 41));
        // The colours swap at source row 74, exactly where strip three
        // starts. Output row 23 must combine two red rows and one blue.
        let start = 23 * 81 * 4;
        let mixed = &strips.data[start..start + 4];
        assert!(mixed[0] > mixed[2] && mixed[2] > mixed[1], "{mixed:?}");
        assert_eq!(strips.data, whole.data);
    }
}
