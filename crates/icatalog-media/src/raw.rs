//! Embedded-JPEG preview extraction from RAW containers (TIFF-based, RAF, CRW, CR3).
//!
//! All parsing is bounds-checked: hostile input yields an error, never a panic.

use crate::{probe, MediaError, Result};

pub(crate) mod crw;

const MAX_PREVIEW: usize = 64 * 1024 * 1024;
const MAX_IFD_DEPTH: usize = 8;
const MAX_IFDS: usize = 64;
const MAX_ENTRIES: usize = 4096;
const MAX_CANDIDATES: usize = 64;
const MAX_BOX_DEPTH: usize = 4;
const MAX_BOXES: usize = 4096;
pub(crate) const RAF_MAGIC: &[u8; 16] = b"FUJIFILMCCD-RAW ";

fn err(msg: &str) -> MediaError {
    MediaError::Decode(msg.to_owned())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Tiff,
    Raf,
    Crw,
    Cr3,
}

fn sniff(bytes: &[u8]) -> Option<Kind> {
    let head = bytes.get(..4)?;
    if head == b"II*\0" || head == b"MM\0*" {
        return Some(Kind::Tiff);
    }
    if bytes.get(..16) == Some(&RAF_MAGIC[..]) {
        return Some(Kind::Raf);
    }
    if crw::matches(bytes) {
        return Some(Kind::Crw);
    }
    if bytes.get(4..8) == Some(&b"ftyp"[..]) && bytes.get(8..12) == Some(&b"crx "[..]) {
        return Some(Kind::Cr3);
    }
    None
}

/// Content-based sniff: true if `bytes` looks like a supported RAW container.
pub fn is_raw(bytes: &[u8]) -> bool {
    sniff(bytes).is_some()
}

/// Return the highest-resolution embedded JPEG preview found in a RAW container.
pub fn raw_preview(bytes: &[u8]) -> Result<Vec<u8>> {
    previews(bytes)?
        .first()
        .map(|jpeg| jpeg.to_vec())
        .ok_or_else(|| err("no usable embedded JPEG preview"))
}

pub(crate) fn previews(bytes: &[u8]) -> Result<Vec<&[u8]>> {
    let kind = sniff(bytes).ok_or_else(|| err("not a supported RAW container"))?;
    let mut cands: Vec<(usize, usize)> = Vec::new();
    match kind {
        Kind::Tiff => tiff_candidates(bytes, &mut cands),
        Kind::Raf => {}
        Kind::Crw => return crw::preview(bytes).map(|jpeg| vec![jpeg]),
        Kind::Cr3 => cr3_candidates(bytes, 0, bytes.len(), 0, &mut 0, &mut cands),
    }
    cands.sort_unstable();
    cands.dedup();
    let declared_tiff = kind == Kind::Tiff && !cands.is_empty();
    // CR3 searches stay inside their boxes, including when an EOI is missing.
    if kind != Kind::Cr3 && cands.is_empty() {
        let mut steps = jpeg_walk_budget(bytes.len());
        cands = scan_jpegs(bytes, &mut steps);
    }
    let mut ranked: Vec<_> = cands
        .into_iter()
        .filter_map(|(off, len)| valid_jpeg(bytes, off, len))
        .collect();
    ranked.sort_by_key(|(area, jpeg)| std::cmp::Reverse((*area, jpeg.len())));
    if declared_tiff && ranked.is_empty() {
        return Err(err("declared JPEG preview is unusable"));
    }
    // The full CR3 JPEG may pass the header probe but fail pixel decode.
    // Allow the saved preview and thumbnail as bounded alternatives.
    let attempts = if kind == Kind::Cr3 { 3 } else { 1 };
    Ok(ranked
        .into_iter()
        .take(attempts)
        .map(|(_, jpeg)| jpeg)
        .collect())
}

fn valid_jpeg(bytes: &[u8], off: usize, len: usize) -> Option<(u64, &[u8])> {
    if !(4..=MAX_PREVIEW).contains(&len) {
        return None;
    }
    let end = off.checked_add(len)?;
    let slice = bytes.get(off..end)?;
    if slice.get(..3)? != [0xFF, 0xD8, 0xFF] {
        return None;
    }
    let info = probe(slice).ok()?;
    if !info.format.eq_ignore_ascii_case("jpeg") {
        return None;
    }
    let width = u64::try_from(info.width).ok()?;
    let height = u64::try_from(info.height).ok()?;
    Some((width.checked_mul(height)?, slice))
}

// Allow a full marker/entropy walk plus retries, even for inputs containing
// many different SOIs whose segments all lead to the same unterminated scan.
fn jpeg_walk_budget(len: usize) -> usize {
    len.saturating_mul(2)
}

