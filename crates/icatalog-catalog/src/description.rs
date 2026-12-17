//! Generated text is derived from a specific preview. Stale or malformed
//! records behave like missing results so they can be generated again.

use crate::{valid_preview_hash, Catalog, CatalogError, Result};
use rusqlite::{functions::FunctionFlags, params, types::ValueRef, Connection, OptionalExtension};

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Description {
    pub text: String,
    pub model: String,
    pub asset_uid: String,
    pub source_hash: String,
    pub preview_hash: String,
}

fn valid_field(value: &str, limit: usize) -> bool {
    value.len() <= limit && !value.trim().is_empty() && !value.chars().any(char::is_control)
}

impl Description {
    fn valid(&self) -> bool {
        valid_field(&self.text, 4096)
            && valid_field(&self.model, 256)
            && valid_field(&self.asset_uid, 1024)
            && valid_field(&self.source_hash, 1024)
            && valid_preview_hash(&self.preview_hash)
    }

    fn current(
        record: ValueRef<'_>,
        uid: ValueRef<'_>,
        source: ValueRef<'_>,
        preview: ValueRef<'_>,
    ) -> Option<Self> {
        let bytes = record.as_blob().ok()?;
        if bytes.len() > 16 * 1024 {
            return None;
        }
        let description: Self = serde_json::from_slice(bytes).ok()?;
        (description.valid()
            && description.asset_uid == uid.as_str().ok()?
            && description.source_hash == source.as_str().ok()?
            && description.preview_hash == preview.as_str().ok()?)
        .then_some(description)
    }
}

pub(crate) fn register(conn: &Connection) -> Result<()> {
    conn.create_scalar_function(
        "icatalog_description",
        4,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            Ok(Description::current(
                ctx.get_raw(0),
                ctx.get_raw(1),
                ctx.get_raw(2),
                ctx.get_raw(3),
            )
            .map(|d| d.text))
        },
    )?;
    Ok(())
}

// Filter on byte length in SQLite before materializing the blob. Only the text
// reaches the normal Unicode substring matcher, never model names or hashes.
const RECORD: &str = "
    metadata_raw d JOIN preview p ON p.asset_id=d.asset_id
    WHERE d.asset_id=asset.id AND d.scheme='description' AND d.key='v1' AND d.seq=0
      AND typeof(d.value)='blob' AND length(d.value)<=16384
      AND p.source_hash=asset.content_hash";

impl Catalog {
    pub(crate) fn description_match_sql(&self) -> Result<String> {
        // Recovery can open a backup from before preview storage, without migration.
        if self.schema_version()? < 7 {
            return Ok("icatalog_contains_ci(NULL, ?)".into());
        }
        Ok(format!(
            "EXISTS (SELECT 1 FROM {RECORD} AND icatalog_contains_ci(
                icatalog_description(d.value,asset.uid,asset.content_hash,p.hash), ?))"
        ))
    }

    /// Read a current generated description, including on offline replicas.
    pub fn description(&self, id: i64) -> Result<Option<Description>> {
        if self.schema_version()? < 7 {
            return Ok(None);
        }
        let sql = format!(
            "SELECT d.value,asset.uid,asset.content_hash,p.hash FROM asset, {RECORD} AND asset.id=?1"
        );
        Ok(self
            .conn
            .prepare_cached(&sql)?
            .query_row([id], |row| {
                Ok(Description::current(
                    row.get_ref(0)?,
                    row.get_ref(1)?,
                    row.get_ref(2)?,
                    row.get_ref(3)?,
                ))
            })
            .optional()?
            .flatten())
    }

    /// Check the original selection and both hashes in the same statement as
    /// the write. A reused row ID or a changed preview invalidates the result.
    pub fn store_description(&self, id: i64, description: &Description) -> Result<()> {
        if !description.valid() {
            return Err(CatalogError::InvalidQuery(
                "invalid generated image description",
            ));
        }
        let record = serde_json::to_vec(description)
            .map_err(|_| CatalogError::InvalidQuery("cannot encode generated image description"))?;
        let changed = self.conn.execute(
            "INSERT INTO metadata_raw(asset_id,scheme,key,seq,value)
             SELECT a.id,'description','v1',0,?1 FROM asset a JOIN preview p ON p.asset_id=a.id
             WHERE a.id=?2 AND a.uid=?3 AND a.content_hash=?4 AND p.source_hash=?4 AND p.hash=?5
             ON CONFLICT(asset_id,scheme,key,seq) DO UPDATE SET value=excluded.value",
            params![
                record,
                id,
                description.asset_uid,
                description.source_hash,
                description.preview_hash
            ],
        )?;
        if changed != 1 {
            return Err(CatalogError::InvalidQuery(
                "asset or preview changed during description generation",
            ));
        }
        Ok(())
    }
}
