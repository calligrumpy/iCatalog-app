use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{Result, SyncError};

fn create_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Reserved temporary file, removed on every return path (including unwinding).
pub struct TempPath(std::path::PathBuf);
impl TempPath {
    pub fn reserve(local: &Path, tag: &str) -> Result<Self> {
        Self::reserve_file(local, tag).map(|(temp, _)| temp)
    }
    pub(crate) fn reserve_file(local: &Path, tag: &str) -> Result<(Self, std::fs::File)> {
        for _ in 0..100 {
            let path = temp_path(&parent_dir(local), tag);
            match create_private(&path) {
                Ok(file) => return Ok((Self(path), file)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(SyncError::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "cannot reserve a sync temporary file",
        )))
    }
    /// Unlink a completed server snapshot while its descriptor is still open.
    /// Windows keeps the file alive until the last delete-sharing handle closes.
    pub(crate) fn unlink(mut self) -> Result<()> {
        std::fs::remove_file(&self.0)?;
        self.0.clear();
        Ok(())
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempPath {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

/// A compact, colon-free UTC timestamp (`YYYYMMDDTHHMMSSZ`) for backup names.
pub fn utc_stamp() -> String {
    icatalog_engine::utc_now_iso8601().replace(['-', ':'], "")
}

/// The directory holding `path`, or `.` when it has no parent, so a temp file
/// and its target rename stay on one filesystem.
pub fn parent_dir(path: &Path) -> PathBuf {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

pub fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    std::fs::File::open(parent_dir(path))?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Local files may exceed the network snapshot limit. Compare exactly the
/// initial length in bounded chunks while the caller holds the writer.
pub(crate) fn matches_backup(source: &mut std::fs::File, path: &Path) -> Result<bool> {
    use std::io::Read;
    let mut backup = std::fs::File::open(path)?;
    let len = source.metadata()?.len();
    if backup.metadata()?.len() != len {
        return Ok(false);
    }
    let mut left = [0u8; 32 * 1024];
    let mut right = [0u8; 32 * 1024];
    let mut remaining = len;
    while remaining > 0 {
        let count = remaining.min(left.len() as u64) as usize;
        let (Some(a), Some(b)) = (left.get_mut(..count), right.get_mut(..count)) else {
            return Err(SyncError::Integrity(
                "invalid backup comparison length".into(),
            ));
        };
        source.read_exact(a)?;
        backup.read_exact(b)?;
        if a != b {
            return Ok(false);
        }
        remaining -= count as u64;
    }
    Ok(source.metadata()?.len() == len && backup.metadata()?.len() == len)
}

/// SHA-256 a regular file in bounded chunks for interrupted-swap identity checks.
pub fn sha256_file(path: &Path) -> Result<String> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.file_type().is_file() {
        return Err(SyncError::Integrity(
            "cannot hash a non-regular sync file".into(),
        ));
    }
    if metadata.len() > crate::protocol::MAX_SNAPSHOT_BYTES {
        return Err(SyncError::Integrity(
            "sync file exceeds the snapshot limit".into(),
        ));
    }
    sha256_reader(&mut std::fs::File::open(path)?)
}

pub(crate) fn sha256_reader(file: &mut std::fs::File) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let count = std::io::Read::read(file, &mut buffer)?;
        if count == 0 {
            break;
        }
        total = total
            .checked_add(count as u64)
            .ok_or_else(|| SyncError::Integrity("sync file length overflow".into()))?;
        if total > crate::protocol::MAX_SNAPSHOT_BYTES {
            return Err(SyncError::Integrity(
                "sync file exceeds the snapshot limit".into(),
            ));
        }
        hasher.update(
            buffer
                .get(..count)
                .ok_or_else(|| SyncError::Integrity("invalid file read length".into()))?,
        );
    }
    let digest = hasher.finalize();
    let mut text = String::with_capacity(64);
    for byte in digest {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let high = HEX
            .get(usize::from(byte >> 4))
            .copied()
            .ok_or_else(|| SyncError::Integrity("invalid digest value".into()))?;
        let low = HEX
            .get(usize::from(byte & 0x0f))
            .copied()
            .ok_or_else(|| SyncError::Integrity("invalid digest value".into()))?;
        text.push(char::from(high));
        text.push(char::from(low));
    }
    Ok(text)
}

/// A hidden temp path in `dir`, unique per call (process id + clock).
pub fn temp_path(dir: &Path, tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    dir.join(format!(
        ".{tag}.icatalog-sync-{}-{nanos}.tmp",
        std::process::id()
    ))
}

/// Reserve a distinct backup without overwriting any existing file or symlink.
/// The caller holds the local SQLite write reservation in DELETE journal mode.
pub fn backup_local(local: &Path) -> Result<Option<PathBuf>> {
    let mut source = match std::fs::File::open(local) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(Some(backup_local_from(local, &mut source)?))
}

/// Copy from the file verified against the active SQLite writer reservation.
pub(crate) fn backup_local_from(local: &Path, source: &mut std::fs::File) -> Result<PathBuf> {
    let stem = local
        .file_stem()
        .unwrap_or_else(|| std::ffi::OsStr::new("catalogue"));
    let extension = local
        .extension()
        .unwrap_or_else(|| std::ffi::OsStr::new("icatalog"));
    let stamp = utc_stamp();
    for n in 0..10000u32 {
        let mut name = stem.to_os_string();
        name.push(if n == 0 {
            format!(".rejected-{stamp}")
        } else {
            format!(".rejected-{stamp}-{n}")
        });
        name.push(".");
        name.push(extension);
        let path = parent_dir(local).join(name);
        match create_private(&path) {
            Ok(mut file) => {
                let result = std::io::copy(source, &mut file).and_then(|_| file.sync_all());
                if let Err(e) = result {
                    let _ = std::fs::remove_file(&path);
                    return Err(e.into());
                }
                sync_parent(&path)?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(SyncError::Protocol(
        "too many existing backups; choose another catalogue directory".into(),
    ))
}

/// Verify that `path` is a valid iCatalog catalogue with the expected id.
pub fn verify_catalogue(path: &Path, expect_id: &str) -> Result<()> {
    // Verification must preserve the bytes being checked. Recovery calls this
    // for both the only backup and a snapshot whose digest is already journaled.
    let catalog = icatalog_catalog::Catalog::open_read_only(path)?;
    let row = catalog.catalogue()?.ok_or_else(|| {
        SyncError::Integrity(format!("not an {} catalogue", icatalog_catalog::APP_NAME))
    })?;
    if row.id != expect_id {
        return Err(SyncError::Integrity(format!(
            "catalogue id '{}' does not match '{}'",
            row.id, expect_id
        )));
    }
    let check: String = catalog
        .connection()
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(icatalog_catalog::CatalogError::from)?;
    if check != "ok" {
        return Err(SyncError::Integrity(format!(
            "sqlite integrity_check: {check}"
        )));
    }
    let mut foreign_keys = catalog
        .connection()
        .prepare("PRAGMA foreign_key_check")
        .map_err(icatalog_catalog::CatalogError::from)?;
    if foreign_keys
        .exists([])
        .map_err(icatalog_catalog::CatalogError::from)?
    {
        return Err(SyncError::Integrity(
            "snapshot has broken foreign-key relationships".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn recovery_files_are_private_and_replacement_preserves_catalogue_mode() {
        use icatalog_engine::{dispatch, Context, Params};
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.icatalog");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let mut context = Context::open(&path).unwrap();
        dispatch(&mut context, "init", &Params::new()).unwrap();
        context.set_sync_required(true).unwrap();
        assert_eq!(mode(&context.sync_state_path().unwrap()), 0o600);

        for permissions in [0o600, 0o640] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(permissions)).unwrap();
            let backup = backup_local(&path).unwrap().unwrap();
            let staged = TempPath::reserve(&path, "download").unwrap();
            assert_eq!(mode(&backup), 0o600);
            assert_eq!(mode(staged.path()), 0o600);
            std::fs::write(staged.path(), std::fs::read(&path).unwrap()).unwrap();
            context.replace_catalogue_file(staged.path()).unwrap();
            assert_eq!(mode(&path), permissions);
        }
    }

    #[cfg(unix)]
    #[test]
    fn replacement_preserves_a_catalogue_group_different_from_the_staging_group() {
        use icatalog_engine::{dispatch, Context, Params};
        use std::os::unix::fs::{fchown, MetadataExt, PermissionsExt};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.icatalog");
        let mut context = Context::open(&path).unwrap();
        dispatch(&mut context, "init", &Params::new()).unwrap();
        let staged = TempPath::reserve(&path, "download").unwrap();
        std::fs::write(staged.path(), std::fs::read(&path).unwrap()).unwrap();
        let staging_group = std::fs::metadata(staged.path()).unwrap().gid();
        let groups = std::process::Command::new("id").arg("-G").output().unwrap();
        assert!(groups.status.success());
        let groups = std::str::from_utf8(&groups.stdout).unwrap();
        let Some(group) = groups
            .split_whitespace()
            .map(|group| group.parse::<u32>().unwrap())
            .find(|group| *group != staging_group)
        else {
            eprintln!("group preservation test needs membership in a second Unix group");
            return;
        };
        let file = std::fs::File::open(&path).unwrap();
        fchown(&file, None, Some(group)).unwrap();
        file.set_permissions(std::fs::Permissions::from_mode(0o640))
            .unwrap();
        drop(file);

        context.replace_catalogue_file(staged.path()).unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        assert_eq!(metadata.gid(), group);
        assert_eq!(metadata.permissions().mode() & 0o777, 0o640);
    }

    #[test]
    fn recovery_compares_the_entire_backup_including_a_partial_last_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("replica");
        let backup = dir.path().join("backup");
        let bytes = vec![1_u8; 65_537];
        std::fs::write(&path, &bytes).unwrap();
        let matches = || matches_backup(&mut std::fs::File::open(&path).unwrap(), &backup).unwrap();
        std::fs::write(&backup, &bytes).unwrap();
        assert!(matches());
        let mut changed = bytes;
        *changed.last_mut().unwrap() = 2;
        std::fs::write(&backup, &changed).unwrap();
        assert!(!matches());
        changed.pop();
        std::fs::write(&backup, changed).unwrap();
        assert!(!matches());
    }

    #[test]
    fn backups_are_distinct_and_temporary_files_are_removed() {
        let dir = std::env::temp_dir().join(format!("icat-backup-v2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let local = dir.join("local.sqlite");
        std::fs::write(&local, b"original").unwrap();
        let a = backup_local(&local).unwrap().unwrap();
        let b = backup_local(&local).unwrap().unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(a).unwrap(), b"original");
        let temp = TempPath::reserve(&local, "check").unwrap();
        let path = temp.path().to_path_buf();
        assert!(path.exists());
        drop(temp);
        assert!(!path.exists());
        let preferred = dir.join("library.icatalog");
        std::fs::write(&preferred, b"preferred").unwrap();
        let copy = backup_local(&preferred).unwrap().unwrap();
        assert_eq!(
            copy.extension().and_then(|ext| ext.to_str()),
            Some("icatalog")
        );
        assert_eq!(std::fs::read(copy).unwrap(), b"preferred");
    }
}
