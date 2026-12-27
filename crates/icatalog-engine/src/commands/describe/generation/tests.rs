use super::*;
use crate::dispatch_guarded;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

fn fixture() -> (tempfile::TempDir, Context) {
    let root = tempfile::tempdir().unwrap();
    let media = root.path().join("originals");
    std::fs::create_dir(&media).unwrap();
    for i in 1..=2 {
        image::RgbImage::from_pixel(10, 5, image::Rgb([i * 80, 0, 0]))
            .save(media.join(format!("{i}.png")))
            .unwrap();
    }
    let mut ctx = Context::open(root.path().join("test.icatalog")).unwrap();
    dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
    dispatch_guarded(
        &mut ctx,
        "import",
        Params::new().set("path", media.to_str().unwrap()),
    )
    .unwrap();
    dispatch_guarded(
        &mut ctx,
        "previews",
        Params::new().set("action", "generate"),
    )
    .unwrap();
    std::fs::remove_dir_all(media).unwrap();
    (root, ctx)
}

#[test]
#[cfg(all(feature = "descriptions", not(target_arch = "wasm32")))]
fn omitted_model_reuses_a_current_smolvlm_description() {
    let (_root, mut ctx) = fixture();
    let mut params = Params::new();
    params.set("action", "generate").set("assets", "1");
    generate(&mut ctx, &params, icatalog_media::smolvlm::MODEL_ID, |_| {
        Ok("Saved description".into())
    })
    .unwrap();
    let before = ctx.catalog().generation().unwrap();
    let result = dispatch_guarded(&mut ctx, "describe", &params).unwrap();
    assert!(result.render().contains("Generated 0, current 1"));
    assert_eq!(ctx.catalog().generation().unwrap(), before);
}

#[test]
fn cancellation_preserves_work_and_resume_skips_it_without_originals() {
    let (_root, mut ctx) = fixture();
    let cancel = Arc::new(AtomicBool::new(false));
    ctx.set_cancel_flag(Some(cancel.clone()));
    let mut params = Params::new();
    params.set("all", "true");
    let first = generate(&mut ctx, &params, "fixture", |image| {
        assert_eq!((image.width, image.height), (10, 5));
        cancel.store(true, Ordering::Relaxed);
        Ok("Red bicycle".into())
    })
    .unwrap();
    assert!(first.render().starts_with("Cancelled"));
    let mut ctx = Context::open_existing(ctx.path()).unwrap();
    let result = generate(&mut ctx, &params, "fixture", |image| {
        assert_eq!(image.asset_id, 2);
        Ok("Cat".into())
    })
    .unwrap();
    assert!(result.render().contains("Generated 1, current 1"));
    let generation = ctx.catalog().generation().unwrap();
    generate(&mut ctx, &params, "fixture", |_| {
        panic!("already generated")
    })
    .unwrap();
    assert_eq!(generation, ctx.catalog().generation().unwrap());
    let shown = dispatch_guarded(
        &mut ctx,
        "describe",
        Params::new().set("action", "show").set("id", "1"),
    )
    .unwrap();
    assert!(shown.render().contains("Red bicycle"));
    for (query, only, hits) in [
        ("BICYCLE", false, 1),
        ("BICYCLE", true, 1),
        (".png", true, 0),
        (".png", false, 2),
    ] {
        let mut find = Params::new();
        find.set("query", query);
        if only {
            find.set("description-only", "true");
        }
        let Outcome::Table { rows, .. } = dispatch_guarded(&mut ctx, "find", &find).unwrap() else {
            panic!()
        };
        assert_eq!(rows.len(), hits);
    }
}

