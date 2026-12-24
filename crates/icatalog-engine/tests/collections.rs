#![cfg(test)]

use icatalog_engine::{dispatch, Context, EngineError, Outcome, Params};

fn params(pairs: &[(&str, &str)]) -> Params {
    let mut params = Params::new();
    for (key, value) in pairs {
        params.set(*key, *value);
    }
    params
}

fn run(ctx: &mut Context, pairs: &[(&str, &str)]) -> Outcome {
    dispatch(ctx, "collection", &params(pairs)).unwrap()
}

fn rows(outcome: Outcome) -> Vec<Vec<String>> {
    match outcome {
        Outcome::Table { rows, .. } => rows,
        Outcome::Text(text) => panic!("expected table, got {text}"),
        _ => panic!("unexpected typed outcome"),
    }
}

fn init(ctx: &mut Context) {
    dispatch(ctx, "init", &Params::new()).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "INSERT INTO folder(id,name) VALUES (1,'Original');
         INSERT INTO asset(id,uid,name,path,folder_id) VALUES
         (1,'one','One.jpg','/synthetic/One.jpg',1),
         (2,'two','Two.jpg','/synthetic/Two.jpg',1);",
        )
        .unwrap();
}

#[test]
fn stale_collection_dialogs_cannot_change_a_replacement() {
    let mut ctx = Context::open_in_memory().unwrap();
    init(&mut ctx);
    run(
        &mut ctx,
        &[
            ("action", "create-smart"),
            ("name", "Original"),
            ("min-rating", "1"),
        ],
    );
    let original = ctx.catalog().collection(1).unwrap().unwrap();
    ctx.catalog().delete_collection(1).unwrap();
    run(
        &mut ctx,
        &[
            ("action", "create-smart"),
            ("name", "Replacement"),
            ("min-rating", "3"),
        ],
    );
    let before = ctx.catalog().collection(1).unwrap().unwrap();
    assert_ne!(before.uid, original.uid);
    for action in ["rename", "set-rules"] {
        let mut request = params(&[
            ("action", action),
            ("id", "1"),
            ("name", "Draft"),
            ("expected-uid", &original.uid),
        ]);
        if action == "set-rules" {
            request.set("min-rating", "5");
        }
        assert!(dispatch(&mut ctx, "collection", &request).is_err());
        let after = ctx.catalog().collection(1).unwrap().unwrap();
        assert_eq!(after.name, before.name);
        assert_eq!(after.rules, before.rules);
    }
}

