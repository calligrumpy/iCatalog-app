//! Computer-local recent catalogues for the desktop home screen.
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 64 * 1024;
const MAX_RECENT: usize = 12;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u32,
    paths: Vec<PathBuf>,
}

#[derive(Default)]
pub(super) struct Controller {
    paths: Vec<PathBuf>,
    path: Option<PathBuf>,
    warning: Option<String>,
}

impl Controller {
    pub fn load_default() -> Self {
        match super::appearance::default_path() {
            Some(settings) => Self::load(settings.with_file_name("recent-catalogues.json")),
            None => Self {
                warning: Some(
                    "Cannot locate the desktop settings directory for recent catalogues.".into(),
                ),
                ..Self::default()
            },
        }
    }

    pub fn load(path: PathBuf) -> Self {
        let mut result = Self {
            path: Some(path.clone()),
            ..Self::default()
        };
        match read(&path) {
            Ok(Some(paths)) => result.paths = paths,
            Ok(None) => {}
            Err(error) => {
                result.warning = Some(format!(
                    "Cannot load recent catalogues: {error}. The saved list was left unchanged."
                ))
            }
        }
        result
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    pub fn record(&mut self, opened: &Path) -> Result<(), String> {
        let path = if opened.is_absolute() {
            opened.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|error| format!("Cannot locate the current directory: {error}"))?
                .join(opened)
        };
        let _lock = self
            .path
            .as_deref()
            .map(super::appearance::SettingsLock::for_settings)
            .transpose()?;
        let mut paths = match &self.path {
            Some(settings) => read(settings)?.unwrap_or_default(),
            None => self.paths.clone(),
        };
        paths.retain(|entry| entry != &path);
        paths.insert(0, path);
        paths.truncate(MAX_RECENT);
        if let Some(settings_path) = &self.path {
            save(settings_path, &paths)?;
        }
        self.paths = paths;
        self.warning = None;
        Ok(())
    }
}

fn read(path: &Path) -> Result<Option<Vec<PathBuf>>, String> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err("recent list must be a regular file of at most 64 KiB".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("recent list exceeds 64 KiB".into());
    }
    let saved: Saved =
        serde_json::from_slice(&bytes).map_err(|_| "invalid recent catalogue list".to_owned())?;
    if saved.version != 1
        || saved.paths.len() > MAX_RECENT
        || saved.paths.iter().any(|p| !p.is_absolute())
    {
        return Err("unsupported or invalid recent catalogue list".into());
    }
    Ok(Some(saved.paths))
}

fn save(path: &Path, paths: &[PathBuf]) -> Result<(), String> {
    let body = serde_json::to_vec(&Saved {
        version: 1,
        paths: paths.to_vec(),
    })
    .map_err(|error| error.to_string())?;
    if body.len() as u64 > MAX_BYTES {
        return Err("recent list exceeds 64 KiB".into());
    }
    let temporary = icatalog_sync::util::TempPath::reserve(path, "recent")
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
    fn recent_list_round_trips_deduplicates_and_bounds() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let saved = dir.path().join("recent.json");
        let mut controller = Controller::load(saved.clone());
        for index in 0..15 {
            controller.record(&dir.path().join(format!("{index}.icatalog")))?;
        }
        controller.record(&dir.path().join("7.icatalog"))?;
        let loaded = Controller::load(saved);
        assert_eq!(loaded.paths().len(), MAX_RECENT);
        assert_eq!(loaded.paths()[0], dir.path().join("7.icatalog"));
        assert_eq!(
            loaded
                .paths()
                .iter()
                .filter(|p| p.ends_with("7.icatalog"))
                .count(),
            1
        );
        Ok(())
    }

    #[test]
    fn malformed_settings_are_preserved() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let saved = dir.path().join("recent.json");
        std::fs::write(&saved, b"not json")?;
        let mut controller = Controller::load(saved.clone());
        assert!(controller.warning().is_some());
        assert!(controller
            .record(&dir.path().join("next.icatalog"))
            .is_err());
        assert!(controller.paths().is_empty());
        assert_eq!(std::fs::read(saved)?, b"not json");
        Ok(())
    }

    #[test]
    fn recent_two_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recent.json");
        let mut first = Controller::load(path.clone());
        let mut second = Controller::load(path.clone());
        first.record(&dir.path().join("first.icatalog")).unwrap();
        second.record(&dir.path().join("second.icatalog")).unwrap();
        let saved = Controller::load(path);
        assert_eq!(saved.paths().len(), 2, "{:?}", saved.paths());
    }
}
