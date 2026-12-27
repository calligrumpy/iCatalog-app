//! Read the current contiguous XMP object per Adobe XMP Part 3, pp. 38–42.
//! Database pages can contain stale copies and artwork placed in the document.
use crate::{MediaError, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use craft_xml::{Canonical, Doctype, El, Limits, Options};
use image::DynamicImage;

const PAGE: usize = 4096;
const MASTER: &[u8] = b"\x06\x06\xed\xf5\xd8\x1d\x46\xe5\xbd\x31\xef\xe7\xfe\x74\xb7\x1d";
const HEADER: &[u8] = b"\xde\x39\x39\x79\x51\x88\x4b\x6c\x8e\x63\xee\xf8\xae\xe0\xdd\x38";
const TRAILER: &[u8] = b"\xfd\xce\xdb\x70\xf7\x86\x4b\x4f\xa4\xd3\xc7\x28\xb3\x41\x71\x06";
const MAX_XML: usize = 16 * 1024 * 1024;
const MAX_ENCODED: usize = 4 * 1024 * 1024;

pub(super) fn candidate(bytes: &[u8]) -> bool {
    bytes.starts_with(MASTER)
}

fn xmp_header(xml: &[u8]) -> bool {
    let prefix = xml.get(..128).unwrap_or(xml);
    let Some(end) = prefix.windows(2).position(|pair| pair == b"?>") else {
        return false;
    };
    let Some(header) = prefix.get(..end).and_then(|b| std::str::from_utf8(b).ok()) else {
        return false;
    };
    header.starts_with("<?xpacket begin=")
        && (header.contains(" id=\"W5M0MpCehiHzreSzNTczkc9d\"")
            || header.contains(" id='W5M0MpCehiHzreSzNTczkc9d'"))
}

fn packet(bytes: &[u8]) -> Option<&[u8]> {
    let first = bytes.get(..PAGE)?;
    let second = bytes.get(PAGE..2 * PAGE)?;
    if !candidate(first) || !candidate(second) {
        return None;
    }
    let sequence = |page: &[u8]| Some(u64::from_le_bytes(page.get(264..272)?.try_into().ok()?));
    let active = if sequence(second)? > sequence(first)? {
        second
    } else {
        first
    };
    let pages = u32::from_le_bytes(active.get(280..284)?.try_into().ok()?);
    if pages < 2 {
        return None;
    }
    let mut objects = bytes.get((pages as usize).checked_mul(PAGE)?..)?;
    for _ in 0..4096 {
        let (header, rest) = objects.split_at_checked(32)?;
        let length = u32::from_le_bytes(header.get(24..28)?.try_into().ok()?);
        let (data, rest) = rest.split_at_checked(length as usize)?;
        let (trailer, rest) = rest.split_at_checked(32)?;
        if header.strip_prefix(HEADER)? != trailer.strip_prefix(TRAILER)? {
            return None;
        }
        objects = rest;
        let Some((size, xml)) = data.split_first_chunk::<4>() else {
            continue;
        };
        // Adobe writers can disagree with the master page's endian flag.
        // The independently framed object must still match the packet exactly.
        if xml.len() != u32::from_le_bytes(*size) as usize
            && xml.len() != u32::from_be_bytes(*size) as usize
        {
            continue;
        }
        if xmp_header(xml) {
            return (xml.len() <= MAX_XML).then_some(xml);
        }
    }
    None
}

fn saved_jpeg(item: &El) -> Option<DynamicImage> {
    let resource = item.child("rdf:Description").unwrap_or(item);
    let value = resource
        .child_text("img:image")
        .or_else(|| resource.attr("img:image").map(Into::into))?;
    if value.len() > MAX_ENCODED {
        return None;
    }
    let encoded: Vec<_> = value.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let jpeg = STANDARD.decode(encoded).ok()?;
    crate::preview_reader(&jpeg).decode().ok()
}

pub(super) fn preview(bytes: &[u8]) -> Result<DynamicImage> {
    let xml = packet(bytes).ok_or_else(|| {
        MediaError::Decode("InDesign document lacks a supported XMP packet".into())
    })?;
    let names = Canonical::new(&[
        ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
        ("xmp", "http://ns.adobe.com/xap/1.0/"),
        ("img", "http://ns.adobe.com/xap/1.0/g/img/"),
    ]);
    let options = Options {
        doctype: Doctype::Reject,
        limits: Limits {
            max_input: MAX_XML,
            max_depth: 32,
            max_nodes: 100_000,
            max_elements: 50_000,
            max_attrs: 256,
            max_attrs_total: 100_000,
        },
        ..Options::canonical(&names).strict()
    };
    let root = options
        .parse(xml)
        .map_err(|e| MediaError::Decode(format!("InDesign XMP: {e}")))?;
    let rdf = if root.name == "rdf:RDF" {
        &root
    } else {
        root.child("rdf:RDF")
            .ok_or_else(|| MediaError::Decode("missing InDesign RDF".into()))?
    };
    // Only document-level image properties. Never follow links or look inside
    // nested resource metadata. Limit JPEG attempts even on many-page files.
    for property in ["xmp:Thumbnails", "xmp:PageInfo"] {
        let mut items = rdf
            .children("rdf:Description")
            .filter(|d| d.attr("rdf:about").is_none_or(str::is_empty))
            .flat_map(|description| description.children(property))
            .flat_map(El::elements)
            .filter(|list| matches!(list.name.as_str(), "rdf:Alt" | "rdf:Seq" | "rdf:Bag"))
            .flat_map(|list| list.children("rdf:li"))
            .take(4);
        if let Some(image) = items.find_map(saved_jpeg) {
            return Ok(image);
        }
    }
    Err(MediaError::Unsupported(
        "InDesign document has no usable saved JPEG preview".into(),
    ))
}
