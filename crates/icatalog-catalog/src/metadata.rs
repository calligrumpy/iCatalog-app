use rusqlite::{params, OptionalExtension};

use crate::{AssetMeta, Catalog, MetadataRaw, Result, Thumbnail};

impl Catalog {
    pub fn insert_thumbnail(&self, t: &Thumbnail) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO thumbnail (asset_id, size_class, source, format, width, height, orientation_applied, bytes, derived_from, generator_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                t.asset_id,
                t.size_class,
                t.source,
                t.format,
                t.width,
                t.height,
                i64::from(t.orientation_applied),
                t.bytes,
                t.derived_from,
                t.generator_version
            ],
        )?;
        Ok(())
    }

    pub fn thumbnail(&self, asset_id: i64, size_class: i64) -> Result<Option<Thumbnail>> {
        self.thumbnail_bounded(asset_id, size_class, usize::MAX)
    }

    /// Read a thumbnail only when its stored blob fits the caller's limit.
    /// SQLite checks the BLOB length before copying the bytes into Rust.
    pub fn thumbnail_bounded(
        &self,
        asset_id: i64,
        size_class: i64,
        max_bytes: usize,
    ) -> Result<Option<Thumbnail>> {
        let max_bytes = i64::try_from(max_bytes).unwrap_or(i64::MAX);
        Ok(self
            .conn
            .query_row(
                "SELECT asset_id, size_class, source, format, width, height, orientation_applied, bytes, derived_from, generator_version
                 FROM thumbnail WHERE asset_id = ?1 AND size_class = ?2 AND length(bytes) <= ?3",
                params![asset_id, size_class, max_bytes],
                |r| {
                    let oa: i64 = r.get(6)?;
                    Ok(Thumbnail {
                        asset_id: r.get(0)?,
                        size_class: r.get(1)?,
                        source: r.get(2)?,
                        format: r.get(3)?,
                        width: r.get(4)?,
                        height: r.get(5)?,
                        orientation_applied: oa != 0,
                        bytes: r.get(7)?,
                        derived_from: r.get(8)?,
                        generator_version: r.get(9)?,
                    })
                },
            )
            .optional()?)
    }

    /// Source file size/time recorded when a thumbnail was generated, without
    /// loading its image bytes during a rescan.
    pub fn thumbnail_derivation(&self, asset_id: i64, size_class: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT derived_from FROM thumbnail WHERE asset_id = ?1 AND size_class = ?2",
                params![asset_id, size_class],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Generator revision without loading thumbnail pixels during a rescan.
    pub fn thumbnail_generator_version(
        &self,
        asset_id: i64,
        size_class: i64,
    ) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT generator_version FROM thumbnail WHERE asset_id=?1 AND size_class=?2",
                params![asset_id, size_class],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Keep a thumbnail's source marker current when only file metadata changed
    /// and the verified content hash still matches the asset.
    pub fn retag_thumbnail(
        &self,
        asset_id: i64,
        size_class: i64,
        derived_from: &str,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE thumbnail SET derived_from = ?3 WHERE asset_id = ?1 AND size_class = ?2",
            params![asset_id, size_class, derived_from],
        )?;
        Ok(())
    }

    pub fn insert_metadata_raw(&self, m: &MetadataRaw) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO metadata_raw (asset_id, scheme, key, seq, value) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![m.asset_id, m.scheme, m.key, m.seq, m.value],
        )?;
        Ok(())
    }

    /// Keep a single raw packet in sync without reading the old blob into
    /// memory. Identical bytes and repeated removals leave the row untouched.
    pub fn set_metadata_packet(
        &self,
        asset_id: i64,
        scheme: &str,
        packet: Option<&[u8]>,
    ) -> Result<bool> {
        let changed = match packet {
            Some(bytes) => self.conn.execute(
                "INSERT INTO metadata_raw (asset_id, scheme, key, seq, value)
                 VALUES (?1, ?2, 'raw', 0, ?3)
                 ON CONFLICT(asset_id, scheme, key, seq) DO UPDATE SET value = excluded.value
                 WHERE metadata_raw.value IS NOT excluded.value",
                params![asset_id, scheme, bytes],
            )?,
            None => self.conn.execute(
                "DELETE FROM metadata_raw
                 WHERE asset_id = ?1 AND scheme = ?2 AND key = 'raw' AND seq = 0",
                params![asset_id, scheme],
            )?,
        };
        Ok(changed != 0)
    }

    /// Remove all extracted rows for one asset and scheme. Used when changed
    /// source bytes no longer contain a previously captured metadata packet.
    pub fn delete_metadata_raw_for_asset_scheme(&self, asset_id: i64, scheme: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM metadata_raw WHERE asset_id = ?1 AND scheme = ?2",
            params![asset_id, scheme],
        )?;
        Ok(())
    }

    pub fn metadata_raw_for_asset(&self, asset_id: i64) -> Result<Vec<MetadataRaw>> {
        self.metadata_raw_query(asset_id, None)
    }

    /// Read one metadata scheme without loading unrelated packets or binary blobs.
    pub fn metadata_raw_for_asset_scheme(
        &self,
        asset_id: i64,
        scheme: &str,
    ) -> Result<Vec<MetadataRaw>> {
        self.metadata_raw_query(asset_id, Some(scheme))
    }

    fn metadata_raw_query(&self, asset_id: i64, scheme: Option<&str>) -> Result<Vec<MetadataRaw>> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, scheme, key, seq, value FROM metadata_raw
             WHERE asset_id = ?1 AND (?2 IS NULL OR scheme = ?2) ORDER BY scheme, key, seq",
        )?;
        let rows = stmt.query_map(params![asset_id, scheme], |r| {
            Ok(MetadataRaw {
                asset_id: r.get(0)?,
                scheme: r.get(1)?,
                key: r.get(2)?,
                seq: r.get(3)?,
                value: r.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_asset_meta(&self, m: &AssetMeta) -> Result<()> {
        self.conn.execute(
            "INSERT INTO asset_meta (asset_id, captured_local, tz_offset_min, make, model, lens, focal_length_mm, f_number, exposure_s, iso, gps_lat, gps_lon, orientation, duration_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(asset_id) DO UPDATE SET
               captured_local = excluded.captured_local,
               tz_offset_min = excluded.tz_offset_min,
               make = excluded.make,
               model = excluded.model,
               lens = excluded.lens,
               focal_length_mm = excluded.focal_length_mm,
               f_number = excluded.f_number,
               exposure_s = excluded.exposure_s,
               iso = excluded.iso,
               gps_lat = excluded.gps_lat,
               gps_lon = excluded.gps_lon,
               orientation = excluded.orientation,
               duration_ms = excluded.duration_ms",
            params![
                m.asset_id,
                m.captured_local,
                m.tz_offset_min,
                m.make,
                m.model,
                m.lens,
                m.focal_length_mm,
                m.f_number,
                m.exposure_s,
                m.iso,
                m.gps_lat,
                m.gps_lon,
                m.orientation,
                m.duration_ms
            ],
        )?;
        Ok(())
    }

    pub fn asset_meta(&self, asset_id: i64) -> Result<Option<AssetMeta>> {
        Ok(self
            .conn
            .query_row(
                "SELECT asset_id, captured_local, tz_offset_min, make, model, lens, focal_length_mm, f_number, exposure_s, iso, gps_lat, gps_lon, orientation, duration_ms
                 FROM asset_meta WHERE asset_id = ?1",
                params![asset_id],
                |r| {
                    Ok(AssetMeta {
                        asset_id: r.get(0)?,
                        captured_local: r.get(1)?,
                        tz_offset_min: r.get(2)?,
                        make: r.get(3)?,
                        model: r.get(4)?,
                        lens: r.get(5)?,
                        focal_length_mm: r.get(6)?,
                        f_number: r.get(7)?,
                        exposure_s: r.get(8)?,
                        iso: r.get(9)?,
                        gps_lat: r.get(10)?,
                        gps_lon: r.get(11)?,
                        orientation: r.get(12)?,
                        duration_ms: r.get(13)?,
                    })
                },
            )
            .optional()?)
    }
}
