use rusqlite::{params, OptionalExtension};

use crate::{Catalog, Folder, Result};

const FOLDER_COLUMNS: &str = "id, parent_id, source_id, path, name";

fn folder_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: r.get(0)?,
        parent_id: r.get(1)?,
        source_id: r.get(2)?,
        path: r.get(3)?,
        name: r.get(4)?,
    })
}

impl Catalog {
    /// Insert a folder that belongs to no source (legacy or manual grouping).
    pub fn insert_folder(&self, parent_id: Option<i64>, name: &str) -> Result<i64> {
        self.insert_folder_at(parent_id, None, name, None)
    }

    /// Insert a folder, optionally rooted in an import source with a path
    /// relative to that source's root.
    pub fn insert_folder_at(
        &self,
        parent_id: Option<i64>,
        source_id: Option<i64>,
        name: &str,
        path: Option<&str>,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO folder (parent_id, source_id, path, name) VALUES (?1, ?2, ?3, ?4)",
            params![parent_id, source_id, path, name],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn folder(&self, id: i64) -> Result<Option<Folder>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {FOLDER_COLUMNS} FROM folder WHERE id = ?1"),
                params![id],
                folder_from_row,
            )
            .optional()?)
    }

    /// Find the folder with this path inside a source (`""` is the root).
    pub fn folder_by_source_path(&self, source_id: i64, path: &str) -> Result<Option<Folder>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {FOLDER_COLUMNS} FROM folder WHERE source_id = ?1 AND path = ?2"),
                params![source_id, path],
                folder_from_row,
            )
            .optional()?)
    }

    pub fn child_folders(&self, parent_id: Option<i64>) -> Result<Vec<Folder>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {FOLDER_COLUMNS} FROM folder WHERE parent_id IS ?1 ORDER BY id"
        ))?;
        let rows = stmt.query_map(params![parent_id], folder_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_asset(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM asset WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// List all folders in the catalogue, ordered by id.
    pub fn all_folders(&self) -> Result<Vec<Folder>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {FOLDER_COLUMNS} FROM folder ORDER BY id"))?;
        let rows = stmt.query_map([], folder_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// List the folders belonging to one source, ordered by path.
    pub fn folders_in_source(&self, source_id: i64) -> Result<Vec<Folder>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {FOLDER_COLUMNS} FROM folder WHERE source_id = ?1 ORDER BY path"
        ))?;
        let rows = stmt.query_map(params![source_id], folder_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

impl Catalog {
    /// Find a bounded group of folders at or beneath a source-relative path.
    pub fn source_subtree(&self, source: i64, path: &str, limit: u32) -> Result<Vec<Folder>> {
        let prefix = format!("{path}/");
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {FOLDER_COLUMNS} FROM folder
             WHERE source_id = ?1 AND (path = ?2 OR substr(path, 1, length(?3)) = ?3)
             ORDER BY id LIMIT ?4"
        ))?;
        let rows = stmt.query_map(params![source, path, prefix, limit], folder_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Find all owners of paths below an absolute directory, including
    /// Unassigned and entries from other sources.
    pub fn assets_below_directory(&self, prefix: &str, limit: u32) -> Result<Vec<crate::Asset>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, uid, folder_id, path, path_raw, name, name_raw, format, file_size,
                    width, height, color_space, mtime, content_hash, missing
             FROM asset WHERE substr(path, 1, length(?1)) = ?1 ORDER BY id LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![prefix, limit], crate::asset_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Update a source folder in place, retaining its hierarchy and assets.
    pub fn relocate_folder(&self, id: i64, new_path: &str, name: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE folder SET path = ?2, name = ?3 WHERE id = ?1",
            params![id, new_path, name],
        )?;
        Ok(())
    }

    /// Change only the filesystem location and folder assignment.
    pub fn relocate_asset(&self, id: i64, folder: i64, new_path: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE asset SET folder_id = ?2, path = ?3 WHERE id = ?1",
            params![id, folder, new_path],
        )?;
        Ok(())
    }
}

impl Catalog {
    pub fn source_subtree_asset_count(&self, source: i64, path: &str) -> Result<u64> {
        let prefix = format!("{path}/");
        Ok(self.conn.query_row(
            "SELECT count(*) FROM asset JOIN folder ON folder.id = asset.folder_id
             WHERE folder.source_id = ?1
               AND (folder.path = ?2 OR substr(folder.path, 1, length(?3)) = ?3)",
            params![source, path, prefix],
            |row| row.get(0),
        )?)
    }
}

impl Catalog {
    /// Detect case and normalization aliases in a destination folder even
    /// when the corresponding original is offline or missing.
    pub fn asset_name_conflicts(&self, folder: i64, name: &str, except: i64) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM asset WHERE folder_id = ?1 AND id <> ?3
                           AND icatalog_name_eq(name, ?2))",
            )?
            .query_row(params![folder, name, except], |row| row.get(0))?)
    }

    pub fn child_folder_name_conflicts(
        &self,
        parent: i64,
        source: i64,
        name: &str,
    ) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM folder WHERE parent_id = ?1 AND source_id = ?2
                           AND icatalog_name_eq(name, ?3))",
            )?
            .query_row(params![parent, source, name], |row| row.get(0))?)
    }
}
