//! Paginated contact sheets from decoded, oriented catalogue images.
mod pdf;

use crate::DecodedImage;
use std::io::{self, Seek, Write};

#[derive(Debug, Clone, Copy)]
pub struct ContactSheetLayout {
    width: f32,
    height: f32,
    columns: u32,
    rows: u32,
}

impl ContactSheetLayout {
    pub const PAPERS: [&'static str; 5] = ["A4", "A3", "A5", "Letter", "Legal"];
    pub const MAX_COLUMNS: u32 = 6;
    pub const MAX_ROWS: u32 = 8;
    pub const MAX_ASSETS: u32 = 100_000;

    /// Portrait paper dimensions in PostScript points.
    pub fn paper_points(paper: &str) -> Option<(f32, f32)> {
        match paper.to_ascii_lowercase().as_str() {
            "a3" => Some((842., 1191.)),
            "a4" => Some((595., 842.)),
            "a5" => Some((420., 595.)),
            "letter" => Some((612., 792.)),
            "legal" => Some((612., 1008.)),
            _ => None,
        }
    }

    pub fn new(
        paper: &str,
        orientation: &str,
        columns: i64,
        rows: i64,
    ) -> Result<Self, &'static str> {
        let (w, h) =
            Self::paper_points(paper).ok_or("paper must be A3, A4, A5, Letter or Legal")?;
        let (width, height) = match orientation {
            "portrait" => (w, h),
            "landscape" => (h, w),
            _ => return Err("orientation must be portrait or landscape"),
        };
        if !(1..=i64::from(Self::MAX_COLUMNS)).contains(&columns)
            || !(1..=i64::from(Self::MAX_ROWS)).contains(&rows)
        {
            return Err("use 1-6 columns and 1-8 rows");
        }
        Ok(Self {
            width,
            height,
            columns: columns as u32,
            rows: rows as u32,
        })
    }
}

/// Keeps one page of drawing commands and one image in memory. The output
/// must start at offset zero and be discarded on any error.
pub struct ContactSheetPdf<W> {
    pdf: pdf::Pdf<W>,
    layout: ContactSheetLayout,
    total: u32,
    count: u32,
    content: Vec<u8>,
    images: String,
}

const MARGIN: f32 = 24.;
const GAP: f32 = 9.;

impl<W: Write + Seek> ContactSheetPdf<W> {
    pub fn new(out: W, layout: ContactSheetLayout, total: u32) -> io::Result<Self> {
        if !(1..=ContactSheetLayout::MAX_ASSETS).contains(&total) {
            return Err(io::Error::other("A contact sheet requires 1-100000 assets"));
        }
        Ok(Self {
            pdf: pdf::Pdf::new(out)?,
            layout,
            total,
            count: 0,
            content: Vec::new(),
            images: String::new(),
        })
    }

