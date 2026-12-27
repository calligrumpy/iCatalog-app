//! SQLite catalogue schema and migrations for iCatalog.

use std::fmt;
use std::path::Path;

use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OpenFlags};

mod annotation;
pub use annotation::AnnotationSelection;
mod category;
pub use category::{category_name, CATEGORY_NAMES, MAX_LABEL};
mod description;
mod embedding;
pub use description::Description;
pub use embedding::EMBEDDING_DIMENSIONS;
mod folder;
mod metadata;
mod model;
mod preview;
mod query;
mod replication;
mod smart;
mod smart_expr;
mod smart_storage;
mod source;
pub mod sync_state;

pub use model::{
    device_of, Annotation, AssetMeta, Collection, Folder, Keyword, MetadataRaw, Source, Thumbnail,
};
pub use preview::{valid_hash as valid_preview_hash, Preview, MAX_PREVIEW_BYTES};
pub use query::{AssetPage, AssetQuery, CatalogStats};
pub use replication::{AnnotationState, CollectionState};
pub use replication::{MAX_SYNC_BYTES, MAX_SYNC_ROWS};
pub use smart::{SmartExpr, SmartPredicate, SmartRules};

/// Shared user-facing product name; executable, crate and file names stay lowercase.
pub const APP_NAME: &str = "iCatalog";

/// Catalogue IDs must round-trip through sync's line response and HTTP header.
pub const MAX_CATALOGUE_ID_BYTES: usize = 1024;

pub fn valid_catalogue_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_CATALOGUE_ID_BYTES
        && id.trim() == id
        && id.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
}

const MIGRATIONS: &[&str] = &[
    include_str!("v1.sql"),
    include_str!("v2.sql"),
    include_str!("v3.sql"),
    include_str!("v4.sql"),
    include_str!("v5.sql"),
    include_str!("v6.sql"),
    include_str!("v7.sql"),
    include_str!("v8.sql"),
    include_str!("v9.sql"),
    include_str!("v10.sql"),
    include_str!("v11.sql"),
    include_str!("v12.sql"),
    include_str!("v13.sql"),
];

/// Errors from opening, migrating or querying a catalogue.
#[derive(Debug)]
pub enum CatalogError {
    /// Underlying SQLite failure.
    Sqlite(rusqlite::Error),
    /// The file is SQLite, but does not contain an initialized iCatalog schema.
    NotCatalogue,
    /// The catalogue was written by a newer iCatalog.
    NewerSchema { found: i64, supported: i64 },
    /// A recorded version is not a valid value.
    InvalidVersion(i64),
    /// A query exceeds a supported input bound.
    InvalidQuery(&'static str),
    /// A stored preview exceeds the supported size bound.
    CorruptPreview,
    /// A catalogue ID cannot be represented safely by sync.
    InvalidCatalogueId,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CatalogError::Sqlite(e) => write!(f, "sqlite error: {e}"),
            CatalogError::NotCatalogue => write!(f, "not an initialized {APP_NAME} catalogue"),
            CatalogError::NewerSchema { found, supported } => write!(
                f,
                "catalogue schema version {found} is newer than supported version {supported}; update {APP_NAME}"
            ),
            CatalogError::InvalidVersion(v) => write!(f, "invalid schema version {v}"),
            CatalogError::InvalidQuery(message) => write!(f, "invalid query: {message}"),
            CatalogError::CorruptPreview => write!(f, "stored preview exceeds 16 MiB"),
            CatalogError::InvalidCatalogueId => write!(f, "invalid catalogue id: use 1-1024 printable ASCII bytes without leading or trailing spaces"),
        }
    }
}

impl std::error::Error for CatalogError {}

impl From<rusqlite::Error> for CatalogError {
    fn from(e: rusqlite::Error) -> Self {
        CatalogError::Sqlite(e)
    }
}

pub type Result<T> = std::result::Result<T, CatalogError>;

/// A row of the `catalogue` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogueRow {
    pub id: String,
    pub generation: i64,
    pub created_utc: String,
}

/// A row of the `asset` table.
#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub id: i64,
    /// Stable id assigned by the caller at first import; never generated here.
    pub uid: String,
    pub folder_id: Option<i64>,
    /// Normalised POSIX path, for queries.
    pub path: String,
    /// Original legacy path bytes, for provenance.
    pub path_raw: Option<Vec<u8>>,
    pub name: String,
    pub name_raw: Option<Vec<u8>>,
    pub format: Option<String>,
    pub file_size: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub color_space: Option<i64>,
    /// File modification time, epoch seconds.
    pub mtime: Option<i64>,
    pub content_hash: Option<String>,
    /// True when the last rescan did not find the file on disk.
    pub missing: bool,
}

