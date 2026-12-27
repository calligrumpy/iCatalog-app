//! Fixed-depth ISO BMFF box and item readers. All slices borrow the source.
use std::collections::BTreeMap;

const MAX_ENTRIES: usize = 8192;
const MAX_EXTENTS: usize = 32768;

#[derive(Clone, Copy)]
pub(super) struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    pub fn code(&mut self) -> Option<&'a [u8; 4]> {
        self.take(4)?.try_into().ok()
    }

    pub fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    pub fn short(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    pub fn word(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(*self.code()?))
    }

    pub fn id(&mut self, wide: bool) -> Option<u32> {
        if wide {
            self.word()
        } else {
            self.short().map(u32::from)
        }
    }

    fn offset(&mut self, size: u8) -> Option<usize> {
        match size {
            0 => Some(0),
            4 => self.word()?.try_into().ok(),
            8 => u64::from_be_bytes(self.take(8)?.try_into().ok()?)
                .try_into()
                .ok(),
            _ => None,
        }
    }

    pub fn full(&mut self, max_version: u8, flags: u8) -> Option<(u8, u8)> {
        let [version, a, b, bits] = *self.code()?;
        (version <= max_version && a == 0 && b == 0 && bits & !flags == 0)
            .then_some((version, bits))
    }

    pub fn next_box(&mut self) -> Option<(&'a [u8; 4], Reader<'a>)> {
        let len = self.0.len();
        let size = self.word()?;
        let tag = self.code()?;
        let size = match size {
            0 => len,
            1 => self.offset(8)?,
            n => usize::try_from(n).ok()?,
        };
        let header = len.checked_sub(self.0.len())?;
        Some((tag, Reader(self.take(size.checked_sub(header)?)?)))
    }

    pub fn children(mut self) -> Option<Boxes<'a>> {
        let mut entries = Vec::new();
        while !self.0.is_empty() {
            if entries.len() >= MAX_ENTRIES {
                return None;
            }
            entries.push(self.next_box()?);
        }
        Some(Boxes(entries))
    }
}

pub(super) struct Boxes<'a>(pub Vec<(&'a [u8; 4], Reader<'a>)>);

impl<'a> Boxes<'a> {
    pub fn named(&self, tag: &'static [u8; 4]) -> impl Iterator<Item = Reader<'a>> + '_ {
        self.0
            .iter()
            .filter_map(move |(t, body)| (*t == tag).then_some(*body))
    }

    pub fn one(&self, tag: &'static [u8; 4]) -> Option<Reader<'a>> {
        let mut found = self.named(tag);
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    pub fn optional(&self, tag: &'static [u8; 4]) -> Option<Reader<'a>> {
        let mut found = self.named(tag);
        let first = found.next().unwrap_or(Reader(&[]));
        found.next().is_none().then_some(first)
    }
}

pub(super) type Locations<'a> = BTreeMap<u32, Vec<&'a [u8]>>;

/// Only local file data (method 0) and data inside meta/idat (method 1).
/// Invalid optional item locations stay empty, so they cannot poison the primary.
pub(super) fn locations<'a>(
    file: &'a [u8],
    top: &Boxes<'a>,
    meta: &Boxes<'a>,
) -> Option<Locations<'a>> {
    let mut media = Vec::new();
    for body in top.named(b"mdat") {
        let start = body.0.as_ptr().addr().checked_sub(file.as_ptr().addr())?;
        media.push(start..start.checked_add(body.0.len())?);
    }
    let idat = meta.optional(b"idat")?.0;
    let mut loc = meta.one(b"iloc")?;
    let (version, _) = loc.full(2, 0)?;
    let sizes = loc.byte()?;
    let base_index = loc.byte()?;
    let wide = version == 2;
    let count = usize::try_from(loc.id(wide)?).ok()?;
    if count > MAX_ENTRIES {
        return None;
    }
    let mut budget = MAX_EXTENTS;
    let mut result = BTreeMap::new();
    for _ in 0..count {
        let id = loc.id(wide)?;
        let method = if version > 0 { loc.short()? } else { 0 };
        let local = loc.short()? == 0;
        let base = loc.offset(base_index >> 4)?;
        let extents = usize::from(loc.short()?);
        budget = budget.checked_sub(extents)?;
        let mut parts = Vec::new();
        for _ in 0..extents {
            if version > 0 {
                loc.offset(base_index & 15)?;
            }
            let offset = loc.offset(sizes >> 4)?;
            let len = loc.offset(sizes & 15)?;
            let Some(start) = base.checked_add(offset) else {
                continue;
            };
            // An omitted or zero length runs to the end of the referenced
            // source. A file extent must still fit entirely in one mdat.
            let end = match (method, len) {
                (0, 0) => file.len(),
                (1, 0) => idat.len(),
                _ => match start.checked_add(len) {
                    Some(end) => end,
                    None => continue,
                },
            };
            let data = match method {
                0 => {
                    let index = media.partition_point(|range| range.end <= start);
                    media
                        .get(index)
                        .filter(|r| r.start <= start && end <= r.end)
                        .and_then(|_| file.get(start..end))
                }
                1 => idat.get(start..end),
                _ => None,
            };
            if let Some(bytes) = data.filter(|v| !v.is_empty()) {
                parts.push(bytes);
            }
        }
        if !local || parts.len() != extents {
            parts.clear();
        }
        if result.insert(id, parts).is_some() {
            return None;
        }
    }
    loc.0.is_empty().then_some(result)
}
