//! Write the ten native ICNS slots and verify Apple's decoded pixels.
use icatalog_media::{decode_rgba, icons::mac_png};
use std::{error::Error, fs, path::Path, process::Command};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn chunk(tag: &[u8; 4], payload: &[u8]) -> Result<Vec<u8>> {
    let len = u32::try_from(payload.len())?
        .checked_add(8)
        .ok_or("ICNS chunk too large")?;
    Ok([tag.as_slice(), &len.to_be_bytes(), payload].concat())
}

// The 16 and 32 point non-Retina slots store four premultiplied ARGB
// planes. iconutil's PNG conversion can treat straight RGB as premultiplied.
// Use literal runs of at most 128 samples so translucent edges stay intact.
fn argb(pixels: &icatalog_media::DecodedImage) -> Result<Vec<u8>> {
    let mut bytes = b"ARGB".to_vec();
    let (rgba, _) = pixels.rgba.as_chunks::<4>();
    for channel in [3, 0, 1, 2] {
        for run in rgba.chunks(128) {
            bytes.push(u8::try_from(run.len().saturating_sub(1))?);
            for pixel in run {
                let alpha = u16::from(pixel[3]);
                let value = if channel == 3 {
                    alpha
                } else {
                    (u16::from(pixel[channel]) * alpha + 127) / 255
                };
                bytes.push(u8::try_from(value)?);
            }
        }
    }
    Ok(bytes)
}

pub(super) fn bundle(icons: &Path) -> Result<()> {
    let mut data = Vec::new();
    let mut expected = Vec::new();
    for (n, normal, retina) in [
        (16, b"ic04", b"ic11"),
        (32, b"ic05", b"ic12"),
        (128, b"ic07", b"ic13"),
        (256, b"ic08", b"ic14"),
        (512, b"ic09", b"ic10"),
    ] {
        for (tag, factor, suffix) in [(normal, 1, ""), (retina, 2, "@2x")] {
            let edge = n * factor;
            let png = mac_png(edge)?;
            let legacy = n <= 32 && factor == 1;
            let payload = if legacy {
                argb(&decode_rgba(&png)?)?
            } else {
                png
            };
            data.extend(chunk(tag, &payload)?);
            expected.push((format!("icon_{n}x{n}{suffix}.png"), edge, legacy, payload));
        }
    }
    let scratch = tempfile::tempdir_in(icons)?;
    let icns = chunk(b"icns", &data)?;
    fs::write(scratch.path().join("icatalog.icns"), &icns)?;
    let status = Command::new("iconutil")
        .current_dir(scratch.path())
        .args(["-c", "iconset", "icatalog.icns"])
        .status()?;
    if !status.success() {
        return Err(format!("iconutil failed to unpack icatalog.icns ({status})").into());
    }
    for (name, edge, legacy, payload) in expected {
        let path = scratch.path().join("icatalog.iconset").join(&name);
        let actual = decode_rgba(&fs::read(path)?)?;
        // Unpremultiplication can round the same sample to different straight
        // RGB values. Compare the exact bytes in the slot's native format.
        let matches = if legacy {
            argb(&actual)? == payload
        } else {
            actual == decode_rgba(&payload)?
        };
        if !matches || (actual.width, actual.height) != (edge, edge) {
            return Err(format!("iconutil changed pixels in {name}").into());
        }
    }
    fs::write(icons.join("icatalog.icns"), icns)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_icons_preserve_alpha_and_premultiplied_colour() {
        let pixel = |red| icatalog_media::DecodedImage {
            width: 1,
            height: 1,
            rgba: vec![red, 47, 149, 128],
        };
        let encoded = argb(&pixel(120)).unwrap();
        assert_eq!(encoded, b"ARGB\0\x80\0\x3c\0\x18\0\x4b");
        assert_eq!(encoded, argb(&pixel(119)).unwrap());
        assert_ne!(encoded, argb(&pixel(123)).unwrap());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rounded_icons_round_trip_despite_unrelated_files() {
        let icons = tempfile::tempdir().unwrap();
        let old = icons.path().join("icatalog.iconset");
        fs::create_dir(&old).unwrap();
        fs::write(old.join(".DS_Store"), b"unrelated").unwrap();
        bundle(icons.path()).unwrap();
        assert!(icons.path().join("icatalog.icns").is_file());
        assert_eq!(fs::read(old.join(".DS_Store")).unwrap(), b"unrelated");
    }
}
