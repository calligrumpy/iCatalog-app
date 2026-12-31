//! Streaming PDF 1.7 subset. Only internal dictionaries, hex glyph IDs and
//! re-encoded pixels reach the file. Objects 1 and 2 are forward references
//! to the page tree and the shared font, completed once all pages are known.
use std::collections::BTreeMap;
use std::io::{self, Seek, Write};

const FONT: &[u8] = include_bytes!("../../../../assets/fonts/JetBrainsMono-Regular.ttf");

pub(super) struct Pdf<W> {
    out: W,
    offsets: Vec<u64>,
    pages: Vec<usize>,
    face: ttf_parser::Face<'static>,
    used: BTreeMap<u16, char>,
}

impl<W: Write + Seek> Pdf<W> {
    pub fn new(mut out: W) -> io::Result<Self> {
        let face = ttf_parser::Face::parse(FONT, 0)
            .map_err(|_| io::Error::other("Invalid bundled font"))?;
        out.write_all(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")?;
        Ok(Self {
            out,
            offsets: vec![0, 0, 0],
            pages: Vec::new(),
            face,
            used: BTreeMap::new(),
        })
    }

    fn position(&mut self) -> io::Result<u64> {
        let offset = self.out.stream_position()?;
        if offset >= 2_147_483_648 {
            return Err(io::Error::other(
                "Contact sheet exceeds 2 GiB. Narrow the results and retry.",
            ));
        }
        Ok(offset)
    }

    fn begin(&mut self) -> io::Result<usize> {
        let id = self.offsets.len();
        let offset = self.position()?;
        self.offsets.push(offset);
        writeln!(self.out, "{id} 0 obj")?;
        Ok(id)
    }

    fn stream(&mut self, attrs: &str, bytes: &[u8]) -> io::Result<usize> {
        let id = self.begin()?;
        writeln!(self.out, "<< {attrs} /Length {} >>\nstream", bytes.len())?;
        self.out.write_all(bytes)?;
        self.out.write_all(b"\nendstream\nendobj\n")?;
        Ok(id)
    }

    pub fn image(&mut self, image: &crate::Thumbnail) -> io::Result<usize> {
        self.stream(&format!("/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode", image.width, image.height), &image.bytes)
    }

    // JetBrains Mono advances 600 font units at PDF's 1000-unit scale.
    pub fn text(
        &mut self,
        page: &mut Vec<u8>,
        x: f32,
        y: f32,
        size: f32,
        text: &str,
    ) -> io::Result<()> {
        write!(page, "BT /F {size} Tf {x:.2} {y:.2} Td <")?;
        for c in text.chars() {
            let c = if c.is_control() { ' ' } else { c };
            let (id, ch) = self
                .face
                .glyph_index(c)
                .map(|g| (g.0, c))
                .or_else(|| self.face.glyph_index('?').map(|g| (g.0, '?')))
                .ok_or_else(|| io::Error::other("Missing fallback glyph"))?;
            self.used.insert(id, ch);
            write!(page, "{id:04X}")?;
        }
        writeln!(page, "> Tj ET")
    }

    pub fn page(&mut self, content: &[u8], images: &str) -> io::Result<()> {
        let stream = self.stream("", content)?;
        let id = self.begin()?;
        writeln!(self.out, "<< /Type /Page /Parent 1 0 R /Resources << /Font << /F 2 0 R >> /XObject << {images} >> >> /Contents {stream} 0 R >>\nendobj")?;
        self.pages.push(id);
        Ok(())
    }

    fn font(&mut self) -> io::Result<()> {
        let mut cmap = b"/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n".to_vec();
        let glyphs = self.used.iter().collect::<Vec<_>>();
        for chunk in glyphs.chunks(100) {
            writeln!(cmap, "{} beginbfchar", chunk.len())?;
            for (id, c) in chunk {
                write!(cmap, "<{id:04X}> <")?;
                for code in c.encode_utf16(&mut [0; 2]) {
                    write!(cmap, "{code:04X}")?;
                }
                writeln!(cmap, ">")?;
            }
            writeln!(cmap, "endbfchar")?;
        }
        writeln!(
            cmap,
            "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend"
        )?;
        let unicode = self.stream("", &cmap)?;
        let file = self.stream(&format!("/Length1 {}", FONT.len()), FONT)?;
        let descriptor = self.begin()?;
        let bounds = self.face.global_bounding_box();
        writeln!(self.out, "<< /Type /FontDescriptor /FontName /JetBrainsMono-Regular /Flags 5 /FontBBox [{} {} {} {}] /ItalicAngle 0 /Ascent {} /Descent {} /CapHeight {} /StemV 80 /FontFile2 {file} 0 R >>\nendobj",
            bounds.x_min, bounds.y_min, bounds.x_max, bounds.y_max, self.face.ascender(), self.face.descender(), self.face.capital_height().unwrap_or(self.face.ascender()))?;
        let cid = self.begin()?;
        writeln!(self.out, "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /JetBrainsMono-Regular /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /CIDToGIDMap /Identity /DW 600 /FontDescriptor {descriptor} 0 R >>\nendobj")?;
        self.offsets[2] = self.position()?;
        writeln!(self.out, "2 0 obj\n<< /Type /Font /Subtype /Type0 /BaseFont /JetBrainsMono-Regular /Encoding /Identity-H /DescendantFonts [{cid} 0 R] /ToUnicode {unicode} 0 R >>\nendobj")
    }

    pub fn finish(mut self, width: f32, height: f32) -> io::Result<()> {
        self.font()?;
        self.offsets[1] = self.position()?;
        write!(
            self.out,
            "1 0 obj\n<< /Type /Pages /MediaBox [0 0 {width} {height}] /Count {} /Kids [",
            self.pages.len()
        )?;
        for page in &self.pages {
            write!(self.out, "{page} 0 R ")?;
        }
        writeln!(self.out, "] >>\nendobj")?;
        let root = self.begin()?;
        writeln!(self.out, "<< /Type /Catalog /Pages 1 0 R >>\nendobj")?;
        let xref = self.position()?;
        let size = self.offsets.len();
        writeln!(self.out, "xref\n0 {size}\n0000000000 65535 f ")?;
        for offset in self.offsets.iter().skip(1) {
            writeln!(self.out, "{offset:010} 00000 n ")?;
        }
        writeln!(
            self.out,
            "trailer\n<< /Size {size} /Root {root} 0 R >>\nstartxref\n{xref}\n%%EOF"
        )?;
        self.position()?;
        self.out.flush()
    }
}