    pub fn add(&mut self, name: &str, image: Option<DecodedImage>) -> io::Result<()> {
        if self.count >= self.total {
            return Err(io::Error::other("Unexpected extra contact sheet entry"));
        }
        let ContactSheetLayout {
            width,
            height,
            columns,
            rows,
        } = self.layout;
        let capacity = columns * rows;
        let slot = self.count % capacity;
        if slot == 0 {
            let label = format!(
                "Page {} of {}",
                self.count / capacity + 1,
                self.total.div_ceil(capacity)
            );
            writeln!(self.content, "0.12 0.18 0.23 rg")?;
            self.pdf.text(
                &mut self.content,
                MARGIN,
                height - 34.,
                13.,
                "Contact Sheet",
            )?;
            self.pdf.text(
                &mut self.content,
                width - MARGIN - label.len() as f32 * 5.4,
                height - 34.,
                9.,
                &label,
            )?;
            writeln!(
                self.content,
                "0.68 0.73 0.76 RG 0.5 w {MARGIN} {} m {} {} l S",
                height - 43.,
                width - MARGIN,
                height - 43.
            )?;
        }
        let step_x = (width - 2. * MARGIN + GAP) / columns as f32;
        let step_y = (height - 55. - MARGIN + GAP) / rows as f32;
        let w = step_x - GAP;
        let h = step_y - GAP - 15.;
        let x = MARGIN + (slot % columns) as f32 * step_x;
        let y = height - 55. - (slot / columns) as f32 * step_y - h;
        writeln!(
            self.content,
            "0.96 0.97 0.975 rg {x:.2} {y:.2} {w:.2} {h:.2} re f"
        )?;
        if let Some(image) = image {
            let pixels = image::RgbaImage::from_raw(image.width, image.height, image.rgba)
                .filter(|p| (1..=1920).contains(&p.width()) && (1..=1920).contains(&p.height()))
                .ok_or_else(|| io::Error::other("Invalid contact sheet pixels"))?;
            // Approximately 300 dpi, capped at the stored resolution. Never
            // include metadata or opaque trailing bytes from the source JPEG.
            let edge = (w.max(h) * 300. / 72.).ceil().min(1920.) as u32;
            let jpeg = crate::encode_thumbnail(image::DynamicImage::ImageRgba8(pixels), edge, None)
                .map_err(io::Error::other)?;
            let id = self.pdf.image(&jpeg)?;
            self.images.push_str(&format!("/I{slot} {id} 0 R "));
            let scale = (w / jpeg.width as f32).min(h / jpeg.height as f32);
            let iw = jpeg.width as f32 * scale;
            let ih = jpeg.height as f32 * scale;
            writeln!(
                self.content,
                "q {iw:.2} 0 0 {ih:.2} {:.2} {:.2} cm /I{slot} Do Q",
                x + (w - iw) / 2.,
                y + (h - ih) / 2.
            )?;
        } else {
            writeln!(self.content, "0.38 0.42 0.45 rg")?;
            self.pdf.text(
                &mut self.content,
                x + w / 2. - 23.1,
                y + h / 2. - 2.5,
                7.,
                "Unavailable",
            )?;
        }
        let size = (w / 15.).clamp(7.5, 9.);
        let caption = caption(name, (w / (size * 0.6)).floor() as usize);
        let left = x + (w - caption.chars().count() as f32 * size * 0.6) / 2.;
        writeln!(self.content, "0.12 0.18 0.23 rg")?;
        // Keep the full filename available to readers that support ActualText
        // even when the printed label is abbreviated or a glyph is missing.
        let actual = name.len() <= 4096;
        if actual {
            write!(self.content, "/Span << /ActualText <FEFF")?;
            for code in name.encode_utf16() {
                write!(self.content, "{code:04X}")?;
            }
            writeln!(self.content, "> >> BDC")?;
        }
        self.pdf
            .text(&mut self.content, left, y - 11., size, &caption)?;
        if actual {
            writeln!(self.content, "EMC")?;
        }
        self.count += 1;
        if slot + 1 == capacity || self.count == self.total {
            self.pdf.page(&self.content, &self.images)?;
            self.content.clear();
            self.images.clear();
        }
        Ok(())
    }

    pub fn finish(self) -> io::Result<u32> {
        if self.count != self.total {
            return Err(io::Error::other("Incomplete contact sheet"));
        }
        self.pdf.finish(self.layout.width, self.layout.height)?;
        Ok(self.total.div_ceil(self.layout.columns * self.layout.rows))
    }
}

