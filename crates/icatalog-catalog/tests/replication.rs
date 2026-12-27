#![cfg(test)]

use icatalog_catalog::{Annotation, Catalog, SmartRules};
fn fixture() -> Catalog {
    let c = Catalog::open_in_memory().unwrap();
    c.insert_catalogue("revision", "t").unwrap();
    c.connection().execute_batch("INSERT INTO asset(id,uid,path,name) VALUES(1,'one','/one','One'); INSERT INTO collection(id,name) VALUES(1,'Album');").unwrap();
    c
}
#[test]
fn generation_and_revisions_are_transactional_and_include_keyword_and_collection_edits() {
    let c = fixture();
    let generation = c.generation().unwrap();
    let a = c.annotation_states().unwrap();
    let collection = c.collection_states().unwrap();
    c.connection().execute_batch("BEGIN; INSERT INTO annotation(asset_id,rating) VALUES(1,5); INSERT INTO keyword(id,name) VALUES(1,'Trip'); INSERT INTO asset_keyword VALUES(1,1); INSERT INTO collection_asset VALUES(1,1);").unwrap();
    assert!(c.generation().unwrap() > generation);
    assert!(c.annotation_states().unwrap()[0].revision > a[0].revision);
    assert!(c.collection_states().unwrap()[0].revision > collection[0].revision);
    c.connection().execute_batch("ROLLBACK").unwrap();
    assert_eq!(c.generation().unwrap(), generation);
    assert_eq!(c.annotation_states().unwrap(), a);
    assert_eq!(c.collection_states().unwrap(), collection);
    c.rename_collection(1, "Renamed").unwrap();
    let r = c.collection_states().unwrap()[0].revision;
    c.set_smart_rules(
        1,
        &SmartRules {
            min_rating: Some(4),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(c.collection_states().unwrap()[0].revision > r);
    let g = c.generation().unwrap();
    c.connection()
        .execute("UPDATE asset SET name='Changed' WHERE id=1", [])
        .unwrap();
    assert!(c.generation().unwrap() > g);
}
#[test]
fn replica_guards_preserve_server_media_and_allow_user_annotations_and_collections() {
    let c = fixture();
    c.set_replica_base(0, b"synthetic baseline").unwrap();
    assert!(c
        .connection()
        .execute("UPDATE asset SET path='/elsewhere'", [])
        .is_err());
    assert!(c.insert_folder(None, "No").is_err());
    assert!(c.set_preview_mode("external").is_err());
    c.set_annotation(&Annotation {
        asset_id: 1,
        rating: 5,
        label: 2,
        caption: None,
        headline: None,
        creator: None,
        copyright: None,
        updated_utc: None,
    })
    .unwrap();
    c.rename_collection(1, "Allowed").unwrap();
    c.add_to_collection(1, 1).unwrap();
    assert_eq!(c.collection_assets(1).unwrap(), vec![1]);
}

#[test]
fn replica_rating_and_label_edits_preserve_existing_server_text() {
    let c = fixture();
    c.connection()
        .execute(
            "INSERT INTO asset(id,uid,path,name) VALUES(2,'two','/two','Two')",
            [],
        )
        .unwrap();
    let original = Annotation {
        asset_id: 1,
        rating: 0,
        label: 0,
        caption: Some("A server caption".into()),
        headline: Some("A server headline".into()),
        creator: Some("Photographer".into()),
        copyright: Some("Copyright holder".into()),
        updated_utc: Some("2026-11-08T00:00:00Z".into()),
    };
    c.set_annotation(&original).unwrap();
    c.set_replica_base(c.generation().unwrap().unwrap(), b"synthetic baseline")
        .unwrap();
    let revision_before = c.annotation_states().unwrap()[0].revision;

    let mut edited = original.clone();
    edited.rating = 5;
    edited.label = 3;
    edited.updated_utc = Some("2026-11-09T00:00:00Z".into());
    c.set_annotation(&edited).unwrap();
    assert_eq!(c.annotation(1).unwrap(), Some(edited.clone()));
    assert_eq!(
        c.annotation_states().unwrap()[0].revision,
        revision_before + 1
    );
    c.set_annotation(&edited).unwrap();
    assert_eq!(
        c.annotation_states().unwrap()[0].revision,
        revision_before + 1
    );

    let mut forbidden = edited.clone();
    forbidden.caption = Some("Changed locally".into());
    assert!(c.set_annotation(&forbidden).is_err());
    assert_eq!(c.annotation(1).unwrap(), Some(edited));

    let mut new_text = original;
    new_text.asset_id = 2;
    assert!(c.set_annotation(&new_text).is_err());
    assert!(c.annotation(2).unwrap().is_none());
    new_text.caption = None;
    new_text.headline = None;
    new_text.creator = None;
    new_text.copyright = None;
    c.set_annotation(&new_text).unwrap();
    assert_eq!(c.annotation(2).unwrap(), Some(new_text));
}
#[test]
fn overflow_is_an_error_and_rolls_back_the_triggering_write() {
    let c = fixture();
    c.set_generation(i64::MAX).unwrap();
    assert!(c.rename_collection(1, "Overflow").is_err());
    assert_eq!(c.collection(1).unwrap().unwrap().name, "Album");
    assert_eq!(c.generation().unwrap(), Some(i64::MAX));
    c.set_generation(1).unwrap();
    c.connection()
        .execute(
            "UPDATE sync_revision SET revision=?1 WHERE kind='asset'",
            [i64::MAX],
        )
        .unwrap();
    assert!(c
        .connection()
        .execute("INSERT INTO annotation(asset_id,rating) VALUES(1,5)", [])
        .is_err());
    assert!(c.annotation(1).unwrap().is_none());
}

#[test]
fn v10_collection_tombstones_migrate_reopen_and_rollback_atomically() {
    let dir = std::env::temp_dir().join(format!("icat-v10-deletions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join("old.sqlite");
    {
        let c = rusqlite::Connection::open(&old).unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_utc TEXT NOT NULL);").unwrap();
        for (index, sql) in [
            include_str!("../src/v1.sql"),
            include_str!("../src/v2.sql"),
            include_str!("../src/v3.sql"),
            include_str!("../src/v4.sql"),
            include_str!("../src/v5.sql"),
            include_str!("../src/v6.sql"),
            include_str!("../src/v7.sql"),
            include_str!("../src/v8.sql"),
            include_str!("../src/v9.sql"),
        ]
        .into_iter()
        .enumerate()
        {
            c.execute_batch(sql).unwrap();
            c.execute("INSERT INTO schema_migrations VALUES(?1,'t')", [index + 1])
                .unwrap();
        }
        c.execute_batch("INSERT INTO catalogue VALUES('test',0,'t',9); INSERT INTO collection(id,name,uid) VALUES(1,'Album','collection:old');").unwrap();
    }
    let failed = dir.join("failed.sqlite");
    std::fs::copy(&old, &failed).unwrap();
    {
        let c = rusqlite::Connection::open(&failed).unwrap();
        c.execute_batch("CREATE TABLE collection_tombstone(uid TEXT PRIMARY KEY)")
            .unwrap();
    }
    assert!(Catalog::open(&failed).is_err());
    let c = rusqlite::Connection::open(&failed).unwrap();
    assert_eq!(
        c.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        9
    );
    assert_eq!(
        c.query_row("SELECT schema_version FROM catalogue", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        9
    );
    drop(c);

    let c = Catalog::open(&old).unwrap();
    assert_eq!(c.schema_version().unwrap(), 12);
    let uid = c.collection_states().unwrap()[0].uid.clone();
    c.set_replica_base(0, b"synthetic baseline").unwrap();
    c.connection()
        .execute_batch("BEGIN; DELETE FROM collection WHERE id=1; ROLLBACK;")
        .unwrap();
    let row = c.collection(1).unwrap().unwrap();
    assert_eq!(row.uid, uid);
    assert_eq!(row.revision, Some(0));
    assert_eq!(c.collection_tombstone_revision(&uid).unwrap(), None);
    c.delete_collection(1).unwrap();
    assert_eq!(c.collection_tombstone_revision(&uid).unwrap(), Some(0));
    assert!(c
        .connection()
        .execute(
            "INSERT INTO collection(name,uid) VALUES('Reused',?1)",
            [&uid]
        )
        .is_err());
    drop(c);
    let c = Catalog::open(&old).unwrap();
    assert_eq!(c.schema_version().unwrap(), 12);
    assert_eq!(c.collection_tombstone_revision(&uid).unwrap(), Some(0));
}

#[test]
fn collection_tombstones_capture_revision_before_member_and_rule_cascades() {
    let c = fixture();
    c.add_to_collection(1, 1).unwrap();
    c.connection()
        .execute("INSERT INTO collection(name) VALUES('Smart')", [])
        .unwrap();
    c.set_smart_rules(
        2,
        &SmartRules {
            min_rating: Some(4),
            ..Default::default()
        },
    )
    .unwrap();
    let states = c.collection_states().unwrap();
    for state in states {
        let id = c.collection_id_by_uid(&state.uid).unwrap().unwrap();
        c.delete_collection(id).unwrap();
        assert_eq!(
            c.collection_tombstone_revision(&state.uid).unwrap(),
            Some(state.revision)
        );
    }
}

#[test]
fn missing_revision_aborts_collection_deletion_without_losing_the_row() {
    let c = fixture();
    let uid = c.collection_states().unwrap()[0].uid.clone();
    c.connection()
        .execute(
            "DELETE FROM sync_revision WHERE kind='collection' AND entity_id=1",
            [],
        )
        .unwrap();
    assert!(c.delete_collection(1).is_err());
    let row = c.collection(1).unwrap().unwrap();
    assert_eq!(row.uid, uid);
    assert_eq!(row.revision, None);
    assert_eq!(c.all_collections().unwrap(), vec![row]);
    assert_eq!(c.collection_tombstone_revision(&uid).unwrap(), None);
}
#[test]
fn migration_from_v6_is_repeatable_and_existing_collection_uids_are_deterministic() {
    let dir = std::env::temp_dir().join(format!("icat-v6-revisions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.sqlite");
    let b = dir.join("b.sqlite");
    {
        let c = rusqlite::Connection::open(&a).unwrap();
        c.execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_utc TEXT NOT NULL)",
        )
        .unwrap();
        for (i, sql) in [
            include_str!("../src/v1.sql"),
            include_str!("../src/v2.sql"),
            include_str!("../src/v3.sql"),
            include_str!("../src/v4.sql"),
            include_str!("../src/v5.sql"),
            include_str!("../src/v6.sql"),
        ]
        .into_iter()
        .enumerate()
        {
            c.execute_batch(sql).unwrap();
            c.execute("INSERT INTO schema_migrations VALUES(?1,'t')", [i + 1])
                .unwrap();
        }
        c.execute_batch("INSERT INTO catalogue VALUES('shared',9,'t',6); INSERT INTO asset(uid,name,path) VALUES('stable','One','/one'); INSERT INTO collection(name) VALUES('Existing'); INSERT INTO collection_asset VALUES(1,1);").unwrap();
    }
    std::fs::copy(&a, &b).unwrap();
    let first = Catalog::open(&a).unwrap();
    let second = Catalog::open(&b).unwrap();
    assert_eq!(
        first.collection_states().unwrap(),
        second.collection_states().unwrap()
    );
    assert_eq!(first.collection_assets(1).unwrap(), vec![1]);
    let uid = first.collection_states().unwrap()[0].uid.clone();
    drop(first);
    assert_eq!(
        Catalog::open(&a).unwrap().collection_states().unwrap()[0].uid,
        uid
    );
}
