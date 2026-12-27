//! Stage artwork for the release executable in this Cargo profile.
mod mac;

use icatalog_media::{
    content_hash,
    icons::{windows_ico, SVG},
};
use std::{env, error::Error, fs, io::Read, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let exe = env::current_exe()?;
    let bin = exe
        .parent()
        .filter(|dir| dir.ends_with("examples"))
        .and_then(Path::parent)
        .ok_or("run desktop_icons through task ui:icons")?;
    stage(bin)
}

fn stage(bin: &Path) -> Result<(), Box<dyn Error>> {
    let icons = bin.join("icons");
    fs::create_dir_all(&icons)?;
    let source = icons.join("app-icon.svg");
    if source.try_exists()? {
        fs::remove_file(&source)?;
    }
    let ui = bin.join(format!("icatalog-ui{}", env::consts::EXE_SUFFIX));
    let hash = executable_hash(&ui)?;
    if cfg!(target_os = "macos") {
        mac::bundle(&icons)?;
    }
    if cfg!(any(target_os = "macos", windows)) {
        fs::write(icons.join("icatalog.ico"), windows_ico()?)?;
    }
    fs::write(icons.join("icatalog-ui.sha256"), hash)?;
    fs::write(source, SVG)?;
    Ok(())
}

// Home embeds the entire SVG. Check it before associating the package
// artwork with this particular executable, even on an icons-only rerun.
fn executable_hash(ui: &Path) -> Result<String, Box<dyn Error>> {
    const LIMIT: u64 = 512 * 1024 * 1024;
    let mut bytes = Vec::new();
    fs::File::open(ui)
        .map_err(|e| {
            format!(
                "cannot open {} ({e}), run task release:build first",
                ui.display()
            )
        })?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT || SVG.is_empty() || !bytes.windows(SVG.len()).any(|w| w == SVG) {
        return Err(
            "expected a release desktop executable with the current SVG, rerun task release:build"
                .into(),
        );
    }
    Ok(content_hash(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refreshing_icons_cannot_certify_a_stale_executable() {
        let dir = tempfile::tempdir().unwrap();
        let ui = dir
            .path()
            .join(format!("icatalog-ui{}", env::consts::EXE_SUFFIX));
        fs::write(&ui, [b"prefix".as_slice(), SVG, b"suffix"].concat()).unwrap();
        assert_eq!(
            executable_hash(&ui).unwrap(),
            content_hash(&fs::read(&ui).unwrap())
        );
        let source = dir.path().join("icons/app-icon.svg");
        fs::create_dir(dir.path().join("icons")).unwrap();
        fs::write(&source, SVG).unwrap();
        fs::write(ui, b"previous artwork").unwrap();
        assert!(stage(dir.path())
            .unwrap_err()
            .to_string()
            .contains("release:build"));
        assert!(!source.exists());
    }
}
