use super::*;
use crate::{dispatch_guarded, Params};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

fn fixture() -> (tempfile::TempDir, Context, String, LegacyCache) {
    let temp = tempfile::tempdir().unwrap();
    let originals = temp.path().join("media");
    fs::create_dir(&originals).unwrap();
    for i in [50, 100] {
        image::RgbImage::from_pixel(10, 5, image::Rgb([i, 15, 55]))
            .save(originals.join(format!("{i}.png")))
            .unwrap();
    }
    let mut ctx = Context::open(temp.path().join("test.icatalog")).unwrap();
    dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
    dispatch_guarded(
        &mut ctx,
        "import",
        Params::new().set("path", originals.to_str().unwrap()),
    )
    .unwrap();
    dispatch_guarded(
        &mut ctx,
        "previews",
        Params::new().set("action", "generate"),
    )
    .unwrap();
    fs::remove_dir_all(originals).unwrap();
    let id = require_catalogue(&ctx).unwrap().id;
    let cache = LegacyCache::new(temp.path(), "fixture", &id);
    (temp, ctx, id, cache)
}
fn vector(index: usize) -> Vec<f32> {
    let mut v = vec![0.; DIM];
    v[index] = 1.;
    v
}

#[test]
fn offline_index_resumes_and_ranks_only_current_previews() {
    let (_tmp, mut ctx, id, cache) = fixture();
    let generation = ctx.catalog().generation().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    ctx.set_cancel_flag(Some(cancel.clone()));
    let partial = generate(&mut ctx, &id, &cache, |_| {
        cancel.store(true, Ordering::Relaxed);
        Ok(vector(0))
    })
    .unwrap();
    assert!(partial.render().contains("cancelled"));
    let mut ctx = Context::open_existing(ctx.path()).unwrap();
    let resumed = generate(&mut ctx, &id, &cache, |_| Ok(vector(1))).unwrap();
    assert!(resumed.render().contains("Indexed 1, cached 1"));
    generate(&mut ctx, &id, &cache, |_| panic!("unexpected inference")).unwrap();
    assert_eq!(
        ctx.catalog().generation().unwrap(),
        Some(generation.unwrap() + 2)
    );
    let mut reader = Context::open_read_only(ctx.path()).unwrap();
    assert!(generate(&mut reader, &id, &cache, |_| panic!()).is_err());
    let matches = search(&reader, id, "fixture", &vector(1)).unwrap();
    let mut q = AssetQuery {
        text_like: Some("not in text".into()),
        ..Default::default()
    };
    matches.apply_at(reader.catalog(), &mut q, 0.).unwrap();
    assert_eq!(q.ranked, vec![2, 1]);
    assert_eq!(
        reader.catalog().query_assets_page(&q, 0, 1).unwrap().assets[0].id,
        2
    );
    dispatch_guarded(
        &mut ctx,
        "previews",
        Params::new().set("action", "remove").set("assets", "2"),
    )
    .unwrap();
    matches.apply_at(reader.catalog(), &mut q, 0.).unwrap();
    assert_eq!(q.ranked, vec![1]);
    ctx.catalog()
        .connection()
        .execute("UPDATE asset SET content_hash='changed' WHERE id=1", [])
        .unwrap();
    matches.apply_at(reader.catalog(), &mut q, 0.).unwrap();
    assert!(q.ranked.is_empty());
    assert!(reader.catalog().query_assets(&q).unwrap().is_empty());
}

#[test]
fn changed_selection_during_inference_is_not_published() {
    let (_tmp, mut ctx, id, cache) = fixture();
    let other = Context::open_existing(ctx.path()).unwrap();
    let mut changed = false;
    let result = generate(&mut ctx, &id, &cache, |_| {
        if !changed {
            changed = true;
            other
                .catalog()
                .connection()
                .execute("UPDATE asset SET uid='replaced' WHERE id=1", [])
                .unwrap();
        }
        Ok(vector(0))
    })
    .unwrap();
    assert!(result
        .render()
        .contains("Indexed 1, cached 0, unavailable or changed 1"));
    assert!(!ctx.catalog().embedding_current(1, "fixture").unwrap());
    assert_eq!(ctx.catalog().asset(1).unwrap().unwrap().uid, "replaced");
}

#[test]
fn corrupted_preview_skipped_and_wrong_catalogue_rejected() {
    let (_tmp, mut ctx, id, cache) = fixture();
    ctx.catalog().connection().execute("UPDATE preview_blob SET bytes=X'1234' WHERE hash=(SELECT hash FROM preview WHERE asset_id=1)",[]).unwrap();
    let summary = generate(&mut ctx, &id, &cache, |_| Ok(vector(0))).unwrap();
    assert!(summary
        .render()
        .contains("Indexed 1, cached 0, unavailable or changed 1"));
    let result = dispatch_guarded(
        &mut ctx,
        "semantic",
        Params::new()
            .set("action", "index")
            .set("catalogue-id", "wrong"),
    );
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Catalogue changed"));
}

