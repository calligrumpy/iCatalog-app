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
        apps: &[Application],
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
        if apps.iter().enumerate().any(|(index, app)| {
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
        self.modify(|_, apps| {
            if apps.len() >= MAX_APPS {
                return Err("At most 32 applications can be saved.".into());
            }
            apps.push(Self::validate(apps, &name, &path, None)?);
            Ok(())
        })
    }

    pub fn update(&mut self, index: usize, name: String, path: PathBuf) -> Result<(), String> {
        self.modify(|view, apps| {
            let index = view.current_index(index, apps)?;
            let app = Self::validate(apps, &name, &path, Some(index))?;
            *apps.get_mut(index).ok_or("Application no longer exists.")? = app;
            Ok(())
        })
    }

    pub fn remove(&mut self, index: usize) -> Result<(), String> {
        self.modify(|view, apps| {
            let index = view.current_index(index, apps)?;
            apps.remove(index);
            Ok(())
        })
    }

    // Another window can change the application or shift it to a different row.
    fn current_index(&self, index: usize, apps: &[Application]) -> Result<usize, String> {
        let selected = self
            .apps
            .get(index)
            .ok_or("Application no longer exists.")?;
        apps.iter().position(|app| app == selected).ok_or_else(|| {
            "That application changed in another window. Reopen the catalogue to review the list.".into()
        })
    }

    fn modify(
        &mut self,
        edit: impl FnOnce(&Self, &mut Vec<Application>) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.unavailable {
            return Err(
                "Applications settings are unavailable; the existing file was preserved.".into(),
            );
        }
        let _lock = self
            .path
            .as_deref()
            .map(super::appearance::SettingsLock::for_settings)
            .transpose()?;
        let latest = self.path.as_deref().map(read).transpose()?;
        let mut apps = latest.as_ref().unwrap_or(&self.apps).clone();
        edit(self, &mut apps)?;
        if let (Some(path), Some(previous)) = (&self.path, latest) {
            if previous != apps {
                write(path, &apps)?;
            }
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

/// Encode a local path for the Linux desktop's D-Bus file interfaces.
#[cfg(any(target_os = "linux", all(unix, test)))]
fn file_uri(path: &Path) -> String {
    use std::fmt::Write as _;
    use std::os::unix::ffi::OsStrExt;

    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
            uri.push(char::from(*byte));
        } else {
            let _ = write!(&mut uri, "%{byte:02X}");
        }
    }
    uri
}

#[cfg(any(test, not(any(target_os = "macos", target_os = "windows"))))]
pub(super) const FILE_MANAGER_LABEL: &str = "Show in File Manager";
#[cfg(target_os = "macos")]
pub(super) const REVEAL_LABEL: &str = "Reveal in Finder";
#[cfg(target_os = "windows")]
pub(super) const REVEAL_LABEL: &str = "Reveal in Explorer";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(super) const REVEAL_LABEL: &str = FILE_MANAGER_LABEL;

#[cfg(target_os = "macos")]
fn finder_command(path: &Path) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command.arg("-R").arg("--").arg(path);
    command
}

#[cfg(target_os = "windows")]
fn explorer_selection(path: &Path) -> Result<std::ffi::OsString, String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStrExt;

    if path
        .as_os_str()
        .encode_wide()
        .any(|unit| matches!(unit, 0 | 34))
    {
        return Err("Cannot reveal an original with an invalid Windows path.".into());
    }
    // Explorer parses its own comma-separated switches. Quote just the path,
    // including commas, while keeping /select, outside the quotes.
    let mut selection = OsString::from("/select,\"");
    selection.push(path);
    selection.push("\"");
    Ok(selection)
}

#[cfg(any(target_os = "linux", all(unix, test)))]
fn show_items_command(path: &Path) -> Command {
    let mut command = Command::new("gdbus");
    command.args([
        "call",
        "--session",
        "--timeout",
        "3",
        "--dest",
        "org.freedesktop.FileManager1",
        "--object-path",
        "/org/freedesktop/FileManager1",
        "--method",
        "org.freedesktop.FileManager1.ShowItems",
        &format!("['{}']", file_uri(path)),
        "",
    ]);
    command
}

