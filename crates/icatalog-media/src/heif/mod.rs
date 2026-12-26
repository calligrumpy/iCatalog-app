//! Bounded HEIC and AVIF stills. Resolve the primary item before decoding pixels.
mod alpha;
mod boxes;
mod properties;
mod render;

use crate::{ColorInfo, ExifData, ImageInfo, MediaError, PreparedMedia, Result};
use boxes::{locations, Locations, Reader};
use std::collections::{BTreeMap, BTreeSet};

const MAX_METADATA: usize = 4 * 1024 * 1024;
const MAX_CANVAS: u64 = 64_000_000;

pub(super) fn candidate(bytes: &[u8]) -> bool {
    // The bytes "ftyp" can also straddle the length and body of a JPEG comment.
    matches!(Reader(bytes).next_box(), Some((b"ftyp", body))
        if (8..=4104).contains(&body.0.len()) && body.0.len().is_multiple_of(4))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Hevc,
    Av1,
    Grid,
    Exif,
    Xmp,
    Other,
}

type Items = BTreeMap<u32, Item>;

fn items(mut info: Reader<'_>) -> Option<Items> {
    let (version, _) = info.full(1, 0)?;
    let count = usize::try_from(info.id(version == 1)?).ok()?;
    let entries = info.children()?;
    if entries.0.len() != count {
        return None;
    }
    let mut items = Items::new();
    for (tag, mut entry) in entries.0 {
        let (version, _) = entry.full(3, 1)?;
        if tag != b"infe" || version < 2 {
            return None;
        }
        let id = entry.id(version == 3)?;
        let protected = entry.short()? != 0;
        let code = entry.code()?;
        let mut fields = entry.0.split(|v| *v == 0);
        fields.next()?; // item_name
        let kind = match code {
            _ if protected => Item::Other,
            b"hvc1" => Item::Hevc,
            b"av01" => Item::Av1,
            b"grid" => Item::Grid,
            b"Exif" => Item::Exif,
            b"mime"
                if fields.next() == Some(b"application/rdf+xml")
                    && fields.next().is_none_or(<[u8]>::is_empty) =>
            {
                Item::Xmp
            }
            _ => Item::Other,
        };
        if id == 0 || items.insert(id, kind).is_some() {
            return None;
        }
    }
    Some(items)
}

#[derive(Default)]
struct Links {
    tiles: Vec<u32>,
    inputs: BTreeMap<u32, Vec<u32>>,
    thumbnails: Vec<u32>,
    exif: Option<u32>,
    xmp: Option<u32>,
}

impl Links {
    // Heifer re-reads the container and resolves auxiliary images itself.
    // Check each reachable input against our local extents before that happens.
    fn local_pixels(&self, root: u32, data: &Locations<'_>) -> bool {
        let mut pending = vec![root];
        let mut seen = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if data.get(&id).is_none_or(Vec::is_empty) {
                return false;
            }
            if let Some(inputs) = self.inputs.get(&id) {
                pending.extend_from_slice(inputs);
            }
        }
        true
    }
}

fn links(
    mut refs: Reader<'_>,
    primary: u32,
    items: &Items,
    alpha_items: &BTreeSet<u32>,
) -> Option<Links> {
    let mut result = Links::default();
    if refs.0.is_empty() {
        return Some(result);
    }
    let wide = refs.full(1, 0)?.0 == 1;
    let mut budget = 32768usize;
    for (tag, mut entry) in refs.children()?.0 {
        if !matches!(tag, b"cdsc" | b"dimg" | b"thmb" | b"auxl" | b"pred") {
            continue;
        }
        let from = entry.id(wide)?;
        let count = entry.short()?;
        budget = budget.checked_sub(usize::from(count))?;
        for _ in 0..count {
            let to = entry.id(wide)?;
            // Derived images and HEVC predictions name their inputs.
            // An alpha image instead names the item it masks.
            if matches!(tag, b"dimg" | b"pred") {
                result.inputs.entry(from).or_default().push(to);
                if tag == b"dimg" && from == primary {
                    result.tiles.push(to);
                }
            } else if tag == b"auxl" && alpha_items.contains(&from) {
                result.inputs.entry(to).or_default().push(from);
            } else if tag == b"thmb" && to == primary {
                result.thumbnails.push(from);
            } else if tag == b"cdsc" && to == primary {
                match items.get(&from) {
                    Some(Item::Exif) => {
                        result.exif.get_or_insert(from);
                    }
                    Some(Item::Xmp) => {
                        result.xmp.get_or_insert(from);
                    }
                    _ => {}
                }
            }
        }
        if !entry.0.is_empty() {
            return None;
        }
    }
    Some(result)
}