/// An open catalogue.
pub struct Catalog {
    conn: Connection,
}

pub(crate) fn asset_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Asset> {
    Ok(Asset {
        id: r.get(0)?,
        uid: r.get(1)?,
        folder_id: r.get(2)?,
        path: r.get(3)?,
        path_raw: r.get(4)?,
        name: r.get(5)?,
        name_raw: r.get(6)?,
        format: r.get(7)?,
        file_size: r.get(8)?,
        width: r.get(9)?,
        height: r.get(10)?,
        color_space: r.get(11)?,
        mtime: r.get(12)?,
        content_hash: r.get(13)?,
        missing: r.get::<_, i64>(14)? != 0,
    })
}

fn latest_version() -> i64 {
    i64::try_from(MIGRATIONS.len()).unwrap_or(i64::MAX)
}

/// Check existing files without changing their schema. A SQLite header or a
/// filename alone does not identify an iCatalog catalogue.
fn validate_existing(conn: &Connection, allow_uninitialized: bool) -> Result<()> {
    for sql in [
        "SELECT id, generation, created_utc, schema_version FROM catalogue LIMIT 0",
        "SELECT version, applied_utc FROM schema_migrations LIMIT 0",
        "SELECT id, parent_id, name FROM folder LIMIT 0",
        "SELECT id, uid, path, name FROM asset LIMIT 0",
        "SELECT asset_id, size_class, bytes FROM thumbnail LIMIT 0",
        "SELECT asset_id, scheme, key, seq, value FROM metadata_raw LIMIT 0",
        "SELECT asset_id, captured_local FROM asset_meta LIMIT 0",
        "SELECT id, name FROM collection LIMIT 0",
        "SELECT collection_id, asset_id FROM collection_asset LIMIT 0",
    ] {
        conn.prepare(sql).map_err(|_| CatalogError::NotCatalogue)?;
    }
    let mut rows = conn
        .prepare("SELECT id, generation, created_utc, schema_version FROM catalogue LIMIT 2")
        .map_err(|_| CatalogError::NotCatalogue)?;
    let mut rows = rows.query([]).map_err(|_| CatalogError::NotCatalogue)?;
    let row = rows.next().map_err(|_| CatalogError::NotCatalogue)?;
    if row.is_none() && !allow_uninitialized {
        return Err(CatalogError::NotCatalogue);
    }
    if let Some(row) = row {
        let _: String = row.get(0).map_err(|_| CatalogError::NotCatalogue)?;
        let _: i64 = row.get(1).map_err(|_| CatalogError::NotCatalogue)?;
        let _: String = row.get(2).map_err(|_| CatalogError::NotCatalogue)?;
        let _: i64 = row.get(3).map_err(|_| CatalogError::NotCatalogue)?;
    }
    if rows
        .next()
        .map_err(|_| CatalogError::NotCatalogue)?
        .is_some()
    {
        return Err(CatalogError::NotCatalogue);
    }
    let (count, min_version, max_version): (i64, Option<i64>, Option<i64>) = conn
        .query_row(
            "SELECT COUNT(*), MIN(version), MAX(version) FROM schema_migrations",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| CatalogError::NotCatalogue)?;
    let Some(version) = max_version else {
        return Err(CatalogError::NotCatalogue);
    };
    if version < 0 {
        return Err(CatalogError::InvalidVersion(version));
    }
    if min_version != Some(1) || count != version {
        return Err(CatalogError::NotCatalogue);
    }
    if version > latest_version() {
        return Err(CatalogError::NewerSchema {
            found: version,
            supported: latest_version(),
        });
    }
    Ok(())
}

fn compact_legacy_uid(uid: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("legacy-long:{:x}", Sha256::digest(uid.as_bytes()))
}

