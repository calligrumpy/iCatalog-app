#![cfg(test)]

use icatalog_catalog::Annotation;
use icatalog_engine::*;

fn tmp(name: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("icat-edit-{name}-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

fn asset(name: &str) -> icatalog_catalog::Asset {
    icatalog_catalog::Asset {
        id: 0,
        uid: format!("u-{name}"),
        folder_id: None,
        path: format!("pics/{name}"),
        path_raw: None,
        name: name.into(),
        name_raw: None,
        format: Some("JPEG".into()),
        file_size: None,
        width: None,
        height: None,
        color_space: None,
        mtime: None,
        content_hash: None,
        missing: false,
    }
}

fn seed(name: &str) -> (Context, i64, i64, std::path::PathBuf) {
    let p = tmp(name);
    let mut ctx = Context::open(&p).unwrap();
    dispatch(&mut ctx, "init", &Params::new()).unwrap();
    let a = ctx.catalog().insert_asset(&asset("sunset.jpg")).unwrap();
    let b = ctx.catalog().insert_asset(&asset("beach.png")).unwrap();
    (ctx, a, b, p)
}

fn edit(ctx: &mut Context, id: i64, kv: &[(&str, &str)]) -> Outcome {
    let mut p = Params::new();
    p.set("id", id.to_string());
    for (k, v) in kv {
        p.set(*k, *v);
    }
    dispatch(ctx, "edit", &p).unwrap()
}

fn names(ctx: &Context, id: i64) -> Vec<String> {
    ctx.catalog()
        .asset_keywords(id)
        .unwrap()
        .into_iter()
        .map(|k| k.name)
        .collect()
}

fn keep(rows: Outcome) -> String {
    match rows {
        Outcome::Text(t) => t,
        Outcome::Table { .. } => panic!("expected text outcome"),
        _ => panic!("unexpected typed outcome"),
    }
}

#[test]
fn rating_and_label() {
    let (mut ctx, a, _, p) = seed("rl");
    let o = keep(edit(&mut ctx, a, &[("rating", "4"), ("label", "2")]));
    assert!(o.contains("rating 4"), "{o}");
    assert!(o.contains("label 2"), "{o}");
    let ann = ctx.catalog().annotation(a).unwrap().unwrap();
    assert_eq!(ann.rating, 4);
    assert_eq!(ann.label, 2);
    assert!(ann.updated_utc.is_some());
    keep(edit(&mut ctx, a, &[("rating", "4")]));
    let ann = ctx.catalog().annotation(a).unwrap().unwrap();
    assert_eq!(ann.rating, 4);
    drop(ctx);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn unchanged_rating_and_label_do_not_write_annotations() {
    let (mut ctx, a, b, p) = seed("noop-annotation");
    edit(&mut ctx, a, &[("rating", "4"), ("label", "2")]);
    let before = ctx.catalog().annotation(a).unwrap().unwrap();
    let generation = ctx.catalog().generation().unwrap();
    let revision = ctx.catalog().annotation_states().unwrap()[0].revision;

    let result = keep(edit(&mut ctx, a, &[("rating", "4"), ("label", "2")]));
    assert!(result.contains("nothing changed"));
    assert_eq!(ctx.catalog().annotation(a).unwrap(), Some(before));
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
    assert_eq!(
        ctx.catalog().annotation_states().unwrap()[0].revision,
        revision
    );

    let result = keep(edit(&mut ctx, b, &[("rating", "0"), ("label", "0")]));
    assert!(result.contains("nothing changed"));
    assert!(ctx.catalog().annotation(b).unwrap().is_none());
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
    drop(ctx);
    let _ = std::fs::remove_file(p);
}

#[test]
fn preserves_other_annotation_fields() {
    let (mut ctx, a, _, p) = seed("pres");
    let ann = Annotation {
        asset_id: a,
        rating: 0,
        label: 0,
        caption: Some("shot at dusk".into()),
        headline: None,
        creator: Some("andy".into()),
        copyright: None,
        updated_utc: None,
    };
    ctx.catalog().set_annotation(&ann).unwrap();
    let o = keep(edit(&mut ctx, a, &[("rating", "5")]));
    assert!(o.contains("rating 5"), "{o}");
    let ann = ctx.catalog().annotation(a).unwrap().unwrap();
    assert_eq!(ann.rating, 5);
    assert_eq!(ann.caption.as_deref(), Some("shot at dusk"));
    assert_eq!(ann.creator.as_deref(), Some("andy"));
    drop(ctx);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn reviewed_batch_clear_checks_generation_before_any_edits() {
    let (mut ctx, a, b, path) = seed("review-clear");
    edit(&mut ctx, a, &[("keyword", "seen")]);
    let mut params = Params::new();
    params
        .set("assets", format!("{a},{b}"))
        .set("clear-keywords", "true")
        .set(
            "expected-generation",
            ctx.catalog().generation().unwrap().unwrap().to_string(),
        );
    let mut other = Context::open_existing(&path).unwrap();
    edit(&mut other, b, &[("keyword", "unseen")]);
    let generation = ctx.catalog().generation().unwrap().unwrap();
    assert!(dispatch(&mut ctx, "edit", &params).is_err());
    assert_eq!(ctx.catalog().generation().unwrap(), Some(generation));
    assert_eq!(names(&ctx, a), ["seen"]);
    assert_eq!(names(&ctx, b), ["unseen"]);
    params.set("expected-generation", generation.to_string());
    dispatch(&mut ctx, "edit", &params).unwrap();
    assert!(names(&ctx, a).is_empty() && names(&ctx, b).is_empty());
    drop(other);
    drop(ctx);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn keywords_add_remove_and_clear() {
    let (mut ctx, a, _, p) = seed("kw");
    let o = keep(edit(&mut ctx, a, &[("keyword", "sunset, beach")]));
    assert!(o.contains("+sunset"), "{o}");
    assert!(o.contains("+beach"), "{o}");
    assert_eq!(names(&ctx, a), vec!["beach", "sunset"]);

    let o = edit(&mut ctx, a, &[("keyword", "sunset")]);
    let o = keep(o);
    assert_eq!(
        o,
        "asset ".to_string()
            + &a.to_string()
            + " (sunset.jpg) already has these values; nothing changed"
    );
    assert_eq!(names(&ctx, a).len(), 2);

    keep(edit(&mut ctx, a, &[("remove-keyword", "sunset")]));
    assert_eq!(names(&ctx, a), vec!["beach"]);

    keep(edit(&mut ctx, a, &[("clear-keywords", "true")]));
    assert!(names(&ctx, a).is_empty());

    let mut other = Params::new();
    other.set("id", a.to_string());
    assert!(matches!(
        dispatch(&mut ctx, "edit", &other),
        Err(EngineError::BadParam(_))
    ));
    drop(ctx);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn combined_keyword_operations_use_the_final_set_for_each_asset() {
    let (mut ctx, a, b, path) = seed("combined-keywords");
    edit(&mut ctx, a, &[("keyword", "alpha")]);
    let result = keep(edit(
        &mut ctx,
        a,
        &[("keyword", "beta"), ("clear-keywords", "true")],
    ));
    assert!(result.contains("keywords cleared"), "{result}");
    assert!(names(&ctx, a).is_empty());
    assert!(!result.contains("+beta"), "{result}");

    let generation = ctx.catalog().generation().unwrap();
    let result = keep(edit(
        &mut ctx,
        b,
        &[
            ("keyword-exact", "Paris, France"),
            ("remove-keyword-exact", "Paris, France"),
        ],
    ));
    assert!(result.contains("nothing changed"), "{result}");
    assert!(names(&ctx, b).is_empty());
    assert_eq!(ctx.catalog().generation().unwrap(), generation);

    edit(&mut ctx, a, &[("keyword", "old,retain")]);
    let mut params = Params::new();
    params
        .set("assets", format!("{a},{b}"))
        .set("keyword", "new,retain")
        .set("remove-keyword", "old,new");
    let result = keep(dispatch(&mut ctx, "edit", &params).unwrap());
    assert_eq!(result, "edited 2 of 2 assets");
    assert_eq!(names(&ctx, a), vec!["retain"]);
    assert_eq!(names(&ctx, b), vec!["retain"]);

    params.set("clear-keywords", "true");
    let result = keep(dispatch(&mut ctx, "edit", &params).unwrap());
    assert_eq!(result, "edited 2 of 2 assets");
    assert!(names(&ctx, a).is_empty());
    assert!(names(&ctx, b).is_empty());
    drop(ctx);
    let reopened = Context::open(&path).unwrap();
    assert!(names(&reopened, a).is_empty());
    assert!(names(&reopened, b).is_empty());
}

#[test]
fn exact_keyword_edit_preserves_commas_and_other_names() {
    let (mut ctx, a, _, p) = seed("exact-keyword");
    edit(&mut ctx, a, &[("keyword", "Paris,France")]);
    edit(&mut ctx, a, &[("keyword-exact", "Paris, France")]);
    assert_eq!(names(&ctx, a), vec!["France", "Paris", "Paris, France"]);
    let result = keep(edit(
        &mut ctx,
        a,
        &[("remove-keyword-exact", "Paris, France")],
    ));
    assert!(result.contains("-Paris, France"));
    assert_eq!(names(&ctx, a), vec!["France", "Paris"]);
    drop(ctx);
    let _ = std::fs::remove_file(p);
}

#[test]
fn other_asset_unaffected() {
    let (mut ctx, a, b, p) = seed("other");
    edit(&mut ctx, a, &[("keyword", "sunset"), ("rating", "5")]);
    assert_eq!(names(&ctx, b), Vec::<String>::new());
    assert!(ctx.catalog().annotation(b).unwrap().is_none());
    drop(ctx);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn validation() {
    let (mut ctx, a, _, p) = seed("val");
    assert!(matches!(
        dispatch(&mut ctx, "edit", &Params::new()),
        Err(EngineError::BadParam(_))
    ));
    let mut no_id = Params::new();
    no_id.set("rating", "3");
    assert!(matches!(
        dispatch(&mut ctx, "edit", &no_id),
        Err(EngineError::BadParam(_))
    ));
    for (k, v) in [
        ("rating", "6"),
        ("rating", "-1"),
        ("rating", "abc"),
        ("label", "11"),
        ("label", "-2"),
        ("id", "9999"),
        ("id", "abc"),
        ("clear-keywords", "banana"),
        ("keyword", ","),
    ] {
        let mut ps = Params::new();
        ps.set("id", a.to_string());
        ps.set(k, v);
        assert!(
            matches!(
                dispatch(&mut ctx, "edit", &ps),
                Err(EngineError::BadParam(_))
            ),
            "{k}={v} should be a BadParam"
        );
    }
    drop(ctx);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn uninitialised_is_unsupported() {
    let p = tmp("uninit");
    let mut ctx = Context::open(&p).unwrap();
    let mut ps = Params::new();
    ps.set("id", "1");
    ps.set("rating", "3");
    assert!(matches!(
        dispatch(&mut ctx, "edit", &ps),
        Err(EngineError::Unsupported(_))
    ));
    drop(ctx);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn invalid_rating_rolls_back_keywords_written_before_validation() {
    let (mut ctx, id, _, path) = seed("rollback");
    let mut params = Params::new();
    params.set("id", id.to_string());
    params.set("keyword", "must-not-survive");
    params.set("rating", "99");
    assert!(dispatch_guarded(&mut ctx, "edit", &params).is_err());
    assert!(names(&ctx, id).is_empty());
    assert_eq!(ctx.catalog().stats().unwrap().keywords, 0);
    assert!(ctx.catalog().annotation(id).unwrap().is_none());
    drop(ctx);
    let ctx = Context::open(&path).unwrap();
    assert!(names(&ctx, id).is_empty());
    drop(ctx);
    let _ = std::fs::remove_file(path);
}

#[test]
fn batch_edit_changes_only_requested_fields_and_skips_duplicates() {
    let (mut ctx, a, b, path) = seed("batch");
    edit(
        &mut ctx,
        a,
        &[("rating", "4"), ("keyword-exact", "Paris, France")],
    );
    edit(
        &mut ctx,
        b,
        &[("label", "3"), ("keyword-exact", "existing")],
    );
    let mut params = Params::new();
    params.set("assets", format!("{a},{b},{a}"));
    params.set("rating", "4");
    params.set("label", "2");
    params.set("keyword-exact", "Paris, France");
    let result = keep(dispatch(&mut ctx, "edit", &params).unwrap());
    assert_eq!(result, "edited 2 of 2 assets");
    for id in [a, b] {
        let annotation = ctx.catalog().annotation(id).unwrap().unwrap();
        assert_eq!((annotation.rating, annotation.label), (4, 2));
    }
    assert_eq!(names(&ctx, a), vec!["Paris, France"]);
    assert_eq!(names(&ctx, b), vec!["Paris, France", "existing"]);
    let generation = ctx.catalog().generation().unwrap();
    assert_eq!(
        keep(dispatch(&mut ctx, "edit", &params).unwrap()),
        "edited 0 of 2 assets"
    );
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
    drop(ctx);
    let reopened = Context::open(&path).unwrap();
    assert_eq!(reopened.catalog().annotation(b).unwrap().unwrap().label, 2);
    drop(reopened);
    let _ = std::fs::remove_file(path);
}

#[test]
fn batch_edit_rejects_invalid_targets_and_rolls_back() {
    let (mut ctx, a, b, path) = seed("batch-rollback");
    let generation = ctx.catalog().generation().unwrap();
    let mut params = Params::new();
    params.set("assets", format!("{a},99999,{b}"));
    params.set("keyword-exact", "must-not-survive");
    assert!(matches!(
        dispatch(&mut ctx, "edit", &params),
        Err(EngineError::BadParam(_))
    ));
    assert!(names(&ctx, a).is_empty());
    assert!(names(&ctx, b).is_empty());
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
    for invalid in ["", "1,", "0,1", "-1,2", "1,nope"] {
        params.set("assets", invalid);
        assert!(matches!(
            dispatch(&mut ctx, "edit", &params),
            Err(EngineError::BadParam(_))
        ));
    }
    params.set("assets", a.to_string());
    params.set("id", a.to_string());
    assert!(matches!(
        dispatch(&mut ctx, "edit", &params),
        Err(EngineError::BadParam(_))
    ));
    drop(ctx);
    let _ = std::fs::remove_file(path);
}
