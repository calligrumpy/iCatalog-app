#![cfg(test)]

use icatalog_catalog::{AssetQuery, Catalog, Description, Preview, SmartRules};

fn fixture() -> (Catalog, Description) {
    let c = Catalog::open_in_memory().unwrap();
    c.insert_catalogue("test", "t").unwrap();
    c.connection()
        .execute_batch(
            "INSERT INTO asset(id,uid,path,name,content_hash) VALUES
            (1,'one','/one','One','source'),
            (2,'two','/strasse','Two',NULL);
         INSERT INTO annotation(asset_id,caption) VALUES(1,'Human caption');
         INSERT INTO collection(id,name) VALUES(1,'Album'),(2,'Smart');
         INSERT INTO collection_asset VALUES(1,1);",
        )
        .unwrap();
    let description = Description {
        text: "Café on a Straße".into(),
        model: "fixture-v1".into(),
        asset_uid: "one".into(),
        source_hash: "source".into(),
        preview_hash: "a".repeat(64),
    };
    c.store_preview_blob(&description.preview_hash, None)
        .unwrap();
    c.store_preview(&Preview {
        asset_id: 1,
        hash: description.preview_hash.clone(),
        width: 1,
        height: 1,
        source_hash: description.source_hash.clone(),
    })
    .unwrap();
    (c, description)
}

fn description_query() -> AssetQuery {
    AssetQuery {
        description_like: Some("STRASSE".into()),
        ..Default::default()
    }
}

#[test]
fn generated_text_is_searchable_before_paging_and_separate_from_annotations_and_smart_text() {
    let (c, d) = fixture();
    let annotations = c.annotation_states().unwrap();
    let generation = c.generation().unwrap();
    c.store_description(1, &d).unwrap();
    assert!(c.generation().unwrap() > generation);
    assert_eq!(c.annotation_states().unwrap(), annotations);
    assert_eq!(
        c.annotation(1).unwrap().unwrap().caption.as_deref(),
        Some("Human caption")
    );
    assert_eq!(c.description(1).unwrap(), Some(d));
    let query = AssetQuery {
        text_like: Some("STRASSE".into()),
        ..Default::default()
    };
    let page = c.query_assets_page(&query, 0, 1).unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.assets[0].id, 1);
    assert_eq!(page.description_matches, [1].into());
    let next = c.query_assets_page(&query, 1, 1).unwrap();
    assert_eq!(next.assets[0].id, 2);
    assert!(next.description_matches.is_empty());
    assert_eq!(c.count_assets(&description_query()).unwrap(), 1);
    for term in ["fixture", "source", "Human", "one"] {
        assert_eq!(
            c.count_assets(&AssetQuery {
                description_like: Some(term.into()),
                ..Default::default()
            })
            .unwrap(),
            0
        );
    }
    c.set_smart_rules(
        2,
        &SmartRules {
            text: Some("café".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(c.collection_assets(2).unwrap().is_empty());
    let q = AssetQuery {
        collection_id: Some(1),
        ..description_query()
    };
    assert_eq!(
        c.description_targets(&q).unwrap(),
        [(1, "one".into(), Some("source".into()))]
    );
    assert_eq!(
        c.description_targets(&AssetQuery::default()).unwrap()[1],
        (2, "two".into(), None)
    );
    c.connection()
        .execute("UPDATE asset SET uid=?1 WHERE id=1", ["x".repeat(1025)])
        .unwrap();
    assert!(c.description_targets(&AssetQuery::default()).is_err());
}

#[test]
fn ranked_hits_and_current_description_matches_stay_in_the_smart_scope() {
    let (c, d) = fixture();
    c.store_description(1, &d).unwrap();
    c.set_smart_rules(
        2,
        &SmartRules {
            text: Some("one".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mut query = AssetQuery {
        ranked: vec![2],
        text_like: Some("CAFÉ".into()),
        ..Default::default()
    };
    let page = c.query_assets_page(&query, 0, 2).unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.assets[0].id, 2);
    assert_eq!(page.assets[1].id, 1);
    assert_eq!(page.description_matches, [1].into());
    query.collection_ids = Some(vec![2]);
    assert_eq!(c.count_assets(&query).unwrap(), 1);
    assert_eq!(c.query_assets(&query).unwrap()[0].id, 1);
    let mut found = Vec::new();
    let scope = AssetQuery {
        collection_ids: Some(vec![2]),
        ..Default::default()
    };
    let mut vector = [0.; icatalog_catalog::EMBEDDING_DIMENSIONS];
    vector[0] = 1.;
    c.store_embedding(
        1,
        &d.asset_uid,
        &d.source_hash,
        &d.preview_hash,
        "fixture",
        &vector,
    )
    .unwrap();
    c.visit_embedding_keys(&scope, "fixture", |id, _| found.push(id))
        .unwrap();
    assert_eq!(found, [1]);
    c.connection().execute("DELETE FROM preview", []).unwrap();
    assert_eq!(c.count_assets(&query).unwrap(), 0);
}

#[test]
fn old_results_cannot_be_found_or_saved_after_identity_or_pixels_change() {
    for change in [
        "UPDATE asset SET uid='replacement' WHERE id=1",
        "UPDATE asset SET content_hash='other' WHERE id=1",
        "UPDATE preview SET hash=(SELECT max(hash) FROM preview_blob)",
        "UPDATE preview SET source_hash='other'",
    ] {
        let (c, d) = fixture();
        c.store_preview_blob(&"b".repeat(64), None).unwrap();
        c.store_description(1, &d).unwrap();
        c.connection().execute_batch(change).unwrap();
        let generation = c.generation().unwrap();
        assert_eq!(c.description(1).unwrap(), None);
        assert_eq!(c.count_assets(&description_query()).unwrap(), 0);
        let q = AssetQuery {
            ranked: vec![1],
            text_like: Some("CAFÉ".into()),
            ..Default::default()
        };
        let page = c.query_assets_page(&q, 0, 1).unwrap();
        assert_eq!(page.assets[0].id, 1);
        assert!(page.description_matches.is_empty());
        assert!(c.store_description(1, &d).is_err());
        assert_eq!(c.generation().unwrap(), generation);
    }
}

#[test]
fn malformed_records_are_ignored_and_regenerable() {
    let (c, d) = fixture();
    c.store_description(1, &d).unwrap();
    let invalid = Description {
        text: "x".repeat(4097),
        ..d.clone()
    };
    assert!(c.store_description(1, &invalid).is_err());
    assert_eq!(c.description(1).unwrap().as_ref(), Some(&d));
    for bytes in [
        vec![255],
        vec![0; 16385],
        serde_json::to_vec(&invalid).unwrap(),
    ] {
        c.connection()
            .execute("UPDATE metadata_raw SET value=?1", [bytes])
            .unwrap();
        assert!(c.description(1).unwrap().is_none());
        assert_eq!(c.count_assets(&description_query()).unwrap(), 0);
    }
    c.store_description(1, &d).unwrap();
    assert_eq!(c.description(1).unwrap(), Some(d));
}