fn payload(parts: &[&[u8]], limit: usize) -> Option<Vec<u8>> {
    let size = parts
        .iter()
        .try_fold(0usize, |n, p| n.checked_add(p.len()))?;
    (size > 0 && size <= limit).then(|| parts.concat())
}

fn grid(data: &[&[u8]], count: usize) -> Option<(u32, u32)> {
    let descriptor = payload(data, 12)?;
    let mut reader = Reader(&descriptor);
    if reader.byte()? != 0 {
        return None;
    }
    let flags = reader.byte()?;
    let rows = usize::from(reader.byte()?) + 1;
    let columns = usize::from(reader.byte()?) + 1;
    if flags > 1 || rows.checked_mul(columns)? != count {
        return None;
    }
    let dimensions = (reader.id(flags == 1)?, reader.id(flags == 1)?);
    reader.0.is_empty().then_some(dimensions)
}

fn format(mut ftyp: Reader<'_>, codec: &Item) -> Option<String> {
    let major = ftyp.code()?;
    let minor = ftyp.code()?;
    let mut heic = false;
    let mut avif = false;
    let mut generic = false;
    // In a compact file the minor version carries the codec brand.
    let brand = if major == b"mif3" { minor } else { major };
    for brand in std::iter::once(brand).chain(ftyp.0.as_chunks::<4>().0) {
        match brand {
            b"heic" | b"heix" | b"heim" | b"heis" => heic = true,
            b"avif" => avif = true,
            b"mif1" => generic = true,
            b"avis" | b"msf1" | b"hevc" | b"hevx" | b"crx " => return None,
            _ => {}
        }
    }
    match codec {
        Item::Hevc if heic || (generic && !avif) => Some("heic".into()),
        Item::Av1 if avif => Some("avif".into()),
        _ => None,
    }
}

pub(super) struct Still<'a> {
    bytes: &'a [u8],
    canvas_pixels: u64,
    has_thumbnail: bool,
    pub info: ImageInfo,
    pub color: ColorInfo,
    orientation: Option<i64>,
    exif: Option<ExifItem<'a>>,
    xmp: Option<Vec<&'a [u8]>>,
}

fn extract<'a>(data: &mut Locations<'a>, id: Option<u32>) -> Option<Vec<&'a [u8]>> {
    id.map(|id| data.remove(&id).unwrap_or_default())
}

// A mini box packs the image, properties and metadata into one bit stream.
// Let the decoder resolve its chunks, retaining only borrowed metadata slices.
fn compact<'a>(file: &'a [u8], ftyp: Reader<'_>, mini: Reader<'_>) -> Option<Still<'a>> {
    if !ftyp.0.starts_with(b"mif3") {
        return None;
    }
    let parsed = heifer::HeifFile::parse(file).ok()?;
    let id = parsed.primary_id;
    let codec = match &parsed.item(id).ok()?.item_type.0 {
        b"hvc1" => Item::Hevc,
        b"av01" => Item::Av1,
        _ => return None,
    };
    let (width, height) = parsed.image_size(id).ok()??;
    crate::check_dims(width, height).ok()?;
    // The low three bits of the second byte encode EXIF orientation minus one.
    let orientation = i64::from(mini.0.get(1)? & 7) + 1;
    let metadata = |kind: &[u8; 4]| {
        let item = parsed.items.iter().find(|item| &item.item_type.0 == kind)?;
        match parsed.item_data(item.id).ok()? {
            std::borrow::Cow::Borrowed(bytes) if bytes.len() <= MAX_METADATA => Some(bytes),
            _ => None,
        }
    };
    Some(Still {
        bytes: file,
        canvas_pixels: u64::from(width) * u64::from(height),
        has_thumbnail: false,
        info: ImageInfo {
            format: format(ftyp, &codec)?,
            width: width.into(),
            height: height.into(),
        },
        color: parsed
            .icc_profile(id)
            .ok()
            .flatten()
            .and_then(properties::icc)
            .unwrap_or_default(),
        orientation: Some(orientation),
        exif: metadata(b"Exif").map(ExifItem::Tiff),
        xmp: metadata(b"mime").map(|bytes| vec![bytes]),
    })
}

