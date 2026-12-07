//! Open originals relative to a known directory without following links inside it.
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

pub(super) struct MediaRoot {
    pub(super) path: PathBuf,
    #[cfg(unix)]
    directory: File,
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
            path,
            #[cfg(unix)]
            directory,
        })
    }

    pub(super) fn still_at(&self, path: &Path) -> io::Result<bool> {
        if fs::canonicalize(path)? != self.path {
            return Ok(false);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let original = self.directory.metadata()?;
            let current = fs::metadata(path)?;
            Ok((original.dev(), original.ino()) == (current.dev(), current.ino()))
        }
        #[cfg(not(unix))]
        Ok(true)
    }

    #[cfg(unix)]
    pub(super) fn open_file(&self, relative: &Path) -> io::Result<File> {
        use rustix::fs::{openat, statat, AtFlags, FileType, Mode, OFlags};
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        let mut current = None;
        let mut parts = relative.components().peekable();
        while let Some(part) = parts.next() {
            let dir = current.as_ref().unwrap_or(&self.directory);
            if parts.peek().is_some() {
                current = Some(File::from(openat(
                    dir,
                    part.as_os_str(),
                    flags | OFlags::DIRECTORY,
                    Mode::empty(),
                )?));
                continue;
            }
            let name = part.as_os_str();
            let metadata = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
            if FileType::from_raw_mode(metadata.st_mode) != FileType::RegularFile {
                return Err(io::Error::other("original is not a regular file"));
            }
            return Ok(File::from(openat(dir, name, flags, Mode::empty())?));
        }
        Err(io::Error::other("original path is empty"))
    }

    #[cfg(not(unix))]
    pub(super) fn open_file(&self, relative: &Path) -> io::Result<File> {
        let mut path = self.path.clone();
        let mut parts = relative.components().peekable();
        while let Some(part) = parts.next() {
            path.push(part.as_os_str());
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
