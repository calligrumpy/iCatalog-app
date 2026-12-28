//! Filtered asset queries and aggregate statistics.

use std::collections::{HashMap, HashSet};

use rusqlite::types::Value;

use crate::{asset_from_row, Asset, Catalog, Result};

/// Filters for [`Catalog::query_assets`]. All filters intersect except that
/// `ranked` and `text_like` match either set of assets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetQuery {
    /// Case-insensitive substring matched against name, path or current generated description.
    pub text_like: Option<String>,
    /// Up to 100 unique positive asset IDs in relevance order. These precede
    /// remaining text matches. Resolve IDs and query in the same read snapshot.
    pub ranked: Vec<i64>,
    /// Case-insensitive substring matched against the current generated description alone.
    pub description_like: Option<String>,
    /// Case-insensitive substring matched against `asset.name`.
    pub name_like: Option<String>,
    /// Case-insensitive substring matched against `asset.path`.
    pub path_like: Option<String>,
    /// Exact keyword name; the asset must have this keyword.
    pub keyword: Option<String>,
    /// Restrict to members of one manual or Smart Collection.
    pub collection_id: Option<i64>,
    /// Match members of any listed collection, without duplicate assets.
    /// An empty list matches nothing; at most 32,000 ids are supported.
    pub collection_ids: Option<Vec<i64>>,
    /// Minimum rating, inclusive; missing annotations count as rating zero.
    pub min_rating: Option<i64>,
    /// Exact label; missing annotations count as label zero.
    pub label: Option<i64>,
    /// Filter by folder id; exact unless `folder_recursive` is true.
    pub folder_id: Option<i64>,
    /// Include descendants of `folder_id` using catalogue parent links, not paths.
    /// Ignored without a folder id or when `folder_id_null` is true.
    pub folder_recursive: bool,
    /// If true, match assets with folder_id IS NULL (takes precedence when filtering unassigned).
    pub folder_id_null: Option<bool>,
    /// Restrict to assets in folders belonging to any of these sources (device/volume view).
    /// An empty list matches nothing.
    pub source_ids: Option<Vec<i64>>,
    /// Inclusive lower bound on `asset_meta.captured_local` (ISO-8601 string, lexical compare).
    pub captured_from: Option<String>,
    /// Inclusive upper bound on `asset_meta.captured_local`.
    pub captured_to: Option<String>,
    /// Max rows (negative treated as "no limit").
    pub limit: Option<i64>,
    /// Rows to skip (NULL/negative treated as 0).
    pub offset: Option<i64>,
}

/// Aggregate counts for a catalogue.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CatalogStats {
    pub assets: i64,
    pub folders: i64,
    pub collections: i64,
    pub keywords: i64,
    pub thumbnails: i64,
    pub generation: Option<i64>,
    pub schema_version: i64,
}

/// One bounded result window and the number of assets matching its filters.
#[derive(Debug, Clone)]
pub struct AssetPage {
    pub assets: Vec<Asset>,
    /// Assigned category IDs keyed by asset ID. Uncategorised assets are omitted.
    pub labels: HashMap<i64, i64>,
    /// Assets on this page whose current generated description matched `text_like`.
    pub description_matches: HashSet<i64>,
    pub total: i64,
}

