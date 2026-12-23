//! Open originals relative to a known directory without following links inside it.
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

/// A legacy display string may be a lossy decoding of the original path.
/// Never use that spelling to select a file on this computer.
pub(super) fn original_path(asset: &icatalog_catalog::Asset) -> crate::Result<&Path> {
    let path = Path::new(&asset.path);
    if asset.path_raw.is_some() || !path.is_absolute() {
        return Err(crate::EngineError::Unsupported(
            "The original needs an unambiguous absolute path on this computer".into(),
        ));
    }
    Ok(path)
}

pub(super) struct MediaRoot {
    pub(super) path: PathBuf,
    #[cfg(unix)]
    directory: File,
    #[cfg(windows)]
    file_id: (u64, u64),
}

#[derive(PartialEq, Eq)]
pub(super) struct MediaRootIdentity {
    path: PathBuf,
    #[cfg(any(unix, windows))]
    file_id: (u64, u64),
}

impl MediaRootIdentity {
    pub(super) fn still_at(&self, path: &Path) -> io::Result<bool> {
        let canonical = fs::canonicalize(path)?;
        if canonical != self.path {
            return Ok(false);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let current = fs::metadata(path)?;
            Ok(self.file_id == (current.dev(), current.ino()))
        }
        #[cfg(windows)]
        return Ok(self.file_id == windows_directory_id(&canonical)?);
        #[cfg(not(any(unix, windows)))]
        Ok(true)
    }
}

impl MediaRoot {
    pub(super) fn open(path: PathBuf) -> io::Result<Self> {
        #[cfg(unix)]
        let directory = {
            use rustix::fs::{open, Mode, OFlags};
            open(
                &path,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map(File::from)?
        };
        Ok(Self {
            #[cfg(windows)]
            file_id: windows_directory_id(&path)?,
            path,
            #[cfg(unix)]
            directory,
        })
    }

    pub(super) fn still_at(&self, path: &Path) -> io::Result<bool> {
        self.identity()?.still_at(path)
    }

    pub(super) fn identity(&self) -> io::Result<MediaRootIdentity> {
        #[cfg(unix)]
        let file_id = {
            use std::os::unix::fs::MetadataExt;
            let metadata = self.directory.metadata()?;
            (metadata.dev(), metadata.ino())
        };
        Ok(MediaRootIdentity {
            path: self.path.clone(),
            #[cfg(unix)]
            file_id,
            #[cfg(windows)]
            file_id: self.file_id,
        })
    }

    #[cfg(unix)]
    fn open_directory(&self, relative: &Path) -> io::Result<File> {
        use rustix::fs::{openat, Mode, OFlags};
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut directory = self.directory.try_clone()?;
        for part in relative.components() {
            let Component::Normal(name) = part else {
                return Err(io::Error::other("invalid source-relative directory"));
            };
            directory = File::from(openat(&directory, name, flags, Mode::empty())?);
        }
        Ok(directory)
    }

    pub(super) fn check_directory(&self, relative: &Path) -> io::Result<()> {
        #[cfg(unix)]
        return self.open_directory(relative).map(drop);
        #[cfg(not(unix))]
        {
            let mut path = self.path.clone();
            for part in relative.components() {
                let Component::Normal(name) = part else {
                    return Err(io::Error::other("invalid source-relative directory"));
                };
                path.push(name);
                let metadata = fs::symlink_metadata(&path)?;
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if metadata.file_attributes() & 0x400 != 0 {
                        return Err(io::Error::other("directory contains a reparse point"));
                    }
                }
                if !metadata.is_dir() {
                    return Err(io::Error::other(
                        "expected a real directory under the source root",
                    ));
                }
            }
            Ok(())
        }
    }

    #[cfg(unix)]
    pub(super) fn open_file(&self, relative: &Path) -> io::Result<File> {
        use rustix::fs::{openat, statat, AtFlags, FileType, Mode, OFlags};
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        let parent = relative
            .parent()
            .ok_or_else(|| io::Error::other("original path is empty"))?;
        let name = relative
            .file_name()
            .ok_or_else(|| io::Error::other("original filename is missing"))?;
        let directory = self.open_directory(parent)?;
        let metadata = statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(metadata.st_mode) != FileType::RegularFile {
            return Err(io::Error::other("original is not a regular file"));
        }
        Ok(File::from(openat(&directory, name, flags, Mode::empty())?))
    }

    #[cfg(not(unix))]
    pub(super) fn open_file(&self, relative: &Path) -> io::Result<File> {
        let mut path = self.path.clone();
        let mut parts = relative.components().peekable();
        while let Some(part) = parts.next() {
            let Component::Normal(name) = part else {
                return Err(io::Error::other("invalid source-relative original path"));
            };
            path.push(name);
            let metadata = fs::symlink_metadata(&path)?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    return Err(io::Error::other("original path contains a reparse point"));
                }
            }
            if metadata.file_type().is_symlink()
                || (parts.peek().is_some() && !metadata.is_dir())
                || (parts.peek().is_none() && !metadata.is_file())
            {
                return Err(io::Error::other(
                    "original path is not a regular file under the root",
                ));
            }
        }
        if !fs::canonicalize(&path)?.starts_with(&self.path) {
            return Err(io::Error::other("original is outside the source root"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(0x0020_0000)
                .open(path)?;
            use std::os::windows::fs::MetadataExt;
            if file.metadata()?.file_attributes() & 0x400 != 0 {
                return Err(io::Error::other("original path contains a reparse point"));
            }
            Ok(file)
        }
        #[cfg(not(windows))]
        File::open(path)
    }
}

#[cfg(windows)]
fn windows_directory_id(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let directory = fs::OpenOptions::new()
        .read(true)
        // BACKUP_SEMANTICS opens directories. OPEN_REPARSE_POINT inspects
        // the root itself after the caller resolves its recorded alias.
        .custom_flags(0x0220_0000)
        .open(path)?;
    let metadata = directory.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("expected a real source root directory"));
    }
    let info = winapi_util::file::information(&directory)?;
    Ok((info.volume_serial_number(), info.file_index()))
}
