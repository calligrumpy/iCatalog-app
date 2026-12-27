//! Computer-local desktop preferences, independent of catalogues and sync.
use super::semantic::Sensitivity;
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

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u32,
    appearance: Preference,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    protect_originals: bool,
    #[serde(default, skip_serializing_if = "Sensitivity::is_default")]
    image_search: Sensitivity,
}

/// Default is intentionally in-memory so headless fixtures never use real settings.
#[derive(Default)]
pub(super) struct Controller {
    preference: Preference,
    protect_originals: bool,
    image_search: Sensitivity,
    path: Option<PathBuf>,
    unavailable: bool,
    repair_invalid: bool,
    warning: Option<String>,
}

impl Controller {
    pub fn load_default() -> Self {
        match default_path() {
            Some(path) => Self::load(path),
            None => Self {
                unavailable: true,
                protect_originals: true,
                warning: Some("Cannot locate an absolute desktop settings directory.".into()),
                ..Self::default()
            },
        }
    }

    pub fn load(path: PathBuf) -> Self {
        let mut controller = Self {
            path: Some(path.clone()),
            ..Self::default()
        };
        match read_settings(&path) {
            Ok(Some(saved)) => {
                controller.preference = saved.appearance;
                controller.protect_originals = saved.protect_originals;
                controller.image_search = saved.image_search;
            }
            Ok(None) => {}
            Err(error) => {
                controller.protect_originals = true;
                controller.repair_invalid = true;
                controller.warning = Some(format!(
                    "Cannot load desktop settings: {error}. Using System appearance and protecting originals."
                ));
            }
        }
        controller
    }

    pub fn preference(&self) -> Preference {
        self.preference
    }

    pub fn protect_originals(&self) -> bool {
        self.protect_originals
    }

    pub fn image_search(&self) -> Sensitivity {
        self.image_search
    }

    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    /// Only an explicit user selection writes, including replacing invalid settings.
    /// On failure both the previous file and the active preference are retained.
    pub fn set(&mut self, preference: Preference) -> Result<(), String> {
        self.save(|settings| settings.appearance = preference)
    }

    pub fn set_protect_originals(&mut self, protect_originals: bool) -> Result<(), String> {
        self.save(|settings| settings.protect_originals = protect_originals)
    }

    pub fn set_image_search(&mut self, sensitivity: Sensitivity) -> Result<(), String> {
        self.save(|settings| settings.image_search = sensitivity)
    }