fn asset_filter(catalog: &Catalog, q: &AssetQuery) -> Result<(String, Vec<Value>)> {
    let mut where_sql = String::from("WHERE 1=1");
    let mut args: Vec<Value> = Vec::new();
    if !q.ranked.is_empty() || q.text_like.is_some() {
        where_sql.push_str(" AND (");
        if !q.ranked.is_empty() {
            let mut seen = HashSet::new();
            if q.ranked.len() > 100 || q.ranked.iter().any(|&id| id <= 0 || !seen.insert(id)) {
                return Err(crate::CatalogError::InvalidQuery(
                    "ranked search requires at most 100 distinct positive asset IDs",
                ));
            }
            // Only decimal i64 literals. Leave SQLite's bound variables for
            // large multi-Collection and device selections.
            let ids = q.ranked.iter().map(i64::to_string).collect::<Vec<_>>();
            where_sql.push_str(&format!("asset.id IN ({})", ids.join(",")));
            if q.text_like.is_some() {
                where_sql.push_str(" OR ");
            }
        }
        if let Some(t) = &q.text_like {
            where_sql
                .push_str("icatalog_contains_ci(name, ?) OR icatalog_contains_ci(path, ?) OR ");
            where_sql.push_str(&catalog.description_match_sql()?);
            args.push(Value::Text(t.clone()));
            args.push(Value::Text(t.clone()));
            args.push(Value::Text(t.clone()));
        }
        where_sql.push(')');
    }
    if let Some(t) = &q.description_like {
        where_sql.push_str(" AND ");
        where_sql.push_str(&catalog.description_match_sql()?);
        args.push(Value::Text(t.clone()));
    }
    if let Some(t) = &q.name_like {
        where_sql.push_str(" AND icatalog_contains_ci(name, ?)");
        args.push(Value::Text(t.clone()));
    }
    if let Some(t) = &q.path_like {
        where_sql.push_str(" AND icatalog_contains_ci(path, ?)");
        args.push(Value::Text(t.clone()));
    }
    if let Some(k) = &q.keyword {
        where_sql.push_str(
            " AND EXISTS (SELECT 1 FROM asset_keyword ak JOIN keyword k ON k.id = ak.keyword_id WHERE ak.asset_id = asset.id AND k.name = ?)",
        );
        args.push(Value::Text(k.clone()));
    }
    if let Some(id) = q.collection_id {
        where_sql.push_str(&format!(" AND EXISTS (SELECT 1 FROM collection c LEFT JOIN smart_collection sc ON sc.collection_id=c.id WHERE c.id=? AND {})", crate::smart::membership_sql()));
        args.push(Value::Integer(id));
    }
    if let Some(ids) = &q.collection_ids {
        if ids.len() > 32_000 {
            return Err(crate::CatalogError::InvalidQuery(
                "select at most 32000 collections at once",
            ));
        }
        if ids.is_empty() {
            where_sql.push_str(" AND 0");
        } else {
            let marks = std::iter::repeat_n("?", ids.len())
                .collect::<Vec<_>>()
                .join(",");
            where_sql.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM collection c LEFT JOIN smart_collection sc ON sc.collection_id=c.id WHERE c.id IN ({marks}) AND {})", crate::smart::membership_sql()
            ));
            args.extend(ids.iter().copied().map(Value::Integer));
        }
    }
    if let Some(r) = q.min_rating {
        where_sql.push_str(
            " AND COALESCE((SELECT rating FROM annotation WHERE asset_id = asset.id), 0) >= ?",
        );
        args.push(Value::Integer(r));
    }
    if let Some(l) = q.label {
        where_sql.push_str(
            " AND COALESCE((SELECT label FROM annotation WHERE asset_id = asset.id), 0) = ?",
        );
        args.push(Value::Integer(l));
    }
    if q.folder_id_null == Some(true) {
        where_sql.push_str(" AND asset.folder_id IS NULL");
    } else if let Some(fid) = q.folder_id {
        if q.folder_recursive {
            // UNION deduplicates visited ids, so even cyclic parent links terminate.
            where_sql.push_str(
                " AND asset.folder_id IN (
                    WITH RECURSIVE subtree(id) AS (
                        SELECT id FROM folder WHERE id = ?
                        UNION
                        SELECT f.id FROM folder f JOIN subtree s ON f.parent_id = s.id
                    ) SELECT id FROM subtree
                )",
            );
        } else {
            where_sql.push_str(" AND asset.folder_id = ?");
        }
        args.push(Value::Integer(fid));
    }
    if let Some(sids) = &q.source_ids {
        if sids.is_empty() {
            where_sql.push_str(" AND 0");
        } else {
            let marks = std::iter::repeat_n("?", sids.len())
                .collect::<Vec<_>>()
                .join(",");
            where_sql.push_str(&format!(
                " AND asset.folder_id IN (SELECT id FROM folder WHERE source_id IN ({marks}))"
            ));
            for sid in sids {
                args.push(Value::Integer(*sid));
            }
        }
    }
    if let Some(d) = &q.captured_from {
        where_sql.push_str(
            " AND EXISTS (SELECT 1 FROM asset_meta m WHERE m.asset_id = asset.id AND m.captured_local >= ?)",
        );
        args.push(Value::Text(d.clone()));
    }
    if let Some(d) = &q.captured_to {
        where_sql.push_str(
            " AND EXISTS (SELECT 1 FROM asset_meta m WHERE m.asset_id = asset.id AND m.captured_local <= ?)",
        );
        args.push(Value::Text(d.clone()));
    }
    Ok((where_sql, args))
}

