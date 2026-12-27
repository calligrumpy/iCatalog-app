use crate::command::ScanProgress;
use crate::command::SyncProgress;
use crate::error::{EngineError, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// An open catalogue session.
pub struct Context {
    path: PathBuf,
    catalog: icatalog_catalog::Catalog,
    catalogue_file: Option<CatalogueFileIdentity>,
    read_only: bool,
    media_read_only: bool,
    migrations_deferred: bool,
    progress: Option<std::sync::Arc<dyn Fn(SyncProgress) + Send + Sync>>,
    scan_progress: Option<Arc<dyn Fn(ScanProgress) + Send + Sync>>,
    cancel: Option<Arc<AtomicBool>>,
}

/// Identity of a particular on-disk file, independent of its pathname and contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogueFileIdentity(u64, u64);

impl CatalogueFileIdentity {
    #[cfg(unix)]
    fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self(metadata.dev(), metadata.ino())
    }

    #[cfg(windows)]
    fn from_windows_info(info: &winapi_util::file::Information) -> Self {
        Self(info.volume_serial_number(), info.file_index())
    }

    fn at_path(path: &Path) -> std::io::Result<Self> {
        #[cfg(unix)]
        return std::fs::metadata(path).map(|metadata| Self::from_metadata(&metadata));
        #[cfg(windows)]
        return {
            if !std::fs::metadata(path)?.is_file() {
                return Err(std::io::Error::other("expected a regular catalogue file"));
            }
            Self::from_file(&File::open(path)?)
        };
        #[cfg(not(any(unix, windows)))]
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "catalogue file identity is unavailable on this platform",
        ))
    }

    fn from_file(file: &File) -> std::io::Result<Self> {
        #[cfg(unix)]
        return file
            .metadata()
            .map(|metadata| Self::from_metadata(&metadata));
        #[cfg(windows)]
        return winapi_util::file::information(file).map(|info| Self::from_windows_info(&info));
        #[cfg(not(any(unix, windows)))]
        {
            let _ = file;
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "catalogue file identity is unavailable on this platform",
            ))
        }
    }
}

impl Context {
    /// Open a session backed by an in-memory catalogue, primarily for tests.
    pub fn open_in_memory() -> Result<Self> {
        Ok(Context {
            path: PathBuf::from(":memory:"),
            catalog: icatalog_catalog::Catalog::open_in_memory()?,
            catalogue_file: None,
            read_only: false,
            media_read_only: false,
            migrations_deferred: false,
            progress: None,
            scan_progress: None,
            cancel: None,
        })
    }

    /// Prepare a destination session without opening, creating or migrating
    /// its file. Used by commands that install a verified new catalogue.
    pub fn for_destination(path: impl AsRef<Path>) -> Result<Self> {
        Ok(Context {
            path: path.as_ref().to_path_buf(),
            catalog: icatalog_catalog::Catalog::open_in_memory()?,
            catalogue_file: None,
            read_only: false,
            media_read_only: false,
            migrations_deferred: false,
            progress: None,
            scan_progress: None,
            cancel: None,
        })
    }

