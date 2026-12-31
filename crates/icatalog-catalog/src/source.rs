//! Import sources (v4/v5, D21): where assets came from, and whether they are present.

use rusqlite::{params, OptionalExtension};

use crate::{asset_from_row, device_of, Asset, Catalog, CatalogError, Result, Source};

const SOURCE_COLUMNS: &str =
    "id, kind, label, identity, last_mount_path, last_seen_utc, device_id, device_label";

impl Catalog {
    /// Insert a source and return its row id (`s.id` is ignored).
    pub fn insert_source(&self, s: &Source) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO source
                 (kind, label, identity, last_mount_path, last_seen_utc, device_id, device_label)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                s.kind,
                s.label,
                s.identity,
                s.last_mount_path,
                s.last_seen_utc,
                s.device_id,
                s.device_label
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Find a source by its stable identity.
    pub fn source_by_identity(&self, identity: &str) -> Result<Option<Source>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {SOURCE_COLUMNS} FROM source WHERE identity = ?1"),
                params![identity],
                source_from_row,
            )
            .optional()?)
    }

    pub fn source(&self, id: i64) -> Result<Option<Source>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {SOURCE_COLUMNS} FROM source WHERE id = ?1"),
                params![id],
                source_from_row,
            )
            .optional()?)
    }

    pub fn all_sources(&self) -> Result<Vec<Source>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {SOURCE_COLUMNS} FROM source ORDER BY id"))?;
        let rows = stmt.query_map([], source_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Return the existing source for `identity` (refreshing its kind, mount
    /// path, device and last-seen time), or insert a new one. An existing
    /// display label belongs to the catalogue and survives reimport.
    ///
    /// Identity is the absolute import-root path for now (D21); re-importing
    /// from the same root therefore reuses the source and its folders.
    pub fn ensure_source(
        &self,
        kind: &str,
        label: &str,
        identity: &str,
        last_mount_path: &str,
        last_seen_utc: &str,
    ) -> Result<i64> {
        let (device_id, device_label) = device_of(last_mount_path);
        if let Some(s) = self.source_by_identity(identity)? {
            self.conn.execute(
                "UPDATE source
                 SET kind = ?2, last_mount_path = ?3, last_seen_utc = ?4,
                     device_id = ?5, device_label = ?6
                 WHERE id = ?1",
                params![
                    s.id,
                    kind,
                    last_mount_path,
                    last_seen_utc,
                    device_id,
                    device_label
                ],
            )?;
            return Ok(s.id);
        }
        self.conn.execute(
            "INSERT INTO source
                 (kind, label, identity, last_mount_path, last_seen_utc, device_id, device_label)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                kind,
                label,
                identity,
                last_mount_path,
                last_seen_utc,
                device_id,
                device_label
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Record that a source was seen at `path` at `seen_utc`.
    pub fn touch_source(&self, id: i64, path: &str, seen_utc: &str) -> Result<()> {
        let (device_id, device_label) = device_of(path);
        self.conn.execute(
            "UPDATE source
             SET last_mount_path = ?2, last_seen_utc = ?3, device_id = ?4, device_label = ?5
             WHERE id = ?1",
            params![id, path, seen_utc, device_id, device_label],
        )?;
        Ok(())
    }

    /// Count folders and assets directly owned by a source, irrespective of
    /// whether other sources overlap its directory tree on disk.
    pub fn source_counts(&self, id: i64) -> Result<(u64, u64)> {
        Ok(self.conn.query_row(
            "SELECT (SELECT count(*) FROM folder WHERE source_id = ?1),
                    (SELECT count(*) FROM asset WHERE folder_id IN
                        (SELECT id FROM folder WHERE source_id = ?1))",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    }

    /// Read at most 256 source assets in id order, using the last id as a cursor.
    pub fn source_assets_after(&self, id: i64, after: Option<i64>) -> Result<Vec<Asset>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, uid, folder_id, path, path_raw, name, name_raw, format, file_size,
                    width, height, color_space, mtime, content_hash, missing
             FROM asset
             WHERE EXISTS (SELECT 1 FROM folder WHERE folder.id = asset.folder_id AND source_id = ?1)
               AND id >= coalesce(?2, -9223372036854775808) AND id IS NOT ?2
             ORDER BY id LIMIT 256",
        )?;
        let rows = statement.query_map(params![id, after], asset_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn rename_source(&self, id: i64, label: &str) -> Result<()> {
        self.with_source_savepoint(|| {
            self.require_source(id)?;
            self.conn.execute(
                "UPDATE source SET label = ?2 WHERE id = ?1 AND label IS NOT ?2",
                params![id, label],
            )?;
            self.conn.execute(
                "UPDATE folder SET name = ?2
                 WHERE source_id = ?1 AND path = '' AND name IS NOT ?2",
                params![id, label],
            )?;
            Ok(())
        })
    }

    /// Record the new location within the same transaction as the asset moves.
    pub fn relink_source(&self, id: i64, path: &str, seen_utc: &str) -> Result<()> {
        let (device_id, device_label) = device_of(path);
        let changed = self.conn.execute(
            "UPDATE source SET identity = ?2, last_mount_path = ?2, last_seen_utc = ?3,
                               device_id = ?4, device_label = ?5
             WHERE id = ?1",
            params![id, path, seen_utc, device_id, device_label],
        )?;
        if changed == 0 {
            return Err(CatalogError::InvalidQuery("source does not exist"));
        }
        Ok(())
    }

    /// Check every row at an exact path, including legacy duplicate paths.
    pub fn asset_path_conflicts(&self, path: &str, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM asset WHERE path = ?1 AND id <> ?2)")?
            .query_row(params![path, id], |row| row.get(0))?)
    }

    /// Prefilter recorded paths by a lower-case ASCII suffix. The displayed
    /// asset name can differ from the actual filename.
    pub fn asset_paths_with_suffix_after(
        &self,
        suffix: &str,
        after: Option<i64>,
    ) -> Result<Vec<(i64, String)>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, path FROM asset
             WHERE lower(substr(path,-length(?1)))=?1
               AND id >= coalesce(?2, -9223372036854775808) AND id IS NOT ?2
             ORDER BY id LIMIT 256",
        )?;
        let rows =
            statement.query_map(params![suffix, after], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Walk path aliases with the same imported basename in bounded pages.
    pub fn asset_paths_named_after(
        &self,
        name: &str,
        after: Option<i64>,
    ) -> Result<Vec<(i64, String)>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, path FROM asset WHERE icatalog_name_eq(name, ?1)
               AND id >= coalesce(?2, -9223372036854775808) AND id IS NOT ?2
             ORDER BY id LIMIT 256",
        )?;
        let rows =
            statement.query_map(params![name, after], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Move an asset owned by this source without modifying any derived data.
    pub fn relink_source_asset(
        &self,
        source_id: i64,
        id: i64,
        path: &str,
        missing: bool,
    ) -> Result<()> {
        let changed = self
            .conn
            .prepare_cached(
                "UPDATE asset SET path = ?3, missing = ?4
             WHERE id = ?2
               AND EXISTS (SELECT 1 FROM folder WHERE folder.id = asset.folder_id AND source_id = ?1)
               AND NOT EXISTS (SELECT 1 FROM asset WHERE path = ?3 AND id <> ?2)",
            )?
            .execute(params![source_id, id, path, missing])?;
        if changed == 0 {
            return Err(CatalogError::InvalidQuery(
                "asset does not belong to this source or its destination is occupied",
            ));
        }
        Ok(())
    }

    /// Remove just this source and its folders. Keep mode detaches the assets
    /// from those folders. Remove mode lets the asset foreign keys cascade.
    pub fn forget_source(&self, id: i64, remove_assets: bool) -> Result<()> {
        self.with_source_savepoint(|| {
            self.require_source(id)?;
            let has_foreign_children: bool = self.conn.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM folder AS child JOIN folder AS parent ON child.parent_id = parent.id
                    WHERE parent.source_id = ?1 AND child.source_id IS NOT ?1
                )",
                [id],
                |row| row.get(0),
            )?;
            if has_foreign_children {
                return Err(CatalogError::InvalidQuery(
                    "source folders contain folders owned outside this source",
                ));
            }
            let sql = if remove_assets {
                "DELETE FROM asset WHERE folder_id IN (SELECT id FROM folder WHERE source_id = ?1)"
            } else {
                "UPDATE asset SET folder_id = NULL
                 WHERE folder_id IN (SELECT id FROM folder WHERE source_id = ?1)"
            };
            self.conn.execute(sql, [id])?;
            if remove_assets && self.schema_version()? >= 7 {
                self.prune_unreferenced_preview_blobs()?;
            }
            self.conn.execute("DELETE FROM source WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    fn require_source(&self, id: i64) -> Result<()> {
        if self.source(id)?.is_none() {
            return Err(CatalogError::InvalidQuery("source does not exist"));
        }
        Ok(())
    }

    fn with_source_savepoint(&self, run: impl FnOnce() -> Result<()>) -> Result<()> {
        self.conn.execute_batch("SAVEPOINT icatalog_source")?;
        let result = run().and_then(|()| {
            self.conn.execute_batch("RELEASE icatalog_source")?;
            Ok(())
        });
        if result.is_err() && !self.conn.is_autocommit() {
            self.conn
                .execute_batch("ROLLBACK TO icatalog_source; RELEASE icatalog_source")?;
        }
        result
    }
}

fn source_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Source> {
    Ok(Source {
        id: r.get(0)?,
        kind: r.get(1)?,
        label: r.get(2)?,
        identity: r.get(3)?,
        last_mount_path: r.get(4)?,
        last_seen_utc: r.get(5)?,
        device_id: r.get(6)?,
        device_label: r.get(7)?,
    })
}