#[test]
fn stale_asset_and_collection_identities_reject_edits_and_membership() {
    let mut ctx = Context::open_in_memory().unwrap();
    init(&mut ctx);
    run(&mut ctx, &[("action", "create"), ("name", "Original")]);
    let collection_uid = ctx.catalog().collection(1).unwrap().unwrap().uid;
    ctx.catalog()
        .connection()
        .execute("DELETE FROM asset WHERE id = 1", [])
        .unwrap();
    ctx.catalog().connection().execute(
        "INSERT INTO asset(id, uid, name, path) VALUES (1, 'replacement', 'New.jpg', '/synthetic/New.jpg')",
        [],
    ).unwrap();
    let edit = params(&[
        ("assets", "2,1"),
        ("asset-uids", r#"["two","one"]"#),
        ("rating", "5"),
    ]);
    assert!(dispatch(&mut ctx, "edit", &edit).is_err());
    assert!(ctx.catalog().annotation(2).unwrap().is_none());
    let membership = params(&[
        ("action", "add"),
        ("id", "1"),
        ("asset", "1"),
        ("asset-uids", r#"["one"]"#),
        ("expected-uid", &collection_uid),
    ]);
    assert!(dispatch(&mut ctx, "collection", &membership).is_err());
    ctx.catalog().delete_collection(1).unwrap();
    run(&mut ctx, &[("action", "create"), ("name", "Replacement")]);
    let membership = params(&[
        ("action", "add"),
        ("id", "1"),
        ("asset", "2"),
        ("asset-uids", r#"["two"]"#),
        ("expected-uid", &collection_uid),
    ]);
    assert!(dispatch(&mut ctx, "collection", &membership).is_err());
    assert!(rows(run(&mut ctx, &[("action", "show"), ("id", "1")])).is_empty());
}

#[test]
fn delete_manual_and_smart_collections_preserves_assets() {
    let mut ctx = Context::open_in_memory().unwrap();
    init(&mut ctx);
    run(&mut ctx, &[("action", "create"), ("name", "Manual")]);
    run(&mut ctx, &[("action", "add"), ("id", "1"), ("asset", "1")]);
    run(
        &mut ctx,
        &[
            ("action", "create-smart"),
            ("name", "Smart"),
            ("min-rating", "1"),
        ],
    );
    assert_eq!(ctx.catalog().all_collections().unwrap().len(), 2);
    run(&mut ctx, &[("action", "delete"), ("id", "1")]);
    assert!(ctx.catalog().collection(1).unwrap().is_none());
    assert_eq!(ctx.catalog().asset(1).unwrap().unwrap().name, "One.jpg");
    assert_eq!(ctx.catalog().all_collections().unwrap().len(), 1);
    run(&mut ctx, &[("action", "delete"), ("id", "2")]);
    assert!(ctx.catalog().all_collections().unwrap().is_empty());
    assert!(dispatch(
        &mut ctx,
        "collection",
        &params(&[("action", "delete"), ("id", "2")])
    )
    .is_err());
    assert!(dispatch(
        &mut ctx,
        "collection",
        &params(&[("action", "delete"), ("id", "0")])
    )
    .is_err());
}

#[test]
fn replica_delete_removes_collection_without_losing_assets() {
    let mut ctx = Context::open_in_memory().unwrap();
    init(&mut ctx);
    run(&mut ctx, &[("action", "create"), ("name", "Keep")]);
    ctx.catalog().set_replica_base(0, b"{}").unwrap();
    run(&mut ctx, &[("action", "delete"), ("id", "1")]);
    assert!(ctx.catalog().collection(1).unwrap().is_none());
    assert!(ctx.catalog().asset(1).unwrap().is_some());
}

#[test]
fn confirmed_delete_refuses_reused_collection_id() {
    let mut ctx = Context::open_in_memory().unwrap();
    init(&mut ctx);
    run(&mut ctx, &[("action", "create"), ("name", "Original")]);
    let original_uid = ctx.catalog().collection(1).unwrap().unwrap().uid;
    ctx.catalog().delete_collection(1).unwrap();
    run(&mut ctx, &[("action", "create"), ("name", "Replacement")]);
    assert_eq!(
        ctx.catalog().collection(1).unwrap().unwrap().name,
        "Replacement"
    );
    let result = dispatch(
        &mut ctx,
        "collection",
        &params(&[
            ("action", "delete"),
            ("id", "1"),
            ("expected-uid", &original_uid),
        ]),
    );
    assert!(result.is_err());
    assert_eq!(
        ctx.catalog().collection(1).unwrap().unwrap().name,
        "Replacement"
    );
}

#[test]
fn collections_persist_without_moving_assets_and_membership_is_idempotent() {
    let path = std::env::temp_dir().join(format!("icat-collections-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut ctx = Context::open(&path).unwrap();
    init(&mut ctx);
    assert!(rows(run(&mut ctx, &[("action", "list")])).is_empty());
    let name = "  Trip '26 🦀  ";
    let created = rows(run(&mut ctx, &[("action", "create"), ("name", name)]));
    assert_eq!(
        created,
        vec![vec![
            "1".to_owned(),
            "Trip '26 🦀".to_owned(),
            "manual".to_owned()
        ]]
    );
    // Names are display text; ids identify collections even when names repeat.
    run(&mut ctx, &[("action", "create"), ("name", name)]);
    assert_eq!(rows(run(&mut ctx, &[("action", "list")])).len(), 2);
    assert!(rows(run(&mut ctx, &[("action", "show"), ("id", "1")])).is_empty());
    for (collection, asset) in [("1", "1"), ("1", "1"), ("1", "2"), ("2", "1")] {
        run(
            &mut ctx,
            &[("action", "add"), ("id", collection), ("asset", asset)],
        );
    }
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![1, 2]);
    let listed = rows(
        dispatch(
            &mut ctx,
            "list",
            &params(&[("collection", "1"), ("limit", "1")]),
        )
        .unwrap(),
    );
    assert_eq!(listed.len(), 1);
    let found = rows(
        dispatch(
            &mut ctx,
            "find",
            &params(&[("query", "Two"), ("collection", "1")]),
        )
        .unwrap(),
    );
    assert_eq!(found[0][0], "2");
    drop(ctx);
    let mut ctx = Context::open(&path).unwrap();
    assert_eq!(
        rows(run(&mut ctx, &[("action", "show"), ("id", "1")])).len(),
        2
    );
    for _ in 0..2 {
        run(
            &mut ctx,
            &[("action", "remove"), ("id", "1"), ("asset", "1")],
        );
    }
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![2]);
    assert_eq!(ctx.catalog().collection_assets(2).unwrap(), vec![1]);
    let asset = ctx.catalog().asset(1).unwrap().unwrap();
    assert_eq!(asset.folder_id, Some(1));
    assert_eq!(asset.path, "/synthetic/One.jpg");
    assert_eq!(ctx.catalog().stats().unwrap().assets, 2);
    drop(ctx);
    let _ = std::fs::remove_file(path);
}

#[test]
fn invalid_operations_report_errors_and_leave_membership_unchanged() {
    let mut ctx = Context::open_in_memory().unwrap();
    assert!(dispatch(&mut ctx, "collection", &params(&[("action", "list")])).is_err());
    init(&mut ctx);
    run(&mut ctx, &[("action", "create"), ("name", "Album")]);
    for pairs in [
        vec![],
        vec![("action", "unknown")],
        vec![("action", "create")],
        vec![("action", "create"), ("name", " \t ")],
        vec![("action", "create"), ("name", "bad\0name")],
        vec![("action", "show")],
        vec![("action", "show"), ("id", "999")],
        vec![("action", "show"), ("id", "-1")],
        vec![("action", "show"), ("id", "NaN")],
        vec![("action", "add"), ("id", "1")],
        vec![("action", "add"), ("id", "1"), ("asset", "999")],
        vec![("action", "remove"), ("id", "999"), ("asset", "1")],
        vec![("action", "remove"), ("id", "1"), ("asset", "0")],
        vec![("action", "list"), ("id", "1")],
        vec![("action", "create"), ("name", "Oops"), ("asset", "1")],
    ] {
        assert!(
            matches!(
                dispatch(&mut ctx, "collection", &params(&pairs)),
                Err(EngineError::BadParam(_))
            ),
            "{pairs:?}"
        );
        assert!(ctx.catalog().collection_assets(1).unwrap().is_empty());
        assert_eq!(ctx.catalog().all_collections().unwrap().len(), 1);
    }
    assert!(dispatch(
        &mut ctx,
        "collection",
        &params(&[("action", "create"), ("name", &"x".repeat(1025))])
    )
    .is_err());
    for id in ["0", "-1", "999", "1e100", "9223372036854775808"] {
        assert!(dispatch(&mut ctx, "list", &params(&[("collection", id)])).is_err());
        assert!(dispatch(
            &mut ctx,
            "find",
            &params(&[("query", ""), ("collection", id)])
        )
        .is_err());
    }
    ctx.catalog()
        .connection()
        .execute_batch(
            "CREATE TRIGGER reject_member AFTER INSERT ON collection_asset
         BEGIN SELECT RAISE(ABORT, 'synthetic collection failure'); END;",
        )
        .unwrap();
    assert!(dispatch(
        &mut ctx,
        "collection",
        &params(&[("action", "add"), ("id", "1"), ("asset", "1")])
    )
    .is_err());
    assert!(ctx.catalog().collection_assets(1).unwrap().is_empty());
    assert!(ctx.catalog().connection().is_autocommit());
}

#[test]
fn batch_membership_validates_every_id_and_rolls_back_failed_adds_and_removes() {
    let mut ctx = Context::open_in_memory().unwrap();
    init(&mut ctx);
    run(&mut ctx, &[("action", "create"), ("name", "Album")]);
    for assets in [
        "",
        "1,",
        "0,1",
        "1,-1",
        "1,NaN",
        "1,9223372036854775808",
        "1,999",
    ] {
        assert!(dispatch(
            &mut ctx,
            "collection",
            &params(&[("action", "add"), ("id", "1"), ("assets", assets)])
        )
        .is_err());
        assert!(ctx.catalog().collection_assets(1).unwrap().is_empty());
    }
    for extra in [
        params(&[
            ("action", "add"),
            ("id", "1"),
            ("asset", "1"),
            ("assets", "2"),
        ]),
        params(&[
            ("action", "add"),
            ("id", "1"),
            ("assets", &"1,".repeat(32_001)),
        ]),
        params(&[
            ("action", "add"),
            ("id", "1"),
            ("assets", &"9".repeat(704_001)),
        ]),
    ] {
        assert!(dispatch(&mut ctx, "collection", &extra).is_err());
    }
    ctx.catalog().connection().execute_batch("CREATE TRIGGER reject_second BEFORE INSERT ON collection_asset WHEN NEW.asset_id=2 BEGIN SELECT RAISE(ABORT, 'second member failed'); END;").unwrap();
    assert!(dispatch(
        &mut ctx,
        "collection",
        &params(&[("action", "add"), ("id", "1"), ("assets", "1,2")])
    )
    .is_err());
    assert!(ctx.catalog().collection_assets(1).unwrap().is_empty());
    ctx.catalog()
        .connection()
        .execute_batch("DROP TRIGGER reject_second")
        .unwrap();
    for _ in 0..2 {
        run(
            &mut ctx,
            &[("action", "add"), ("id", "1"), ("assets", "1, 2,1")],
        );
    }
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![1, 2]);
    ctx.catalog().connection().execute_batch("CREATE TRIGGER reject_second BEFORE DELETE ON collection_asset WHEN OLD.asset_id=2 BEGIN SELECT RAISE(ABORT, 'second removal failed'); END;").unwrap();
    assert!(dispatch(
        &mut ctx,
        "collection",
        &params(&[("action", "remove"), ("id", "1"), ("assets", "1,2")])
    )
    .is_err());
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![1, 2]);
    ctx.catalog()
        .connection()
        .execute_batch("DROP TRIGGER reject_second")
        .unwrap();
    for _ in 0..2 {
        run(
            &mut ctx,
            &[("action", "remove"), ("id", "1"), ("assets", "1,2")],
        );
    }
    assert!(ctx.catalog().collection_assets(1).unwrap().is_empty());
    assert_eq!(ctx.catalog().stats().unwrap().assets, 2);
    assert!(ctx.catalog().connection().is_autocommit());
}

#[test]
fn reviewed_replica_delete_checks_members_and_rules_before_writing_a_tombstone() {
    let mut ctx = Context::open_in_memory().unwrap();
    init(&mut ctx);
    run(&mut ctx, &[("action", "create"), ("name", "Album")]);
    run(
        &mut ctx,
        &[
            ("action", "create-smart"),
            ("name", "Picks"),
            ("min-rating", "3"),
        ],
    );
    ctx.catalog().set_replica_base(0, b"{}").unwrap();
    for (id, change) in [
        (1, [("action", "add"), ("id", "1"), ("asset", "2")]),
        (
            2,
            [("action", "set-rules"), ("id", "2"), ("min-rating", "4")],
        ),
    ] {
        let before = ctx.catalog().collection(id).unwrap().unwrap();
        run(&mut ctx, &change);
        let after = ctx.catalog().collection(id).unwrap().unwrap();
        let delete = params(&[
            ("action", "delete"),
            ("id", &id.to_string()),
            ("expected-uid", &before.uid),
            ("expected-revision", &before.revision.unwrap().to_string()),
        ]);
        assert!(dispatch(&mut ctx, "collection", &delete).is_err());
        assert_eq!(ctx.catalog().collection(id).unwrap(), Some(after));
        assert_eq!(
            ctx.catalog()
                .collection_tombstone_revision(&before.uid)
                .unwrap(),
            None
        );
    }
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![2]);
}