const ASSET_COLUMNS: &str = "id, uid, folder_id, path, path_raw, name, name_raw, format, file_size, width, height, color_space, mtime, content_hash, missing";

fn asset_select(catalog: &Catalog, q: &AssetQuery, columns: &str) -> Result<(String, Vec<Value>)> {
    let (where_sql, mut args) = asset_filter(catalog, q)?;
    let mut sql = format!("SELECT {columns} FROM asset {where_sql} ORDER BY ");
    if !q.ranked.is_empty() {
        sql.push_str("CASE asset.id");
        for (rank, id) in q.ranked.iter().enumerate() {
            sql.push_str(&format!(" WHEN {id} THEN {rank}"));
        }
        sql.push_str(&format!(" ELSE {} END, ", q.ranked.len()));
    }
    sql.push_str("asset.id");
    let limit = q.limit.filter(|n| *n >= 0);
    let offset = q.offset.filter(|o| *o > 0);
    match (limit, offset) {
        (Some(n), Some(o)) => {
            sql.push_str(" LIMIT ? OFFSET ?");
            args.push(Value::Integer(n));
            args.push(Value::Integer(o));
        }
        (Some(n), None) => {
            sql.push_str(" LIMIT ?");
            args.push(Value::Integer(n));
        }
        (None, Some(o)) => {
            sql.push_str(" LIMIT -1 OFFSET ?");
            args.push(Value::Integer(o));
        }
        (None, None) => {}
    }
    Ok((sql, args))
}

impl Catalog {
    /// Stream current embedding identities for matching assets before paging.
    /// Callers ranking a scope omit `text_like` and `ranked` from this query.
    pub fn visit_embedding_keys(
        &self,
        q: &AssetQuery,
        model: &str,
        mut visit: impl FnMut(i64, &[u8; 32]),
    ) -> Result<()> {
        if self.schema_version()? < 13 {
            return Ok(());
        }
        let (where_sql, mut args) = asset_filter(self, q)?;
        args.push(Value::Text(model.to_owned()));
        let sql = format!(
            "SELECT asset.id, e.checksum {} {where_sql} AND asset.id > 0 AND e.model=?",
            crate::embedding::CURRENT
        );
        let mut stmt = self.connection().prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
        while let Some(row) = rows.next()? {
            let Ok(bytes) = row.get_ref(1)?.as_blob() else {
                continue;
            };
            if let Ok(key) = bytes.try_into() {
                visit(row.get(0)?, key);
            }
        }
        Ok(())
    }

    /// Count assets matching the same predicates as [`Self::query_assets`].
    /// The query's row limit and offset do not affect this count.
    pub fn count_assets(&self, q: &AssetQuery) -> Result<i64> {
        let (where_sql, args) = asset_filter(self, q)?;
        let sql = format!("SELECT COUNT(*) FROM asset {where_sql}");
        Ok(self
            .connection()
            .query_row(&sql, rusqlite::params_from_iter(args.iter()), |row| {
                row.get(0)
            })?)
    }

    /// Return at most 512 assets from a stable query window in result order.
    /// The explicit offset and limit replace any paging fields in `q`.
    pub fn query_assets_page(&self, q: &AssetQuery, offset: i64, limit: i64) -> Result<AssetPage> {
        if offset < 0 || !(1..=512).contains(&limit) {
            return Err(crate::CatalogError::InvalidQuery(
                "asset page requires nonnegative offset and limit from 1 to 512",
            ));
        }
        let total = self.count_assets(q)?;
        let mut page_query = q.clone();
        page_query.offset = Some(offset);
        page_query.limit = Some(limit);
        let mut labels = HashMap::new();
        let (assets, description_matches) = self.search_rows(&page_query, Some(&mut labels))?;
        Ok(AssetPage {
            assets,
            labels,
            description_matches,
            total,
        })
    }

    /// List results and the IDs whose current generated description matched
    /// `text_like`, including rows that also matched a name, path or ranked ID.
    pub fn query_assets_with_description_matches(
        &self,
        q: &AssetQuery,
    ) -> Result<(Vec<Asset>, HashSet<i64>)> {
        self.search_rows(q, None)
    }

