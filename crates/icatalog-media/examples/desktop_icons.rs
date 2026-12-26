//! Stage native package artwork alongside the binaries built for this target.
//! Cargo places this helper in the selected profile's examples/ directory.
use icatalog_media::icons::{mac_png, windows_ico};
use std::{env, error::Error, fs, path::Path, process::Command};

fn main() -> Result<(), Box<dyn Error>> {
    let exe = env::current_exe()?;
    let bin = exe
        .parent()
        .filter(|dir| dir.ends_with("examples"))
        .and_then(Path::parent)
        .ok_or("run desktop_icons through task ui:icons")?;
    let icons = bin.join("icons");
    fs::create_dir_all(&icons)?;
    // Publish the matching SVG only after every output has passed validation.
    let source = icons.join("app-icon.svg");
    if source.try_exists()? {
        fs::remove_file(&source)?;
    }
    fs::write(icons.join("icatalog.ico"), windows_ico()?)?;
    if cfg!(target_os = "macos") {
        mac_bundle(&icons)?;
    }
    fs::write(
        source,
        include_bytes!("../../../packaging/icons/app-icon.svg"),
    )?;
    Ok(())
}

fn mac_bundle(icons: &Path) -> Result<(), Box<dyn Error>> {
    let set = icons.join("icatalog.iconset");
    fs::create_dir_all(&set)?;
    for n in [16, 32, 128, 256, 512] {
        for (factor, suffix) in [(1, ""), (2, "@2x")] {
            fs::write(
                set.join(format!("icon_{n}x{n}{suffix}.png")),
                mac_png(n * factor)?,
            )?;
        }
    }
    for (format, input, output) in [
        ("icns", "icatalog.iconset", "icatalog.icns"),
        ("iconset", "icatalog.icns", "check.iconset"),
    ] {
        let status = Command::new("iconutil")
            .current_dir(icons)
            .args(["-c", format, input, "-o", output])
            .status()?;
        if !status.success() {
            return Err(format!("iconutil failed to create {output} ({status})").into());
        }
    }
    for entry in fs::read_dir(set)? {
        let entry = entry?;
        let actual = icons.join("check.iconset").join(entry.file_name());
        let expected = icatalog_media::decode_rgba(&fs::read(entry.path())?)?;
        let decoded = icatalog_media::decode_rgba(&fs::read(&actual)?)?;
        if expected.rgba != decoded.rgba {
            return Err(format!("iconutil changed pixels in {}", actual.display()).into());
        }
    }
    Ok(())
}