#[test]
fn imports_only_matching_legacy_entries_then_uses_the_catalogue_alone() {
    let (_tmp, mut ctx, id, cache) = fixture();
    fs::create_dir(&cache.directory).unwrap();
    let first = ctx.catalog().preview(1).unwrap().unwrap().hash;
    let second = ctx.catalog().preview(2).unwrap().unwrap().hash;
    let mut bytes: Vec<_> = vector(0).iter().flat_map(|n| n.to_le_bytes()).collect();
    bytes.extend(cache.checksum(&first, &bytes));
    let misplaced = cache.directory.join(format!("{second}.vec"));
    fs::write(cache.directory.join(format!("{first}.vec")), &bytes).unwrap();
    fs::write(&misplaced, &bytes).unwrap();
    assert!(cache.read(&second).is_none());
    assert!(cache.read("../invalid").is_none());
    let mut inferred = 0;
    let result = generate(&mut ctx, &id, &cache, |_| {
        inferred += 1;
        Ok(vector(1))
    })
    .unwrap();
    assert_eq!(inferred, 1);
    assert!(result.render().contains("Imported 1"));
    assert_eq!(fs::read(misplaced).unwrap(), bytes);
    fs::remove_dir_all(&cache.directory).unwrap();
    generate(&mut ctx, &id, &cache, |_| panic!("unexpected inference")).unwrap();
    assert!(!cache.directory.exists());
    let matches = search(&ctx, id.clone(), "fixture", &vector(0)).unwrap();
    let mut query = AssetQuery::default();
    matches.apply_at(ctx.catalog(), &mut query, 0.).unwrap();
    assert_eq!(query.ranked, [1, 2]);
    // Even the same row number, source and preview must not inherit a prior score.
    ctx.catalog()
        .connection()
        .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
        .unwrap();
    generate(&mut ctx, &id, &cache, |_| Ok(vector(0))).unwrap();
    matches.apply_at(ctx.catalog(), &mut query, 0.).unwrap();
    assert_eq!(query.ranked, [2]);
    assert!(search(&ctx, id, "other model", &vector(0)).is_err());
}

#[test]
fn failed_publication_preserves_completed_entries_and_can_resume() {
    let (_tmp, mut ctx, id, cache) = fixture();
    ctx.catalog()
        .connection()
        .execute_batch(
            "CREATE TRIGGER fail_second BEFORE INSERT ON image_embedding WHEN NEW.asset_id=2
         BEGIN SELECT RAISE(ABORT,'test failure'); END;",
        )
        .unwrap();
    let error = generate(&mut ctx, &id, &cache, |_| Ok(vector(1))).unwrap_err();
    assert!(error.to_string().contains("Saved 1"));
    assert!(ctx.catalog().embedding_current(1, "fixture").unwrap());
    assert!(!ctx.catalog().embedding_current(2, "fixture").unwrap());
    ctx.catalog()
        .connection()
        .execute_batch("DROP TRIGGER fail_second")
        .unwrap();
    let result = generate(&mut ctx, &id, &cache, |_| Ok(vector(0))).unwrap();
    assert!(result.render().contains("Indexed 1, cached 1"));
}

#[test]
fn copied_checksum_cannot_borrow_another_assets_score() {
    let (_tmp, mut ctx, id, cache) = fixture();
    generate(&mut ctx, &id, &cache, |_| Ok(vector(0))).unwrap();
    ctx.catalog().connection().execute(
        "UPDATE image_embedding SET checksum=(SELECT checksum FROM image_embedding WHERE asset_id=1) WHERE asset_id=2", []
    ).unwrap();
    let matches = search(&ctx, id, "fixture", &vector(0)).unwrap();
    let mut query = AssetQuery::default();
    matches.apply(ctx.catalog(), &mut query).unwrap();
    assert_eq!(query.ranked, [1]);
}

