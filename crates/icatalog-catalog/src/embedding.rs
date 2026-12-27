//! Server-owned image embeddings. Read at most one fixed-size vector at a time.
use crate::{valid_preview_hash, Catalog, CatalogError::InvalidQuery, Result};
use rusqlite::{params, Row};
use sha2::{Digest, Sha256};

pub const EMBEDDING_DIMENSIONS: usize = 768;
const SIZE: usize = EMBEDDING_DIMENSIONS * 4;

// Both score calculation and scoped display use this identity check. The
// external preview bytes themselves need not be cached on this computer.
pub(crate) const CURRENT: &str = "
 FROM asset JOIN image_embedding e ON e.asset_id=asset.id
 AND e.asset_uid=asset.uid AND e.source_hash=asset.content_hash
 JOIN preview p ON p.asset_id=asset.id AND p.source_hash=e.source_hash
 AND p.hash=e.preview_hash
 AND typeof(e.embedding)='blob' AND length(e.embedding)=3072
 AND typeof(e.checksum)='blob' AND length(e.checksum)=32
 AND length(CAST(e.asset_uid AS BLOB)) BETWEEN 1 AND 1024
 AND length(CAST(e.source_hash AS BLOB)) BETWEEN 1 AND 1024
 AND length(CAST(e.preview_hash AS BLOB))=64";

fn valid_vector(v: &[f32]) -> bool {
    v.len() == EMBEDDING_DIMENSIONS && (v.iter().map(|n| n * n).sum::<f32>() - 1.).abs() <= 0.001
}

fn checksum(
    id: i64,
    uid: &str,
    source: &str,
    preview: &str,
    model: &str,
    bytes: &[u8],
) -> [u8; 32] {
    let mut sha = Sha256::new().chain_update(id.to_le_bytes());
    for field in [uid, source, preview, model] {
        sha.update((field.len() as u64).to_le_bytes());
        sha.update(field.as_bytes());
    }
    sha.chain_update(bytes).finalize().into()
}

fn decode(row: &Row<'_>, model: &str) -> Option<([u8; 32], [f32; EMBEDDING_DIMENSIONS])> {
    let uid = row.get_ref(1).ok()?.as_str().ok()?;
    let source = row.get_ref(2).ok()?.as_str().ok()?;
    let hash = row.get_ref(3).ok()?.as_str().ok()?;
    let bytes = row.get_ref(4).ok()?.as_blob().ok()?;
    let digest = checksum(row.get(0).ok()?, uid, source, hash, model, bytes);
    if !valid_preview_hash(hash)
        || bytes.len() != SIZE
        || row.get_ref(5).ok()?.as_blob().ok()? != digest
    {
        return None;
    }
    let mut vector = [0.; EMBEDDING_DIMENSIONS];
    for (n, b) in vector.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *n = f32::from_le_bytes(*b);
    }
    valid_vector(&vector).then_some((digest, vector))
}

impl Catalog {
    /// Fast availability hint for the desktop. Actual reads verify each row.
    pub fn has_embeddings(&self, model: &str) -> Result<bool> {
        if self.schema_version()? < 13 {
            return Ok(false);
        }
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM image_embedding WHERE model=?1)",
            [model],
            |row| row.get(0),
        )?)
    }

    /// Return false from the visitor to stop a long scan early.
    pub fn visit_embeddings(
        &self,
        model: &str,
        visit: impl FnMut(i64, &[u8; 32], &[f32]) -> bool,
    ) -> Result<()> {
        self.read_embeddings(model, None, visit)
    }

    pub fn embedding_current(&self, id: i64, model: &str) -> Result<bool> {
        let mut found = false;
        self.read_embeddings(model, Some(id), |_, _, _| {
            found = true;
            false
        })?;
        Ok(found)
    }

    fn read_embeddings(
        &self,
        model: &str,
        id: Option<i64>,
        mut visit: impl FnMut(i64, &[u8; 32], &[f32]) -> bool,
    ) -> Result<()> {
        if self.schema_version()? < 13 {
            return Ok(());
        }
        let mut sql = format!(
            "SELECT e.asset_id,e.asset_uid,e.source_hash,e.preview_hash,e.embedding,e.checksum
             {CURRENT} WHERE e.model=?1"
        );
        if id.is_some() {
            sql.push_str(" AND e.asset_id=?2");
        }
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = if let Some(id) = id {
            stmt.query(params![model, id])?
        } else {
            stmt.query([model])?
        };
        while let Some(row) = rows.next()? {
            if let Some((key, v)) = decode(row, model) {
                if !visit(row.get(0)?, &key, &v) {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Publish a result only for the original asset, source and preview.
    /// A repeated, byte-identical write is a no-op and returns false.
    pub fn store_embedding(
        &self,
        id: i64,
        uid: &str,
        source: &str,
        preview: &str,
        model: &str,
        vector: &[f32],
    ) -> Result<bool> {
        if id <= 0
            || !(1..=1024).contains(&uid.len())
            || !(1..=1024).contains(&source.len())
            || !valid_preview_hash(preview)
            || !(1..=256).contains(&model.len())
            || model.trim().is_empty()
            || !valid_vector(vector)
        {
            return Err(InvalidQuery("invalid image embedding"));
        }
        let bytes: Vec<_> = vector.iter().flat_map(|v| v.to_le_bytes()).collect();
        let digest = checksum(id, uid, source, preview, model, &bytes);
        let changed = self.conn.execute(
            "INSERT INTO image_embedding(asset_id,asset_uid,source_hash,preview_hash,model,embedding,checksum)
             SELECT a.id,a.uid,a.content_hash,p.hash,?5,?6,?7 FROM asset a JOIN preview p ON p.asset_id=a.id
             WHERE a.id=?1 AND a.uid=?2 AND a.content_hash=?3 AND p.source_hash=?3 AND p.hash=?4
               AND NOT EXISTS(SELECT 1 FROM replica_base)
             ON CONFLICT(asset_id) DO UPDATE SET
              asset_uid=excluded.asset_uid,source_hash=excluded.source_hash,preview_hash=excluded.preview_hash,
              model=excluded.model,embedding=excluded.embedding,checksum=excluded.checksum
             WHERE (asset_uid,source_hash,preview_hash,model,embedding,checksum) IS NOT
               (excluded.asset_uid,excluded.source_hash,excluded.preview_hash,excluded.model,excluded.embedding,excluded.checksum)",
            params![id, uid, source, preview, model, bytes, digest],
        )?;
        if changed == 0 {
            let same: bool = self.conn.query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 {CURRENT}
                          WHERE e.asset_id=?1 AND e.asset_uid=?2 AND e.source_hash=?3
                          AND e.preview_hash=?4 AND e.model=?5 AND e.embedding=?6 AND e.checksum=?7
                          AND NOT EXISTS(SELECT 1 FROM replica_base))"
                ),
                params![id, uid, source, preview, model, bytes, digest],
                |r| r.get(0),
            )?;
            if !same {
                return Err(InvalidQuery(
                    "asset or preview changed, or catalogue is a replica",
                ));
            }
        }
        Ok(changed != 0)
    }
}
