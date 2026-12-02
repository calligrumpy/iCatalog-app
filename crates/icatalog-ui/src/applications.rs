//! Computer-local preferred applications and platform launch helpers.
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const MAX_BYTES: u64 = 64 * 1024;
const MAX_APPS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Application {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u32,
    applications: Vec<SavedApplication>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedApplication {
    name: String,
    path: Vec<u32>,
}

#[cfg(unix)]
fn encode_path(path: &Path) -> Vec<u32> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str()
        .as_bytes()
        .iter()
        .map(|byte| u32::from(*byte))
        .collect()
}
#[cfg(windows)]
fn encode_path(path: &Path) -> Vec<u32> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().map(u32::from).collect()
}
#[cfg(unix)]
fn decode_path(path: &[u32]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let bytes: Option<Vec<u8>> = path.iter().map(|v| u8::try_from(*v).ok()).collect();
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes?)))
}
#[cfg(windows)]
fn decode_path(path: &[u32]) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let units: Option<Vec<u16>> = path.iter().map(|v| u16::try_from(*v).ok()).collect();
    Some(PathBuf::from(std::ffi::OsString::from_wide(&units?)))
}

#[derive(Default)]
pub(super) struct Controller {
    path: Option<PathBuf>,
    apps: Vec<Application>,
    warning: Option<String>,
    unavailable: bool,
}
impl Controller {
    pub fn load_default() -> Self {
        match super::appearance::default_path() {
            Some(path) => Self::load(path.with_file_name("applications.json")),
            None => Self {
                unavailable: true,
                warning: Some("Cannot locate the applications settings directory.".into()),
                ..Self::default()
            },
        }
    }
    fn load(path: PathBuf) -> Self {
        let mut result = Self {
            path: Some(path.clone()),
            ..Self::default()
        };
        match read(&path) {
            Ok(apps) => result.apps = apps,
            Err(error) => {
                result.unavailable = true;
                result.warning = Some(format!(
                    "Cannot load applications: {error}. Settings were left unchanged. Repair or move {} and restart iCatalog.", path.display()
                ));
            }
        }
        result
    }
    pub fn apps(&self) -> &[Application] {
        &self.apps
    }
    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }
    fn validate(
        &self,
        name: &str,
        path: &Path,
        editing: Option<usize>,
    ) -> Result<Application, String> {
        let name = name.trim();
        if name.is_empty() || name.len() > 200 || name.chars().any(char::is_control) {
            return Err("Enter an application name of at most 200 characters.".into());
        }
        if !path.is_absolute() || encode_path(path).len() > 4096 {
            return Err("Choose an absolute application path of at most 4096 units.".into());
        }
        if self.apps.iter().enumerate().any(|(index, app)| {
            Some(index) != editing && (app.path == path || app.name.eq_ignore_ascii_case(name))
        }) {
            return Err("That application or name is already saved.".into());
        }
        Ok(Application {
            name: name.into(),
            path: path.to_path_buf(),
        })
    }
    pub fn add(&mut self, name: String, path: PathBuf) -> Result<(), String> {
        if self.apps.len() >= MAX_APPS {
            return Err("At most 32 applications can be saved.".into());
        }
        let app = self.validate(&name, &path, None)?;
        let mut apps = self.apps.clone();
        apps.push(app);
        self.save(apps)
    }
    pub fn update(&mut self, index: usize, name: String, path: PathBuf) -> Result<(), String> {
        let current = self
            .apps
            .get(index)
            .ok_or("Application no longer exists.")?;
        let app = self.validate(&name, &path, Some(index))?;
        if &app == current {
            return Ok(());
        }
        let mut apps = self.apps.clone();
        if let Some(item) = apps.get_mut(index) {
            *item = app;
        }
        self.save(apps)
    }
    pub fn remove(&mut self, index: usize) -> Result<(), String> {
        if index >= self.apps.len() {
            return Err("Application no longer exists.".into());
        }
        let mut apps = self.apps.clone();
        apps.remove(index);
        self.save(apps)
    }
    fn save(&mut self, apps: Vec<Application>) -> Result<(), String> {
        if self.unavailable {
            return Err(
                "Applications settings are unavailable; the existing file was preserved.".into(),
            );
        }
        if let Some(path) = &self.path {
            write(path, &apps)?;
        }
        self.apps = apps;
        self.warning = None;
        Ok(())
    }
}
fn read(path: &Path) -> Result<Vec<Application>, String> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err("settings must be a regular file of at most 64 KiB".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("settings exceed 64 KiB".into());
    }
    let saved: Saved = serde_json::from_slice(&bytes).map_err(|_| "invalid settings")?;
    if saved.version != 1 || saved.applications.len() > MAX_APPS {
        return Err("unsupported or oversized settings".into());
    }
    let mut apps = Vec::new();
    for item in saved.applications {
        if item.name.trim().is_empty()
            || item.name.len() > 200
            || item.name.chars().any(char::is_control)
            || item.path.len() > 4096
        {
            return Err("invalid application entry".into());
        }
        let path = decode_path(&item.path).ok_or("invalid application path")?;
        if !path.is_absolute()
            || apps
                .iter()
                .any(|a: &Application| a.path == path || a.name.eq_ignore_ascii_case(&item.name))
        {
            return Err("invalid or duplicate application entry".into());
        }
        apps.push(Application {
            name: item.name,
            path,
        });
    }
    Ok(apps)
}
fn write(path: &Path, apps: &[Application]) -> Result<(), String> {
    let saved = Saved {
        version: 1,
        applications: apps
            .iter()
            .map(|a| SavedApplication {
                name: a.name.clone(),
                path: encode_path(&a.path),
            })
            .collect(),
    };
    let bytes = serde_json::to_vec(&saved).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Applications settings exceed 64 KiB.".into());
    }
    std::fs::create_dir_all(path.parent().ok_or("settings have no parent")?)
        .map_err(|e| e.to_string())?;
    let temp =
        icatalog_sync::util::TempPath::reserve(path, "applications").map_err(|e| e.to_string())?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(temp.path())
        .map_err(|e| e.to_string())?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    std::fs::rename(temp.path(), path).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn application_command(app: &Path, original: &Path) -> Result<Command, String> {
    let meta = std::fs::metadata(app)
        .map_err(|e| format!("Cannot access application {}: {e}", app.display()))?;
    #[cfg(target_os = "macos")]
    let valid = meta.is_file()
        || (meta.is_dir()
            && app
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("app")));
    #[cfg(not(target_os = "macos"))]
    let valid = meta.is_file();
    if !valid || !app.is_absolute() {
        return Err("The selected application is not a valid application file.".into());
    }
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = Command::new("/usr/bin/open");
        c.arg("-a").arg(app).arg("--");
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = Command::new(app);
    command.arg(original);
    Ok(command)
}
pub(super) fn launch(app: &Path, original: &Path) -> Result<(), String> {
    let mut command = application_command(app, original)?;
    #[cfg(target_os = "macos")]
    {
        let status = command
            .status()
            .map_err(|e| format!("Cannot launch application: {e}"))?;
        if !status.success() {
            return Err(format!(
                "Cannot open original with the selected application ({status})."
            ));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut child = command
            .spawn()
            .map_err(|e| format!("Cannot launch application: {e}"))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    Ok(())
}

/// Returns false when no usable native chooser is available.
pub(super) fn system_chooser(path: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        Command::new("rundll32.exe")
            .arg("shell32.dll,OpenAs_RunDLL")
            .arg(path)
            .spawn()
            .is_ok()
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut uri = String::from("file://");
        for byte in path.as_os_str().as_bytes() {
            if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
                uri.push(char::from(*byte));
            } else {
                use std::fmt::Write as _;
                let _ = write!(&mut uri, "%{byte:02X}");
            }
        }
        Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.freedesktop.portal.Desktop",
                "--object-path",
                "/org/freedesktop/portal/desktop",
                "--method",
                "org.freedesktop.portal.OpenURI.OpenURI",
                "",
                &uri,
                "{'ask': <true>}",
            ])
            .output()
            .is_ok_and(|output| output.status.success())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = path;
        false
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_removal_and_invalid_file_preservation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("apps.json");
        let mut controller = Controller::load(path.clone());
        let app = dir.path().join("My application");
        controller.add("Editor".into(), app.clone()).unwrap();
        assert!(controller
            .add("Editor".into(), dir.path().join("other"))
            .is_err());
        assert_eq!(
            Controller::load(path.clone()).apps(),
            &[Application {
                name: "Editor".into(),
                path: app
            }]
        );
        controller.remove(0).unwrap();
        assert!(Controller::load(path.clone()).apps().is_empty());
        std::fs::write(&path, b"invalid").unwrap();
        let mut damaged = Controller::load(path.clone());
        assert!(damaged.warning().is_some());
        assert!(damaged
            .add("Editor".into(), dir.path().join("app"))
            .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"invalid");
    }

    #[test]
    fn editing_is_atomic_and_rejects_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("apps.json");
        let mut controller = Controller::load(path.clone());
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        controller.add("First".into(), first.clone()).unwrap();
        controller.add("Second".into(), second.clone()).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(controller
            .update(0, "SECOND".into(), first.clone())
            .is_err());
        assert!(controller
            .update(0, "First".into(), second.clone())
            .is_err());
        assert!(controller
            .update(3, "Missing".into(), first.clone())
            .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        controller.update(0, "First".into(), first).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let replacement = dir.path().join("replacement");
        controller
            .update(0, "Revised".into(), replacement.clone())
            .unwrap();
        assert_eq!(
            Controller::load(path.clone()).apps()[0],
            Application {
                name: "Revised".into(),
                path: replacement
            }
        );
        // Make the destination unwritable while retaining the active list in memory.
        controller.path = Some(dir.path().join("missing-parent-file").join("apps.json"));
        std::fs::write(dir.path().join("missing-parent-file"), b"not a directory").unwrap();
        assert!(controller.update(0, "Failure".into(), second).is_err());
        assert_eq!(controller.apps()[0].name, "Revised");
        assert_eq!(Controller::load(path).apps()[0].name, "Revised");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_application_path_round_trips() {
        use std::os::unix::ffi::OsStringExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("apps.json");
        let app = dir
            .path()
            .join(std::ffi::OsString::from_vec(vec![b'a', 0xff]));
        let mut controller = Controller::load(path.clone());
        controller.add("Editor".into(), app.clone()).unwrap();
        assert_eq!(Controller::load(path).apps()[0].path, app);
    }

    #[test]
    fn launch_passes_paths_as_arguments_and_rejects_missing_application() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("editor $(unsafe)");
        let original = dir.path().join("image ; strange.jpg");
        assert!(application_command(&app, &original).is_err());
        std::fs::write(&app, b"app").unwrap();
        let command = application_command(&app, &original).unwrap();
        let args: Vec<_> = command.get_args().collect();
        #[cfg(target_os = "macos")]
        assert_eq!(
            args,
            vec![
                std::ffi::OsStr::new("-a"),
                app.as_os_str(),
                std::ffi::OsStr::new("--"),
                original.as_os_str()
            ]
        );
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(command.get_program(), app.as_os_str());
            assert_eq!(args, vec![original.as_os_str()]);
        }
    }
}
