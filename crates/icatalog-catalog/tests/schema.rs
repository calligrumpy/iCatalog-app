#![cfg(test)]

use icatalog_catalog::*;

#[test]
fn adopting_reserved_connection_preserves_lock_and_connection_invariants() {
    let path = tmp("adopt-reserved");
    let original = Catalog::open(&path).unwrap();
    original.insert_catalogue("reserved", "today").unwrap();
    drop(original);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON; BEGIN IMMEDIATE;")
        .unwrap();
    let adopted = Catalog::from_existing_connection(conn).unwrap();
    assert!(!adopted.connection().is_autocommit());
    let matches: bool = adopted
        .connection()
        .query_row(
            "SELECT icatalog_contains_ci('Straße', 'STRASSE')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(matches);
    assert!(adopted
        .connection()
        .execute(
            "INSERT INTO folder(id,parent_id,name) VALUES(1,999,'orphan')",
            []
        )
        .is_err());
    let competing = rusqlite::Connection::open(&path).unwrap();
    competing.busy_timeout(std::time::Duration::ZERO).unwrap();
    assert!(competing.execute_batch("BEGIN IMMEDIATE").is_err());
    adopted.connection().execute_batch("ROLLBACK").unwrap();
    competing
        .execute_batch("BEGIN IMMEDIATE; ROLLBACK")
        .unwrap();
    drop(competing);
    drop(adopted);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn adopting_reserved_connection_rejects_disabled_foreign_keys() {
    let path = tmp("adopt-no-fk");
    let original = Catalog::open(&path).unwrap();
    original.insert_catalogue("reserved", "today").unwrap();
    drop(original);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=OFF; BEGIN IMMEDIATE")
        .unwrap();
    assert!(matches!(
        Catalog::from_existing_connection(conn),
        Err(CatalogError::InvalidQuery(_))
    ));
    let reopened = Catalog::open_existing(&path).unwrap();
    reopened
        .connection()
        .execute_batch("BEGIN IMMEDIATE; ROLLBACK")
        .unwrap();
    drop(reopened);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn adopting_existing_connection_never_migrates_an_older_catalogue() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_utc TEXT NOT NULL)",
    )
    .unwrap();
    conn.execute_batch(include_str!("../src/v1.sql")).unwrap();
    conn.execute_batch("INSERT INTO catalogue VALUES('old',0,'today',1); INSERT INTO schema_migrations VALUES(1,'today')").unwrap();
    let adopted = Catalog::from_existing_connection(conn).unwrap();
    assert_eq!(count(&adopted, "schema_migrations"), 1);
    let schema_version: i64 = adopted
        .connection()
        .query_row("SELECT schema_version FROM catalogue", [], |row| row.get(0))
        .unwrap();
    assert_eq!(schema_version, 1);
    assert!(adopted
        .connection()
        .prepare("SELECT * FROM replica_base")
        .is_err());
}

