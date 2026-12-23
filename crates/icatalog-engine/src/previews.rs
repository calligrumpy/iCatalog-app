//! Preview storage shared by engine commands and pull-only sync.
use crate::{EngineError, Result};
use icatalog_catalog::{valid_preview_hash, Catalog, MAX_PREVIEW_BYTES};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub fn hash(bytes: &[u8]) -> String {
    icatalog_media::content_hash(bytes)
        .strip_prefix("sha256:")
        .unwrap_or("")
        .to_owned()
}
fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
pub(crate) fn cache_directory(path: &Path) -> PathBuf {
    parent(path).join("previews")
}

fn store_dir(path: &Path) -> Result<PathBuf> {
    let dir = cache_directory(path);
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if !m.is_dir() || m.file_type().is_symlink() => {
            return Err(EngineError::Unsupported(
                "preview directory must be a real directory".into(),
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(&dir)?;
        }
        Err(e) => return Err(e.into()),
    }
    Ok(dir)
}
fn checked_hash(hash: &str) -> Result<()> {
    if valid_preview_hash(hash) {
        Ok(())
    } else {
        Err(EngineError::BadParam(
            "preview hash must be 64 lowercase hexadecimal characters".into(),
        ))
    }
}
pub fn read(c: &Catalog, path: &Path, hash: &str) -> Result<Option<Vec<u8>>> {
    checked_hash(hash)?;
    if !c.preview_is_referenced(hash)? {
        return Ok(None);
    }
    let embedded = match c.preview_bytes(hash) {
        Ok(bytes) => bytes,
        Err(icatalog_catalog::CatalogError::CorruptPreview) => {
            return Err(EngineError::CorruptPreview);
        }
        Err(e) => return Err(e.into()),
    };
    let bytes = if let Some(bytes) = embedded {
        bytes
    } else {
        let dir = cache_directory(path);
        if let Ok(m) = std::fs::symlink_metadata(&dir) {
            if m.file_type().is_symlink() || !m.is_dir() {
                return Err(EngineError::Unsupported("invalid preview directory".into()));
            }
        }
        let preview_path = dir.join(format!("{hash}.jpg"));
        // Do not open devices, pipes, or links supplied as cache entries. A FIFO
        // would otherwise block the preview worker indefinitely before read limits apply.
        match std::fs::symlink_metadata(&preview_path) {
            Ok(metadata) if !metadata.file_type().is_file() => {
                return Err(EngineError::Unsupported(
                    "preview cache entry must be a regular file, not a link or special file".into(),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        let file = match std::fs::File::open(preview_path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut bytes = Vec::new();
        file.take((MAX_PREVIEW_BYTES as u64) + 1)
            .read_to_end(&mut bytes)?;
        bytes
    };
    if bytes.len() > MAX_PREVIEW_BYTES || self::hash(&bytes) != hash {
        return Err(EngineError::CorruptPreview);
    }
    Ok(Some(bytes))
}
/// Treat only invalid cached bytes as absent, leaving I/O and catalogue failures visible.
pub fn read_recoverable(c: &Catalog, path: &Path, hash: &str) -> Result<Option<Vec<u8>>> {
    match read(c, path, hash) {
        Err(EngineError::CorruptPreview) => Ok(None),
        other => other,
    }
}

/// Compare parent directories so an aliased original is protected even
/// when the file itself is currently missing.
fn check_originals(
    c: &Catalog,
    dir: &Path,
    name: &str,
    names: Option<&HashSet<String>>,
) -> Result<()> {
    let resolved = std::fs::canonicalize(dir)?;
    let occupied = |path: &str| {
        EngineError::Unsupported(format!(
            "preview destination is a catalogued original: {path}. Move the catalogue or use embedded previews."
        ))
    };
    for candidate in [dir.join(name), resolved.join(name)] {
        if let Some(path) = candidate.to_str() {
            if c.asset_by_path(path)?.is_some() {
                return Err(occupied(path));
            }
        }
    }
    if names.is_some_and(|names| !names.contains(name)) {
        return Ok(());
    }
    let mut after = None;
    loop {
        let candidates = c.preview_path_candidates(name, after)?;
        if candidates.is_empty() {
            return Ok(());
        }
        for (id, original) in candidates {
            after = Some(id);
            let path = Path::new(&original);
            if !path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
            {
                continue;
            }
            let Some(parent) = path.parent() else {
                continue;
            };
            match std::fs::canonicalize(parent) {
                Ok(real) if real == resolved => return Err(occupied(&original)),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
}

fn write_external(
    c: &Catalog,
    path: &Path,
    hash: &str,
    bytes: &[u8],
    names: Option<&HashSet<String>>,
) -> Result<()> {
    let dir = store_dir(path)?;
    let name = format!("{hash}.jpg");
    let destination = dir.join(&name);
    let existing = match std::fs::symlink_metadata(&destination) {
        Ok(metadata) if metadata.is_file() => Some(metadata),
        Ok(_) => {
            return Err(EngineError::Unsupported(
                "preview cache entry must be a regular file".into(),
            ))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    check_originals(c, &dir, &name, names)?;
    if let Some(metadata) = &existing {
        if metadata.len() == bytes.len() as u64 {
            let mut contents = Vec::new();
            std::fs::File::open(&destination)?
                .take(MAX_PREVIEW_BYTES as u64 + 1)
                .read_to_end(&mut contents)?;
            if contents == bytes {
                return Ok(());
            }
        }
        if c.preview_mode()? != "external" || !c.preview_is_referenced(hash)? {
            return Err(EngineError::Unsupported(format!(
                "another file occupies preview destination {}",
                destination.display()
            )));
        }
    }
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    if existing.is_some() {
        temp.persist(&destination).map_err(|e| e.error)?;
    } else {
        temp.persist_noclobber(&destination).map_err(|e| e.error)?;
    }
    #[cfg(unix)]
    std::fs::File::open(&dir)?.sync_all()?;
    Ok(())
}
/// Cache only a referenced, hash-verified preview; never reads original media.
pub fn cache(c: &Catalog, path: &Path, hash: &str, bytes: &[u8]) -> Result<()> {
    checked_hash(hash)?;
    if bytes.len() > MAX_PREVIEW_BYTES || self::hash(bytes) != hash {
        return Err(EngineError::BadParam(
            "preview failed its size or SHA-256 check".into(),
        ));
    }
    if !c.preview_is_referenced(hash)? {
        return Err(EngineError::BadParam(
            "preview is not referenced by this catalogue".into(),
        ));
    }
    Storage::new(c, &c.preview_mode()?)?.store(c, path, hash, bytes)
}

/// Reuse the name prefilter only within one command's catalogue snapshot.
pub(crate) enum Storage {
    Embedded,
    External(Option<HashSet<String>>),
}

impl Storage {
    pub(crate) fn new(c: &Catalog, mode: &str) -> Result<Self> {
        match mode {
            "external" => Ok(Self::External(c.preview_original_names()?)),
            "embedded" => Ok(Self::Embedded),
            _ => Err(EngineError::BadParam("invalid preview storage mode".into())),
        }
    }

    pub(crate) fn store(&self, c: &Catalog, path: &Path, hash: &str, bytes: &[u8]) -> Result<()> {
        checked_hash(hash)?;
        if bytes.len() > MAX_PREVIEW_BYTES || self::hash(bytes) != hash {
            return Err(EngineError::BadParam("invalid preview bytes".into()));
        }
        if let Self::External(names) = self {
            write_external(c, path, hash, bytes, names.as_ref())?;
            c.store_preview_blob(hash, None)?;
        } else {
            c.store_preview_blob(hash, Some(bytes))?;
        }
        Ok(())
    }
}
