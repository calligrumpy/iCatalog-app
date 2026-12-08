//! Inspect and mutate single directory entries without replacing a destination.
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Identity {
    pub(super) device: u64,
    inode: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) id: Identity,
    pub(super) directory: bool,
}

pub(super) struct Directory {
    file: File,
    #[cfg(windows)]
    path: std::path::PathBuf,
    // Keep Windows ancestors open without FILE_SHARE_DELETE while using a path.
    #[cfg(windows)]
    _parents: Vec<File>,
}

impl Directory {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::other("directory path is not absolute"));
        }
        #[cfg(unix)]
        {
            use rustix::fs::{open, openat, Mode, OFlags};
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let mut file = File::from(open("/", flags, Mode::empty())?);
            for part in path.components() {
                match part {
                    Component::RootDir => {}
                    Component::Normal(name) => {
                        file = File::from(openat(&file, name, flags, Mode::empty())?);
                    }
                    _ => return Err(io::Error::other("invalid directory component")),
                }
            }
            Ok(Self { file })
        }
        #[cfg(windows)]
        {
            let mut parents = Vec::new();
            let mut path_buf = std::path::PathBuf::new();
            for part in path.components() {
                match part {
                    Component::Prefix(_) => path_buf.push(part),
                    Component::RootDir | Component::Normal(_) => {
                        path_buf.push(part);
                        let file = windows_open(&path_buf, true)?;
                        if !file.metadata()?.is_dir() {
                            return Err(io::Error::other("path is not a directory"));
                        }
                        parents.push(file);
                    }
                    _ => return Err(io::Error::other("invalid directory component")),
                }
            }
            let file = parents
                .pop()
                .ok_or_else(|| io::Error::other("empty directory"))?;
            Ok(Self {
                file,
                path: path_buf,
                _parents: parents,
            })
        }
        #[cfg(not(any(unix, windows)))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "local file operations unavailable",
        ))
    }

    pub(super) fn below(&self, relative: &Path) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use rustix::fs::{openat, Mode, OFlags};
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let mut file = self.file.try_clone()?;
            for part in relative.components() {
                let Component::Normal(name) = part else {
                    return Err(io::Error::other("invalid directory component"));
                };
                file = File::from(openat(&file, name, flags, Mode::empty())?);
            }
            Ok(Self { file })
        }
        #[cfg(windows)]
        {
            Self::open(&self.path.join(relative))
        }
        #[cfg(not(any(unix, windows)))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "local file operations unavailable",
        ))
    }

    pub(super) fn verify_file(
        &self,
        name: &OsStr,
        expected: Identity,
        hash: &str,
    ) -> io::Result<()> {
        #[cfg(unix)]
        let file = {
            use rustix::fs::{openat, Mode, OFlags};
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
            File::from(openat(&self.file, name, flags, Mode::empty())?)
        };
        #[cfg(windows)]
        let file = windows_open(&self.path.join(name), false)?;
        #[cfg(not(any(unix, windows)))]
        let file: File = Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "local file operations unavailable",
        ))?;
        use std::io::Read;
        let limit = crate::commands::scan::MAX_FILE;
        let metadata = file.metadata()?;
        if identity(&file)? != expected || !metadata.is_file() || metadata.len() > limit {
            return Err(io::Error::other(
                "original identity changed or file exceeds the scan limit",
            ));
        }
        let (actual, len) = icatalog_media::content_hash_reader((&file).take(limit + 1))?;
        if actual != hash
            || len != metadata.len()
            || file.metadata()?.modified()? != metadata.modified()?
        {
            return Err(io::Error::other(
                "original changed; refresh it before moving",
            ));
        }
        Ok(())
    }

    pub(super) fn identity(&self) -> io::Result<Identity> {
        identity(&self.file)
    }

    pub(super) fn entry(&self, name: &OsStr) -> io::Result<Option<Entry>> {
        #[cfg(unix)]
        // dev_t is signed on macOS and unsigned on Linux. Use the same
        // representation as std::os::unix::fs::MetadataExt for comparison.
        #[allow(clippy::unnecessary_cast)]
        let entry = || -> io::Result<Entry> {
            use rustix::fs::{statat, AtFlags, FileType};
            let stat = statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW)?;
            let kind = FileType::from_raw_mode(stat.st_mode);
            if !matches!(kind, FileType::Directory | FileType::RegularFile) {
                return Err(io::Error::other(
                    "entry is neither a regular file nor a directory",
                ));
            }
            Ok(Entry {
                id: Identity {
                    device: stat.st_dev as u64,
                    inode: stat.st_ino as u64,
                },
                directory: kind == FileType::Directory,
            })
        };
        #[cfg(windows)]
        let entry = || -> io::Result<Entry> {
            let file = windows_open(&self.path.join(name), false)?;
            let meta = file.metadata()?;
            if !meta.is_dir() && !meta.is_file() {
                return Err(io::Error::other(
                    "entry is neither a regular file nor a directory",
                ));
            }
            Ok(Entry {
                id: identity(&file)?,
                directory: meta.is_dir(),
            })
        };
        #[cfg(not(any(unix, windows)))]
        let entry = || {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "local file operations unavailable",
            ))
        };
        match entry() {
            Ok(entry) => Ok(Some(entry)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(super) fn create(&self, name: &OsStr) -> io::Result<()> {
        #[cfg(unix)]
        return rustix::fs::mkdirat(&self.file, name, rustix::fs::Mode::from_raw_mode(0o777))
            .map_err(Into::into);
        #[cfg(windows)]
        return fs::create_dir(self.path.join(name));
        #[cfg(not(any(unix, windows)))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "local file operations unavailable",
        ))
    }

    pub(super) fn rename(&self, old: &OsStr, target: &Self, new: &OsStr) -> io::Result<()> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            use rustix::fs::{renameat_with, RenameFlags};
            renameat_with(&self.file, old, &target.file, new, RenameFlags::NOREPLACE)
                .map_err(Into::into)
        }
        #[cfg(windows)]
        {
            renamore::rename_exclusive(self.path.join(old), target.path.join(new))
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "exclusive rename unavailable",
        ))
    }

    pub(super) fn sync(&self) -> io::Result<()> {
        #[cfg(unix)]
        self.file.sync_all()?;
        Ok(())
    }
}