#[test]
fn smart_batch_retries_after_a_failed_write_and_regenerates_for_a_new_model() {
    let (_root, mut ctx) = fixture();
    let id = ctx.catalog().insert_collection("PNGs").unwrap();
    ctx.catalog()
        .set_smart_rules(
            id,
            &icatalog_catalog::SmartRules {
                format: Some("png".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let mut params = Params::new();
    params.set("collection", id.to_string());
    // An invalid second result must roll back independently of the first.
    let error = generate(&mut ctx, &params, "v1", |image| {
        Ok(if image.asset_id == 1 { "First" } else { "" }.into())
    })
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("invalid generated image description"));
    assert!(ctx.catalog().description(2).unwrap().is_none());
    let report = generate(&mut ctx, &params, "v1", |image| {
        assert_eq!(image.asset_id, 2);
        Ok("Second".into())
    })
    .unwrap();
    assert!(report.render().contains("Generated 1, current 1"));
    let report = generate(&mut ctx, &params, "v2", |_| Ok("New".into())).unwrap();
    assert!(report.render().contains("Generated 2"));
    assert_eq!(ctx.catalog().description(1).unwrap().unwrap().model, "v2");
}

#[test]
fn regeneration_reruns_the_current_model_and_only_writes_changed_text() {
    let (_root, mut ctx) = fixture();
    let mut params = Params::new();
    params.set("assets", "1");
    generate(&mut ctx, &params, "model", |_| Ok("Original".into())).unwrap();
    let saved = ctx.catalog().description(1).unwrap().unwrap();
    let before = ctx.catalog().generation().unwrap();
    params.set("regenerate", "true").set(
        "expected-description",
        serde_json::to_string(&saved).unwrap(),
    );
    let identical = generate(&mut ctx, &params, "model", |_| Ok("Original".into())).unwrap();
    assert!(identical.render().contains("Identical results: 1"));
    assert_eq!(ctx.catalog().generation().unwrap(), before);
    assert!(generate(&mut ctx, &params, "model", |_| Err(
        EngineError::Unsupported("model unavailable".into())
    ))
    .is_err());
    assert_eq!(ctx.catalog().description(1).unwrap(), Some(saved));

    let result = generate(&mut ctx, &params, "model", |image| {
        assert_eq!(image.asset_id, 1);
        Ok("Revised".into())
    })
    .unwrap();
    assert!(result.render().contains("Generated 1, current 0"));
    assert!(ctx.catalog().generation().unwrap() > before);
    assert!(generate(&mut ctx, &params, "model", |_| panic!("stale selection")).is_err());
    assert_eq!(
        ctx.catalog().description(1).unwrap().unwrap().text,
        "Revised"
    );
    assert!(ctx.catalog().description(2).unwrap().is_none());
}

#[test]
fn concurrent_same_model_regeneration_preserves_the_first_published_change() {
    let (_root, mut ctx) = fixture();
    let mut params = Params::new();
    params.set("assets", "1").set("regenerate", "true");
    generate(&mut ctx, &params, "model", |_| Ok("Before".into())).unwrap();
    let mut writer = Context::open_existing(ctx.path()).unwrap();
    let summary = generate(&mut ctx, &params, "model", |_| {
        generate(&mut writer, &params, "model", |_| Ok("First".into()))?;
        Ok("Late".into())
    })
    .unwrap();
    assert!(summary.render().contains("changed assets 1"));
    assert_eq!(ctx.catalog().description(1).unwrap().unwrap().text, "First");
}

#[test]
fn a_failed_switch_or_concurrent_generation_preserves_the_saved_description() {
    let (_root, mut ctx) = fixture();
    let mut writer = Context::open_existing(ctx.path()).unwrap();
    let mut params = Params::new();
    params.set("assets", "1");
    let summary = generate(&mut ctx, &params, "blip", |_| {
        generate(&mut writer, &params, "florence2", |_| Ok("First".into()))?;
        Ok("Late".into())
    })
    .unwrap();
    assert!(summary.render().contains("changed assets 1"));
    let before = ctx.catalog().generation().unwrap();
    assert!(generate(&mut ctx, &params, "blip", |_| {
        Err(EngineError::Unsupported("Unavailable weights".into()))
    })
    .is_err());
    assert_eq!(ctx.catalog().generation().unwrap(), before);
    let saved = ctx.catalog().description(1).unwrap().unwrap();
    assert_eq!(saved.model, "florence2");
    assert_eq!(saved.text, "First");
}

#[test]
fn concurrent_replacement_during_inference_cannot_receive_the_old_result() {
    let (_root, mut ctx) = fixture();
    let writer = Context::open_existing(ctx.path()).unwrap();
    let result = generate(
        &mut ctx,
        Params::new().set("assets", "2,2"),
        "fixture",
        |_| {
            let mut asset = writer.catalog().asset(2).unwrap().unwrap();
            let reference = writer.catalog().preview(2).unwrap().unwrap();
            writer
                .catalog()
                .connection()
                .execute("DELETE FROM asset WHERE id=2", [])
                .unwrap();
            asset.uid = writer.catalog().new_asset_uid().unwrap();
            assert_eq!(writer.catalog().insert_asset(&asset).unwrap(), 2);
            writer.catalog().store_preview(&reference).unwrap();
            Ok("Old image".into())
        },
    )
    .unwrap();
    assert!(result.render().contains("changed assets 1"));
    assert!(ctx.catalog().description(2).unwrap().is_none());
}

#[test]
fn in_place_generation_through_an_alias_ignores_unrelated_marker_rows() {
    let (root, ctx) = fixture();
    let alias = root.path().join("alias.icatalog");
    std::fs::hard_link(ctx.path(), &alias).unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "INSERT INTO metadata_raw VALUES (1, 'preview_generator', 'other', 0, 123)",
            [],
        )
        .unwrap();
    let mut other = Context::open_existing(&alias).unwrap();
    let result = generate(
        &mut other,
        Params::new().set("all", "true"),
        "fixture",
        |_| Ok("Red".into()),
    )
    .unwrap();
    assert!(result.render().contains("Generated 2"));
    assert_eq!(ctx.catalog().description(1).unwrap().unwrap().text, "Red");
}

#[test]
fn description_generation_checks_the_preview_version_for_the_detected_format() {
    let (_root, mut ctx) = fixture();
    // Keep the synthetic JPEG pixels and simulate a current and a stale HEIC preview.
    let catalog = ctx.catalog();
    catalog
        .connection()
        .execute("UPDATE asset SET format='heic'", [])
        .unwrap();
    let preview = catalog.preview(1).unwrap().unwrap();
    catalog
        .insert_metadata_raw(&icatalog_catalog::MetadataRaw {
            asset_id: 1,
            scheme: "preview_generator".into(),
            key: "jpeg".into(),
            seq: 0,
            value: format!(
                "{}:{}",
                icatalog_media::generator_version(Some("heic")),
                preview.hash
            )
            .into_bytes(),
        })
        .unwrap();
    let result = generate(
        &mut ctx,
        Params::new().set("all", "true"),
        "fixture",
        |image| {
            assert_eq!(image.asset_id, 1);
            Ok("Red".into())
        },
    )
    .unwrap();
    assert!(result.render().contains("unavailable previews 1"));
    assert_eq!(ctx.catalog().description(1).unwrap().unwrap().text, "Red");
    assert!(ctx.catalog().description(2).unwrap().is_none());
}

#[test]
fn missing_and_corrupt_previews_are_skipped_without_model_loading() {
    let (_root, mut ctx) = fixture();
    let conn = ctx.catalog().connection();
    conn.execute("DELETE FROM preview WHERE asset_id=1", [])
        .unwrap();
    conn.execute("UPDATE preview_blob SET bytes=x'00'", [])
        .unwrap();
    let result = generate(
        &mut ctx,
        Params::new().set("all", "true"),
        "fixture",
        |_| panic!("invalid preview"),
    )
    .unwrap();
    assert!(result.render().contains("unavailable previews 2"));
}

#[test]
fn description_batch_continues_after_missing_bytes_or_inconsistent_dimensions() {
    for sql in [
        "UPDATE preview_blob SET bytes=NULL WHERE hash=(SELECT hash FROM preview WHERE asset_id=1)",
        "UPDATE preview SET width=width+1 WHERE asset_id=1",
    ] {
        let (_root, mut ctx) = fixture();
        ctx.catalog().connection().execute(sql, []).unwrap();
        let report = generate(
            &mut ctx,
            Params::new().set("all", "true"),
            "fixture",
            |image| {
                assert_eq!(image.asset_id, 2);
                Ok("Second".into())
            },
        )
        .unwrap();
        assert!(report.render().contains("unavailable previews 1"));
        assert!(ctx.catalog().description(1).unwrap().is_none());
        assert_eq!(
            ctx.catalog().description(2).unwrap().unwrap().text,
            "Second"
        );
    }
}

#[test]
fn selection_checks_stable_identities_and_collection_membership() {
    let (_root, mut ctx) = fixture();
    let id = ctx.catalog().insert_collection("Test").unwrap();
    ctx.catalog().add_to_collection(id, 2).unwrap();
    let uid = ctx.catalog().collection(id).unwrap().unwrap().uid;
    let mut params = Params::new();
    params
        .set("collection", id.to_string())
        .set("collection-uid", &uid);
    generate(&mut ctx, &params, "fixture", |image| {
        assert_eq!(image.asset_id, 2);
        Ok("A duck".into())
    })
    .unwrap();
    assert!(ctx.catalog().description(1).unwrap().is_none());
    assert_eq!(
        ctx.catalog().description(2).unwrap().unwrap().text,
        "A duck"
    );
    params.set("collection-uid", "replaced");
    assert!(selection(&ctx, &params).is_err());
    assert!(selection(
        &ctx,
        Params::new()
            .set("all", "true")
            .set("catalogue-id", "replaced")
    )
    .is_err());
    assert!(selection(
        &ctx,
        Params::new()
            .set("assets", "1")
            .set("asset-uids", r#"["replaced"]"#)
    )
    .is_err());
    assert!(selection(&ctx, Params::new().set("all", "true").set("assets", "1")).is_err());
    let reader = Context::open_read_only(ctx.path()).unwrap();
    assert!(selection(&reader, Params::new().set("all", "true")).is_err());
}