/// Find the end (exclusive) of the JPEG starting at `start`, by walking segments.
fn jpeg_end(bytes: &[u8], start: usize, steps: &mut usize) -> Option<usize> {
    if bytes.get(start..start.checked_add(3)?)? != [0xFF, 0xD8, 0xFF] {
        return None;
    }
    let mut pos = start.checked_add(2)?;
    loop {
        *steps = steps.checked_sub(1)?;
        // Expect a marker.
        if *bytes.get(pos)? != 0xFF {
            return None;
        }
        let mut m = *bytes.get(pos.checked_add(1)?)?;
        pos = pos.checked_add(1)?;
        while m == 0xFF {
            *steps = steps.checked_sub(1)?;
            pos = pos.checked_add(1)?;
            m = *bytes.get(pos)?;
        }
        pos = pos.checked_add(1)?;
        match m {
            0xD9 => return Some(pos),
            0xD8 => return None, // Unexpected SOI. Retry from the new start.
            0x00 | 0x01 | 0xD0..=0xD7 => continue,
            _ => {}
        }
        let len = usize::from(u16::from_be_bytes([
            *bytes.get(pos)?,
            *bytes.get(pos.checked_add(1)?)?,
        ]));
        if len < 2 {
            return None;
        }
        pos = pos.checked_add(len)?;
        if m == 0xDA {
            // Entropy-coded data: skip to the next real marker.
            loop {
                *steps = steps.checked_sub(1)?;
                let b = *bytes.get(pos)?;
                if b == 0xFF {
                    let n = *bytes.get(pos.checked_add(1)?)?;
                    if n != 0x00 && !(0xD0..=0xD7).contains(&n) && n != 0xFF {
                        break;
                    }
                    if n == 0xFF {
                        pos = pos.checked_add(1)?;
                        continue;
                    }
                    pos = pos.checked_add(2)?;
                } else {
                    pos = pos.checked_add(1)?;
                }
            }
        }
    }
}

/// The SOI search advances monotonically. All segment walks, including failed
/// attempts, draw from one budget. Skip past found JPEGs to ignore nested ones.
fn scan_jpegs(bytes: &[u8], steps: &mut usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while *steps > 0 && out.len() < MAX_CANDIDATES {
        let Some(tail) = bytes.get(i..) else { break };
        let Some(rel) = tail.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]) else {
            break;
        };
        let start = i.saturating_add(rel);
        match jpeg_end(bytes, start, steps) {
            Some(end) if end > start => {
                out.push((start, end - start));
                i = end;
            }
            _ => i = start.saturating_add(1),
        }
    }
    out
}

struct Tiff<'a> {
    b: &'a [u8],
    le: bool,
}

impl Tiff<'_> {
    fn u16(&self, o: usize) -> Option<u16> {
        let a = self.b.get(o..o.checked_add(2)?)?;
        let a = [*a.first()?, *a.get(1)?];
        Some(if self.le {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        })
    }
    fn u32(&self, o: usize) -> Option<u32> {
        let a = self.b.get(o..o.checked_add(4)?)?;
        let a = [*a.first()?, *a.get(1)?, *a.get(2)?, *a.get(3)?];
        Some(if self.le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
    }
    /// SHORT/LONG values of an entry (capped).
    fn values(&self, entry: usize) -> Option<Vec<u32>> {
        let ty = self.u16(entry.checked_add(2)?)?;
        let count = usize::try_from(self.u32(entry.checked_add(4)?)?).ok()?;
        let size = match ty {
            3 => 2usize,
            4 => 4usize,
            _ => return None,
        };
        if count == 0 || count > MAX_ENTRIES {
            return None;
        }
        let total = count.checked_mul(size)?;
        let data = if total <= 4 {
            entry.checked_add(8)?
        } else {
            usize::try_from(self.u32(entry.checked_add(8)?)?).ok()?
        };
        let mut v = Vec::with_capacity(count);
        for k in 0..count {
            let o = data.checked_add(k.checked_mul(size)?)?;
            v.push(if size == 2 {
                u32::from(self.u16(o)?)
            } else {
                self.u32(o)?
            });
        }
        Some(v)
    }
}

