//! Computer-local appearance preferences, independent of catalogues and sync.
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Preference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u32,
    appearance: Preference,
}

/// Default is intentionally in-memory so headless fixtures never use real settings.
#[derive(Default)]
pub(super) struct Controller {
    preference: Preference,
    path: Option<PathBuf>,
    unavailable: bool,
    warning: Option<String>,
}

impl Controller {
    pub fn load_default() -> Self {
        match default_path() {
            Some(path) => Self::load(path),
            None => Self {
                unavailable: true,
                warning: Some("Cannot locate an absolute appearance settings directory.".into()),
                ..Self::default()
            },
        }
    }

    pub fn load(path: PathBuf) -> Self {
        let mut controller = Self {
            path: Some(path.clone()),
            ..Self::default()
        };
        match read_preference(&path) {
            Ok(Some(preference)) => controller.preference = preference,
            Ok(None) => {}
            Err(error) => {
                controller.warning = Some(format!(
                    "Cannot load appearance settings: {error}. Using System; the file is unchanged."
                ));
            }
        }
        controller
    }

    pub fn preference(&self) -> Preference {
        self.preference
    }

    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    /// Only an explicit user selection writes, including replacing invalid settings.
    /// On failure both the previous file and the active preference are retained.
    pub fn set(&mut self, preference: Preference) -> Result<(), String> {
        let saved = if self.unavailable {
            Err("Cannot locate an absolute appearance settings directory.".into())
        } else if let Some(path) = &self.path {
            save_preference(path, preference)
        } else {
            Ok(())
        };
        if let Err(error) = saved {
            let message = format!("Cannot save appearance settings: {error}");
            self.warning = Some(message.clone());
            return Err(message);
        }
        self.preference = preference;
        self.warning = None;
        Ok(())
    }

    pub fn apply(&self, ctx: &egui::Context) {
        ctx.set_theme(match self.preference {
            Preference::System => egui::ThemePreference::System,
            Preference::Light => egui::ThemePreference::Light,
            Preference::Dark => egui::ThemePreference::Dark,
        });
    }
}

pub(super) fn default_path() -> Option<PathBuf> {
    if let Some(directory) = std::env::var_os("ICATALOG_UI_STATE_DIR") {
        return state_path(PathBuf::from(directory));
    }
    #[cfg(target_os = "macos")]
    let directory = std::env::home_dir()?.join("Library/Application Support/icatalog");
    #[cfg(target_os = "windows")]
    let directory = PathBuf::from(std::env::var_os("APPDATA")?).join("icatalog");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let directory = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))?
        .join("icatalog");
    state_path(directory)
}

fn state_path(directory: PathBuf) -> Option<PathBuf> {
    directory
        .is_absolute()
        .then(|| directory.join("settings.json"))
}

fn read_preference(path: &Path) -> Result<Option<Preference>, String> {
    // Reject FIFOs and symlinks before opening to avoid blocking startup.
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err("appearance settings must be a regular file of at most 4 KiB".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("appearance settings exceed 4 KiB".into());
    }
    let saved: Saved =
        serde_json::from_slice(&bytes).map_err(|_| "invalid appearance settings".to_owned())?;
    if saved.version != 1 {
        return Err("unsupported appearance settings version".into());
    }
    Ok(Some(saved.appearance))
}