fn migrate(conn: &mut Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
           version INTEGER PRIMARY KEY,
           applied_utc TEXT NOT NULL
         );",
    )?;
    let current: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?;
    let latest = latest_version();
    if current < 0 {
        return Err(CatalogError::InvalidVersion(current));
    }
    if current > latest {
        return Err(CatalogError::NewerSchema {
            found: current,
            supported: latest,
        });
    }
    let skip = usize::try_from(current).map_err(|_| CatalogError::InvalidVersion(current))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(skip) {
        let version = i64::try_from(i + 1).map_err(|_| CatalogError::InvalidVersion(-1))?;
        let tx = conn.transaction()?;
        if version == 12 {
            tx.create_scalar_function(
                "icatalog_compact_legacy_uid",
                1,
                FunctionFlags::SQLITE_UTF8
                    | FunctionFlags::SQLITE_DETERMINISTIC
                    | FunctionFlags::SQLITE_DIRECTONLY,
                |ctx| Ok(compact_legacy_uid(&ctx.get::<String>(0)?)),
            )?;
        }
        tx.execute_batch(sql)?;
        if version == 12 {
            tx.remove_function("icatalog_compact_legacy_uid", 1)?;
        }
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_utc) VALUES (?1, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
            params![version],
        )?;
        tx.commit()?;
    }
    Ok(())
}

/// SQLite may parse a leading `file:` as a URI even without SQLITE_OPEN_URI
/// when its global URI option is enabled. An explicit relative prefix keeps
/// the exact filesystem name while preventing URI interpretation.
fn sqlite_literal_path(path: &Path) -> std::path::PathBuf {
    if path.as_os_str().as_encoded_bytes().starts_with(b"file:") {
        Path::new(".").join(path)
    } else {
        path.to_path_buf()
    }
}

fn register_text_search(conn: &Connection) -> Result<()> {
    smart_storage::register(conn)?;
    description::register(conn)?;
    use caseless::default_case_fold_str;

    conn.create_scalar_function(
        "icatalog_format_matches",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            Ok(match (ctx.get_raw(0).as_str(), ctx.get_raw(1).as_str()) {
                (Ok(asset), Ok(rule)) => smart::format_matches(asset, rule),
                _ => false,
            })
        },
    )?;
    conn.create_scalar_function(
        "icatalog_contains_ci",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let haystack: Option<String> = ctx.get(0)?;
            let needle: Option<String> = ctx.get(1)?;
            Ok(match (haystack, needle) {
                (Some(haystack), Some(needle)) => {
                    default_case_fold_str(&haystack).contains(&default_case_fold_str(&needle))
                }
                _ => false,
            })
        },
    )?;
    conn.create_scalar_function(
        "icatalog_name_eq",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let left: String = ctx.get(0)?;
            let right: String = ctx.get(1)?;
            Ok(caseless::canonical_caseless_match_str(&left, &right))
        },
    )?;
    Ok(())
}

impl Catalog {
    /// Adopt an existing, initialized catalogue connection without migrations.
    /// An existing transaction (including its writer reservation) is preserved.
    /// Callers with an active transaction must enable foreign keys before BEGIN.
    /// This is used to transfer a verified recovery reservation into its Context.
    pub fn from_existing_connection(conn: Connection) -> Result<Self> {
        validate_existing(&conn, false)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let foreign_keys: bool = conn.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
        if !foreign_keys {
            return Err(CatalogError::InvalidQuery(
                "enable foreign keys before reserving a catalogue connection",
            ));
        }
        register_text_search(&conn)?;
        smart_storage::legacy_read_view(&conn)?;
        Ok(Catalog { conn })
    }

    fn from_conn(mut conn: Connection, existing: bool) -> Result<Self> {
        if existing {
            validate_existing(&conn, false)?;
        }
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        register_text_search(&conn)?;
        migrate(&mut conn)?;
        Ok(Catalog { conn })
    }