    fn search_rows(
        &self,
        q: &AssetQuery,
        mut labels: Option<&mut HashMap<i64, i64>>,
    ) -> Result<(Vec<Asset>, HashSet<i64>)> {
        let mut columns = ASSET_COLUMNS.to_owned();
        if labels.is_some() {
            columns
                .push_str(", (SELECT label FROM annotation WHERE asset_id=asset.id) AS category");
        }
        if q.text_like.is_some() {
            columns.push_str(&format!(
                ", {} AS description_match",
                self.description_match_sql()?
            ));
        }
        let (sql, mut args) = asset_select(self, q, &columns)?;
        if let Some(text) = &q.text_like {
            // The projection's parameter precedes the filter and paging parameters.
            args.insert(0, Value::Text(text.clone()));
        }
        let mut stmt = self.connection().prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
        let mut assets = Vec::new();
        let mut description_matches = HashSet::new();
        while let Some(row) = rows.next()? {
            let asset = asset_from_row(row)?;
            if let Some(labels) = &mut labels {
                if let Some(label) = row.get::<_, Option<i64>>("category")?.filter(|&id| id != 0) {
                    labels.insert(asset.id, label);
                }
            }
            if q.text_like.is_some() && row.get::<_, bool>("description_match")? {
                description_matches.insert(asset.id);
            }
            assets.push(asset);
        }
        Ok((assets, description_matches))
    }

