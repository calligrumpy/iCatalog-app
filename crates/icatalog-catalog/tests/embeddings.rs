#![cfg(test)]

use icatalog_catalog::{Catalog, Preview, EMBEDDING_DIMENSIONS};

fn fixture() -> (Catalog, String, [f32; EMBEDDING_DIMENSIONS]) {
    let c = Catalog::open_in_memory().unwrap();
    c.insert_catalogue("test", "t").unwrap();
    c.connection().execute(
        "INSERT INTO asset(id,uid,path,name,content_hash) VALUES (1,'one','/one','One','source')", []
    ).unwrap();
    let hash = "a".repeat(64);
    c.store_preview_blob(&hash, None).unwrap();
    c.store_preview(&Preview {
        asset_id: 1,
        hash: hash.clone(),
        width: 1,
        height: 1,
        source_hash: "source".into(),
    })
    .unwrap();
    let mut vector = [0.; EMBEDDING_DIMENSIONS];
    vector[0] = 0.6;
    vector[1] = -0.8;
    (c, hash, vector)
}

#[test]
fn round_trip_rejects_damage_and_recovers_without_editing_annotations() {
    let (c, hash, vector) = fixture();
    let save = || {
        c.store_embedding(1, "one", "source", &hash, "fixture", &vector)
            .unwrap()
    };
    let annotations = c.annotation_states().unwrap();
    let before = c.generation().unwrap().unwrap();
    assert!(save());
    assert!(!save());
    assert_eq!(c.generation().unwrap(), Some(before + 1));
    assert!(c.has_embeddings("fixture").unwrap());
    assert!(!c.embedding_current(1, "different").unwrap());
    let mut read = Vec::new();
    c.visit_embeddings("fixture", |id, _, v| {
        assert_eq!(id, 1);
        read.extend_from_slice(v);
        true
    })
    .unwrap();
    assert_eq!(read, vector);
    for change in [
        "UPDATE image_embedding SET embedding=zeroblob(3072)",
        "UPDATE image_embedding SET checksum=zeroblob(32)",
        "UPDATE image_embedding SET model='different'",
        "PRAGMA ignore_check_constraints=ON; UPDATE image_embedding SET embedding=x'1234'; PRAGMA ignore_check_constraints=OFF"
    ] {
        c.connection().execute_batch(change).unwrap();
        assert!(!c.embedding_current(1, "fixture").unwrap());
        assert!(!c.embedding_current(1, "different").unwrap());
        assert!(save());
        assert!(c.embedding_current(1, "fixture").unwrap());
    }
    assert_eq!(c.annotation_states().unwrap(), annotations);
}

#[test]
fn rejects_invalid_vectors_and_stale_writes() {
    let (c, hash, vector) = fixture();
    for bad in [
        &[0.][..],
        &[0.; EMBEDDING_DIMENSIONS],
        &[1.; EMBEDDING_DIMENSIONS],
        &[f32::NAN; EMBEDDING_DIMENSIONS],
        &[f32::INFINITY; EMBEDDING_DIMENSIONS],
    ] {
        assert!(c
            .store_embedding(1, "one", "source", &hash, "fixture", bad)
            .is_err());
    }
    assert!(!c.has_embeddings("fixture").unwrap());
    for change in [
        "UPDATE asset SET uid='two'",
        "UPDATE asset SET content_hash='new'",
        "UPDATE preview SET source_hash='changed'",
        "DELETE FROM preview",
    ] {
        let tx = c.connection().unchecked_transaction().unwrap();
        c.store_embedding(1, "one", "source", &hash, "fixture", &vector)
            .unwrap();
        tx.execute(change, []).unwrap();
        assert!(!c.embedding_current(1, "fixture").unwrap());
        assert!(c
            .store_embedding(1, "one", "source", &hash, "fixture", &vector)
            .is_err());
        tx.rollback().unwrap();
        assert!(!c.has_embeddings("fixture").unwrap());
    }
}