    /// Create a literal catalogue file if absent; validate existing files before
    /// applying pending migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if path.as_os_str().is_empty() || path == Path::new(":memory:") {
            return Err(rusqlite::Error::InvalidPath(path.to_path_buf()).into());
        }
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(file) => {
                drop(file);
                let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
                Self::from_conn(
                    Connection::open_with_flags(sqlite_literal_path(path), flags)?,
                    false,
                )
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let conn = Connection::open_with_flags(
                    sqlite_literal_path(path),
                    OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )?;
                validate_existing(&conn, true)?;
                Self::from_conn(conn, false)
            }
            Err(_) => {
                // Let SQLite report its native path/access error to callers.
                Self::from_conn(
                    Connection::open_with_flags(
                        sqlite_literal_path(path),
                        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                    )?,
                    true,
                )
            }
        }
    }

    /// Open an existing catalogue without SQLite's create flag, applying pending
    /// migrations. Refuse special in-memory/temporary paths and treat filenames
    /// literally rather than interpreting SQLite URI parameters.
    pub fn open_existing(path: impl AsRef<Path>) -> Result<Self> {
        Self::from_conn(Self::existing_writer(path.as_ref())?, true)
    }

    /// Read the identity before deciding whether sync recovery permits migration.
    /// The existing writer lets SQLite roll back an interrupted transaction on
    /// first read. Never create, initialise or migrate the file in this probe.
    pub fn inspect_for_recovery(path: &Path) -> Result<CatalogueRow> {
        let catalog = Self::from_existing_connection(Self::existing_writer(path)?)?;
        catalog.catalogue()?.ok_or(CatalogError::NotCatalogue)
    }

    /// Open a second writer for an already migrated catalogue. A background
    /// command must never upgrade another file that appeared at the same path.
    pub fn open_current(path: impl AsRef<Path>) -> Result<Self> {
        let catalog = Self::from_existing_connection(Self::existing_writer(path.as_ref())?)?;
        if catalog.schema_version()? != latest_version() {
            return Err(CatalogError::InvalidQuery(
                "catalogue schema changed, reopen the intended catalogue",
            ));
        }
        Ok(catalog)
    }

    fn existing_writer(path: &Path) -> Result<Connection> {
        if path == Path::new(":memory:") || !path.is_file() {
            return Err(rusqlite::Error::InvalidPath(path.to_path_buf()).into());
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        Ok(Connection::open_with_flags(
            sqlite_literal_path(path),
            flags,
        )?)
    }

    /// Open and validate an existing catalogue without migrations or write access.
    /// This is intended for inspecting recovery backups from the desktop.
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if path == Path::new(":memory:") || !path.is_file() {
            return Err(rusqlite::Error::InvalidPath(path.to_path_buf()).into());
        }
        let conn = Connection::open_with_flags(
            sqlite_literal_path(path),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        validate_existing(&conn, false)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        register_text_search(&conn)?;
        smart_storage::legacy_read_view(&conn)?;
        Ok(Catalog { conn })
    }

    /// Open a fresh in-memory catalogue.
    pub fn open_in_memory() -> Result<Self> {
        Self::from_conn(Connection::open_in_memory()?, false)
    }

    /// Highest applied schema version.
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |r| r.get(0),
        )?)
    }

    /// Borrow the underlying connection.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn insert_catalogue(&self, id: &str, created_utc: &str) -> Result<()> {
        if !valid_catalogue_id(id) {
            return Err(CatalogError::InvalidCatalogueId);
        }
        self.conn.execute(
            "INSERT INTO catalogue (id, generation, created_utc, schema_version) VALUES (?1, 0, ?2, ?3)",
            params![id, created_utc, self.schema_version()?],
        )?;
        Ok(())
    }

    pub fn catalogue(&self) -> Result<Option<CatalogueRow>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, generation, created_utc FROM catalogue LIMIT 1")?;
        let mut rows = stmt.query([])?;
        match rows.next()? {
            Some(r) => Ok(Some(CatalogueRow {
                id: r.get(0)?,
                generation: r.get(1)?,
                created_utc: r.get(2)?,
            })),
            None => Ok(None),
        }
    }

    /// Allocate a fresh identity for a new import, independently of its media bytes.
    pub fn new_asset_uid(&self) -> Result<String> {
        Ok(self
            .conn
            .query_row("SELECT 'asset:' || lower(hex(randomblob(16)))", [], |r| {
                r.get(0)
            })?)
    }

    /// Insert an asset (its `id` field is ignored) and return the new row id.
    pub fn insert_asset(&self, a: &Asset) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO asset (uid, folder_id, path, path_raw, name, name_raw, format, file_size, width, height, color_space, mtime, content_hash, missing)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                a.uid, a.folder_id, a.path, a.path_raw, a.name, a.name_raw, a.format,
                a.file_size, a.width, a.height, a.color_space, a.mtime, a.content_hash,
                i64::from(a.missing)
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn asset(&self, id: i64) -> Result<Option<Asset>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, uid, folder_id, path, path_raw, name, name_raw, format, file_size, width, height, color_space, mtime, content_hash, missing
             FROM asset WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![id])?;
        match rows.next()? {
            Some(r) => Ok(Some(asset_from_row(r)?)),
            None => Ok(None),
        }
    }

    /// Look up an asset by exact path (lowest `id` if several share it).
    pub fn asset_by_path(&self, path: &str) -> Result<Option<Asset>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn
            .query_row(
                "SELECT id, uid, folder_id, path, path_raw, name, name_raw, format, file_size, width, height, color_space, mtime, content_hash, missing
                 FROM asset WHERE path = ?1 ORDER BY id LIMIT 1",
                params![path],
                asset_from_row,
            )
            .optional()?)
    }

    /// Whether any asset currently has these bytes. A UID may outlive its
    /// original content after Update, so it cannot answer this question.
    pub fn has_content_hash(&self, hash: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM asset WHERE content_hash=?1)",
            [hash],
            |r| r.get(0),
        )?)
    }

    /// Update the mutable columns of an asset by `a.id`; `uid` is never changed.
    pub fn update_asset(&self, a: &Asset) -> Result<()> {
        self.conn.execute(
            "UPDATE asset SET folder_id = ?2, path = ?3, path_raw = ?4, name = ?5, name_raw = ?6, format = ?7,
                 file_size = ?8, width = ?9, height = ?10, color_space = ?11, mtime = ?12, content_hash = ?13, missing = ?14
             WHERE id = ?1",
            params![
                a.id, a.folder_id, a.path, a.path_raw, a.name, a.name_raw, a.format,
                a.file_size, a.width, a.height, a.color_space, a.mtime, a.content_hash,
                i64::from(a.missing)
            ],
        )?;
        Ok(())
    }

    /// Set or clear the `missing` flag of one asset.
    pub fn set_asset_missing(&self, id: i64, missing: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE asset SET missing = ?2 WHERE id = ?1",
            params![id, i64::from(missing)],
        )?;
        Ok(())
    }

    /// Look up an asset by its stable `uid`.
    pub fn asset_by_uid(&self, uid: &str) -> Result<Option<Asset>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn
            .query_row(
                "SELECT id, uid, folder_id, path, path_raw, name, name_raw, format, file_size, width, height, color_space, mtime, content_hash, missing
                 FROM asset WHERE uid = ?1",
                params![uid],
                asset_from_row,
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(uid: &str, path_raw: Option<Vec<u8>>, name_raw: Option<Vec<u8>>) -> Asset {
        Asset {
            id: 0,
            uid: uid.into(),
            folder_id: None,
            path: "a/b".into(),
            path_raw,
            name: "b".into(),
            name_raw,
            format: Some("JPEG".into()),
            file_size: Some(10),
            width: Some(1),
            height: Some(2),
            color_space: None,
            mtime: Some(1_700_000_000),
            content_hash: None,
            missing: false,
        }
    }

    #[test]
    fn missing_flag_and_update() {
        let c = Catalog::open_in_memory().unwrap();
        let id = c.insert_asset(&asset("m", None, None)).unwrap();
        assert!(!c.asset(id).unwrap().unwrap().missing);
        c.set_asset_missing(id, true).unwrap();
        assert!(c.asset_by_path("a/b").unwrap().unwrap().missing);
        c.set_asset_missing(id, false).unwrap();
        let mut a = c.asset(id).unwrap().unwrap();
        assert!(!a.missing);
        a.content_hash = Some("h2".into());
        a.missing = true;
        c.update_asset(&a).unwrap();
        assert_eq!(c.asset(id).unwrap().unwrap(), a);
        assert!(c.asset_by_path("zzz").unwrap().is_none());
    }

    #[test]
    fn lookup_by_uid() {
        let c = Catalog::open_in_memory().unwrap();
        c.insert_catalogue("cat-1", "2026-10-10T00:00:00Z").unwrap();
        let id = c.insert_asset(&asset("known", None, None)).unwrap();
        assert_eq!(c.asset_by_uid("known").unwrap().unwrap().id, id);
        assert!(c.asset_by_uid("nope").unwrap().is_none());
    }

    #[test]
    fn round_trip_raw_bytes_and_uid_unique() {
        let c = Catalog::open_in_memory().unwrap();
        c.insert_catalogue("cat-1", "2026-10-10T00:00:00Z").unwrap();
        let row = c.catalogue().unwrap().unwrap();
        assert_eq!(row.id, "cat-1");
        assert_eq!(row.generation, 0);
        let p = vec![0x8a, 0xff, 0x00, 0xc4, b':', 0xfe];
        let n = vec![0xff, 0xfe, 0x80];
        let id = c
            .insert_asset(&asset("u1", Some(p.clone()), Some(n.clone())))
            .unwrap();
        let got = c.asset(id).unwrap().unwrap();
        assert_eq!(got.path_raw, Some(p));
        assert_eq!(got.name_raw, Some(n));
        assert_eq!(got.mtime, Some(1_700_000_000));
        assert!(c.insert_asset(&asset("u1", None, None)).is_err());
        assert!(c.asset(9999).unwrap().is_none());
    }

    #[test]
    fn adversarial_bytes() {
        let c = Catalog::open_in_memory().unwrap();
        let big: Vec<u8> = (0..=255u8).cycle().take(100_000).collect();
        for (i, b) in [vec![], vec![0], big].into_iter().enumerate() {
            let id = c
                .insert_asset(&asset(&format!("u{i}"), Some(b.clone()), Some(b.clone())))
                .unwrap();
            assert_eq!(c.asset(id).unwrap().unwrap().path_raw, Some(b));
        }
    }

    #[test]
    fn migrations_idempotent() {
        let dir = std::env::temp_dir().join(format!("icat-mig-{}", std::process::id()));
        let _ = std::fs::remove_file(&dir);
        {
            let c = Catalog::open(&dir).unwrap();
            c.insert_catalogue("mig", "2026-11-11T00:00:00Z").unwrap();
            assert_eq!(c.schema_version().unwrap(), latest_version());
        }
        let c = Catalog::open(&dir).unwrap();
        assert_eq!(c.schema_version().unwrap(), latest_version());
        let n: i64 = c
            .connection()
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, latest_version());
        drop(c);
        let _ = std::fs::remove_file(&dir);
    }

    fn legacy_collection(version: usize, catalogue_id: &str) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
            CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_utc TEXT NOT NULL)",
        )
        .unwrap();
        for (index, sql) in MIGRATIONS.iter().take(version).enumerate() {
            conn.execute_batch(sql).unwrap();
            conn.execute("INSERT INTO schema_migrations VALUES (?1,'t')", [index + 1])
                .unwrap();
            if index + 1 == 6 {
                conn.execute("INSERT INTO catalogue VALUES(?1,9,'t',6)", [catalogue_id])
                    .unwrap();
                conn.execute_batch(
                    "INSERT INTO asset(uid,name,path) VALUES('stable','One','/one');
                    INSERT INTO collection(name) VALUES('Existing');
                    INSERT INTO collection_asset VALUES(1,1);",
                )
                .unwrap();
            }
        }
        conn
    }

    #[test]
    fn v13_trigger_collision_rolls_back_then_retries_without_losing_edits() {
        let mut c = Catalog {
            conn: legacy_collection(11, "upgrade"),
        };
        // Let v12 commit, then fail midway through the v13 DDL.
        c.conn
            .execute_batch(
                "INSERT INTO annotation(asset_id,rating) VALUES(1,4);
                 CREATE TRIGGER image_embedding_generation_update AFTER UPDATE ON asset
                 BEGIN SELECT 1; END;",
            )
            .unwrap();
        c.set_replica_base(4, b"baseline").unwrap();
        let annotations = c.annotation_states().unwrap();
        let collections = c.collection_states().unwrap();
        let before = c.generation().unwrap().unwrap();
        assert!(migrate(&mut c.conn)
            .unwrap_err()
            .to_string()
            .contains("image_embedding_generation_update"));
        assert_eq!(c.schema_version().unwrap(), 12);
        let (version, tables): (i64, i64) = c
            .conn
            .query_row(
                "SELECT schema_version,
                  (SELECT count(*) FROM sqlite_schema WHERE name='image_embedding')
                 FROM catalogue",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((version, tables), (12, 0));
        assert_eq!(c.generation().unwrap(), Some(before + 1));

        c.conn
            .execute("DROP TRIGGER image_embedding_generation_update", [])
            .unwrap();
        let c = Catalog::from_conn(c.conn, true).unwrap();
        assert_eq!(c.schema_version().unwrap(), 13);
        assert_eq!(c.generation().unwrap(), Some(before + 2));
        let reopened = Catalog::from_conn(c.conn, true).unwrap();
        assert_eq!(reopened.generation().unwrap(), Some(before + 2));
        assert_eq!(reopened.annotation_states().unwrap(), annotations);
        assert_eq!(reopened.collection_states().unwrap(), collections);
        assert_eq!(
            reopened.replica_base().unwrap(),
            Some((4, b"baseline".to_vec()))
        );
    }

    #[test]
    fn v13_embedding_constraints_and_transactional_generation() {
        let c = Catalog::from_conn(legacy_collection(11, "vectors"), true).unwrap();
        let annotations = c.annotation_states().unwrap();
        let before = c.generation().unwrap().unwrap();
        let insert = "INSERT INTO image_embedding VALUES(
            1,'stable','source',lower(hex(zeroblob(32))),'model',zeroblob(3072),zeroblob(32))";
        c.conn.execute(insert, []).unwrap();
        assert_eq!(c.generation().unwrap(), Some(before + 1));
        for invalid in [
            "asset_id=2",
            "asset_uid=''",
            "source_hash=hex(zeroblob(513))",
            "preview_hash=printf('%064X',15)",
            "preview_hash=char(0)||printf('%063d',0)",
            "model=hex(zeroblob(129))",
            "embedding=zeroblob(3071)",
            "embedding=printf('%03072d',0)",
            "checksum=zeroblob(33)",
            "checksum=hex(zeroblob(16))",
        ] {
            assert!(
                c.conn
                    .execute(&format!("UPDATE image_embedding SET {invalid}"), [])
                    .is_err(),
                "{invalid}"
            );
        }
        c.conn
            .execute("UPDATE image_embedding SET embedding=zeroblob(3072)", [])
            .unwrap();
        assert_eq!(c.generation().unwrap(), Some(before + 1));
        c.conn
            .execute_batch(
                "BEGIN; UPDATE image_embedding SET model='changed'; DELETE FROM image_embedding;",
            )
            .unwrap();
        assert_eq!(c.generation().unwrap(), Some(before + 3));
        assert_eq!(c.annotation_states().unwrap(), annotations);
        c.conn.execute_batch("ROLLBACK").unwrap();
        assert_eq!(c.generation().unwrap(), Some(before + 1));
        assert_eq!(
            c.conn
                .execute("UPDATE image_embedding SET model='model'", [])
                .unwrap(),
            1
        );
        c.conn.execute("DELETE FROM asset WHERE id=1", []).unwrap();
        assert_eq!(
            c.conn.execute("DELETE FROM image_embedding", []).unwrap(),
            0
        );
    }

    #[test]
    fn v12_repairs_only_oversized_v7_ids_across_independent_upgrades() {
        for len in [1015, 1016, 1024] {
            let id = "a".repeat(len);
            let legacy = format!("legacy:{id}:1");
            let expected = if len == 1015 {
                legacy
            } else {
                compact_legacy_uid(&legacy)
            };
            assert!(expected.len() <= 1024);
            for version in [6, 11] {
                let c = Catalog::from_conn(legacy_collection(version, &id), true).unwrap();
                let states = c.collection_states().unwrap();
                assert_eq!(states[0].uid, expected);
                assert_eq!(states[0].name, "Existing");
                assert_eq!(states[0].revision, 0);
                assert_eq!(c.collection_assets(1).unwrap(), vec![1]);
                let generation = c.generation().unwrap();
                assert_eq!(generation, Some(if len == 1015 { 16 } else { 17 }));
                let reopened = Catalog::from_conn(c.conn, true).unwrap();
                assert_eq!(reopened.generation().unwrap(), generation);
                assert_eq!(reopened.collection_states().unwrap(), states);
                assert!(reopened
                    .connection()
                    .execute("UPDATE collection SET uid='replacement'", [])
                    .is_err());
                reopened.delete_collection(1).unwrap();
                assert_eq!(
                    reopened.collection_tombstone_revision(&expected).unwrap(),
                    Some(0)
                );
            }
        }
    }

    #[test]
    fn v12_keeps_unrelated_catalogue_identities_distinct() {
        let first = Catalog::from_conn(legacy_collection(6, &"a".repeat(1024)), true).unwrap();
        let second = Catalog::from_conn(
            legacy_collection(11, &format!("{}b", "a".repeat(1023))),
            true,
        )
        .unwrap();
        let reviewed = first.collection(1).unwrap().unwrap().uid;
        let replacement = second.collection(1).unwrap().unwrap();
        assert_ne!(reviewed, replacement.uid);
        assert!(second.delete_collection_if_uid(1, &reviewed).is_err());
        assert_eq!(second.collection(1).unwrap().unwrap(), replacement);
        assert_eq!(second.collection_assets(1).unwrap(), vec![1]);
    }

    #[test]
    fn v12_collision_rolls_back_the_repair_and_restores_immutability() {
        let id = "a".repeat(1024);
        let mut conn = legacy_collection(11, &id);
        conn.execute(
            "INSERT INTO collection_tombstone VALUES(?1,3)",
            [compact_legacy_uid(&format!("legacy:{id}:1"))],
        )
        .unwrap();
        assert!(migrate(&mut conn)
            .unwrap_err()
            .to_string()
            .contains("deleted collection uid cannot be reused"));
        assert_eq!(
            conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| row
                .get::<_, i64>(
                0
            ))
            .unwrap(),
            11
        );
        assert_eq!(
            conn.query_row("SELECT length(uid) FROM collection", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            1033
        );
        assert!(conn
            .execute("UPDATE collection SET uid='replacement'", [])
            .is_err());
        conn.execute("DELETE FROM collection_tombstone", [])
            .unwrap();
        migrate(&mut conn).unwrap();
    }

    #[test]
    fn v11_preserves_existing_categories_and_replica_state() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_utc TEXT NOT NULL);",
        )
        .unwrap();
        for (index, sql) in MIGRATIONS.iter().take(10).enumerate() {
            conn.execute_batch(sql).unwrap();
            conn.execute("INSERT INTO schema_migrations VALUES (?1,'t')", [index + 1])
                .unwrap();
        }
        conn.execute_batch(
            "INSERT INTO catalogue VALUES('test',0,'t',10);
             INSERT INTO asset(id,uid,path,name) VALUES(1,'a','/a','a');
             INSERT INTO annotation VALUES(1,4,7,'caption','headline','creator','copyright','t');
             INSERT INTO collection(id,uid,name) VALUES(1,'c','Pink');
             INSERT INTO smart_collection VALUES(1);
             INSERT INTO smart_rule_node VALUES(1,0,NULL,0,NULL,NULL,NULL),(1,1,0,2,'label',NULL,7);
             INSERT INTO replica_base VALUES(1,12,X'0102');",
        )
        .unwrap();
        let generation = |conn: &Connection| {
            conn.query_row("SELECT generation FROM catalogue", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
        };
        let states = |conn: &Connection| {
            conn.prepare("SELECT revision FROM sync_revision ORDER BY kind")
                .unwrap()
                .query_map([], |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let before = generation(&conn);
        let revisions = states(&conn);
        let c = Catalog::from_conn(conn, true).unwrap();
        assert_eq!(generation(c.connection()), before + 3);
        assert_eq!(states(c.connection()), revisions);
        assert_eq!(c.replica_base().unwrap(), Some((12, vec![1, 2])));
        assert_eq!(c.collection_assets(1).unwrap(), vec![1]);
        let old = c.annotation(1).unwrap().unwrap();
        assert_eq!((old.rating, old.label), (4, 7));
        assert_eq!(old.caption.as_deref(), Some("caption"));
        assert_eq!(old.updated_utc.as_deref(), Some("t"));
        let mut edited = old.clone();
        edited.label = 11;
        assert!(c.set_annotation(&edited).is_err());
        edited.label = 10;
        c.set_annotation(&edited).unwrap();
        assert_eq!(c.annotation(1).unwrap().unwrap(), edited);
        assert!(c.collection_assets(1).unwrap().is_empty());
        c.connection()
            .execute(
                "UPDATE smart_rule_node SET int_value=10 WHERE ordinal=1",
                [],
            )
            .unwrap();
        assert_eq!(c.collection_assets(1).unwrap(), vec![1]);
        assert!(c
            .connection()
            .execute(
                "UPDATE smart_rule_node SET int_value=11 WHERE ordinal=1",
                []
            )
            .is_err());
        assert_eq!(generation(c.connection()), before + 5);
        assert_eq!(
            states(c.connection()),
            revisions
                .into_iter()
                .map(|revision| revision + 1)
                .collect::<Vec<_>>()
        );
        edited.caption = None;
        assert!(c.set_annotation(&edited).is_err());
    }

    #[test]
    fn newer_version_refused() {
        let dir = std::env::temp_dir().join(format!("icat-new-{}", std::process::id()));
        let _ = std::fs::remove_file(&dir);
        {
            let c = Catalog::open(&dir).unwrap();
            c.insert_catalogue("newer", "2026-11-11T00:00:00Z").unwrap();
            c.connection()
                .execute(
                    "INSERT INTO schema_migrations (version, applied_utc) VALUES (?1, 'x')",
                    params![latest_version() + 1],
                )
                .unwrap();
        }
        match Catalog::open(&dir) {
            Err(CatalogError::NewerSchema { .. }) => {}
            _ => panic!("expected NewerSchema"),
        }
        let _ = std::fs::remove_file(&dir);
    }
}
