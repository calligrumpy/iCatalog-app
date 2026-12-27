//! Preview references and optional embedded bytes. Hash validation precedes paths.
use crate::{Catalog, CatalogError, Result};
use rusqlite::{params, OptionalExtension};

pub const MAX_PREVIEW_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub asset_id: i64,
    pub hash: String,
    pub width: i64,
    pub height: i64,
    pub source_hash: String,
}

pub fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Catalog {
    /// Match only the generator marker, without materializing other metadata.
    pub fn preview_generator_matches(&self, id: i64, marker: &[u8]) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM metadata_raw WHERE asset_id=?1
             AND scheme='preview_generator' AND key='jpeg' AND seq=0
             AND typeof(value)='blob' AND length(value)=length(?2) AND value=?2)",
            )?
            .query_row(params![id, marker], |row| row.get(0))?)
    }

    pub fn preview_mode(&self) -> Result<String> {
        Ok(self.conn.query_row(
            "SELECT mode FROM preview_setting WHERE singleton=1",
            [],
            |r| r.get(0),
        )?)
    }
    pub fn set_preview_mode(&self, mode: &str) -> Result<()> {
        if !matches!(mode, "embedded" | "external") {
            return Err(CatalogError::InvalidQuery(
                "preview mode must be embedded or external",
            ));
        }
        self.conn.execute(
            "UPDATE preview_setting SET mode=?1 WHERE singleton=1 AND mode!=?1",
            [mode],
        )?;
        Ok(())
    }
    /// Build one bounded prefilter for a batch of external writes. Cache
    /// filenames are ASCII. None means every name needs a full alias check.
    pub fn preview_original_names(&self) -> Result<Option<std::collections::HashSet<String>>> {
        let mut statement = self.conn.prepare(
            "SELECT lower(substr(path, -68)) FROM asset
             WHERE length(CAST(path AS BLOB)) >= 68 AND lower(substr(path,-4)) = '.jpg'",
        )?;
        let mut names = std::collections::HashSet::new();
        for row in statement.query_map([], |row| row.get::<_, String>(0))? {
            let name = row?;
            if name.strip_suffix(".jpg").is_some_and(valid_hash) {
                if names.len() >= crate::MAX_SYNC_ROWS {
                    return Ok(None);
                }
                names.insert(name);
            }
        }
        Ok(Some(names))
    }

    /// Use the recorded path itself in case the display name differs.
    /// Callers verify the final component and resolve directory aliases.
    pub fn preview_path_candidates(
        &self,
        name: &str,
        after: Option<i64>,
    ) -> Result<Vec<(i64, String)>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, path FROM asset
             WHERE lower(substr(path,-68))=?1
               AND id >= coalesce(?2, -9223372036854775808) AND id IS NOT ?2
             ORDER BY id LIMIT 256",
        )?;
        let rows =
            statement.query_map(params![name, after], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn preview(&self, asset_id: i64) -> Result<Option<Preview>> {
        Ok(self
            .conn
            .query_row(
                "SELECT asset_id,hash,width,height,source_hash FROM preview WHERE asset_id=?1",
                [asset_id],
                |r| {
                    Ok(Preview {
                        asset_id: r.get(0)?,
                        hash: r.get(1)?,
                        width: r.get(2)?,
                        height: r.get(3)?,
                        source_hash: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }
    pub fn preview_hashes(&self) -> Result<Vec<String>> {
        let mut s = self
            .conn
            .prepare("SELECT DISTINCT hash FROM preview ORDER BY hash LIMIT 100001")?;
        let rows = s.query_map([], |r| r.get(0))?;
        let hashes = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        if hashes.len() > crate::MAX_SYNC_ROWS {
            return Err(CatalogError::InvalidQuery(
                "too many previews to process at once",
            ));
        }
        Ok(hashes)
    }
    pub fn preview_is_referenced(&self, hash: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM preview WHERE hash=?1)",
            [hash],
            |r| r.get(0),
        )?)
    }
    /// Test membership using the preview blob's hash index without loading bytes.
    pub fn has_preview_blob(&self, hash: &str) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM preview_blob WHERE hash=?1)")?
            .query_row([hash], |r| r.get(0))?)
    }
    pub fn preview_bytes(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        if !valid_hash(hash) {
            return Err(CatalogError::InvalidQuery("invalid preview hash"));
        }
        let length: Option<i64> = self
            .conn
            .query_row(
                "SELECT length(bytes) FROM preview_blob WHERE hash=?1",
                [hash],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        if length.is_some_and(|n| n < 0 || n > MAX_PREVIEW_BYTES as i64) {
            return Err(CatalogError::CorruptPreview);
        }
        Ok(self
            .conn
            .query_row(
                "SELECT bytes FROM preview_blob WHERE hash=?1",
                [hash],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }
    pub fn store_preview_blob(&self, hash: &str, bytes: Option<&[u8]>) -> Result<()> {
        if !valid_hash(hash) || bytes.is_some_and(|b| b.len() > MAX_PREVIEW_BYTES) {
            return Err(CatalogError::InvalidQuery("invalid preview hash or size"));
        }
        self.conn.execute("INSERT INTO preview_blob(hash,bytes) VALUES(?1,?2) ON CONFLICT(hash) DO UPDATE SET bytes=excluded.bytes WHERE bytes IS NOT excluded.bytes",params![hash,bytes])?;
        Ok(())
    }

    /// Remove stored previews in the caller's command transaction. None targets
    /// the whole catalogue. Count asset references, even when JPEGs are shared.
    /// External files can be shared by multiple catalogues and stay on disk.
    pub fn remove_previews(&self, asset_ids: Option<&[i64]>) -> Result<usize> {
        if self.conn.is_autocommit() {
            return Err(CatalogError::InvalidQuery(
                "preview removal requires a transaction",
            ));
        }
        let removed = if let Some(ids) = asset_ids {
            let mut reference = self.conn.prepare("DELETE FROM preview WHERE asset_id=?1")?;
            let mut marker = self.conn.prepare(
                "DELETE FROM metadata_raw WHERE asset_id=?1 AND scheme='preview_generator'",
            )?;
            let mut count = 0usize;
            for &id in ids {
                count = count.saturating_add(reference.execute([id])?);
                marker.execute([id])?;
            }
            count
        } else {
            let count = self.conn.execute("DELETE FROM preview", [])?;
            self.conn.execute(
                "DELETE FROM metadata_raw WHERE scheme='preview_generator'",
                [],
            )?;
            count
        };
        self.prune_unreferenced_preview_blobs()?;
        Ok(removed)
    }

    /// Remove preview bytes no longer referenced by any asset. Keep shared
    /// blobs while at least one asset still refers to their hash.
    pub fn prune_unreferenced_preview_blobs(&self) -> Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM preview_blob WHERE hash IS NULL OR hash NOT IN (
                SELECT hash FROM preview
            )",
            [],
        )?)
    }
    pub fn store_preview(&self, p: &Preview) -> Result<()> {
        self.conn.execute("INSERT INTO preview(asset_id,hash,width,height,source_hash) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(asset_id) DO UPDATE SET hash=excluded.hash,width=excluded.width,height=excluded.height,source_hash=excluded.source_hash",params![p.asset_id,p.hash,p.width,p.height,p.source_hash])?;
        Ok(())
    }
}