#[test]
fn adopting_unrelated_database_leaves_its_bytes_unchanged() {
    let path = tmp("adopt-unrelated");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE notes(message TEXT); INSERT INTO notes VALUES('keep')")
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        Catalog::from_existing_connection(conn),
        Err(CatalogError::NotCatalogue)
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn catalogue_id_must_be_safe_for_sync_transport() {
    let c = Catalog::open_in_memory().unwrap();
    for id in ["", " leading", "trailing ", "line\nbreak", "nonascii-é"] {
        assert!(matches!(
            c.insert_catalogue(id, "2026-11-10T00:00:00Z"),
            Err(CatalogError::InvalidCatalogueId)
        ));
        assert!(c.catalogue().unwrap().is_none());
    }
    c.insert_catalogue("Family Photos", "2026-11-10T00:00:00Z")
        .unwrap();
    assert_eq!(c.catalogue().unwrap().unwrap().id, "Family Photos");
}

#[test]
fn open_existing_refuses_missing_and_special_paths_and_preserves_existing_data() {
    let path = tmp("open-existing");
    assert!(Catalog::open_existing(&path).is_err());
    assert!(!path.exists());
    assert!(Catalog::open_existing("").is_err());
    assert!(Catalog::open_existing(":memory:").is_err());
    assert!(Catalog::open_existing(std::env::temp_dir()).is_err());
    let c = Catalog::open(&path).unwrap();
    c.insert_catalogue("existing", "2026-11-08T00:00:00Z")
        .unwrap();
    drop(c);
    let c = Catalog::open_existing(&path).unwrap();
    assert_eq!(c.catalogue().unwrap().unwrap().id, "existing");
    drop(c);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn creating_a_catalogue_rejects_ephemeral_special_paths() {
    assert!(Catalog::open("").is_err());
    assert!(Catalog::open(":memory:").is_err());
}

#[test]
fn rejected_sqlite_database_is_unchanged_regardless_of_filename() {
    for suffix in ["sqlite", "icatalog"] {
        let path = tmp(&format!("unrelated-{suffix}")).with_extension(suffix);
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE notes(message TEXT NOT NULL); INSERT INTO notes VALUES('keep me');",
            )
            .unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            Catalog::open_existing(&path),
            Err(CatalogError::NotCatalogue)
        ));
        assert!(matches!(
            Catalog::open(&path),
            Err(CatalogError::NotCatalogue)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn partial_catalogue_schema_is_rejected_without_migration() {
    let path = tmp("partial-catalogue");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE catalogue(id TEXT PRIMARY KEY, generation INTEGER NOT NULL, created_utc TEXT NOT NULL, schema_version INTEGER NOT NULL); INSERT INTO catalogue VALUES('lookalike',0,'today',1);").unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        Catalog::open_existing(&path),
        Err(CatalogError::NotCatalogue)
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn historical_catalogue_ids_remain_openable() {
    let path = tmp("historical-id");
    {
        let c = Catalog::open(&path).unwrap();
        c.insert_catalogue("temporary", "").unwrap();
        c.connection()
            .execute("UPDATE catalogue SET id=' Café family '", [])
            .unwrap();
    }
    let c = Catalog::open_existing(&path).unwrap();
    assert_eq!(c.catalogue().unwrap().unwrap().id, " Café family ");
    assert_eq!(c.catalogue().unwrap().unwrap().created_utc, "");
    drop(c);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn creation_can_resume_an_uninitialized_icatalog_shell() {
    let path = tmp("retry-init");
    let first = Catalog::open(&path).unwrap();
    assert!(first.catalogue().unwrap().is_none());
    drop(first);
    assert!(matches!(
        Catalog::open_existing(&path),
        Err(CatalogError::NotCatalogue)
    ));
    let retry = Catalog::open(&path).unwrap();
    retry.insert_catalogue("retry", "").unwrap();
    drop(retry);
    assert_eq!(
        Catalog::open_existing(&path)
            .unwrap()
            .catalogue()
            .unwrap()
            .unwrap()
            .id,
        "retry"
    );
    std::fs::remove_file(path).unwrap();
}

fn asset(uid: &str, path: &str) -> Asset {
    Asset {
        id: 0,
        uid: uid.into(),
        folder_id: None,
        path: path.into(),
        path_raw: None,
        name: "n".into(),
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

fn tmp(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("icat-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

fn count(c: &Catalog, table: &str) -> i64 {
    c.connection()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn thumb(asset_id: i64, size_class: i64) -> Thumbnail {
    Thumbnail {
        asset_id,
        size_class,
        source: "rendered".into(),
        format: "jpeg".into(),
        width: 10,
        height: 20,
        orientation_applied: true,
        bytes: vec![0, 255, 1, 254],
        derived_from: Some("h".into()),
        generator_version: 1,
    }
}

fn meta_raw(asset_id: i64, scheme: &str, key: &str, seq: i64) -> MetadataRaw {
    MetadataRaw {
        asset_id,
        scheme: scheme.into(),
        key: key.into(),
        seq,
        value: vec![1, 2, 0xff],
    }
}

fn annotation(asset_id: i64, rating: i64, label: i64) -> Annotation {
    Annotation {
        asset_id,
        rating,
        label,
        caption: Some("cap".into()),
        headline: None,
        creator: Some("me".into()),
        copyright: None,
        updated_utc: Some("2026-10-10T00:00:00Z".into()),
    }
}

#[test]
#[cfg(not(windows))]
fn device_derivation_groups_by_volume() {
    assert_eq!(
        device_of("/Users/andy/Pictures"),
        ("/".into(), "This Mac".into())
    );
    assert_eq!(
        device_of("/private/var/folders/x/y"),
        ("/".into(), "This Mac".into())
    );
    assert_eq!(
        device_of("/Volumes/NAS/Photos"),
        ("/Volumes/NAS".into(), "NAS".into())
    );
    assert_eq!(
        device_of("/mnt/disc/2024"),
        ("/mnt/disc".into(), "disc".into())
    );
    assert_eq!(device_of("/media/usb"), ("/media/usb".into(), "usb".into()));
    assert_eq!(device_of("relative/path"), ("/".into(), "This Mac".into()));
    // A pre-v5 source still reports a device.
    let old = Source {
        id: 1,
        kind: "local".into(),
        label: "20230327".into(),
        identity: "/Users/andy/Pictures/20230327".into(),
        last_mount_path: Some("/Users/andy/Pictures/20230327".into()),
        last_seen_utc: None,
        device_id: None,
        device_label: None,
    };
    assert_eq!(old.device(), ("/".into(), "This Mac".into()));
}

#[test]
#[cfg(windows)]
fn device_derivation_uses_windows_root_for_foreign_posix_paths() {
    // Imported source paths from another OS remain valid catalogue strings.
    // Windows parses them under its local root rather than as Unix mounts.
    assert_eq!(
        device_of("/Volumes/NAS/Photos"),
        ("\\".into(), "This Mac".into())
    );
    assert_eq!(device_of("relative/path"), ("\\".into(), "This Mac".into()));
}

#[test]
fn folder_round_trip() {
    let c = Catalog::open_in_memory().unwrap();
    let root = c.insert_folder(None, "root").unwrap();
    let child = c.insert_folder(Some(root), "child").unwrap();
    assert_eq!(
        c.folder(child).unwrap().unwrap(),
        Folder {
            id: child,
            parent_id: Some(root),
            source_id: None,
            path: None,
            name: "child".into()
        }
    );
    assert_eq!(c.child_folders(None).unwrap().len(), 1);
    assert_eq!(c.child_folders(Some(root)).unwrap()[0].id, child);
    assert!(c.folder(999).unwrap().is_none());
    assert!(c.insert_folder(Some(999), "bad").is_err());
}

#[test]
fn source_round_trip_and_idempotent_ensure() {
    let c = Catalog::open_in_memory().unwrap();
    let src = Source {
        id: 0,
        kind: "optical".into(),
        label: "DISC_1".into(),
        identity: "/Volumes/DISC_1".into(),
        last_mount_path: Some("/Volumes/DISC_1".into()),
        last_seen_utc: Some("2026-10-23T00:00:00Z".into()),
        device_id: Some("/Volumes/DISC_1".into()),
        device_label: Some("DISC_1".into()),
    };
    let id = c.insert_source(&src).unwrap();
    let mut got = c.source(id).unwrap().unwrap();
    assert_eq!(got.label, "DISC_1");
    assert_eq!(got.kind, "optical");
    assert_eq!(got.device_label.as_deref(), Some("DISC_1"));
    // identity is unique
    assert!(c.insert_source(&src).is_err());
    // ensure_source reuses the row and refreshes the volatile fields
    let same = c
        .ensure_source(
            "optical",
            "DISC_1",
            "/Volumes/DISC_1",
            "/Volumes/DISC_1",
            "2026-10-24T00:00:00Z",
        )
        .unwrap();
    assert_eq!(same, id);
    got = c.source(id).unwrap().unwrap();
    assert_eq!(got.last_seen_utc.as_deref(), Some("2026-10-24T00:00:00Z"));
    #[cfg(not(windows))]
    assert_eq!(got.device_id.as_deref(), Some("/Volumes/DISC_1"));
    #[cfg(windows)]
    assert_eq!(got.device_id.as_deref(), Some("\\"));
    assert_eq!(c.all_sources().unwrap().len(), 1);
    c.touch_source(id, "/mnt/disc", "2026-10-25T00:00:00Z")
        .unwrap();
    assert_eq!(
        c.source(id).unwrap().unwrap().last_mount_path.as_deref(),
        Some("/mnt/disc")
    );
    #[cfg(not(windows))]
    assert_eq!(
        c.source(id).unwrap().unwrap().device_label.as_deref(),
        Some("disc")
    );
    #[cfg(windows)]
    assert_eq!(
        c.source(id).unwrap().unwrap().device_label.as_deref(),
        Some("This Mac")
    );
    assert!(c.source_by_identity("nope").unwrap().is_none());
    assert!(c.source(999).unwrap().is_none());
}

#[test]
fn source_folders_unique_by_path_and_cascade() {
    let c = Catalog::open_in_memory().unwrap();
    let sid = c.ensure_source("local", "Photos", "/p", "/p", "t").unwrap();
    let root = c
        .insert_folder_at(None, Some(sid), "Photos", Some(""))
        .unwrap();
    let sub = c
        .insert_folder_at(Some(root), Some(sid), "2024", Some("2024"))
        .unwrap();
    assert_eq!(c.folder(sub).unwrap().unwrap().source_id, Some(sid));
    assert_eq!(
        c.folder_by_source_path(sid, "2024").unwrap().unwrap().id,
        sub
    );
    assert_eq!(c.folder_by_source_path(sid, "").unwrap().unwrap().id, root);
    assert!(c.folder_by_source_path(sid, "2025").unwrap().is_none());
    assert_eq!(c.folders_in_source(sid).unwrap().len(), 2);
    // one folder per (source, relative path)
    assert!(c
        .insert_folder_at(Some(root), Some(sid), "dup", Some("2024"))
        .is_err());
    // deleting a source removes its folders
    c.connection()
        .execute("DELETE FROM source WHERE id = ?1", [sid])
        .unwrap();
    assert!(c.all_folders().unwrap().is_empty());
}

#[test]
fn forgetting_a_source_preserves_unrelated_rows_and_can_keep_its_assets() {
    for remove in [false, true] {
        let c = Catalog::open_in_memory().unwrap();
        c.insert_catalogue("forget", "now").unwrap();
        let first = c
            .ensure_source("local", "Outer", "/outer", "/outer", "t")
            .unwrap();
        let nested = c
            .ensure_source("local", "Nested", "/outer/nested", "/outer/nested", "t")
            .unwrap();
        let first_root = c
            .insert_folder_at(None, Some(first), "Outer", Some(""))
            .unwrap();
        let first_sub = c
            .insert_folder_at(Some(first_root), Some(first), "part", Some("part"))
            .unwrap();
        let nested_root = c
            .insert_folder_at(None, Some(nested), "Nested", Some(""))
            .unwrap();
        let mut original = asset("first", "/outer/part/photo.png");
        original.folder_id = Some(first_sub);
        let id = c.insert_asset(&original).unwrap();
        original.id = id;
        let mut other = asset("other", "/outer/nested/other.png");
        other.folder_id = Some(nested_root);
        other.id = c.insert_asset(&other).unwrap();
        let col = c.insert_collection("Both").unwrap();
        c.add_to_collection(col, id).unwrap();
        c.add_to_collection(col, other.id).unwrap();
        let rating = annotation(id, 4, 0);
        c.set_annotation(&rating).unwrap();
        assert_eq!(c.source_counts(first).unwrap(), (2, 1));
        assert_eq!(
            c.source_assets_after(first, None).unwrap(),
            vec![original.clone()]
        );
        assert!(c.source_assets_after(first, Some(id)).unwrap().is_empty());

        c.connection()
            .execute_batch(
                "CREATE TEMP TRIGGER prevent_forget BEFORE DELETE ON source
             BEGIN SELECT RAISE(ABORT, 'simulated write failure'); END",
            )
            .unwrap();
        let generation = c.catalogue().unwrap().unwrap().generation;
        assert!(c.forget_source(first, remove).is_err());
        assert_eq!(c.catalogue().unwrap().unwrap().generation, generation);
        assert_eq!(c.asset(id).unwrap(), Some(original.clone()));
        assert_eq!(c.collection_assets(col).unwrap(), vec![id, other.id]);
        c.connection()
            .execute_batch("DROP TRIGGER prevent_forget")
            .unwrap();

        c.forget_source(first, remove).unwrap();
        assert!(c.source(first).unwrap().is_none());
        assert_eq!(c.all_folders().unwrap().len(), 1);
        assert_eq!(c.asset(other.id).unwrap(), Some(other.clone()));
        if remove {
            assert!(c.asset(id).unwrap().is_none());
            assert!(c.annotation(id).unwrap().is_none());
            assert_eq!(c.collection_assets(col).unwrap(), vec![other.id]);
        } else {
            original.folder_id = None;
            assert_eq!(c.asset(id).unwrap(), Some(original));
            assert_eq!(c.annotation(id).unwrap(), Some(rating));
            assert_eq!(c.collection_assets(col).unwrap(), vec![id, other.id]);
        }
    }
}

#[test]
fn forgetting_sources_prunes_only_unreferenced_preview_blobs() {
    let path = tmp("forget-preview");
    let c = Catalog::open(&path).unwrap();
    c.insert_catalogue("preview-forget", "now").unwrap();
    let hash = "a".repeat(64);
    let bytes = b"synthetic preview bytes";
    c.store_preview_blob(&hash, Some(bytes)).unwrap();
    let mut sources = Vec::new();
    for name in ["one", "two"] {
        let root = format!("/{name}");
        let source = c.ensure_source("local", name, &root, &root, "now").unwrap();
        let folder = c
            .insert_folder_at(None, Some(source), name, Some(""))
            .unwrap();
        let mut item = asset(name, &format!("{root}/image.jpg"));
        item.folder_id = Some(folder);
        let id = c.insert_asset(&item).unwrap();
        c.store_preview(&Preview {
            asset_id: id,
            hash: hash.clone(),
            width: 1,
            height: 1,
            source_hash: "synthetic".into(),
        })
        .unwrap();
        sources.push(source);
    }
    c.forget_source(sources[0], true).unwrap();
    assert_eq!(
        c.preview_bytes(&hash).unwrap().as_deref(),
        Some(bytes.as_slice())
    );
    c.forget_source(sources[1], true).unwrap();
    assert_eq!(c.preview_bytes(&hash).unwrap(), None);
    let snapshot = tmp("forget-preview-snapshot");
    c.connection()
        .execute("VACUUM INTO ?1", [snapshot.to_str().unwrap()])
        .unwrap();
    let copy = rusqlite::Connection::open(snapshot).unwrap();
    let count: i64 = copy
        .query_row("SELECT count(*) FROM preview_blob", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn relinking_and_renaming_keep_asset_and_folder_identity() {
    let c = Catalog::open_in_memory().unwrap();
    let id = c
        .ensure_source("network", "Old", "/old", "/old", "t")
        .unwrap();
    let folder = c.insert_folder_at(None, Some(id), "Old", Some("")).unwrap();
    let mut original = asset("photo", "/old/photo.png");
    original.folder_id = Some(folder);
    original.id = c.insert_asset(&original).unwrap();
    let collision = c
        .insert_asset(&asset("existing", "/new/photo.png"))
        .unwrap();
    assert!(c
        .asset_path_conflicts("/new/photo.png", original.id)
        .unwrap());
    assert!(c
        .relink_source_asset(id, original.id, "/new/photo.png", false)
        .is_err());
    c.delete_asset(collision).unwrap();

    c.rename_source(id, "Keep this name").unwrap();
    c.relink_source(id, "/new", "now").unwrap();
    c.relink_source_asset(id, original.id, "/new/photo.png", true)
        .unwrap();
    original.path = "/new/photo.png".into();
    original.missing = true;
    assert_eq!(c.asset(original.id).unwrap(), Some(original));
    assert_eq!(c.folder(folder).unwrap().unwrap().name, "Keep this name");
    assert!(c.source_by_identity("/old").unwrap().is_none());
    assert_eq!(
        c.ensure_source("network", "New", "/new", "/new", "then")
            .unwrap(),
        id
    );
    let source = c.source(id).unwrap().unwrap();
    assert_eq!(source.label, "Keep this name");
    assert_eq!(source.last_mount_path.as_deref(), Some("/new"));
}

#[test]
fn thumbnail_round_trip_and_constraint() {
    let c = Catalog::open_in_memory().unwrap();
    let a = c.insert_asset(&asset("u", "p")).unwrap();
    let t = thumb(a, 1);
    assert_eq!(c.thumbnail_generator_version(a, 1).unwrap(), None);
    c.insert_thumbnail(&t).unwrap();
    assert_eq!(c.thumbnail_generator_version(a, 1).unwrap(), Some(1));
    assert_eq!(c.thumbnail(a, 1).unwrap().unwrap(), t);
    assert!(c.thumbnail(a, 2).unwrap().is_none());
    c.insert_thumbnail(&t).unwrap(); // replaces the same (asset_id, size_class)
    assert_eq!(count(&c, "thumbnail"), 1);
    let mut t2 = thumb(a, 2);
    t2.orientation_applied = false;
    t2.derived_from = None;
    c.insert_thumbnail(&t2).unwrap();
    assert_eq!(c.thumbnail(a, 2).unwrap().unwrap(), t2);
}

#[test]
fn thumbnail_bounded_skips_oversized_stored_blob() {
    let c = Catalog::open_in_memory().unwrap();
    let a = c.insert_asset(&asset("oversized", "p")).unwrap();
    let mut t = thumb(a, 1);
    t.bytes = vec![0; 8 * 1024 * 1024 + 1];
    c.insert_thumbnail(&t).unwrap();
    assert!(c
        .thumbnail_bounded(a, 1, 8 * 1024 * 1024)
        .unwrap()
        .is_none());
    assert_eq!(c.thumbnail_bounded(a, 1, t.bytes.len()).unwrap(), Some(t));
}

#[test]
fn metadata_raw_round_trip_and_replace() {
    let c = Catalog::open_in_memory().unwrap();
    let a = c.insert_asset(&asset("u", "p")).unwrap();
    let rows = [
        meta_raw(a, "iptc_iim", "2:25", 0),
        meta_raw(a, "iptc_iim", "2:25", 1),
        meta_raw(a, "exif_tiff", "all", 0),
        meta_raw(a, "xmp_packet", "all", 0),
    ];
    for r in &rows {
        c.insert_metadata_raw(r).unwrap();
    }
    let got = c.metadata_raw_for_asset(a).unwrap();
    assert_eq!(got.len(), 4);
    for r in &rows {
        assert!(got.contains(r));
    }
    // Same primary key replaces rather than erroring (idempotent ingest).
    c.insert_metadata_raw(&rows[0]).unwrap();
    assert_eq!(c.metadata_raw_for_asset(a).unwrap().len(), 4);
}

#[test]
fn asset_meta_round_trip_and_upsert() {
    let c = Catalog::open_in_memory().unwrap();
    let a = c.insert_asset(&asset("u", "p")).unwrap();
    let mut m = AssetMeta {
        asset_id: a,
        captured_local: Some("2020-01-02T03:04:05".into()),
        tz_offset_min: Some(-300),
        make: Some("Make".into()),
        model: None,
        lens: None,
        focal_length_mm: Some(35.5),
        f_number: Some(1.8),
        exposure_s: None,
        iso: Some(400),
        gps_lat: Some(-12.5),
        gps_lon: None,
        orientation: Some(6),
        duration_ms: None,
    };
    c.upsert_asset_meta(&m).unwrap();
    assert_eq!(c.asset_meta(a).unwrap().unwrap(), m);
    m.iso = None;
    m.model = Some("M".into());
    c.upsert_asset_meta(&m).unwrap();
    assert_eq!(c.asset_meta(a).unwrap().unwrap(), m);
    assert_eq!(count(&c, "asset_meta"), 1);
    assert!(c.asset_meta(999).unwrap().is_none());
}

#[test]
fn collection_round_trip_and_constraint() {
    let c = Catalog::open_in_memory().unwrap();
    let a = c.insert_asset(&asset("u", "p")).unwrap();
    let b = c.insert_asset(&asset("v", "p")).unwrap();
    let col = c.insert_collection("Best").unwrap();
    assert_eq!(c.collection(col).unwrap().unwrap().name, "Best");
    assert!(c.collection(999).unwrap().is_none());
    c.add_to_collection(col, a).unwrap();
    c.add_to_collection(col, a).unwrap();
    c.add_to_collection(col, b).unwrap();
    assert_eq!(c.collection_assets(col).unwrap(), vec![a, b]);
    c.remove_from_collection(col, a).unwrap();
    assert_eq!(c.collection_assets(col).unwrap(), vec![b]);
    assert!(c
        .connection()
        .execute(
            "INSERT INTO collection_asset (collection_id, asset_id) VALUES (?1, ?2)",
            [col, b]
        )
        .is_err());
}

#[test]
fn selected_collection_memberships_are_bounded_deduplicated_and_filtered() {
    let c = Catalog::open_in_memory().unwrap();
    c.connection().execute_batch(
        "WITH RECURSIVE n(id) AS (VALUES(1) UNION ALL SELECT id+1 FROM n WHERE id<1100)
         INSERT INTO asset(id,uid,path,name) SELECT id,'synthetic-'||id,'/synthetic/'||id,'Asset '||id FROM n;"
    ).unwrap();
    let album = c.insert_collection("Album").unwrap();
    let other = c.insert_collection("Other").unwrap();
    for id in [1, 501, 1100] {
        c.add_to_collection(album, id).unwrap();
    }
    for id in [1, 999] {
        c.add_to_collection(other, id).unwrap();
    }
    assert!(c.collection_memberships(&[]).unwrap().is_empty());
    assert_eq!(
        c.collection_memberships(&[501, 1, 1]).unwrap(),
        vec![(1, album), (1, other), (501, album)]
    );
    assert!(c.collection_memberships(&[-1, 0, 9999]).unwrap().is_empty());
    let maximum: Vec<i64> = (1..=32_000).collect();
    assert_eq!(c.collection_memberships(&maximum).unwrap().len(), 5);
    assert!(matches!(
        c.collection_memberships(&vec![1; 32_001]),
        Err(CatalogError::InvalidQuery(_))
    ));
}

#[test]
fn keyword_and_annotation_round_trip() {
    let c = Catalog::open_in_memory().unwrap();
    let a = c.insert_asset(&asset("u", "p")).unwrap();
    let k = c.ensure_keyword("sunset", Some(&[0xff, 0x80])).unwrap();
    assert_eq!(c.ensure_keyword("sunset", None).unwrap(), k);
    let k2 = c.ensure_keyword("beach", None).unwrap();
    c.add_asset_keyword(a, k).unwrap();
    c.add_asset_keyword(a, k).unwrap();
    c.add_asset_keyword(a, k2).unwrap();
    let kws = c.asset_keywords(a).unwrap();
    assert_eq!(kws.len(), 2);
    assert_eq!(kws[1].name_raw, Some(vec![0xff, 0x80]));
    assert_eq!(c.assets_for_keyword(k).unwrap(), vec![a]);
    c.remove_asset_keyword(a, k).unwrap();
    assert!(c.assets_for_keyword(k).unwrap().is_empty());
    assert!(c
        .connection()
        .execute("INSERT INTO keyword (name) VALUES ('beach')", [])
        .is_err());

    let mut an = annotation(a, 3, 2);
    c.set_annotation(&an).unwrap();
    assert_eq!(c.annotation(a).unwrap().unwrap(), an);
    an.rating = 5;
    an.caption = None;
    c.set_annotation(&an).unwrap();
    assert_eq!(c.annotation(a).unwrap().unwrap(), an);
    assert!(c.annotation(999).unwrap().is_none());
}

#[test]
fn annotation_selection_distinguishes_common_zero_from_mixed_values() {
    let c = Catalog::open_in_memory().unwrap();
    let a = c.insert_asset(&asset("selection-a", "a")).unwrap();
    let b = c.insert_asset(&asset("selection-b", "b")).unwrap();
    let ids = [b, a, a];
    assert_eq!(
        c.annotation_selection(&ids).unwrap(),
        AnnotationSelection {
            rating: Some(0),
            label: Some(0)
        }
    );
    c.set_annotation(&annotation(a, 3, 0)).unwrap();
    assert_eq!(
        c.annotation_selection(&ids).unwrap(),
        AnnotationSelection {
            rating: None,
            label: Some(0)
        }
    );
    c.set_annotation(&annotation(b, 3, 2)).unwrap();
    assert_eq!(
        c.annotation_selection(&ids).unwrap(),
        AnnotationSelection {
            rating: Some(3),
            label: None
        }
    );
    assert!(c.annotation_selection(&[a, 999]).is_err());
    assert!(c.annotation_selection(&[]).is_err());
}

#[test]
fn annotation_check_constraints() {
    let c = Catalog::open_in_memory().unwrap();
    let a = c.insert_asset(&asset("u", "p")).unwrap();
    assert!(c.set_annotation(&annotation(a, 99, 0)).is_err());
    assert!(c.set_annotation(&annotation(a, 0, 99)).is_err());
    assert!(c.set_annotation(&annotation(a, -1, 0)).is_err());
    assert!(c.set_annotation(&annotation(a, 5, 7)).is_ok());
}

#[test]
fn fk_cascade_on_asset_delete() {
    let c = Catalog::open_in_memory().unwrap();
    let a = c.insert_asset(&asset("u", "p")).unwrap();
    c.insert_thumbnail(&thumb(a, 1)).unwrap();
    c.insert_metadata_raw(&meta_raw(a, "s", "k", 0)).unwrap();
    c.upsert_asset_meta(&AssetMeta {
        asset_id: a,
        captured_local: None,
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
    })
    .unwrap();
    let col = c.insert_collection("c").unwrap();
    c.add_to_collection(col, a).unwrap();
    let k = c.ensure_keyword("k", None).unwrap();
    c.add_asset_keyword(a, k).unwrap();
    c.set_annotation(&annotation(a, 1, 1)).unwrap();
    c.delete_asset(a).unwrap();
    for t in [
        "thumbnail",
        "metadata_raw",
        "asset_meta",
        "collection_asset",
        "asset_keyword",
        "annotation",
        "asset",
    ] {
        assert_eq!(count(&c, t), 0, "{t}");
    }
    assert_eq!(count(&c, "keyword"), 1);
    assert_eq!(count(&c, "collection"), 1);
}

#[test]
fn uid_unique_path_not_unique_and_raw_bytes() {
    let c = Catalog::open_in_memory().unwrap();
    let mut a = asset("u1", "same");
    a.path_raw = Some(vec![0x8a, 0xff, 0x00, 0xc4]);
    a.name_raw = Some(vec![0xfe, 0x80]);
    let id = c.insert_asset(&a).unwrap();
    let got = c.asset(id).unwrap().unwrap();
    assert_eq!(got.path_raw, a.path_raw);
    assert_eq!(got.name_raw, a.name_raw);
    assert!(c.insert_asset(&asset("u1", "other")).is_err());
    c.insert_asset(&asset("u2", "same")).unwrap();
    let mut uni = asset("u3", "päth/日本語/🎞");
    uni.name = "名前".into();
    let id = c.insert_asset(&uni).unwrap();
    assert_eq!(c.asset(id).unwrap().unwrap().path, "päth/日本語/🎞");
}

#[test]
fn metadata_raw_insert_is_idempotent_and_replaces() {
    let c = Catalog::open_in_memory().unwrap();
    let a = c.insert_asset(&asset("u1", "p1")).unwrap();
    let m = meta_raw(a, "xmp_packet", "raw", 0);
    c.insert_metadata_raw(&m).unwrap();
    c.insert_metadata_raw(&m).unwrap();
    assert_eq!(c.metadata_raw_for_asset(a).unwrap().len(), 1);
    let mut m2 = m.clone();
    m2.value = vec![9, 9];
    c.insert_metadata_raw(&m2).unwrap();
    let rows = c.metadata_raw_for_asset(a).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].value, vec![9, 9]);
}

#[test]
fn packet_changes_are_byte_exact_and_scoped_to_one_row() {
    let c = Catalog::open_in_memory().unwrap();
    let id = c.insert_asset(&asset("u1", "p1")).unwrap();
    c.insert_metadata_raw(&meta_raw(id, "xmp_packet", "raw", 0))
        .unwrap();
    let set = |packet: Option<&[u8]>| c.set_metadata_packet(id, "xmp_sidecar", packet).unwrap();
    assert!(!set(None));
    assert!(set(Some(b"abc")));
    assert!(!set(Some(b"abc")));
    assert!(set(Some(b"abd")));
    assert_eq!(
        c.metadata_raw_for_asset_scheme(id, "xmp_sidecar").unwrap()[0].value,
        b"abd"
    );
    assert!(set(None));
    assert!(!set(None));
    assert_eq!(
        c.metadata_raw_for_asset(id).unwrap()[0].scheme,
        "xmp_packet"
    );
}

#[test]
fn generation_bump() {
    let c = Catalog::open_in_memory().unwrap();
    assert_eq!(c.generation().unwrap(), None);
    assert!(c.bump_generation().is_err());
    c.insert_catalogue("id", "2026-10-10T00:00:00Z").unwrap();
    assert_eq!(c.generation().unwrap(), Some(0));
    assert_eq!(c.bump_generation().unwrap(), 1);
    assert_eq!(c.bump_generation().unwrap(), 2);
    assert_eq!(c.generation().unwrap(), Some(2));
}

#[test]
fn migrations_apply_once_and_idempotent() {
    let p = tmp("mig");
    {
        let c = Catalog::open(&p).unwrap();
        c.insert_catalogue("mig", "2026-11-11T00:00:00Z").unwrap();
        assert_eq!(c.schema_version().unwrap(), 12);
        assert_eq!(count(&c, "schema_migrations"), 12);
    }
    let c = Catalog::open(&p).unwrap();
    assert_eq!(c.schema_version().unwrap(), 12);
    assert_eq!(count(&c, "schema_migrations"), 12);
    drop(c);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn invalid_and_newer_versions_refused() {
    let p = tmp("neg");
    {
        let conn = rusqlite::Connection::open(&p).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_utc TEXT NOT NULL);",
        )
        .unwrap();
        conn.execute_batch(include_str!("../src/v1.sql")).unwrap();
        conn.execute_batch("INSERT INTO catalogue VALUES('negative',0,'today',1); INSERT INTO schema_migrations VALUES (-5,'x');").unwrap();
    }
    assert!(matches!(
        Catalog::open(&p),
        Err(CatalogError::InvalidVersion(-5))
    ));
    let _ = std::fs::remove_file(&p);

    let p = tmp("newer");
    {
        let c = Catalog::open(&p).unwrap();
        c.insert_catalogue("newer", "2026-11-11T00:00:00Z").unwrap();
        c.connection()
            .execute(
                "INSERT INTO schema_migrations (version, applied_utc) VALUES (13, 'x')",
                [],
            )
            .unwrap();
    }
    let Err(error) = Catalog::open(&p) else {
        panic!("a newer schema must be refused");
    };
    assert!(matches!(
        error,
        CatalogError::NewerSchema {
            found: 13,
            supported: 12
        }
    ));
    assert_eq!(
        error.to_string(),
        format!(
            "catalogue schema version 13 is newer than supported version 12; update {}",
            icatalog_catalog::APP_NAME
        )
    );
    let _ = std::fs::remove_file(&p);
}

#[test]
fn garbage_file_is_error_not_panic() {
    let p = tmp("garbage");
    let junk: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
    std::fs::write(&p, junk).unwrap();
    assert!(Catalog::open(&p).is_err());
    std::fs::write(&p, b"SQLite format 3\0truncated").unwrap();
    assert!(Catalog::open(&p).is_err());
    let _ = std::fs::remove_file(&p);
}