#[test]
fn minimum_is_inclusive_and_literal_hits_survive_threshold_changes() {
    let (_tmp, mut ctx, id, cache) = fixture();
    let mut coordinate = 0;
    generate(&mut ctx, &id, &cache, |_| {
        coordinate += 1;
        Ok(vector(coordinate))
    })
    .unwrap();
    let mut query_vector = vector(0);
    query_vector[1] = crate::DEFAULT_SIMILARITY;
    query_vector[2] = crate::BROAD_SIMILARITY;
    query_vector[0] = (1. - query_vector[1].powi(2) - query_vector[2].powi(2)).sqrt();
    let matches = search(&ctx, id, "fixture", &query_vector).unwrap();
    let catalog = ctx.catalog();
    let mut q = AssetQuery {
        text_like: Some("unrelated".into()),
        ..Default::default()
    };
    matches.apply(catalog, &mut q).unwrap();
    assert_eq!(q.ranked, [1]);
    let hits = matches
        .apply_at(catalog, &mut q, crate::BROAD_SIMILARITY)
        .unwrap();
    assert_eq!(hits, [(1, 0.075), (2, 0.05)]);
    assert!(matches
        .apply_at(catalog, &mut q, crate::STRICT_SIMILARITY)
        .unwrap()
        .is_empty());
    assert!(catalog.query_assets(&q).unwrap().is_empty());
    for invalid in [-1.01, 1.01, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(matches.apply_at(catalog, &mut q, invalid).is_err());
    }

    let asset = catalog.asset(2).unwrap().unwrap();
    let preview = catalog.preview(2).unwrap().unwrap();
    catalog
        .store_description(
            2,
            &icatalog_catalog::Description {
                text: "A green Straße".into(),
                model: "test".into(),
                asset_uid: asset.uid,
                source_hash: preview.source_hash,
                preview_hash: preview.hash,
            },
        )
        .unwrap();
    let options = super::super::SearchOptions {
        minimum: crate::DEFAULT_SIMILARITY,
        show_scores: true,
    };
    for (needle, first, second) in [
        ("STRASSE", "SigLIP 2", "Generated description"),
        ("MEDIA/", "SigLIP 2 + Path", "Path"),
        (".PNG", "SigLIP 2 + Filename", "Filename"),
    ] {
        q.text_like = Some(needle.into());
        let hits = matches
            .apply_at(catalog, &mut q, crate::DEFAULT_SIMILARITY)
            .unwrap();
        let Outcome::Table { rows, .. } = options.table(catalog, &q, &hits).unwrap() else {
            panic!()
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(&rows[0][4..], [first, "0.075000", "0.075"]);
        assert_eq!(&rows[1][4..], [second, "-", "-"]);
    }

    catalog
        .connection()
        .execute(
            "UPDATE asset SET path='/Straße/Straße.png', name='Straße.png' WHERE id=2",
            [],
        )
        .unwrap();
    q.text_like = Some("STRASSE".into());
    let broad = super::super::SearchOptions {
        minimum: crate::BROAD_SIMILARITY,
        show_scores: true,
    };
    let hits = matches.apply_at(catalog, &mut q, broad.minimum).unwrap();
    let Outcome::Table { rows, .. } = broad.table(catalog, &q, &hits).unwrap() else {
        panic!()
    };
    assert_eq!(rows.len(), 2);
    assert_eq!(
        &rows[1][4..],
        [
            "SigLIP 2 + Filename + Path + Generated description",
            "0.050000",
            "0.05"
        ]
    );
    let hits = matches.apply_at(catalog, &mut q, options.minimum).unwrap();
    let Outcome::Table { rows, .. } = options.table(catalog, &q, &hits).unwrap() else {
        panic!()
    };
    assert_eq!(
        &rows[1][4..],
        ["Filename + Path + Generated description", "-", "-"]
    );
    q.text_like = None;
    let hits = matches.apply_at(catalog, &mut q, broad.minimum).unwrap();
    let Outcome::Table { rows, .. } = broad.table(catalog, &q, &hits).unwrap() else {
        panic!()
    };
    assert_eq!(rows[1][4], "SigLIP 2");
}

#[test]
fn rank_in_scope_before_the_twenty_hit_cap_and_before_paging() {
    let (_tmp, ctx, id, _cache) = fixture();
    let catalog = ctx.catalog();
    let album = catalog.insert_collection("Last two").unwrap();
    let hash = catalog.preview(1).unwrap().unwrap().hash;
    for i in 3..=25 {
        let uid = format!("id-{i}");
        catalog
            .connection()
            .execute(
                "INSERT INTO asset(id,uid,path,name,content_hash) VALUES(?1,?2,?2,?2,?2)",
                (i, &uid),
            )
            .unwrap();
        catalog
            .store_preview(&Preview {
                asset_id: i,
                hash: hash.clone(),
                source_hash: uid.clone(),
                width: 1,
                height: 1,
            })
            .unwrap();
        catalog
            .store_embedding(i, &uid, &uid, &hash, "fixture", &vector(0))
            .unwrap();
        if i > 23 {
            catalog.add_to_collection(album, i).unwrap();
        }
    }
    let matches = search(&ctx, id, "fixture", &vector(0)).unwrap();
    let mut q = AssetQuery {
        text_like: Some("unrelated".into()),
        limit: Some(1),
        ..Default::default()
    };
    matches.apply(catalog, &mut q).unwrap();
    assert_eq!(q.ranked, (3..=22).collect::<Vec<_>>());
    q.text_like = Some("id-25".into());
    q.limit = None;
    let options = super::super::SearchOptions {
        minimum: 1.,
        show_scores: true,
    };
    let hits = matches.apply_at(catalog, &mut q, options.minimum).unwrap();
    let Outcome::Table { rows, .. } = options.table(catalog, &q, &hits).unwrap() else {
        panic!()
    };
    assert_eq!(rows.len(), 21);
    assert_eq!(&rows[20][4..], ["Filename", "-", "-"]);
    q.limit = Some(1);
    q.collection_id = Some(album);
    assert_eq!(
        matches.apply_at(catalog, &mut q, 1.).unwrap(),
        [(24, 1.), (25, 1.)]
    );
    assert_eq!(catalog.count_assets(&q).unwrap(), 2);
    assert_eq!(catalog.query_assets(&q).unwrap()[0].id, 24);
}