    /// List matching assets, ranked IDs first and remaining matches by ID.
    pub fn query_assets(&self, q: &AssetQuery) -> Result<Vec<Asset>> {
        let (sql, args) = asset_select(self, q, ASSET_COLUMNS)?;
        let mut stmt = self.connection().prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), asset_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Snapshot the identities needed for a resumable description batch without
    /// keeping an open read transaction during inference.
    pub fn description_targets(
        &self,
        q: &AssetQuery,
    ) -> Result<Vec<(i64, String, Option<String>)>> {
        use crate::CatalogError::InvalidQuery;
        let (sql, args) = asset_select(self, q, "id, uid, content_hash")?;
        let mut statement = self.conn.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params_from_iter(args))?;
        let mut targets = Vec::new();
        let mut budget = 128 * 1024 * 1024usize;
        while let Some(row) = rows.next()? {
            let invalid = || InvalidQuery("invalid asset identity for description generation");
            let uid = row.get_ref(1)?.as_str().map_err(|_| invalid())?;
            let hash = row.get_ref(2)?.as_str_or_null().map_err(|_| invalid())?;
            if uid.is_empty() || uid.len() > 1024 || hash.is_some_and(|h| h.len() > 1024) {
                return Err(invalid());
            }
            let size = std::mem::size_of::<(i64, String, Option<String>)>()
                + uid.len()
                + hash.map_or(0, str::len);
            if targets.len() >= 1_000_000 || size > budget {
                return Err(InvalidQuery(
                    "description batch is too large; select fewer assets",
                ));
            }
            budget -= size;
            targets.push((row.get(0)?, uid.to_owned(), hash.map(str::to_owned)));
        }
        Ok(targets)
    }

    /// Aggregate counts for the catalogue.
    pub fn stats(&self) -> Result<CatalogStats> {
        let conn = self.connection();
        Ok(CatalogStats {
            assets: conn.query_row("SELECT COUNT(*) FROM asset", [], |r| r.get(0))?,
            folders: conn.query_row("SELECT COUNT(*) FROM folder", [], |r| r.get(0))?,
            collections: conn.query_row("SELECT COUNT(*) FROM collection", [], |r| r.get(0))?,
            keywords: conn.query_row("SELECT COUNT(*) FROM keyword", [], |r| r.get(0))?,
            thumbnails: conn.query_row("SELECT COUNT(*) FROM thumbnail", [], |r| r.get(0))?,
            generation: self.generation()?,
            schema_version: self.schema_version()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Annotation, AssetMeta, Thumbnail};

    fn mk(uid: &str, path: &str, name: &str) -> Asset {
        Asset {
            id: 0,
            uid: uid.into(),
            folder_id: None,
            path: path.into(),
            path_raw: None,
            name: name.into(),
            name_raw: None,
            format: None,
            file_size: None,
            width: None,
            height: None,
            color_space: None,
            mtime: None,
            content_hash: None,
            missing: false,
        }
    }

    fn setup() -> (Catalog, Vec<i64>) {
        let c = Catalog::open_in_memory().unwrap();
        c.insert_catalogue("cat", "2026-01-01T00:00:00Z").unwrap();
        let ids = vec![
            c.insert_asset(&mk("u1", "pics/Beach/one.jpg", "one.jpg"))
                .unwrap(),
            c.insert_asset(&mk("u2", "pics/city/Two.png", "Two.png"))
                .unwrap(),
            c.insert_asset(&mk("u3", "docs/three.tif", "three.tif"))
                .unwrap(),
        ];
        (c, ids)
    }

    fn ids(v: Vec<Asset>) -> Vec<i64> {
        v.into_iter().map(|a| a.id).collect()
    }

    fn ann(asset_id: i64, rating: i64, label: i64) -> Annotation {
        Annotation {
            asset_id,
            rating,
            label,
            caption: None,
            headline: None,
            creator: None,
            copyright: None,
            updated_utc: None,
        }
    }

    fn meta(asset_id: i64, captured: Option<&str>) -> AssetMeta {
        AssetMeta {
            asset_id,
            captured_local: captured.map(String::from),
            tz_offset_min: None,
            make: None,
            model: None,
            lens: None,
            focal_length_mm: None,
            f_number: None,
            exposure_s: None,
            iso: None,
            gps_lat: None,
            gps_lon: None,
            orientation: None,
            duration_ms: None,
        }
    }

    #[test]
    fn no_filters_returns_all_ordered() {
        let (c, i) = setup();
        assert_eq!(ids(c.query_assets(&AssetQuery::default()).unwrap()), i);
    }

    #[test]
    fn ranked_search_combines_literal_matches_before_paging_and_respects_scope() {
        let (c, i) = setup();
        let mut q = AssetQuery {
            ranked: vec![i[2], i[1]],
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[2], i[1]]);
        q.text_like = Some("pics".into());
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[2], i[1], i[0]]);
        q.limit = Some(1);
        q.offset = Some(1);
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[1]]);
        assert_eq!(c.count_assets(&q).unwrap(), 3);
        let album = c.insert_collection("subset").unwrap();
        for id in [i[0], i[2]] {
            c.add_to_collection(album, id).unwrap();
        }
        q.collection_ids = Some(vec![album]);
        let first = c.query_assets_page(&q, 0, 1).unwrap();
        assert_eq!(first.total, 2);
        assert_eq!(ids(first.assets), vec![i[2]]);
        assert_eq!(
            ids(c.query_assets_page(&q, 1, 1).unwrap().assets),
            vec![i[0]]
        );
        c.set_annotation(&ann(i[0], 5, 1)).unwrap();
        q.min_rating = Some(4);
        assert_eq!(
            ids(c.query_assets_page(&q, 0, 1).unwrap().assets),
            vec![i[0]]
        );
    }

    #[test]
    fn ranked_search_validates_ids_and_preserves_large_collection_selections() {
        let (c, i) = setup();
        for ranked in [vec![0], vec![-1], vec![i[0], i[0]], (1..=101).collect()] {
            let q = AssetQuery {
                ranked,
                ..Default::default()
            };
            assert!(matches!(
                c.count_assets(&q),
                Err(crate::CatalogError::InvalidQuery(_))
            ));
        }
        let album = c.insert_collection("subset").unwrap();
        c.add_to_collection(album, i[0]).unwrap();
        let q = AssetQuery {
            collection_ids: Some(vec![album; 32_000]),
            ranked: (1..=100).collect(),
            text_like: Some("none".into()),
            ..Default::default()
        };
        assert_eq!(
            ids(c.query_assets_page(&q, 0, 1).unwrap().assets),
            vec![i[0]]
        );
    }

    #[test]
    fn search_streams_matching_current_embeddings_before_paging() {
        let (c, i) = setup();
        let hash = "ab".repeat(32);
        c.store_preview_blob(&hash, None).unwrap();
        for &id in &i {
            let mut a = c.asset(id).unwrap().unwrap();
            a.content_hash = Some(format!("source-{id}"));
            c.update_asset(&a).unwrap();
            c.store_preview(&crate::Preview {
                asset_id: id,
                hash: hash.clone(),
                width: 1,
                height: 1,
                source_hash: format!("source-{id}"),
            })
            .unwrap();
            let mut vector = [0.; crate::EMBEDDING_DIMENSIONS];
            vector[0] = 1.;
            c.store_embedding(
                id,
                &a.uid,
                &format!("source-{id}"),
                &hash,
                "fixture",
                &vector,
            )
            .unwrap();
        }
        c.connection()
            .execute(
                "UPDATE preview SET source_hash='stale' WHERE asset_id=?1",
                [i[1]],
            )
            .unwrap();
        let mut q = AssetQuery {
            limit: Some(0),
            offset: Some(10),
            ..Default::default()
        };
        let visit = |q: &AssetQuery| {
            let mut found = Vec::new();
            c.visit_embedding_keys(q, "fixture", |id, _| {
                found.push(id);
            })
            .unwrap();
            found.sort_unstable();
            found
        };
        assert_eq!(visit(&q), vec![i[0], i[2]]);
        let album = c.insert_collection("subset").unwrap();
        c.add_to_collection(album, i[0]).unwrap();
        q.collection_id = Some(album);
        assert_eq!(visit(&q), vec![i[0]]);
        c.connection()
            .execute_batch("PRAGMA foreign_keys=OFF; UPDATE preview SET hash='bad'")
            .unwrap();
        assert!(visit(&q).is_empty());
    }

    #[test]
    fn text_name_path_filters() {
        let (c, i) = setup();
        let q = |f: fn(&mut AssetQuery)| {
            let mut q = AssetQuery::default();
            f(&mut q);
            ids(c.query_assets(&q).unwrap())
        };
        assert_eq!(q(|q| q.text_like = Some("TWO".into())), vec![i[1]]);
        assert_eq!(q(|q| q.text_like = Some("docs".into())), vec![i[2]]);
        assert!(q(|q| q.text_like = Some("zzz".into())).is_empty());
        assert_eq!(q(|q| q.name_like = Some(".jpg".into())), vec![i[0]]);
        assert!(q(|q| q.name_like = Some("docs".into())).is_empty());
        assert_eq!(q(|q| q.path_like = Some("beach".into())), vec![i[0]]);
        assert!(q(|q| q.path_like = Some("three.tif2".into())).is_empty());
    }

    #[test]
    fn unicode_case_variants_match_names_and_paths() {
        let c = Catalog::open_in_memory().unwrap();
        c.insert_catalogue("unicode-search", "t").unwrap();
        let name_id = c
            .insert_asset(&mk("name", "/photos/café.jpg", "café.jpg"))
            .unwrap();
        let path_id = c
            .insert_asset(&mk("path", "/Été/summer.jpg", "summer.jpg"))
            .unwrap();
        let sigma_id = c
            .insert_asset(&mk("sigma", "/photos/ΟΣ.jpg", "ΟΣ.jpg"))
            .unwrap();
        let sharp_s_id = c
            .insert_asset(&mk("sharp-s", "/photos/Straße.jpg", "Straße.jpg"))
            .unwrap();

        let q = AssetQuery {
            text_like: Some("CAFÉ".into()),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![name_id]);
        let q = AssetQuery {
            name_like: Some("CAFÉ".into()),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![name_id]);
        let q = AssetQuery {
            path_like: Some("été".into()),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![path_id]);
        let q = AssetQuery {
            text_like: Some("ΟΣ".into()),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![sigma_id]);
        let q = AssetQuery {
            text_like: Some("STRASSE".into()),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![sharp_s_id]);
    }

    #[test]
    fn keyword_filter() {
        let (c, i) = setup();
        let k = c.ensure_keyword("sunset", None).unwrap();
        c.add_asset_keyword(i[0], k).unwrap();
        c.add_asset_keyword(i[2], k).unwrap();
        let q = AssetQuery {
            keyword: Some("sunset".into()),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[0], i[2]]);
        let q = AssetQuery {
            keyword: Some("nope".into()),
            ..Default::default()
        };
        assert!(c.query_assets(&q).unwrap().is_empty());
    }

    #[test]
    fn collection_membership_composes_with_filters_and_paging() {
        let (c, i) = setup();
        let album = c.insert_collection("Album").unwrap();
        let other = c.insert_collection("Other").unwrap();
        for id in [i[0], i[2], i[0]] {
            c.add_to_collection(album, id).unwrap();
        }
        c.add_to_collection(other, i[0]).unwrap();
        assert_eq!(c.asset_collection_ids(i[0]).unwrap(), vec![album, other]);
        assert_eq!(c.all_collections().unwrap().len(), 2);
        let mut q = AssetQuery {
            collection_id: Some(album),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[0], i[2]]);
        assert_eq!(c.count_assets(&q).unwrap(), 2);
        assert_eq!(
            ids(c.query_assets_page(&q, 1, 1).unwrap().assets),
            vec![i[2]]
        );
        q.limit = Some(1);
        q.offset = Some(1);
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[2]]);
        q.limit = None;
        q.offset = None;
        q.text_like = Some("beach".into());
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[0]]);
        assert_eq!(c.count_assets(&q).unwrap(), 1);
        q.text_like = None;
        let keyword = c.ensure_keyword("keep", None).unwrap();
        c.add_asset_keyword(i[2], keyword).unwrap();
        c.set_annotation(&ann(i[2], 5, 2)).unwrap();
        q.keyword = Some("keep".into());
        q.min_rating = Some(4);
        q.label = Some(2);
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[2]]);
        c.remove_from_collection(album, i[2]).unwrap();
        assert!(c.query_assets(&q).unwrap().is_empty());
        assert_eq!(c.count_assets(&q).unwrap(), 0);
        assert_eq!(c.collection_assets(other).unwrap(), vec![i[0]]);
        c.connection()
            .execute("DELETE FROM asset WHERE id = ?1", [i[0]])
            .unwrap();
        assert!(c.collection_assets(album).unwrap().is_empty());
        assert!(c.collection_assets(other).unwrap().is_empty());
        assert_eq!(c.all_collections().unwrap().len(), 2);
    }

    #[test]
    fn multiple_collection_filter_unions_without_duplicates_and_composes() {
        let (c, i) = setup();
        let a = c.insert_collection("A").unwrap();
        let b = c.insert_collection("B").unwrap();
        for (collection, asset) in [(a, i[0]), (a, i[1]), (b, i[1]), (b, i[2])] {
            c.add_to_collection(collection, asset).unwrap();
        }
        let mut q = AssetQuery {
            collection_ids: Some(vec![a, b, a]),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), i);
        q.limit = Some(1);
        q.offset = Some(1);
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[1]]);
        q.limit = None;
        q.offset = None;
        q.text_like = Some("three".into());
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[2]]);
        q.text_like = None;
        c.set_annotation(&ann(i[1], 5, 2)).unwrap();
        q.min_rating = Some(4);
        q.label = Some(2);
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[1]]);
        q.min_rating = None;
        q.label = None;
        q.collection_id = Some(a);
        q.collection_ids = Some(vec![b]);
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[1]]);
        q.collection_id = None;
        q.collection_ids = Some(vec![]);
        assert!(c.query_assets(&q).unwrap().is_empty());
        q.collection_ids = Some(vec![i64::MIN, i64::MAX]);
        assert!(c.query_assets(&q).unwrap().is_empty());
        q.collection_ids = Some(vec![a; 32_001]);
        assert!(matches!(
            c.query_assets(&q),
            Err(crate::CatalogError::InvalidQuery(_))
        ));
    }

    #[test]
    fn rating_and_label_filters() {
        let (c, i) = setup();
        c.set_annotation(&ann(i[0], 5, 2)).unwrap();
        c.set_annotation(&ann(i[1], 3, 7)).unwrap();
        let q = AssetQuery {
            min_rating: Some(4),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[0]]);
        let q = AssetQuery {
            min_rating: Some(3),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[0], i[1]]);
        let q = AssetQuery {
            label: Some(7),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[1]]);
    }

    #[test]
    fn zero_rating_and_label_include_assets_without_annotation() {
        let (c, i) = setup();
        c.set_annotation(&ann(i[0], 5, 2)).unwrap();
        c.set_annotation(&ann(i[1], 0, 0)).unwrap();
        let mut q = AssetQuery {
            min_rating: Some(0),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), i);
        q.label = Some(0);
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[1], i[2]]);
        q.min_rating = None;
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[1], i[2]]);
    }

    #[test]
    fn captured_range() {
        let (c, i) = setup();
        c.upsert_asset_meta(&meta(i[0], Some("2020-06-01T00:00:00Z")))
            .unwrap();
        c.upsert_asset_meta(&meta(i[1], Some("2021-06-01T00:00:00Z")))
            .unwrap();
        c.upsert_asset_meta(&meta(i[2], None)).unwrap();
        let q = AssetQuery {
            captured_from: Some("2020-06-01T00:00:00Z".into()),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[0], i[1]]);
        let q = AssetQuery {
            captured_to: Some("2020-12-31T00:00:00Z".into()),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[0]]);
        let q = AssetQuery {
            captured_from: Some("2021-01-01T00:00:00Z".into()),
            captured_to: Some("2021-12-31T00:00:00Z".into()),
            ..Default::default()
        };
        assert_eq!(ids(c.query_assets(&q).unwrap()), vec![i[1]]);
    }

    #[test]
    fn source_filter_selects_a_device() {
        let (c, i) = setup();
        let s1 = c.ensure_source("local", "P1", "/a", "/a", "t").unwrap();
        let s2 = c.ensure_source("network", "N", "/b", "/b", "t").unwrap();
        let f1 = c.insert_folder_at(None, Some(s1), "P1", Some("")).unwrap();
        let f2 = c.insert_folder_at(None, Some(s2), "N", Some("")).unwrap();
        for (idx, fid) in [(0, f1), (2, f2)] {
            let mut a = c.asset(i[idx]).unwrap().unwrap();
            a.folder_id = Some(fid);
            c.update_asset(&a).unwrap();
        }
        let run = |sids: Option<Vec<i64>>| {
            ids(c
                .query_assets(&AssetQuery {
                    source_ids: sids,
                    ..Default::default()
                })
                .unwrap())
        };
        assert_eq!(run(Some(vec![s1])), vec![i[0]]);
        assert_eq!(run(Some(vec![s1, s2])), vec![i[0], i[2]]);
        assert!(run(Some(vec![])).is_empty());
        assert_eq!(run(None), i);
    }

    #[test]
    fn paging() {
        let (c, i) = setup();
        let run = |limit, offset| {
            ids(c
                .query_assets(&AssetQuery {
                    limit,
                    offset,
                    ..Default::default()
                })
                .unwrap())
        };
        assert_eq!(run(Some(2), None), vec![i[0], i[1]]);
        assert_eq!(run(Some(2), Some(1)), vec![i[1], i[2]]);
        assert_eq!(run(None, Some(2)), vec![i[2]]);
        assert_eq!(run(Some(-1), Some(-5)), i);
        assert!(run(Some(0), None).is_empty());
    }

    #[test]
    fn bounded_pages_and_counts_share_filters_and_ignore_legacy_paging() {
        let (c, i) = setup();
        let q = AssetQuery {
            name_like: Some("o".into()),
            limit: Some(0),
            offset: Some(99),
            ..Default::default()
        };
        assert_eq!(c.count_assets(&q).unwrap(), 2);
        let first = c.query_assets_page(&q, 0, 1).unwrap();
        assert_eq!(first.total, 2);
        assert_eq!(ids(first.assets), vec![i[0]]);
        let second = c.query_assets_page(&q, 1, 1).unwrap();
        assert_eq!(second.total, 2);
        assert_eq!(ids(second.assets), vec![i[1]]);
        let beyond = c.query_assets_page(&q, 2, 1).unwrap();
        assert_eq!(beyond.total, 2);
        assert!(beyond.assets.is_empty());
        for (offset, limit) in [(-1, 1), (0, 0), (0, 513), (i64::MAX, -1)] {
            assert!(matches!(
                c.query_assets_page(&q, offset, limit),
                Err(crate::CatalogError::InvalidQuery(_))
            ));
        }
    }

    #[test]
    fn stats_counts() {
        let (c, i) = setup();
        c.insert_folder(None, "f").unwrap();
        c.insert_collection("col").unwrap();
        c.ensure_keyword("k", None).unwrap();
        c.insert_thumbnail(&Thumbnail {
            asset_id: i[0],
            size_class: 1,
            source: "s".into(),
            format: "jpeg".into(),
            width: 1,
            height: 1,
            orientation_applied: false,
            bytes: vec![1],
            derived_from: None,
            generator_version: 1,
        })
        .unwrap();
        let s = c.stats().unwrap();
        assert_eq!(s.assets, 3);
        assert_eq!(s.folders, 1);
        assert_eq!(s.collections, 1);
        assert_eq!(s.keywords, 1);
        assert_eq!(s.thumbnails, 1);
        assert_eq!(s.generation, c.generation().unwrap());
        assert_eq!(s.schema_version, 13);
    }
}