pub(super) fn reveal(path: &Path) -> Result<&'static str, String> {
    #[cfg(target_os = "macos")]
    {
        let status = finder_command(path)
            .status()
            .map_err(|error| format!("Cannot reveal original in Finder: {error}"))?;
        if !status.success() {
            return Err(format!("Cannot reveal original in Finder ({status})."));
        }
        Ok("Requested revealing the original in Finder.")
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        let system_root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or("Cannot locate Windows File Explorer.")?;
        Command::new(system_root.join("explorer.exe"))
            .raw_arg(explorer_selection(path)?)
            .spawn()
            .map_err(|error| format!("Cannot reveal original in Explorer: {error}"))?;
        Ok("Requested revealing the original in Explorer.")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        #[cfg(target_os = "linux")]
        if show_items_command(path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            return Ok("Requested showing the original in the file manager.");
        }

        let folder = path
            .parent()
            .ok_or("The original has no containing folder.")?;
        open::that_detached(folder)
            .map_err(|error| format!("Cannot open containing folder: {error}"))?;
        Ok("Requested opening the containing folder.")
    }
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
        let uri = file_uri(path);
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
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn finder_reveals_path_without_reinterpreting_its_characters() {
        let path = Path::new("/Volumes/Photos/Trips, 2026/A \"photo\".jpg");
        let command = finder_command(path);
        assert_eq!(command.get_program(), "/usr/bin/open");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                std::ffi::OsStr::new("-R"),
                std::ffi::OsStr::new("--"),
                path.as_os_str()
            ]
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn explorer_quotes_the_file_path_after_the_select_switch() {
        let path = Path::new(r"C:\Photos\Trips, 2026\A & B.jpg");
        assert_eq!(
            explorer_selection(path).unwrap(),
            r#"/select,"C:\Photos\Trips, 2026\A & B.jpg""#
        );
        assert!(explorer_selection(Path::new(r#"C:\Photos\Bad"name.jpg"#)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn file_manager_receives_a_single_escaped_file_uri() {
        let command = show_items_command(Path::new("/Photos/é #%, 'A'.jpg"));
        assert_eq!(command.get_program(), "gdbus");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(
            args.get(9).copied(),
            Some(std::ffi::OsStr::new(
                "org.freedesktop.FileManager1.ShowItems"
            ))
        );
        assert_eq!(
            args.get(10).copied(),
            Some(std::ffi::OsStr::new(
                "['file:///Photos/%C3%A9%20%23%25%2C%20%27A%27.jpg']"
            ))
        );
        assert_eq!(args.get(11).copied(), Some(std::ffi::OsStr::new("")));
    }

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
    fn stale_application_edits_follow_the_original_entry_or_fail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("apps.json");
        let mut first = Controller::load(path.clone());
        let editor = dir.path().join("editor");
        let viewer = dir.path().join("viewer");
        first.add("Editor".into(), editor.clone()).unwrap();
        first.add("Viewer".into(), viewer.clone()).unwrap();
        let mut second = Controller::load(path.clone());
        first.remove(0).unwrap();
        first.add("Replaced".into(), editor.clone()).unwrap();

        // Neither the same path nor the same position is sufficient.
        assert!(second.remove(0).is_err());
        assert!(second.update(0, "Wrong".into(), editor).is_err());
        assert_eq!(Controller::load(path.clone()).apps(), first.apps());
        second.update(1, "Revised".into(), viewer).unwrap();
        assert_eq!(second.apps()[0].name, "Revised");
        assert_eq!(second.apps()[1].name, "Replaced");
        first.remove(1).unwrap();
        let saved = Controller::load(path);
        assert_eq!(saved.apps().len(), 1);
        assert_eq!(saved.apps()[0].name, "Revised");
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

    #[test]
    fn applications_two_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("apps.json");
        let mut first = Controller::load(path.clone());
        let mut second = Controller::load(path.clone());
        first
            .add("Editor".into(), dir.path().join("editor"))
            .unwrap();
        second
            .add("Viewer".into(), dir.path().join("viewer"))
            .unwrap();
        let saved = Controller::load(path);
        assert_eq!(saved.apps().len(), 2, "{:?}", saved.apps());
    }
}