#[test]
fn conversion_rechecks_the_selected_collection_and_the_reviewed_match_set() {
    let mut ctx = Context::open_in_memory().unwrap();
    init(&mut ctx);
    run(&mut ctx, &[("action", "create"), ("name", "Album")]);
    let original = ctx.catalog().collection(1).unwrap().unwrap();
    let mut request = params(&[
        ("action", "convert-smart"),
        ("id", "1"),
        ("text", "Two"),
        ("expected-uid", &original.uid),
        ("expected-revision", &original.revision.unwrap().to_string()),
    ]);
    // A second session could recreate the same name, row id and revision.
    ctx.catalog().delete_collection(1).unwrap();
    run(&mut ctx, &[("action", "create"), ("name", "Album")]);
    let replacement = ctx.catalog().collection(1).unwrap().unwrap();
    assert_eq!(replacement.revision, original.revision);
    assert_ne!(replacement.uid, original.uid);
    assert!(dispatch(&mut ctx, "collection", &request).is_err());
    assert_eq!(ctx.catalog().collection(1).unwrap().unwrap(), replacement);
    request.set("expected-uid", &replacement.uid);
    run(&mut ctx, &[("action", "add"), ("id", "1"), ("asset", "1")]);
    assert!(dispatch(&mut ctx, "collection", &request).is_err());
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), [1]);
    let manual = ctx.catalog().collection(1).unwrap().unwrap();
    request.set("expected-revision", manual.revision.unwrap().to_string());
    dispatch(&mut ctx, "collection", &request).unwrap();
    let smart = ctx.catalog().collection(1).unwrap().unwrap();
    let mut freeze = params(&[
        ("action", "convert-manual"),
        ("id", "1"),
        ("expected-uid", &smart.uid),
        ("expected-revision", &smart.revision.unwrap().to_string()),
        (
            "expected-generation",
            &ctx.catalog().generation().unwrap().unwrap().to_string(),
        ),
    ]);
    // The match count stays one but the matching asset changes.
    ctx.catalog()
        .connection()
        .execute_batch(
            "UPDATE asset SET name='Other.jpg',path='/other.jpg' WHERE id=2;
         UPDATE asset SET name='Two.jpg' WHERE id=1;",
        )
        .unwrap();
    let generation = ctx.catalog().generation().unwrap().unwrap();
    assert!(dispatch(&mut ctx, "collection", &freeze).is_err());
    assert_eq!(ctx.catalog().collection(1).unwrap(), Some(smart));
    assert_eq!(ctx.catalog().generation().unwrap(), Some(generation));
    freeze.set("expected-generation", generation.to_string());
    dispatch(&mut ctx, "collection", &freeze).unwrap();
    assert_eq!(ctx.catalog().collection_assets(1).unwrap(), [1]);
    assert!(ctx.catalog().smart_rules(1).unwrap().is_none());
}