    /// Reject any occupied catalogue or companion name before creation.
    /// Use OS strings so the check also applies to non-UTF-8 filenames.
    pub fn require_new_destination(path: &Path) -> std::io::Result<()> {
        for suffix in [
            "",
            "-journal",
            "-wal",
            "-shm",
            ".sync-state.sqlite",
            ".sync-state.sqlite-journal",
            ".sync-state.sqlite-wal",
            ".sync-state.sqlite-shm",
            ".media-operation.json",
            ".sync.toml",
            ".sync-url",
        ] {
            let mut name = path.as_os_str().to_os_string();
            name.push(suffix);
            let path = Path::new(&name);
            match std::fs::symlink_metadata(path) {
                Ok(_) => {
                    let kind = match suffix {
                        "" => "catalogue destination",
                        ".media-operation.json" => "folder operation journal",
                        ".sync.toml" | ".sync-url" => "connection settings file",
                        s if s.starts_with(".sync-state") => "sync recovery state",
                        _ => "SQLite sidecar",
                    };
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        format!("{kind} already exists at {}. Choose a new path or use sync for an existing replica.", path.display()),
                    ));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Open (creating if absent) the catalogue at `path`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_mode(path.as_ref(), OpenMode::Create)
    }

    /// Open an existing on-disk catalogue without creating a missing file.
    pub fn open_existing(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_mode(path.as_ref(), OpenMode::Existing)
    }

    /// Reopen a current catalogue without creating or migrating a replacement.
    pub fn open_current(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_mode(path.as_ref(), OpenMode::Current)
    }

    fn open_with_mode(path: &Path, mode: OpenMode) -> Result<Self> {
        let path = path.to_path_buf();
        if mode != OpenMode::Create && !path.is_file() {
            return Err(crate::error::EngineError::BadParam(
                "catalogue must be an existing file; check its path and mounts, or run init explicitly"
                    .into(),
            ));
        }
        // Removing SQLite's create flag also covers removal between the check
        // above and opening the connection.
        let (catalog, migrations_deferred, catalogue_file) = open_catalogue(&path, mode)?;
        Ok(Context {
            path,
            catalog,
            catalogue_file,
            read_only: false,
            media_read_only: false,
            migrations_deferred,
            progress: None,
            scan_progress: None,
            cancel: None,
        })
    }

    /// Open a catalogue using SQLite read-only flags, without migrations.
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let before = CatalogueFileIdentity::at_path(&path).ok();
        let catalog = icatalog_catalog::Catalog::open_read_only(&path)?;
        let catalogue_file =
            before.filter(|id| CatalogueFileIdentity::at_path(&path).ok() == Some(*id));
        Ok(Context {
            path,
            catalog,
            catalogue_file,
            read_only: true,
            media_read_only: false,
            migrations_deferred: false,
            progress: None,
            scan_progress: None,
            cancel: None,
        })
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Prevent commands from changing originals or their directories.
    pub fn set_media_read_only(&mut self, protect: bool) {
        self.media_read_only = protect;
    }

    pub fn media_read_only(&self) -> bool {
        self.media_read_only
    }

    /// A pending media operation requires explicit inspection and recovery.
    pub fn media_operation_pending(&self) -> Result<bool> {
        crate::commands::media_operation::pending(self)
    }

    /// Block operations that would replace the catalogue while paths are pending.
    pub fn require_no_pending_media_operation(&self) -> Result<()> {
        if self.media_operation_pending()? {
            return Err(crate::commands::media_operation::recovery_required());
        }
        Ok(())
    }

    /// Called inside the command transaction after reading the catalogue.
    /// Keep one companion connection for a whole batch of annotation edits.
    pub(crate) fn pending_conflicts(
        &self,
        catalogue_id: &str,
    ) -> Result<Option<icatalog_catalog::sync_state::SyncStateDb>> {
        use icatalog_catalog::sync_state::{companion_path, SyncStateDb};
        if self.path == Path::new(":memory:") || !self.catalog.is_replica()? {
            return Ok(None);
        }
        self.verify_open_catalogue_path()?;
        match std::fs::symlink_metadata(companion_path(&self.path)?) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        let state = SyncStateDb::open(&self.path, catalogue_id, false)?;
        match state.recovery_phase()?.as_deref() {
            Some("snapshot_ready") => Err(EngineError::Unsupported(
                "recover the interrupted sync snapshot before editing".into(),
            )),
            Some("conflicts" | "applying" | "retry") => Ok(Some(state)),
            _ => Ok(None),
        }
    }

    pub(crate) fn require_no_pending_sync_snapshot(&self, catalogue_id: &str) -> Result<()> {
        use icatalog_catalog::sync_state::{companion_path, SyncStateDb};
        match std::fs::symlink_metadata(companion_path(&self.path)?) {
            Ok(_)
                if SyncStateDb::open(&self.path, catalogue_id, false)?
                    .snapshot_recovery_pending()? =>
            {
                Err(EngineError::Unsupported(
                    "recover the interrupted sync snapshot before managing files".into(),
                ))
            }
            Ok(_) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// The main file is held read-only until an interrupted sync snapshot has
    /// been verified, or unreadable recovery state has been repaired. Unlike an
    /// explicitly opened backup, this session still permits recovery commands.
    pub fn migrations_deferred(&self) -> bool {
        self.migrations_deferred
    }

    /// Restore the normal catalogue connection only after the sync journal no
    /// longer needs the pre-migration bytes for digest/generation verification.
    pub fn resume_after_sync_recovery(&mut self) -> Result<()> {
        let (catalog, deferred, catalogue_file) = open_catalogue(&self.path, OpenMode::Existing)?;
        self.catalog = catalog;
        self.catalogue_file = catalogue_file;
        self.migrations_deferred = deferred;
        if deferred {
            return Err(EngineError::Unsupported(
                "sync recovery is pending; inspect sync-resolve list and recover before editing"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Install a task-local progress callback. No callback is retained by default.
    pub fn set_progress_sink(
        &mut self,
        sink: Option<std::sync::Arc<dyn Fn(SyncProgress) + Send + Sync>>,
    ) {
        self.progress = sink;
    }

    /// Install a bounded, task-local scan progress callback.
    pub fn set_scan_progress_sink(
        &mut self,
        sink: Option<Arc<dyn Fn(ScanProgress) + Send + Sync>>,
    ) {
        self.scan_progress = sink;
    }

    pub fn report_scan_progress(&self, progress: ScanProgress) {
        if let Some(sink) = &self.scan_progress {
            sink(progress);
        }
    }

    /// Cooperative cancellation for local scans and description generation.
    pub fn set_cancel_flag(&mut self, flag: Option<Arc<AtomicBool>>) {
        self.cancel = flag;
    }

    pub fn check_cancelled(&self) -> Result<()> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            Err(EngineError::Cancelled)
        } else {
            Ok(())
        }
    }

    pub fn report_progress(&self, progress: SyncProgress) {
        if let Some(sink) = &self.progress {
            sink(progress);
        }
    }

    /// Durable per-catalogue sync-required latch, kept outside the replaceable catalogue.
    pub fn sync_required(&self) -> Result<bool> {
        let Some(path) = self.sync_state_path() else {
            return Ok(false);
        };
        if !path.is_file() {
            return Ok(self.migrations_deferred);
        }
        let row = self
            .catalog
            .catalogue()?
            .ok_or_else(|| EngineError::Unsupported("catalogue is not initialised".into()))?;
        let state = icatalog_catalog::sync_state::SyncStateDb::open(&self.path, &row.id, false)?;
        let recovery_pending = state.snapshot_recovery_pending()?;
        Ok(state.required()? || recovery_pending || self.migrations_deferred)
    }

    /// Set or clear the durable sync-required latch. It is independent of a backup/snapshot replacement.
    pub fn set_sync_required(&self, required: bool) -> Result<()> {
        let row = self
            .catalog
            .catalogue()?
            .ok_or_else(|| EngineError::Unsupported("catalogue is not initialised".into()))?;
        icatalog_catalog::sync_state::SyncStateDb::open(&self.path, &row.id, true)?
            .set_required(required)?;
        Ok(())
    }

    /// Companion SQLite state path shared by sync and recovery workflows.
    pub fn sync_state_path(&self) -> Option<PathBuf> {
        if self.path == Path::new(":memory:") {
            return None;
        }
        icatalog_catalog::sync_state::companion_path(&self.path).ok()
    }

    /// Catalogue file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Shared access to the catalogue.
    pub fn catalog(&self) -> &icatalog_catalog::Catalog {
        &self.catalog
    }

    /// Mutable access to the catalogue.
    pub fn catalog_mut(&mut self) -> &mut icatalog_catalog::Catalog {
        &mut self.catalog
    }

    /// Require a regular pathname before replacing this catalogue file.
    /// Replacing a linked pathname would detach the new replica from its aliases.
    pub fn ensure_replaceable_path(&self) -> Result<()> {
        self.catalogue_file_identity().map(|_| ())
    }

    /// Identity captured when this connection opened, independent of subsequent
    /// path replacements. Compare with a worker's connection before dispatch.
    pub fn opened_catalogue_identity(&self) -> Option<CatalogueFileIdentity> {
        self.catalogue_file
    }

    /// Bind a reviewed command to this open file without imposing sync's
    /// separate restrictions on aliases. A renamed file can keep its identity.
    pub(crate) fn reviewed_file_id(&self) -> Result<[u8; 16]> {
        let mut bytes = [0; 16];
        if self.path != Path::new(":memory:") {
            let current = self.verify_catalogue_identity()?;
            bytes[..8].copy_from_slice(&current.0.to_le_bytes());
            bytes[8..].copy_from_slice(&current.1.to_le_bytes());
        }
        Ok(bytes)
    }

    /// Compare the live pathname with this connection without imposing
    /// the stricter link rules for replacing a replica.
    pub fn verify_catalogue_identity(&self) -> Result<CatalogueFileIdentity> {
        let current = CatalogueFileIdentity::at_path(&self.path)?;
        if self.catalogue_file != Some(current) {
            return Err(EngineError::Unsupported(
                "catalogue file changed. Reopen it and review the source again.".into(),
            ));
        }
        Ok(current)
    }

    /// Inspect the replaceable file currently found at the catalogue path.
    pub fn catalogue_file_identity(&self) -> Result<CatalogueFileIdentity> {
        let metadata = std::fs::symlink_metadata(&self.path)?;
        let kind = metadata.file_type();
        if kind.is_symlink() {
            return Err(EngineError::Unsupported(
                "sync cannot replace a catalogue symlink; open its real file path".into(),
            ));
        }
        if !kind.is_file() {
            return Err(EngineError::Unsupported(
                "sync requires a regular catalogue file".into(),
            ));
        }
        #[cfg(unix)]
        return {
            use std::os::unix::fs::MetadataExt;
            if metadata.nlink() > 1 {
                return Err(EngineError::Unsupported(
                    "sync cannot replace a catalogue with hard links; use a separate copy".into(),
                ));
            }
            Ok(CatalogueFileIdentity::from_metadata(&metadata))
        };
        #[cfg(windows)]
        return {
            let file = self.open_catalogue_file()?;
            let info = winapi_util::file::information(&file)?;
            if info.number_of_links() > 1 {
                return Err(EngineError::Unsupported(
                    "sync cannot replace a catalogue with hard links; use a separate copy".into(),
                ));
            }
            Ok(CatalogueFileIdentity::from_windows_info(&info))
        };
        #[cfg(not(any(unix, windows)))]
        Err(EngineError::Unsupported(
            "catalogue file identity is unavailable on this platform".into(),
        ))
    }

    /// In-place writes follow the original path even when it is an alias.
    #[cfg(any(test, all(feature = "descriptions", not(target_arch = "wasm32"))))]
    pub(crate) fn verify_in_place_catalogue(&self) -> Result<()> {
        if self.path == Path::new(":memory:") && self.catalogue_file.is_none() {
            return Ok(());
        }
        if self.catalogue_file != Some(CatalogueFileIdentity::at_path(&self.path)?) {
            return Err(EngineError::Unsupported(
                "catalogue file changed during generation; reopen the intended catalogue".into(),
            ));
        }
        Ok(())
    }

    /// Ensure the pathname still identifies the file associated with this SQLite connection.
    pub fn verify_open_catalogue_path(&self) -> Result<()> {
        let expected = self.catalogue_file.ok_or_else(catalogue_path_changed)?;
        self.verify_catalogue_file_at_path(expected)
    }

    fn verify_catalogue_file_at_path(&self, expected: CatalogueFileIdentity) -> Result<()> {
        match self.catalogue_file_identity() {
            Ok(actual) if actual == expected => Ok(()),
            Err(EngineError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(catalogue_path_changed())
            }
            Err(error) => Err(error),
            Ok(_) => Err(catalogue_path_changed()),
        }
    }

    /// Bind a recovery reservation to the current pathname only if its file identity survives opening.
    pub fn adopt_catalogue_reservation(
        &mut self,
        catalogue: icatalog_catalog::Catalog,
        expected: CatalogueFileIdentity,
    ) -> Result<()> {
        self.verify_catalogue_file_at_path(expected)?;
        self.catalog = catalogue;
        self.catalogue_file = Some(expected);
        Ok(())
    }

    fn open_catalogue_file(&self) -> Result<File> {
        #[cfg(unix)]
        let file = {
            use rustix::fs::{open, Mode, OFlags};
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            File::from(open(&self.path, flags, Mode::empty()).map_err(std::io::Error::from)?)
        };
        #[cfg(windows)]
        let file = {
            use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
            let file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(0x0020_0000) // FILE_FLAG_OPEN_REPARSE_POINT
                .open(&self.path)?;
            if file.metadata()?.file_attributes() & 0x400 != 0 {
                return Err(catalogue_path_changed());
            }
            file
        };
        #[cfg(not(any(unix, windows)))]
        let file = File::open(&self.path)?;
        if !file.metadata()?.is_file() {
            return Err(catalogue_path_changed());
        }
        Ok(file)
    }

    /// Open the verified catalogue for its private pre-replacement backup.
    /// Keep this handle open until the SQLite reservation is released on Unix.
    pub fn open_catalogue_backup_source(&self) -> Result<File> {
        self.verify_open_catalogue_path()?;
        let file = self.open_catalogue_file()?;
        if Some(CatalogueFileIdentity::from_file(&file)?) != self.catalogue_file {
            return Err(catalogue_path_changed());
        }
        Ok(file)
    }

    /// Replace the on-disk catalogue with `temp` (a verified catalogue file on
    /// the same filesystem), closing the connection so the rename is atomic,
    /// then reopen it. On failure the existing file is left in place and the
    /// connection is reopened. Used by the sync client's download-and-swap.
    pub fn replace_catalogue_file(&mut self, temp: &Path) -> Result<()> {
        self.verify_open_catalogue_path()?;
        // Keep file operations out of the gap between closing SQLite's writer
        // reservation and publishing the replacement.
        let _media_lock = crate::commands::media_operation::lock(self)?;
        self.require_no_pending_media_operation()?;
        self.verify_open_catalogue_path()?;
        #[cfg(unix)]
        {
            use rustix::fs::{open, Mode, OFlags};
            use std::os::unix::fs::{fchown, MetadataExt, PermissionsExt};
            let original = std::fs::metadata(&self.path)?;
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            let staged = std::fs::File::from(
                open(temp, flags, Mode::empty()).map_err(std::io::Error::from)?,
            );
            let staged_metadata = staged.metadata()?;
            if !staged_metadata.is_file() || staged_metadata.nlink() != 1 {
                return Err(EngineError::Unsupported(
                    "replacement snapshot must be a regular file with a single link".into(),
                ));
            }
            let uid = (original.uid() != staged_metadata.uid()).then_some(original.uid());
            let gid = (original.gid() != staged_metadata.gid()).then_some(original.gid());
            if uid.is_some() || gid.is_some() {
                fchown(&staged, uid, gid).map_err(|error| {
                    EngineError::Unsupported(format!(
                        "cannot preserve catalogue ownership during replacement: {error}"
                    ))
                })?;
            }
            let mode = original.permissions().mode() & 0o777;
            staged.set_permissions(std::fs::Permissions::from_mode(mode))?;
            staged.sync_all()?;
        }
        let placeholder = icatalog_catalog::Catalog::open_in_memory()?;
        self.verify_open_catalogue_path()?;
        let old = std::mem::replace(&mut self.catalog, placeholder);
        drop(old);
        let result = self
            .verify_open_catalogue_path()
            .and_then(|()| std::fs::rename(temp, &self.path).map_err(EngineError::from));
        if result.is_err() && self.verify_open_catalogue_path().is_err() {
            self.catalogue_file = None;
            return Err(EngineError::Unsupported(
                "the local catalogue path changed after the database connection closed; reopen the intended catalogue before syncing".into(),
            ));
        }
        let (catalog, deferred, catalogue_file) = open_catalogue(&self.path, OpenMode::Existing)?;
        self.catalog = catalog;
        self.catalogue_file = catalogue_file;
        self.migrations_deferred = deferred;
        result
    }
}

fn catalogue_path_changed() -> EngineError {
    EngineError::Unsupported(
        "the local catalogue file changed at this path; reopen the intended catalogue before syncing"
            .into(),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenMode {
    Create,
    Existing,
    Current,
}

fn open_catalogue(
    path: &Path,
    mode: OpenMode,
) -> Result<(
    icatalog_catalog::Catalog,
    bool,
    Option<CatalogueFileIdentity>,
)> {
    let before = CatalogueFileIdentity::at_path(path);
    if mode == OpenMode::Create
        && path != Path::new(":memory:")
        && matches!(&before, Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        Context::require_new_destination(path)?;
    }
    let (catalogue, deferred) = open_catalogue_contents(path, mode)?;
    let after = CatalogueFileIdentity::at_path(path).ok();
    let identity = match before {
        Ok(before) => after.filter(|after| *after == before),
        Err(error) if mode == OpenMode::Create && error.kind() == std::io::ErrorKind::NotFound => {
            after
        }
        Err(_) => None,
    };
    Ok((catalogue, deferred, identity))
}

/// Let SQLite recover interrupted transactions before inspecting sync state.
/// If the companion cannot be inspected, defer migration and let sync-check /
/// sync-resolve report the original error. This also preserves existing desktop
/// behavior: a damaged companion permits browsing but never enables edits.
fn open_catalogue_contents(
    path: &Path,
    mode: OpenMode,
) -> Result<(icatalog_catalog::Catalog, bool)> {
    let companion = icatalog_catalog::sync_state::companion_path(path)?;
    let companion_exists = match std::fs::symlink_metadata(&companion) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    if companion_exists {
        let row = icatalog_catalog::Catalog::inspect_for_recovery(path)?;
        let pending =
            icatalog_catalog::sync_state::SyncStateDb::inspect_for_recovery(path, &row.id);
        if !matches!(pending, Ok(false)) {
            return Ok((icatalog_catalog::Catalog::open_read_only(path)?, true));
        }
    }
    let catalog = match mode {
        OpenMode::Create => icatalog_catalog::Catalog::open(path)?,
        OpenMode::Existing => icatalog_catalog::Catalog::open_existing(path)?,
        OpenMode::Current => icatalog_catalog::Catalog::open_current(path)?,
    };
    Ok((catalog, false))
}

/// Process policy shared by CLI and desktop. A malformed value fails closed.
pub fn media_protection_from_env() -> Result<bool> {
    match std::env::var("ICATALOG_READ_ONLY_MEDIA") {
        Ok(value) if value == "true" => Ok(true),
        Ok(value) if value == "false" => Ok(false),
        Err(std::env::VarError::NotPresent) => Ok(false),
        _ => Err(EngineError::BadParam(
            "ICATALOG_READ_ONLY_MEDIA must be true or false".into(),
        )),
    }
}