fn tiff_candidates(bytes: &[u8], out: &mut Vec<(usize, usize)>) {
    let le = bytes.get(..2) == Some(&b"II"[..]);
    let t = Tiff { b: bytes, le };
    let Some(first) = t.u32(4).and_then(|v| usize::try_from(v).ok()) else {
        return;
    };
    let mut queue: Vec<(usize, usize)> = vec![(first, 0)];
    let mut visited: Vec<usize> = Vec::new();
    while let Some((ifd, depth)) = queue.pop() {
        if depth > MAX_IFD_DEPTH
            || visited.len() >= MAX_IFDS
            || ifd == 0
            || visited.contains(&ifd)
            || out.len() >= MAX_CANDIDATES
        {
            continue;
        }
        visited.push(ifd);
        let Some(n) = t.u16(ifd) else { continue };
        let n = usize::from(n).min(MAX_ENTRIES);
        let (mut jo, mut jl, mut comp) = (None, None, None);
        let (mut so, mut sc): (Option<Vec<u32>>, Option<Vec<u32>>) = (None, None);
        for i in 0..n {
            let Some(e) = i
                .checked_mul(12)
                .and_then(|x| x.checked_add(2))
                .and_then(|x| x.checked_add(ifd))
            else {
                break;
            };
            let Some(tag) = t.u16(e) else { break };
            match tag {
                0x0201 => jo = t.values(e).and_then(|v| v.first().copied()),
                0x0202 => jl = t.values(e).and_then(|v| v.first().copied()),
                0x0103 => comp = t.values(e).and_then(|v| v.first().copied()),
                0x0111 => so = t.values(e),
                0x0117 => sc = t.values(e),
                0x014A => {
                    if let Some(v) = t.values(e) {
                        for off in v.into_iter().take(16) {
                            if let Ok(o) = usize::try_from(off) {
                                queue.push((o, depth + 1));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if let (Some(o), Some(l)) = (jo, jl) {
            push(out, o, l);
        }
        if let (Some(6 | 7), Some(so), Some(sc)) = (comp, so, sc) {
            if let Some(&o) = so.first() {
                let total = sc.iter().try_fold(0u32, |a, &c| a.checked_add(c));
                if let Some(l) = total {
                    push(out, o, l);
                }
            }
        }
        let next = n
            .checked_mul(12)
            .and_then(|x| x.checked_add(2))
            .and_then(|x| x.checked_add(ifd))
            .and_then(|e| t.u32(e))
            .and_then(|v| usize::try_from(v).ok());
        if let Some(nx) = next {
            queue.push((nx, depth + 1));
        }
    }
}

/// True pixel dimensions of the full-resolution image in a RAW container, when
/// the container declares them (TIFF-based RAW: the sub-image whose
/// NewSubfileType bit 0 is clear, i.e. not a reduced-resolution preview).
/// Returns None when it cannot be determined (e.g. CR3/RAF, or tags absent).
pub fn raw_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    match sniff(bytes) {
        Some(Kind::Crw) => return crw::dimensions(bytes),
        Some(Kind::Tiff) => {}
        // OM-1 uses a TIFF directory with an ORF signature. Use its
        // dimensions independently of the saved JPEG and sensor decoder.
        None if bytes.starts_with(b"IIRO") => {}
        _ => return None,
    }
    let t = Tiff {
        b: bytes,
        le: bytes.get(..2) == Some(&b"II"[..]),
    };
    let first = usize::try_from(t.u32(4)?).ok()?;
    let mut queue: Vec<(usize, usize)> = vec![(first, 0)];
    let mut visited: Vec<usize> = Vec::new();
    let mut best: Option<(u32, u32)> = None;
    let mut exif_ifds: Vec<usize> = Vec::new();
    while let Some((ifd, depth)) = queue.pop() {
        if depth > MAX_IFD_DEPTH || visited.len() >= MAX_IFDS || ifd == 0 || visited.contains(&ifd)
        {
            continue;
        }
        visited.push(ifd);
        let Some(n) = t.u16(ifd) else { continue };
        let n = usize::from(n).min(MAX_ENTRIES);
        let (mut subfile, mut w, mut h) = (None, None, None);
        for i in 0..n {
            let Some(e) = i
                .checked_mul(12)
                .and_then(|x| x.checked_add(2))
                .and_then(|x| x.checked_add(ifd))
            else {
                break;
            };
            let Some(tag) = t.u16(e) else { break };
            match tag {
                0x00FE => subfile = t.values(e).and_then(|v| v.first().copied()),
                0x0100 => w = t.values(e).and_then(|v| v.first().copied()),
                0x0101 => h = t.values(e).and_then(|v| v.first().copied()),
                0x8769 => {
                    if let Some(o) = t
                        .values(e)
                        .and_then(|v| v.first().copied())
                        .and_then(|o| usize::try_from(o).ok())
                    {
                        if exif_ifds.len() < 16 {
                            exif_ifds.push(o);
                        }
                    }
                }
                0x014A => {
                    if let Some(v) = t.values(e) {
                        for off in v.into_iter().take(16) {
                            if let Ok(o) = usize::try_from(off) {
                                queue.push((o, depth + 1));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if let (Some(w), Some(h)) = (w, h) {
            let full = subfile.is_none_or(|s| s & 1 == 0);
            if full && w > 0 && h > 0 {
                let area = |d: (u32, u32)| u64::from(d.0).saturating_mul(u64::from(d.1));
                if best.is_none_or(|b| area((w, h)) > area(b)) {
                    best = Some((w, h));
                }
            }
        }
        let next = n
            .checked_mul(12)
            .and_then(|x| x.checked_add(2))
            .and_then(|x| x.checked_add(ifd))
            .and_then(|e| t.u32(e))
            .and_then(|v| usize::try_from(v).ok());
        if let Some(nx) = next {
            queue.push((nx, depth + 1));
        }
    }
    if best.is_some() {
        return best;
    }
    // Fallback: ExifIFD PixelXDimension / PixelYDimension.
    for ifd in exif_ifds {
        let Some(n) = t.u16(ifd) else { continue };
        let n = usize::from(n).min(MAX_ENTRIES);
        let (mut w, mut h) = (None, None);
        for i in 0..n {
            let Some(e) = i
                .checked_mul(12)
                .and_then(|x| x.checked_add(2))
                .and_then(|x| x.checked_add(ifd))
            else {
                break;
            };
            let Some(tag) = t.u16(e) else { break };
            match tag {
                0xA002 => w = t.values(e).and_then(|v| v.first().copied()),
                0xA003 => h = t.values(e).and_then(|v| v.first().copied()),
                _ => {}
            }
        }
        if let (Some(w), Some(h)) = (w, h) {
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        }
    }
    None
}

fn push(out: &mut Vec<(usize, usize)>, off: u32, len: u32) {
    if let (Ok(o), Ok(l)) = (usize::try_from(off), usize::try_from(len)) {
        out.push((o, l));
    }
}

fn cr3_candidates(
    bytes: &[u8],
    start: usize,
    end: usize,
    depth: usize,
    count: &mut usize,
    out: &mut Vec<(usize, usize)>,
) {
    if depth > MAX_BOX_DEPTH {
        return;
    }
    let end = end.min(bytes.len());
    let mut pos = start;
    while pos < end && *count < MAX_BOXES && out.len() < MAX_CANDIDATES {
        *count += 1;
        let Some(size32) = bytes
            .get(pos..pos.saturating_add(4))
            .and_then(|s| <[u8; 4]>::try_from(s).ok())
            .map(u32::from_be_bytes)
        else {
            return;
        };
        let Some(ty) = bytes.get(pos.saturating_add(4)..pos.saturating_add(8)) else {
            return;
        };
        let (hdr, size) = match size32 {
            0 => (8usize, end - pos),
            1 => {
                let Some(big) = bytes
                    .get(pos.saturating_add(8)..pos.saturating_add(16))
                    .and_then(|s| <[u8; 8]>::try_from(s).ok())
                    .map(u64::from_be_bytes)
                else {
                    return;
                };
                let Ok(big) = usize::try_from(big) else {
                    return;
                };
                (16usize, big)
            }
            n => (8usize, usize::try_from(n).unwrap_or(0)),
        };
        if size < hdr {
            return;
        }
        let Some(box_end) = pos.checked_add(size) else {
            return;
        };
        let box_end = box_end.min(end);
        let body = pos + hdr;
        match ty {
            b"moov" => cr3_candidates(bytes, body, box_end, depth + 1, count, out),
            b"uuid" => {
                // Canon's preview UUID has eight bytes of version/flags and
                // count before PRVW. Other UUIDs may start directly with boxes.
                const PREVIEW_UUID: [u8; 16] = [
                    0xea, 0xf4, 0x2b, 0x5e, 0x1c, 0x98, 0x4b, 0x88, 0xb9, 0xfb, 0xb7, 0xdc, 0x40,
                    0x6e, 0x4d, 0x16,
                ];
                let skip = if bytes
                    .get(body..box_end)
                    .is_some_and(|b| b.starts_with(&PREVIEW_UUID) && b.get(28..32) == Some(b"PRVW"))
                {
                    24
                } else {
                    16
                };
                cr3_candidates(
                    bytes,
                    body.saturating_add(skip),
                    box_end,
                    depth + 1,
                    count,
                    out,
                );
            }
            b"mdat" if depth == 0 => {
                // EOS R starts media data with a full-size JPEG. Other layouts
                // can have several JPEGs or padding before the first image.
                if let Some(payload) = bytes.get(body..box_end) {
                    let mut steps = jpeg_walk_budget(payload.len());
                    let remaining = MAX_CANDIDATES.saturating_sub(out.len());
                    out.extend(
                        scan_jpegs(payload, &mut steps)
                            .into_iter()
                            .take(remaining)
                            .map(|(off, len)| (body.saturating_add(off), len)),
                    );
                }
            }
            b"PRVW" | b"THMB" => {
                // The preview JPEG follows a box-local header whose size varies
                // by camera; search a bounded prefix of the payload for its SOI.
                const SCAN_WINDOW: usize = 1024 * 1024;
                let window_end = body.saturating_add(SCAN_WINDOW).min(box_end);
                if let (Some(w), Some(container)) =
                    (bytes.get(body..window_end), bytes.get(..box_end))
                {
                    if let Some(rel) = w.windows(3).position(|x| x == [0xFF, 0xD8, 0xFF]) {
                        let s = body.saturating_add(rel);
                        let mut steps = jpeg_walk_budget(box_end.saturating_sub(s));
                        if let Some(e) = jpeg_end(container, s, &mut steps) {
                            out.push((s, e - s));
                        }
                    }
                }
            }
            _ => {}
        }
        if box_end <= pos {
            return;
        }
        pos = box_end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{codecs::jpeg::JpegEncoder, ExtendedColorType};

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let px: Vec<u8> = (0..w * h * 3).map(|i| (i % 251) as u8).collect();
        let mut out = Vec::new();
        JpegEncoder::new(&mut out)
            .encode(&px, w, h, ExtendedColorType::Rgb8)
            .unwrap();
        out
    }

    fn w16(le: bool, v: u16) -> [u8; 2] {
        if le {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }
    fn w32(le: bool, v: u32) -> [u8; 4] {
        if le {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }

    /// TIFF with a chain of IFDs, each pointing at one JPEG via 0x0201/0x0202.
    fn tiff(le: bool, jpegs: &[Vec<u8>], bad_offset: bool) -> Vec<u8> {
        let ifd_size = 2 + 2 * 12 + 4;
        let mut out = Vec::new();
        out.extend_from_slice(if le { b"II*\0" } else { b"MM\0*" });
        out.extend_from_slice(&w32(le, 8));
        let mut data_off = 8 + ifd_size * jpegs.len();
        for (i, j) in jpegs.iter().enumerate() {
            out.extend_from_slice(&w16(le, 2));
            let off = if bad_offset {
                0x7FFF_0000
            } else {
                data_off as u32
            };
            for (tag, val) in [(0x0201u16, off), (0x0202, j.len() as u32)] {
                out.extend_from_slice(&w16(le, tag));
                out.extend_from_slice(&w16(le, 4));
                out.extend_from_slice(&w32(le, 1));
                out.extend_from_slice(&w32(le, val));
            }
            let next = if i + 1 < jpegs.len() {
                8 + ifd_size * (i + 1)
            } else {
                0
            };
            out.extend_from_slice(&w32(le, next as u32));
            data_off += j.len();
        }
        for j in jpegs {
            out.extend_from_slice(j);
        }
        out
    }

    fn cr3(j: &[u8]) -> Vec<u8> {
        let mut prvw = vec![0u8; 20];
        prvw.extend_from_slice(j);
        let mut prvw_box = ((prvw.len() + 8) as u32).to_be_bytes().to_vec();
        prvw_box.extend_from_slice(b"PRVW");
        prvw_box.extend_from_slice(&prvw);
        let mut uuid = vec![0u8; 16];
        uuid.extend_from_slice(&prvw_box);
        let mut uuid_box = ((uuid.len() + 8) as u32).to_be_bytes().to_vec();
        uuid_box.extend_from_slice(b"uuid");
        uuid_box.extend_from_slice(&uuid);
        let mut moov = ((uuid_box.len() + 8) as u32).to_be_bytes().to_vec();
        moov.extend_from_slice(b"moov");
        moov.extend_from_slice(&uuid_box);
        let mut out = 24u32.to_be_bytes().to_vec();
        out.extend_from_slice(b"ftypcrx \0\0\0\x01crx isom");
        out.extend_from_slice(&moov);
        out
    }

    #[test]
    fn tiff_le_and_be() {
        let j = jpeg(16, 16);
        for le in [true, false] {
            let f = tiff(le, std::slice::from_ref(&j), false);
            assert!(is_raw(&f));
            assert_eq!(raw_preview(&f).unwrap(), j);
        }
    }

    #[test]
    fn largest_candidate_wins() {
        let small = jpeg(8, 8);
        let big = jpeg(64, 64);
        let f = tiff(true, &[small, big.clone()], false);
        assert_eq!(raw_preview(&f).unwrap(), big);
    }

    #[test]
    fn higher_resolution_preview_wins_even_when_its_jpeg_is_smaller() {
        let noisy_small = jpeg(64, 64);
        let mut flat_large = Vec::new();
        JpegEncoder::new(&mut flat_large)
            .encode(&vec![0; 160 * 160 * 3], 160, 160, ExtendedColorType::Rgb8)
            .unwrap();
        assert!(noisy_small.len() > flat_large.len());
        let tiff_file = tiff(true, &[noisy_small.clone(), flat_large.clone()], false);
        assert!(raw_preview(&tiff_file).unwrap() == flat_large);
        let mut raf_file = RAF_MAGIC.to_vec();
        raf_file.extend_from_slice(&noisy_small);
        raf_file.extend_from_slice(&flat_large);
        assert!(raw_preview(&raf_file).unwrap() == flat_large);
    }

    #[test]
    fn raf_preview() {
        let j = jpeg(16, 16);
        let mut f = RAF_MAGIC.to_vec();
        f.extend_from_slice(&[0u8; 40]);
        f.extend_from_slice(&j);
        f.extend_from_slice(&[0u8; 10]);
        assert!(is_raw(&f));
        assert_eq!(raw_preview(&f).unwrap(), j);
        assert_eq!(
            crate::prepare_media(&f, "raf", 256)
                .unwrap()
                .metadata_errors,
            0
        );

        // A readable JPEG with a broken EXIF packet still reports the error.
        let mut bad = RAF_MAGIC.to_vec();
        bad.extend(b"\xff\xd8\xff\xe1\0\x0bExif\0\0bad");
        bad.extend(&j[2..]);
        assert_eq!(
            crate::prepare_media(&bad, "raf", 256)
                .unwrap()
                .metadata_errors,
            1
        );
    }

    #[test]
    fn fallback_charges_failed_walks_to_one_linear_budget() {
        // Every APP1 jumps to the same scan with no end marker. Rewalking
        // that suffix for every candidate would be quadratic.
        for count in [8u16, 128, 1024] {
            let good = jpeg(8, 8);
            let mut bytes = good.clone();
            for remaining in (1..=count).rev() {
                bytes.extend_from_slice(&[0xff, 0xd8, 0xff, 0xe1]);
                bytes.extend_from_slice(&(6 * remaining - 4).to_be_bytes());
            }
            bytes.extend_from_slice(&[0xff, 0xda, 0, 2]);
            bytes.resize(bytes.len() + 4096, 0);
            let mut steps = jpeg_walk_budget(bytes.len());
            assert_eq!(steps, 2 * bytes.len());
            assert_eq!(scan_jpegs(&bytes, &mut steps), [(0, good.len())]);
            assert_eq!(steps, 0);
        }
    }

    #[test]
    fn fallback_retries_after_incomplete_starts() {
        let mut bytes = RAF_MAGIC.to_vec();
        bytes.extend_from_slice(&[0xff, 0xd8].repeat(4096));
        let good = jpeg(8, 8);
        bytes.extend_from_slice(&good);
        assert_eq!(raw_preview(&bytes).unwrap(), good);
    }

    #[test]
    fn cr3_preview() {
        let j = jpeg(16, 16);
        let f = cr3(&j);
        assert!(is_raw(&f));
        assert_eq!(raw_preview(&f).unwrap(), j);
        let mut candidates = Vec::new();
        cr3_candidates(&f, 0, f.len(), 0, &mut 0, &mut candidates);
        assert_eq!(candidates, [(f.len() - j.len(), j.len())]);

        // A declared box cannot borrow an EOI from a following sibling.
        let mut split = cr3(&j[..j.len() - 2]);
        split.extend_from_slice(&[0xff, 0xd9]);
        candidates.clear();
        cr3_candidates(&split, 0, split.len(), 0, &mut 0, &mut candidates);
        assert!(candidates.is_empty());
        assert!(raw_preview(&split).is_err());
    }

    #[test]
    fn cr3_media_walk_retries_bad_starts_and_considers_later_jpegs() {
        let mut bytes = b"\0\0\0\x10ftypcrx \0\0\0\0".to_vec();
        let mut payload = jpeg(8, 6);
        let medium = jpeg(16, 12);
        payload.extend(&medium);
        bytes.extend(((payload.len() + 8) as u32).to_be_bytes());
        bytes.extend(b"mdat");
        bytes.extend(payload);
        assert_eq!(raw_preview(&bytes).unwrap(), medium);
        let large = jpeg(32, 24);
        bytes.extend(b"\0\0\0\0mdat\xff\xd8\xff\xe1\xff\xff");
        bytes.extend(&large);
        assert_eq!(raw_preview(&bytes).unwrap(), large);
    }

    #[test]
    fn cr3_ranks_canon_preview_and_leading_media_jpeg_above_thumbnail() {
        fn bx(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
            let mut bytes = ((data.len() + 8) as u32).to_be_bytes().to_vec();
            bytes.extend(kind);
            bytes.extend(data);
            bytes
        }
        let mut bytes = bx(b"ftyp", b"crx \0\0\0\x01crx isom");
        let small = jpeg(8, 6);
        bytes.extend(bx(b"moov", &bx(b"THMB", &small)));
        let medium = jpeg(24, 16);
        let mut uuid = vec![
            0xea, 0xf4, 0x2b, 0x5e, 0x1c, 0x98, 0x4b, 0x88, 0xb9, 0xfb, 0xb7, 0xdc, 0x40, 0x6e,
            0x4d, 0x16,
        ];
        uuid.extend(1u64.to_be_bytes());
        uuid.extend(bx(b"PRVW", &medium));
        bytes.extend(bx(b"uuid", &uuid));
        assert_eq!(raw_preview(&bytes).unwrap(), medium);

        let large = jpeg(48, 32);
        let mut full = bytes.clone();
        full.extend(b"\0\0\0\x01mdat");
        full.extend(((large.len() + 16) as u64).to_be_bytes());
        full.extend(&large);
        assert_eq!(raw_preview(&full).unwrap(), large);
        assert_eq!(raw_dimensions(&full), None);

        // An EOI outside mdat cannot complete the largest JPEG.
        let mut split = bytes.clone();
        split.extend(bx(b"mdat", &large[..large.len() - 2]));
        split.extend([0xff, 0xd9]);
        assert_eq!(raw_preview(&split).unwrap(), medium);

        // Header dimensions are readable but decoding exceeds the side limit.
        let mut bad = large;
        let sof = bad.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        bad[sof + 7..sof + 9].copy_from_slice(&u16::MAX.to_be_bytes());
        bytes.extend(bx(b"mdat", &bad));
        assert_eq!(raw_preview(&bytes).unwrap(), bad);
        let prepared = crate::prepare_media(&bytes, "cr3", 256).unwrap();
        assert_eq!(
            (prepared.thumbnail.width, prepared.thumbnail.height),
            (24, 16)
        );
    }

    fn heap(records: &[(u16, &[u8])]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut directory = (records.len() as u16).to_le_bytes().to_vec();
        for (tag, value) in records {
            directory.extend(tag.to_le_bytes());
            directory.extend((value.len() as u32).to_le_bytes());
            directory.extend((data.len() as u32).to_le_bytes());
            data.extend_from_slice(value);
        }
        directory.extend((data.len() as u32).to_le_bytes());
        data.extend(directory);
        data
    }

    fn crw(records: &[(u16, &[u8])]) -> Vec<u8> {
        let mut bytes = b"II\x1a\0\0\0HEAPCCDR".to_vec();
        bytes.resize(26, 0);
        bytes.extend(heap(records));
        bytes
    }

    #[test]
    fn crw_reads_ciff_camera_and_original_dimensions_separately_from_jpeg() {
        let camera = heap(&[(0x080a, b"Canon\0Synthetic\0padding")]);
        let info = [3000u32, 2000, 0, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let props = heap(&[(0x1810, &info), (0x2807, &camera)]);
        let j = jpeg(32, 20);
        let bytes = crw(&[(0x2005, &jpeg(64, 64)), (0x2007, &j), (0x300a, &props)]);
        assert!(is_raw(&bytes));
        assert_eq!(raw_preview(&bytes).unwrap(), j);
        assert_eq!(raw_dimensions(&bytes), Some((3000, 2000)));
        let p = crate::prepare_media(&bytes, "CRW", 256).unwrap();
        assert_eq!(p.source, "raw_preview");
        assert_eq!(p.metadata_errors, 0);
        assert_eq!((p.width, p.height), (Some(3000), Some(2000)));
        assert_eq!((p.thumbnail.width, p.thumbnail.height), (32, 20));
        assert_eq!(p.exif.make.as_deref(), Some("Canon"));
        assert_eq!(p.exif.model.as_deref(), Some("Synthetic"));
        assert_eq!(p.exif.orientation, Some(1));
        assert_eq!(crate::generator_version(Some(&p.format)), 4);
    }

    #[test]
    fn crw_rejects_bad_directory_or_record_even_with_intact_jpeg_bytes() {
        let j = jpeg(8, 8);
        let bytes = crw(&[(0x2007, &j)]);
        assert_eq!(raw_dimensions(&bytes), None);
        let table = 26 + j.len();
        for (pos, replacement) in [
            (2, u32::MAX),
            (table + 4, u32::MAX),
            (table + 8, u32::MAX),
            (table + 4, j.len() as u32 - 2),
            (table + 4, j.len() as u32 + 1),
            (bytes.len() - 4, u32::MAX),
            (table, u32::MAX),
        ] {
            let mut bad = bytes.clone();
            bad[pos..pos + 4].copy_from_slice(&replacement.to_le_bytes());
            assert!(raw_preview(&bad).is_err());
            assert!(crate::prepare_media(&bad, "crw", 256).is_err());
        }
        assert!(raw_preview(&crw(&[(0x2005, &j)])).is_err());
    }

    #[test]
    fn non_raw_rejected() {
        let mut png = Vec::new();
        image::DynamicImage::new_rgb8(2, 2)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert!(!is_raw(&png));
        assert!(raw_preview(&png).is_err());
        assert!(raw_preview(&[1, 2, 3, 4, 5, 6, 7, 8, 9]).is_err());
        assert!(!is_raw(&[]));
    }

    #[test]
    fn bigtiff_rejected() {
        assert!(!is_raw(b"II+\0\x08\0\0\0"));
        assert!(raw_preview(b"MM\0+\0\x08\0\0").is_err());
    }

    #[test]
    fn out_of_range_offset_errors() {
        let f = tiff(true, &[jpeg(8, 8)], true);
        assert!(raw_preview(&f).is_err());
    }

    #[test]
    fn nested_exif_jpeg_not_truncated() {
        // Outer JPEG whose APP1 embeds a smaller JPEG (with its own EOI).
        let inner = jpeg(8, 8);
        let outer = jpeg(32, 32);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&inner);
        let seg_len = (app1.len() + 2) as u16;
        let mut v = vec![0xFF, 0xD8, 0xFF, 0xE1];
        v.extend_from_slice(&seg_len.to_be_bytes());
        v.extend_from_slice(&app1);
        v.extend_from_slice(outer.get(2..).unwrap());
        let mut f = RAF_MAGIC.to_vec();
        f.extend_from_slice(&v);
        assert_eq!(raw_preview(&f).unwrap(), v);
    }

    /// LE TIFF; each IFD is a list of (tag, value) LONG entries; IFD i chains
    /// to i+1; `sub` = (parent ifd index, child ifd index) adds a SubIFD tag.
    fn tiff_ifds(ifds: &[Vec<(u16, u32)>], sub: Option<(usize, usize)>) -> Vec<u8> {
        let size = |n: usize| 2 + 12 * n + 4;
        let mut lists: Vec<Vec<(u16, u32)>> = ifds.to_vec();
        let mut offs = Vec::new();
        let mut pos = 8usize;
        // Provisional layout (sub entry adds one entry to parent).
        if let Some((p, _)) = sub {
            lists[p].push((0x014A, 0));
        }
        for l in &lists {
            offs.push(pos);
            pos += size(l.len());
        }
        if let Some((p, c)) = sub {
            let off = offs[c] as u32;
            lists[p].last_mut().unwrap().1 = off;
        }
        let mut out = b"II*\0".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes());
        for (i, l) in lists.iter().enumerate() {
            out.extend_from_slice(&(l.len() as u16).to_le_bytes());
            let mut l = l.clone();
            l.sort_by_key(|e| e.0);
            for (tag, v) in l {
                out.extend_from_slice(&tag.to_le_bytes());
                out.extend_from_slice(&4u16.to_le_bytes());
                out.extend_from_slice(&1u32.to_le_bytes());
                out.extend_from_slice(&v.to_le_bytes());
            }
            let next = if sub.is_none() && i + 1 < lists.len() {
                offs[i + 1] as u32
            } else {
                0
            };
            out.extend_from_slice(&next.to_le_bytes());
        }
        out
    }

    #[test]
    fn orf_dimensions_ignore_reduced_images_and_invalid_offsets() {
        let mut bytes = tiff_ifds(
            &[
                vec![(256, 5220), (257, 3912)],
                vec![(254, 1), (256, 6400), (257, 4800)],
            ],
            None,
        );
        bytes[..4].copy_from_slice(b"IIRO");
        assert_eq!(raw_dimensions(&bytes), Some((5220, 3912)));
        assert_eq!(crate::generator_version(Some("orf")), 4);
        bytes[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(raw_dimensions(&bytes), None);
    }

    #[test]
    fn dimensions_from_subifd() {
        let f = tiff_ifds(
            &[
                vec![(254, 1), (256, 1024), (257, 683)],
                vec![(254, 0), (256, 6048), (257, 4024)],
            ],
            Some((0, 1)),
        );
        assert_eq!(raw_dimensions(&f), Some((6048, 4024)));
    }

    #[test]
    fn dimensions_largest_candidate() {
        let f = tiff_ifds(
            &[
                vec![(254, 0), (256, 100), (257, 100)],
                vec![(254, 0), (256, 6048), (257, 4024)],
            ],
            None,
        );
        assert_eq!(raw_dimensions(&f), Some((6048, 4024)));
    }

    #[test]
    fn dimensions_reduced_only_is_none() {
        let f = tiff_ifds(&[vec![(254, 1), (256, 1024), (257, 683)]], None);
        assert_eq!(raw_dimensions(&f), None);
    }

    /// Reduced-only IFD0 with an ExifIFD (IFD index 1, via 0x8769 -> its offset).
    fn tiff_with_exif(exif: Vec<(u16, u32)>) -> Vec<u8> {
        // IFD0 has 3 entries + ExifIFD pointer = 4 entries.
        let ifd0_size = 2 + 12 * 4 + 4;
        let exif_off = (8 + ifd0_size) as u32;
        let mut f = tiff_ifds(
            &[vec![(254, 1), (256, 1024), (257, 683), (0x8769, exif_off)]],
            None,
        );
        f.extend_from_slice(&(exif.len() as u16).to_le_bytes());
        for (tag, v) in exif {
            f.extend_from_slice(&tag.to_le_bytes());
            f.extend_from_slice(&4u16.to_le_bytes());
            f.extend_from_slice(&1u32.to_le_bytes());
            f.extend_from_slice(&v.to_le_bytes());
        }
        f.extend_from_slice(&0u32.to_le_bytes());
        f
    }

    #[test]
    fn dimensions_from_exif_ifd() {
        let f = tiff_with_exif(vec![(0xA002, 6000), (0xA003, 4000)]);
        assert_eq!(raw_dimensions(&f), Some((6000, 4000)));
    }

    #[test]
    fn dimensions_exif_ifd_unusable_is_none() {
        assert_eq!(raw_dimensions(&tiff_with_exif(vec![(0xA002, 6000)])), None);
        assert_eq!(
            raw_dimensions(&tiff_with_exif(vec![(0xA002, 0), (0xA003, 0)])),
            None
        );
        assert_eq!(raw_dimensions(&tiff_with_exif(vec![])), None);
    }

    #[test]
    fn dimensions_exif_ifd_truncation_safe() {
        let f = tiff_with_exif(vec![(0xA002, 6000), (0xA003, 4000)]);
        for n in 0..f.len() {
            let _ = raw_dimensions(f.get(..n).unwrap());
        }
    }

    #[test]
    fn dimensions_plain_tiff_uses_ifd0() {
        let f = tiff_ifds(&[vec![(256, 20), (257, 10)]], None);
        assert_eq!(raw_dimensions(&f), Some((20, 10)));
    }

    #[test]
    fn dimensions_cr3_raf_none_and_truncation_safe() {
        let j = jpeg(16, 16);
        assert_eq!(raw_dimensions(&cr3(&j)), None);
        let mut raf = RAF_MAGIC.to_vec();
        raf.extend_from_slice(&j);
        assert_eq!(raw_dimensions(&raf), None);
        let f = tiff_ifds(
            &[
                vec![(254, 1), (256, 1024), (257, 683)],
                vec![(254, 0), (256, 6048), (257, 4024)],
            ],
            Some((0, 1)),
        );
        for n in 0..f.len() {
            let _ = raw_dimensions(f.get(..n).unwrap());
        }
    }

    #[test]
    fn truncation_and_mutation_never_panic() {
        let j = jpeg(16, 16);
        let files = [
            tiff(true, &[jpeg(8, 8), j.clone()], false),
            tiff(false, std::slice::from_ref(&j), false),
            cr3(&j),
            crw(&[(0x2007, &j)]),
            {
                let mut f = RAF_MAGIC.to_vec();
                f.extend_from_slice(&j);
                f
            },
        ];
        for f in &files {
            for n in 0..f.len() {
                let t = f.get(..n).unwrap();
                let _ = is_raw(t);
                let _ = raw_preview(t);
            }
            for i in 0..f.len().min(120) {
                for b in [0x00u8, 0xFF, 0x7F] {
                    let mut m = f.clone();
                    if let Some(x) = m.get_mut(i) {
                        *x = b;
                    }
                    let _ = raw_preview(&m);
                }
            }
        }
    }
}