#[test]
fn invalid_conversions_leave_members_and_rules_unchanged() {
    let mut ctx = Context::open_in_memory().unwrap();
    init(&mut ctx);
    run(&mut ctx, &[("action", "create"), ("name", "Album")]);
    run(&mut ctx, &[("action", "add"), ("id", "1"), ("asset", "1")]);
    run(
        &mut ctx,
        &[
            ("action", "create-smart"),
            ("name", "Rated"),
            ("min-rating", "3"),
        ],
    );
    let before = ctx.catalog().collection_states().unwrap();
    let generation = ctx.catalog().generation().unwrap();
    for (action, id, extra) in [
        ("convert-manual", "1", vec![]),
        ("convert-manual", "2", vec![("text", "Two")]),
        ("convert-manual", "2", vec![("expected-generation", "0")]),
        ("convert-manual", "2", vec![("expected-revision", "-1")]),
        ("convert-smart", "2", vec![("text", "One")]),
        ("convert-smart", "1", vec![("min-rating", "6")]),
        ("convert-smart", "1", vec![("rules-json", "{}")]),
        ("convert-smart", "1", vec![]),
        ("convert-smart", "1", vec![("name", "New"), ("text", "One")]),
        (
            "convert-smart",
            "1",
            vec![("text", "One"), ("expected-uid", "wrong")],
        ),
        ("convert-smart", "999", vec![("text", "One")]),
    ] {
        let mut request = params(&extra);
        request.set("action", action).set("id", id);
        assert!(
            dispatch(&mut ctx, "collection", &request).is_err(),
            "{request:?}"
        );
        assert_eq!(ctx.catalog().collection_states().unwrap(), before);
        assert_eq!(ctx.catalog().generation().unwrap(), generation);
    }
}