fn parse(file: &[u8]) -> Option<Still<'_>> {
    if !candidate(file) {
        return None;
    }
    let top = Reader(file).children()?;
    if top.named(b"moov").next().is_some() {
        return None;
    }
    let ftyp = top.one(b"ftyp")?;
    if top.named(b"mini").next().is_some() {
        if top.named(b"meta").next().is_some() {
            return None;
        }
        let mini = top.one(b"mini")?;
        // Probe, XMP and colour reads can run outside prepare's unwind guard.
        return std::panic::catch_unwind(|| compact(file, ftyp, mini)).ok()?;
    }
    let mut meta = top.one(b"meta")?;
    meta.full(0, 0)?;
    let meta = meta.children()?;
    let mut handler = meta.one(b"hdlr")?;
    handler.full(0, 0)?;
    handler.word()?;
    if handler.code()? != b"pict" {
        return None;
    }
    let mut pitm = meta.one(b"pitm")?;
    let wide = pitm.full(1, 0)?.0 == 1;
    let primary = pitm.id(wide)?;
    let items = items(meta.one(b"iinf")?)?;
    let props = properties::properties(meta.one(b"iprp")?, primary)?;
    let links = links(meta.optional(b"iref")?, primary, &items, &props.alpha_items)?;
    let mut data = locations(file, &top, &meta)?;
    if !links.local_pixels(primary, &data) {
        return None;
    }
    let mut codec = items.get(&primary)?;
    if *codec == Item::Grid {
        let tiles = &links.tiles;
        if grid(data.get(&primary)?, tiles.len())? != props.extent {
            return None;
        }
        codec = items.get(tiles.first()?)?;
        if tiles.iter().any(|id| items.get(id) != Some(codec)) {
            return None;
        }
    }
    let format = format(ftyp, codec)?;
    let (width, height) = props.dimensions;
    // Heifer chooses a thumbnail internally. Only use that path for one
    // unambiguous, locally stored, coded thumbnail of this primary.
    let has_thumbnail = matches!(links.thumbnails.as_slice(), [id]
        if *id != primary && matches!(items.get(id), Some(Item::Av1 | Item::Hevc))
        && links.local_pixels(*id, &data));
    Some(Still {
        bytes: file,
        canvas_pixels: u64::from(props.extent.0) * u64::from(props.extent.1),
        has_thumbnail,
        info: ImageInfo {
            format,
            width: width.into(),
            height: height.into(),
        },
        color: props.color,
        orientation: props.orientation,
        exif: extract(&mut data, links.exif).map(ExifItem::Extents),
        xmp: extract(&mut data, links.xmp),
    })
}

pub(super) fn read(file: &[u8]) -> Result<Still<'_>> {
    parse(file).ok_or_else(|| MediaError::Decode("invalid or unsupported HEIF still image".into()))
}

enum ExifItem<'a> {
    Extents(Vec<&'a [u8]>),
    Tiff(&'a [u8]),
}

fn exif(item: &ExifItem<'_>) -> Option<ExifData> {
    let bytes;
    let tiff = match item {
        ExifItem::Tiff(tiff) => *tiff,
        ExifItem::Extents(parts) => {
            bytes = payload(parts, MAX_METADATA)?;
            // Offset is relative to the end of the four-byte offset field.
            let mut item = Reader(&bytes);
            let start = usize::try_from(item.word()?).ok()?;
            // Some writers leave the JPEG APP1 prefix at offset zero.
            let data = item.0.get(start..)?;
            data.strip_prefix(b"Exif\0\0").unwrap_or(data)
        }
    };
    if !tiff.starts_with(b"II*\0") && !tiff.starts_with(b"MM\0*") {
        return None;
    }
    crate::read_exif(std::io::Cursor::new(tiff)).ok()
}

impl Still<'_> {
    pub fn packet(&self) -> Option<String> {
        let bytes = payload(self.xmp.as_ref()?, MAX_METADATA)?;
        String::from_utf8(bytes).ok()
    }

    pub fn prepare(self, edge: u32, orientation: Option<i64>) -> Result<PreparedMedia> {
        let metadata = self.exif.as_ref().and_then(exif);
        let packet = self.packet();
        let metadata_errors = u64::from(self.exif.is_some() && metadata.is_none())
            + u64::from(self.xmp.is_some() && packet.is_none());
        let mut exif = metadata.unwrap_or_default();
        exif.orientation = self.orientation.or(exif.orientation);
        let orientation = orientation
            .filter(|v| (1..=8).contains(v))
            .or(exif.orientation);
        let (thumbnail, source) = self.render(edge, orientation)?;
        Ok(PreparedMedia {
            format: self.info.format,
            width: Some(self.info.width),
            height: Some(self.info.height),
            exif,
            metadata_errors,
            color: self.color,
            xmp_packet: packet,
            thumbnail,
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_budget_is_cumulative_across_extents() {
        let part = vec![0; MAX_METADATA / 2 + 1];
        assert!(payload(&[&part, &part], MAX_METADATA).is_none());
    }
}
