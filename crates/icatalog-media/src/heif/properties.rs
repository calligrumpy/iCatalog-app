//! Resolve properties by their one-based index in ipco, in ipma association order.
use super::boxes::Reader;
use crate::ColorInfo;
use std::collections::BTreeSet;

pub(super) fn icc(bytes: &[u8]) -> Option<ColorInfo> {
    if bytes.len() > 16 * 1024 * 1024 {
        return None;
    }
    let (model, name) = crate::color::icc_info(bytes)?;
    Some(ColorInfo {
        model,
        profile: Some(name.unwrap_or_else(|| "Embedded ICC profile".into())),
    })
}

#[derive(Default)]
pub(super) struct Properties {
    pub dimensions: (u32, u32),
    pub extent: (u32, u32),
    pub orientation: Option<i64>,
    pub color: ColorInfo,
    pub alpha_items: BTreeSet<u32>,
}

// Match Heifer's two alpha URNs. Other auxiliaries (depth, gain maps)
// are not inputs to the SDR decoder. Subtype bytes follow the terminator.
fn is_alpha(prop: &Reader<'_>) -> bool {
    let Some(name) = prop.0.get(4..) else {
        return false;
    };
    [
        heifer::ALPHA_URN,
        "urn:mpeg:mpegB:cicp:systems:auxiliary:alpha",
    ]
    .iter()
    .any(|urn| {
        name.strip_prefix(urn.as_bytes())
            .is_some_and(|tail| tail.is_empty() || tail.first() == Some(&0))
    })
}

pub(super) fn properties(iprp: Reader<'_>, primary: u32) -> Option<Properties> {
    let boxes = iprp.children()?;
    let props = boxes.one(b"ipco")?.children()?;
    let mut associations = None;
    let mut output = Properties::default();
    let mut budget = 65536usize;
    for mut map in boxes.named(b"ipma") {
        let (version, flags) = map.full(1, 1)?;
        for _ in 0..map.word()? {
            let id = map.id(version == 1)?;
            let count = map.byte()?;
            budget = budget.checked_sub(usize::from(count).checked_add(1)?)?;
            let mut indices = Vec::new();
            for _ in 0..count {
                let index = if flags == 1 {
                    map.short()? & 0x7fff
                } else {
                    u16::from(map.byte()? & 0x7f)
                };
                if let Some(index) = usize::from(index).checked_sub(1) {
                    if matches!(props.0.get(index), Some((b"auxC", prop)) if is_alpha(prop)) {
                        output.alpha_items.insert(id);
                    }
                    if id == primary {
                        indices.push(index);
                    }
                }
            }
            if id == primary && associations.replace(indices).is_some() {
                return None;
            }
        }
        if !map.0.is_empty() {
            return None;
        }
    }
    let mut extent = None;
    let mut crop = None;
    let mut rotation = None;
    let mut mirror = None;
    for index in associations? {
        let (tag, mut prop) = *props.0.get(index)?;
        match tag {
            b"ispe" => {
                prop.full(0, 0)?;
                if extent.replace((prop.word()?, prop.word()?)).is_some() {
                    return None;
                }
            }
            b"clap" => {
                if crop.replace(prop).is_some() {
                    return None;
                }
                continue;
            }
            b"irot" => {
                let angle = prop.byte()?;
                if angle > 3 || rotation.replace(angle).is_some() {
                    return None;
                }
                // A rotation after a reflection reverses the rotation direction.
                if mirror.is_some() {
                    rotation = Some((4 - angle) % 4);
                }
            }
            b"imir" => {
                let axis = prop.byte()?;
                if axis > 1 || mirror.replace(axis).is_some() {
                    return None;
                }
            }
            b"colr" => {
                if matches!(prop.code()?, b"prof" | b"rICC") {
                    if let Some(color) = icc(prop.0) {
                        output.color = color;
                    }
                }
                continue;
            }
            _ => continue,
        }
        if !prop.0.is_empty() {
            return None;
        }
    }
    let (w, h) = extent?;
    crate::check_dims(w, h).ok()?;
    output.extent = (w, h);
    output.dimensions = match crop {
        Some(prop) => aperture(prop, w, h)?,
        None => (w, h),
    };
    crate::check_dims(output.dimensions.0, output.dimensions.1).ok()?;
    if rotation.is_some() || mirror.is_some() {
        // EXIF orientations indexed by quarter turns counterclockwise, then mirror.
        let codes = match mirror {
            None => [1, 8, 3, 6],
            Some(0) => [4, 5, 2, 7], // top-bottom
            Some(_) => [2, 7, 4, 5], // left-right
        };
        output.orientation = codes.get(usize::from(rotation.unwrap_or(0))).copied();
    }
    Some(output)
}

// The aperture centre may be displaced by at most half the padding on each
// axis. Compare fractions directly to preserve half-pixel offsets.
fn aperture(mut prop: Reader<'_>, w: u32, h: u32) -> Option<(u32, u32)> {
    let mut dimension = || {
        let numerator = prop.word()?;
        let denominator = prop.word()?;
        if numerator.checked_rem(denominator)? != 0 {
            return None;
        }
        numerator.checked_div(denominator)
    };
    let crop = (dimension()?, dimension()?);
    for padding in [w.checked_sub(crop.0)?, h.checked_sub(crop.1)?] {
        let offset = i32::from_be_bytes(*prop.code()?).unsigned_abs();
        let denominator = prop.word()?;
        if denominator == 0 || 2 * u64::from(offset) > u64::from(padding) * u64::from(denominator) {
            return None;
        }
    }
    prop.0.is_empty().then_some(crop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_aperture_allows_half_pixel_padding_but_must_stay_in_bounds() {
        for (offset, denominator, valid) in [
            (-1, 2, true),
            (1, 2, true),
            (0, 0, false),
            (1, 1, false),
            (i32::MIN, 1, false),
        ] {
            let bytes = [173i32, 1, 117, 1, offset, denominator, -1, 2]
                .into_iter()
                .flat_map(i32::to_be_bytes)
                .collect::<Vec<_>>();
            assert_eq!(
                aperture(Reader(&bytes), 174, 118),
                valid.then_some((173, 117))
            );
        }
    }
}