fn save_preference(path: &Path, appearance: Preference) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or("appearance settings path has no parent")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let body = serde_json::to_vec(&Saved {
        version: 1,
        appearance,
    })
    .map_err(|error| error.to_string())?;
    let temporary = icatalog_sync::util::TempPath::reserve(path, "appearance")
        .map_err(|error| error.to_string())?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(temporary.path())
        .map_err(|error| error.to_string())?;
    file.write_all(&body)
        .and_then(|()| file.sync_all())
        .map_err(|error| error.to_string())?;
    drop(file);
    std::fs::rename(temporary.path(), path).map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_missing_file_default() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("nested/settings.json");
        let mut controller = Controller::load(path.clone());
        assert_eq!(controller.preference(), Preference::System);
        assert!(controller.warning().is_none());
        assert!(!path.exists());
        for preference in [Preference::Light, Preference::Dark, Preference::System] {
            controller.set(preference)?;
            let restored = Controller::load(path.clone());
            assert_eq!(restored.preference(), preference);
            assert!(restored.warning().is_none());
        }
        assert_eq!(
            std::fs::read_dir(path.parent().ok_or("no parent")?)?.count(),
            1
        );
        Ok(())
    }

    #[test]
    fn hostile_settings_remain_until_explicit_selection() -> Result<(), Box<dyn std::error::Error>>
    {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("settings.json");
        for bytes in [
            b"not json".to_vec(),
            br#"{"version":2,"appearance":"dark"}"#.to_vec(),
            br#"{"version":1,"appearance":"unknown"}"#.to_vec(),
            br#"{"version":1,"appearance":"dark","unexpected":true}"#.to_vec(),
            vec![b' '; 4097],
        ] {
            std::fs::write(&path, &bytes)?;
            let mut controller = Controller::load(path.clone());
            assert_eq!(controller.preference(), Preference::System);
            assert!(controller.warning().is_some());
            controller.apply(&egui::Context::default());
            assert_eq!(std::fs::read(&path)?, bytes);
            controller.set(Preference::System)?;
            assert!(Controller::load(path.clone()).warning().is_none());
        }
        Ok(())
    }

    #[test]
    fn failed_save_preserves_active_preference_and_destination(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("settings.json");
        let mut controller = Controller::load(path.clone());
        controller.set(Preference::Light)?;
        std::fs::remove_file(&path)?;
        std::fs::create_dir(&path)?;
        std::fs::write(path.join("keep"), "untouched")?;
        assert!(controller.set(Preference::Dark).is_err());
        assert_eq!(controller.preference(), Preference::Light);
        assert!(controller
            .warning()
            .is_some_and(|text| text.contains("Cannot save")));
        assert_eq!(std::fs::read_to_string(path.join("keep"))?, "untouched");
        assert_eq!(std::fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn fifo_and_symlink_are_rejected_before_open() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::{symlink, FileTypeExt};

        let directory = tempfile::tempdir()?;
        let fifo = directory.path().join("fifo");
        assert!(std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()?
            .success());
        let link = directory.path().join("settings.json");
        symlink(&fifo, &link)?;
        for path in [&fifo, &link] {
            let controller = Controller::load(path.clone());
            assert!(controller
                .warning()
                .is_some_and(|text| text.contains("regular file")));
        }
        assert!(std::fs::symlink_metadata(&fifo)?.file_type().is_fifo());
        assert!(std::fs::symlink_metadata(&link)?.file_type().is_symlink());
        let mut controller = Controller::load(link.clone());
        controller.set(Preference::Dark)?;
        assert_eq!(Controller::load(link).preference(), Preference::Dark);
        assert!(std::fs::symlink_metadata(&fifo)?.file_type().is_fifo());
        Ok(())
    }

    #[test]
    fn forced_themes_and_system_changes_apply() -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let mut controller = Controller::default();
        for preference in [Preference::Light, Preference::Dark, Preference::System] {
            controller.set(preference)?;
            controller.apply(&ctx);
            for system_theme in [egui::Theme::Dark, egui::Theme::Light] {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        system_theme: Some(system_theme),
                        ..Default::default()
                    },
                    |_| {},
                );
                // This headless check has no renderer to consume texture updates.
                output.textures_delta.clear();
                assert_eq!(
                    ctx.theme(),
                    match preference {
                        Preference::System => system_theme,
                        Preference::Light => egui::Theme::Light,
                        Preference::Dark => egui::Theme::Dark,
                    }
                );
            }
        }
        Ok(())
    }

    #[test]
    fn production_directory_must_be_absolute() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        assert_eq!(
            state_path(directory.path().into()),
            Some(directory.path().join("settings.json"))
        );
        assert!(state_path("relative".into()).is_none());
        let mut controller = Controller {
            unavailable: true,
            ..Default::default()
        };
        assert!(controller.set(Preference::Dark).is_err());
        assert_eq!(controller.preference(), Preference::System);
        Ok(())
    }
}
