//! Read-only XMP companions. Always open relative to the original's vetted root.
use super::{read_source, Context, Ingested, MediaRoot, Result, XmpData};
use icatalog_media::{parse_xmp_sidecar, MAX_XMP_SIDECAR_BYTES};
use std::io::ErrorKind;
use std::path::Path;

const SUFFIXES: [&str; 8] = ["xmp", "XMP", "Xmp", "xMp", "xmP", "XMp", "XmP", "xMP"];

/// Limit probes to suffixes seen during discovery. A single-asset Refresh
/// tries every spelling directly without listing siblings.
#[derive(Clone, Copy, Default)]
pub(in crate::commands) struct Extensions([bool; SUFFIXES.len()]);

impl Extensions {
    pub(super) const ALL: Self = Self([true; SUFFIXES.len()]);

    pub(super) fn observe(&mut self, name: &Path) -> bool {
        let Some(ext) = name.extension() else {
            return false;
        };
        for (seen, suffix) in self.0.iter_mut().zip(SUFFIXES) {
            if ext == suffix {
                *seen = true;
                return true;
            }
        }
        false
    }
}

pub(super) struct Source<'a> {
    pub root: &'a MediaRoot,
    pub relative: &'a Path,
    pub extensions: Extensions,
}

#[derive(Default)]
pub(super) struct Captured {
    pub errors: u64,
    changed: bool,
    data: Option<XmpData>,
}

impl Captured {
    pub fn outcome(self) -> Ingested {
        let errors = self.errors;
        if self.changed {
            Ingested::Changed { errors }
        } else {
            Ingested::Unchanged { errors }
        }
    }

    pub fn seed(self, embedded: Option<XmpData>) -> Option<XmpData> {
        let Some(mut fields) = self.data else {
            return embedded;
        };
        if let Some(fallback) = embedded {
            fields.rating = fields.rating.or(fallback.rating);
            fields.label = fields.label.or(fallback.label);
            fields.description = fields.description.or(fallback.description);
            if fields.keywords.is_empty() {
                fields.keywords = fallback.keywords;
            }
        }
        Some(fields)
    }
}

impl Source<'_> {
    // Prefer the file-specific companion over one shared by a RAW+JPEG pair.
    // Only a missing candidate permits falling through to a lower priority.
    fn read(&self) -> std::result::Result<Option<(Vec<u8>, XmpData)>, ()> {
        for append in [true, false] {
            for (seen, suffix) in self.extensions.0.into_iter().zip(SUFFIXES) {
                if !seen {
                    continue;
                }
                let path = if append {
                    self.relative.with_added_extension(suffix)
                } else {
                    self.relative.with_extension(suffix)
                };
                let file = match self.root.open_file(&path) {
                    Ok(file) => file,
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    // Adding another extension can exceed the filesystem's
                    // component limit even though the stem companion fits.
                    #[cfg(unix)]
                    Err(e)
                        if append
                            && e.raw_os_error()
                                == Some(rustix::io::Errno::NAMETOOLONG.raw_os_error()) =>
                    {
                        continue
                    }
                    #[cfg(windows)]
                    Err(e) if append && e.raw_os_error() == Some(206) => continue, // ERROR_FILENAME_EXCED_RANGE
                    Err(_) => return Err(()),
                };
                let md = file.metadata().map_err(|_| ())?;
                if !md.is_file() {
                    return Err(());
                }
                let bytes =
                    read_source(file, md.len(), MAX_XMP_SIDECAR_BYTES as u64).map_err(|_| ())?;
                let fields = parse_xmp_sidecar(&bytes).map_err(|_| ())?;
                return Ok(Some((bytes, fields)));
            }
        }
        // A missing ancestor also yields NotFound. Preserve the last packet
        // when the original's directory disappeared while hashing the file.
        let parent = self.relative.parent().ok_or(())?;
        self.root.check_directory(parent).map_err(|_| ())?;
        Ok(None)
    }

    pub fn capture(&self, ctx: &Context, id: i64) -> Result<Captured> {
        ctx.check_cancelled()?;
        let packet = match self.read() {
            Ok(packet) => packet,
            // An unreadable or incomplete replacement keeps the last good packet.
            Err(()) => {
                return Ok(Captured {
                    errors: 1,
                    ..Captured::default()
                })
            }
        };
        let changed = ctx.catalog().set_metadata_packet(
            id,
            "xmp_sidecar",
            packet.as_ref().map(|(bytes, _)| bytes.as_slice()),
        )?;
        Ok(Captured {
            changed,
            data: packet.map(|(_, fields)| fields),
            errors: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_parent_is_not_a_sidecar_removal() {
        let dir = tempfile::tempdir().unwrap();
        let root = MediaRoot::open(dir.path().canonicalize().unwrap()).unwrap();
        let parent = dir.path().join("roll");
        std::fs::create_dir(&parent).unwrap();
        let source = Source {
            root: &root,
            relative: Path::new("roll/photo.jpg"),
            extensions: Extensions::ALL,
        };
        assert!(source.read().unwrap().is_none());
        std::fs::rename(&parent, dir.path().join("moved")).unwrap();
        assert!(source.read().is_err());
    }
}