#[cfg(unix)]
fn identity(file: &File) -> io::Result<Identity> {
    use std::os::unix::fs::MetadataExt;
    let stat = file.metadata()?;
    Ok(Identity {
        device: stat.dev(),
        inode: stat.ino(),
    })
}

#[cfg(windows)]
fn identity(file: &File) -> io::Result<Identity> {
    let info = winapi_util::file::information(file)?;
    Ok(Identity {
        device: info.volume_serial_number(),
        inode: info.file_index(),
    })
}

#[cfg(not(any(unix, windows)))]
fn identity(_: &File) -> io::Result<Identity> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "local file operations unavailable",
    ))
}

#[cfg(windows)]
fn windows_open(path: &Path, pin: bool) -> io::Result<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    // BACKUP_SEMANTICS allows directory opens. OPEN_REPARSE_POINT inspects the
    // entry itself. Keeping DELETE sharing off pins directory names.
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(if pin { 3 } else { 7 })
        .custom_flags(0x0220_0000)
        .open(path)?;
    if file.metadata()?.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("path contains a reparse point"));
    }
    Ok(file)
}

pub(super) fn sync_parent(_path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let parent = _path
            .parent()
            .ok_or_else(|| io::Error::other("path has no parent"))?;
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

/// Version 1 has no stored nonce. Bind its review to the opened journal file
/// and its exact contents, without changing it during read-only inspection.
pub(super) fn legacy_operation_id(file: &File, bytes: &[u8]) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    let id = identity(file)?;
    let mut digest = Sha256::new();
    digest.update(id.device.to_le_bytes());
    digest.update(id.inode.to_le_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        digest.update(metadata.ctime().to_le_bytes());
        digest.update(metadata.ctime_nsec().to_le_bytes());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let metadata = file.metadata()?;
        digest.update(metadata.creation_time().to_le_bytes());
        digest.update(metadata.last_write_time().to_le_bytes());
    }
    digest.update(bytes);
    Ok(format!("legacy-{:x}", digest.finalize()))
}

pub(super) fn companion_file(path: &Path, lock: bool) -> io::Result<File> {
    #[cfg(unix)]
    let file = {
        use rustix::fs::{open, Mode, OFlags};
        let common = OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        let flags = common
            | if lock {
                OFlags::WRONLY | OFlags::CREATE
            } else {
                OFlags::RDONLY
            };
        File::from(open(path, flags, Mode::RUSR | Mode::WUSR)?)
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        let file = fs::OpenOptions::new()
            .read(!lock)
            .write(lock)
            .create(lock)
            .custom_flags(0x0020_0000)
            .open(path)?;
        if file.metadata()?.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other(
                "file operation companion is a reparse point",
            ));
        }
        file
    };
    #[cfg(not(any(unix, windows)))]
    let file: File = Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "local file operations unavailable",
    ))?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(
            "file operation companion is not a regular file",
        ));
    }
    Ok(file)
}