fn caption(name: &str, limit: usize) -> String {
    if name.chars().take(limit + 1).count() <= limit {
        return name.to_owned();
    }
    let tail = (limit / 2).min(10);
    let mut text: String = name.chars().take(limit.saturating_sub(tail + 1)).collect();
    text.push('…');
    let end: Vec<_> = name.chars().rev().take(tail).collect();
    text.extend(end.into_iter().rev());
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn two_pages_render_as_expected_with_uncropped_portrait_and_landscape() {
        let layout = ContactSheetLayout::new("Letter", "landscape", 2, 1).unwrap();
        let mut bytes = Cursor::new(Vec::new());
        let mut sheet = ContactSheetPdf::new(&mut bytes, layout, 3).unwrap();
        let solid = |width, height, color: [u8; 4]| {
            Some(DecodedImage {
                width,
                height,
                rgba: color.repeat((width * height) as usize),
            })
        };
        sheet
            .add("Café (1).jpg", solid(80, 40, [250, 0, 0, 255]))
            .unwrap();
        sheet.add("Ω.png", solid(40, 80, [0, 0, 250, 255])).unwrap();
        sheet.add("\n) /Launch (bad🦀", None).unwrap();
        assert_eq!(sheet.finish().unwrap(), 2);
        let bytes = bytes.into_inner();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("/Launch"));
        assert!(text.contains("D83EDD80> >> BDC")); // crab emoji in ActualText
        assert!(text.contains("> <00E9>"));
        assert!(text.contains("> <03A9>"));
        let doc = craft_pdf::open_slice_with_options(&bytes, None, &Default::default()).unwrap();
        assert_eq!(doc.pages().len(), 2);
        for page in doc.pages().iter() {
            assert_eq!(page.render_dimensions(), (792., 612.));
        }
        let (page, _, _) = crate::craft_documents::prepare_document(&bytes, "pdf", 1000).unwrap();
        let pixels = page.to_rgb8();
        let red = pixels.get_pixel(40, 320).0;
        let blue = pixels.get_pixel(580, 70).0;
        assert!(red[0] > 230 && red[1] < 20);
        assert!(blue[2] > 230 && blue[1] < 20);
        for (x, y) in [(40, 70), (430, 320)] {
            assert!(pixels.get_pixel(x, y).0.iter().all(|c| *c > 225));
        }
    }

    #[test]
    fn paper_sizes_dense_grid_and_long_caption() {
        for paper in ContactSheetLayout::PAPERS {
            for orientation in ["portrait", "landscape"] {
                let layout = ContactSheetLayout::new(paper, orientation, 6, 8).unwrap();
                let mut bytes = Cursor::new(Vec::new());
                let mut sheet = ContactSheetPdf::new(&mut bytes, layout, 49).unwrap();
                for _ in 0..49 {
                    sheet
                        .add("Full resolution image with a long name.jpg", None)
                        .unwrap();
                }
                assert_eq!(sheet.finish().unwrap(), 2);
                let doc =
                    craft_pdf::open_slice_with_options(bytes.get_ref(), None, &Default::default())
                        .unwrap();
                assert_eq!(doc.pages().len(), 2);
                let (w, h) = doc.pages().first().unwrap().render_dimensions();
                assert_eq!(w > h, orientation == "landscape");
            }
        }
        let label = caption(&format!("é{}.jpg", "🦀".repeat(10000)), 12);
        assert_eq!(label.chars().count(), 12);
        assert!(label.starts_with('é') && label.contains('…') && label.ends_with(".jpg"));
    }

    #[test]
    fn invalid_pixels_and_short_writes_fail() {
        let layout = ContactSheetLayout::new("A4", "portrait", 4, 5).unwrap();
        let mut sheet = ContactSheetPdf::new(Cursor::new(Vec::new()), layout, 1).unwrap();
        assert!(sheet
            .add(
                "",
                Some(DecodedImage {
                    width: u32::MAX,
                    height: u32::MAX,
                    rgba: vec![]
                })
            )
            .is_err());
        assert!(sheet.finish().is_err());
        let mut buffer = [0u8; 512];
        let mut sheet = ContactSheetPdf::new(Cursor::new(&mut buffer[..]), layout, 1).unwrap();
        assert!(sheet
            .add("missing.jpg", None)
            .and_then(|_| sheet.finish())
            .is_err());
    }
}