    fn save(&mut self, change: impl FnOnce(&mut Saved)) -> Result<(), String> {
        let mut settings = Saved {
            version: 1,
            appearance: self.preference,
            protect_originals: self.protect_originals,
            image_search: self.image_search,
        };
        let saved = (|| {
            if self.unavailable {
                return Err("Cannot locate an absolute desktop settings directory.".into());
            }
            let _lock = self
                .path
                .as_deref()
                .map(SettingsLock::for_settings)
                .transpose()?;
            if let Some(path) = &self.path {
                match read_settings(path) {
                    Ok(Some(current)) => settings = current,
                    Ok(None) => {}
                    Err(error) if !self.repair_invalid => return Err(error),
                    Err(_) => {}
                }
            }
            change(&mut settings);
            settings.image_search.validate()?;
            if let Some(path) = &self.path {
                save_settings(path, settings)?;
            }
            Ok::<_, String>(())
        })();
        if let Err(error) = saved {
            let message = format!("Cannot save desktop settings: {error}");
            self.warning = Some(message.clone());
            return Err(message);
        }
        self.preference = settings.appearance;
        self.protect_originals = settings.protect_originals;
        self.image_search = settings.image_search;
        self.repair_invalid = false;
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

pub(super) struct SettingsLock(std::fs::File);

impl SettingsLock {
    pub(super) fn for_settings(path: &Path) -> Result<Self, String> {
        let parent = path.parent().ok_or("desktop settings path has no parent")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        Self::acquire(&path.with_extension("lock"))
    }

    pub(super) fn acquire(path: &Path) -> Result<Self, String> {
        let file = open_settings_lock(path)?;
        file.try_lock().map_err(|error| error.to_string())?;
        Ok(Self(file))
    }
}

impl Drop for SettingsLock {
    fn drop(&mut self) {
        // A concurrent fork may retain the open file description until exec.
        // Release the lock before closing our descriptor.
        let _ = self.0.unlock();
    }
}

fn open_settings_lock(path: &Path) -> Result<std::fs::File, String> {
    #[cfg(unix)]
    let file = {
        use rustix::fs::{open, Mode, OFlags};
        std::fs::File::from(
            open(
                path,
                OFlags::WRONLY
                    | OFlags::CREATE
                    | OFlags::NOFOLLOW
                    | OFlags::NONBLOCK
                    | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|error| error.to_string())?,
        )
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(0x0020_0000)
            .open(path)
            .map_err(|error| error.to_string())?;
        if file
            .metadata()
            .map_err(|error| error.to_string())?
            .file_attributes()
            & 0x400
            != 0
        {
            return Err("desktop settings lock is a reparse point".into());
        }
        file
    };
    if !file
        .metadata()
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err("desktop settings lock must be a regular file".into());
    }
    Ok(file)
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

fn read_settings(path: &Path) -> Result<Option<Saved>, String> {
    // Reject FIFOs and symlinks before opening to avoid blocking startup.
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err("desktop settings must be a regular file of at most 4 KiB".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("desktop settings exceed 4 KiB".into());
    }
    let saved: Saved =
        serde_json::from_slice(&bytes).map_err(|_| "invalid desktop settings".to_owned())?;
    if saved.version != 1 {
        return Err("unsupported desktop settings version".into());
    }
    saved.image_search.validate()?;
    Ok(Some(saved))
}

fn save_settings(path: &Path, settings: Saved) -> Result<(), String> {
    let body = serde_json::to_vec(&settings).map_err(|error| error.to_string())?;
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
            2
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
            br#"{"version":1,"appearance":"dark","image_search":{"custom":1.1}}"#.to_vec(),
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
        assert_eq!(std::fs::read_dir(directory.path())?.count(), 2);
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
    fn busy_settings_lock_preserves_preferences() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("settings.json");
        let lock = open_settings_lock(&path.with_extension("lock"))?;
        lock.lock()?;
        let mut controller = Controller::load(path.clone());
        assert!(controller.set(Preference::Dark).is_err());
        assert_eq!(controller.preference(), Preference::System);
        assert!(!path.exists());
        lock.unlock()?;
        controller.set(Preference::Dark)?;
        assert_eq!(Controller::load(path).preference(), Preference::Dark);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn settings_lock_releases_while_a_duplicate_descriptor_is_open(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("settings.json");
        let lock = SettingsLock::acquire(&path.with_extension("lock"))?;
        let inherited = lock.0.try_clone()?;
        let mut controller = Controller::load(path.clone());
        assert!(controller.set(Preference::Dark).is_err());
        drop(lock);
        controller.set(Preference::Dark)?;
        assert_eq!(Controller::load(path).preference(), Preference::Dark);
        drop(inherited);
        Ok(())
    }

    #[test]
    fn busy_lock_does_not_prevent_retrying_invalid_settings_repair(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("settings.json");
        std::fs::write(&path, "invalid")?;
        let mut controller = Controller::load(path.clone());
        let lock = open_settings_lock(&path.with_extension("lock"))?;
        lock.lock()?;
        assert!(controller.set(Preference::Dark).is_err());
        lock.unlock()?;
        controller.set(Preference::Dark)?;
        assert_eq!(Controller::load(path).preference(), Preference::Dark);
        Ok(())
    }

    #[test]
    fn concurrent_controllers_preserve_independent_preferences(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("settings.json");
        let mut first = Controller::load(path.clone());
        let mut second = Controller::load(path.clone());
        first.set_protect_originals(true)?;
        second.set_image_search(Sensitivity::Strict)?;
        first.set_image_search(Sensitivity::Custom(0.0625))?;
        second.set(Preference::Dark)?;
        let restored = Controller::load(path);
        assert!(restored.protect_originals());
        assert_eq!(restored.preference(), Preference::Dark);
        assert_eq!(restored.image_search(), Sensitivity::Custom(0.0625));
        Ok(())
    }

    #[test]
    fn sensitivity_validates_and_round_trips_old_and_new_preferences(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("settings.json");
        let old = br#"{"version":1,"appearance":"dark","protect_originals":true}"#;
        std::fs::write(&path, old)?;
        let mut controller = Controller::load(path.clone());
        assert_eq!(controller.image_search(), Sensitivity::Balanced);
        for value in [f32::NAN, f32::INFINITY, -1.001, 1.001] {
            assert!(controller
                .set_image_search(Sensitivity::Custom(value))
                .is_err());
            assert_eq!(controller.image_search(), Sensitivity::Balanced);
            assert_eq!(std::fs::read(&path)?, old);
        }
        for choice in [
            Sensitivity::Broad,
            Sensitivity::Strict,
            Sensitivity::Custom(-1.0),
            Sensitivity::Custom(1.0),
            Sensitivity::Balanced,
        ] {
            controller.set_image_search(choice)?;
            let reopened = Controller::load(path.clone());
            assert_eq!(reopened.image_search(), choice);
            assert_eq!(reopened.preference(), Preference::Dark);
            assert!(reopened.protect_originals());
        }
        assert_eq!(std::fs::read(path)?, old);
        Ok(())
    }

    #[test]
    fn changed_invalid_settings_are_not_overwritten() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("settings.json");
        let mut first = Controller::load(path.clone());
        let mut second = Controller::load(path.clone());
        first.set_protect_originals(true)?;
        std::fs::write(&path, "invalid")?;
        assert!(second.set(Preference::Dark).is_err());
        assert_eq!(std::fs::read_to_string(path)?, "invalid");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn fifo_settings_lock_fails_without_blocking() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("settings.json");
        assert!(std::process::Command::new("mkfifo")
            .arg(path.with_extension("lock"))
            .status()?
            .success());
        let mut controller = Controller::load(path);
        assert!(controller.set(Preference::Dark).is_err());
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
