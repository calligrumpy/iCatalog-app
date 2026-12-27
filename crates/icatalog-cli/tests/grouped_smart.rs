#![cfg(test)]

use std::process::{Command, Output};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_icatalog"))
        .args(args)
        .output()
        .unwrap()
}
fn success(args: &[&str]) -> String {
    let output = cli(args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn preview_smart_does_not_apply_pending_migrations() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("backup.icatalog");
    let path = path.to_str().unwrap();
    success(&["init", path]);
    // Mark a compatible fixture as awaiting the v11 category migration.
    let ctx = icatalog_engine::Context::open_existing(path).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "INSERT INTO asset(id,uid,name,path,format) VALUES(1,'a','a.jpg','/a.jpg','JPEG');
             INSERT INTO annotation(asset_id,rating) VALUES(1,4);
             DELETE FROM schema_migrations WHERE version > 10;
             UPDATE catalogue SET schema_version = 10;",
        )
        .unwrap();
    let generation = ctx.catalog().generation().unwrap();
    drop(ctx);
    let before = std::fs::read(path).unwrap();

    let preview = success(&[
        "collection",
        path,
        "preview-smart",
        "--format",
        "JPEG",
        "--min-rating",
        "4",
    ]);
    assert!(preview.starts_with("1 matching item\n"), "{preview}");
    assert_eq!(std::fs::read(path).unwrap(), before);
    let ctx = icatalog_engine::Context::open_read_only(path).unwrap();
    assert_eq!(ctx.catalog().schema_version().unwrap(), 10);
    assert_eq!(ctx.catalog().generation().unwrap(), generation);
}

#[test]
fn grouped_rules_round_trip_through_cli_and_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("grouped.icatalog");
    let path = path.to_str().unwrap();
    success(&["init", path]);
    let rules = r#"{"all":[{"any":[{"field":"format","value":"PTG, REB, CLIP"},{"field":"keyword","value":"painting"}]},{"field":"min-rating","value":4}]}"#;
    let preview = success(&["collection", path, "preview-smart", "--rules-json", rules]);
    assert!(
        preview.contains("0 matching items")
            && preview.contains(" OR ")
            && preview.contains(" AND "),
        "{preview}"
    );
    success(&[
        "collection",
        path,
        "create-smart",
        "--name",
        "Paintings",
        "--rules-json",
        rules,
    ]);
    let exported = success(&["collection", path, "rules", "--id", "1", "--output", "json"]);
    assert!(exported.contains("\"any\""));
    success(&[
        "collection",
        path,
        "set-rules",
        "--id",
        "1",
        "--name",
        "Favourite paintings",
        "--rules-json",
        exported.trim(),
    ]);
    let reopened = success(&["collection", path, "rules", "--id", "1", "--output", "json"]);
    assert_eq!(reopened, exported);
    let before = std::fs::read(path).unwrap();
    for args in [
        vec![
            "collection",
            path,
            "set-rules",
            "--id",
            "1",
            "--name",
            "Bad",
            "--rules-json",
            r#"{"any":[]}"#,
        ],
        vec![
            "collection",
            path,
            "preview-smart",
            "--rules-json",
            rules,
            "--format",
            "PTG",
        ],
        vec!["collection", path, "rules", "--id", "1", "--output", "yaml"],
    ] {
        let output = cli(&args);
        assert!(!output.status.success(), "{args:?}");
        assert!(!String::from_utf8_lossy(&output.stderr).contains("panicked"));
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
    let help = success(&["--help"]);
    assert!(help.contains("--rules-json") && help.contains("--output"));
}

#[test]
fn convert_manual_and_smart_in_place_across_cli_invocations() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("convert.icatalog");
    let path = path.to_str().unwrap();
    success(&["init", path]);
    success(&["collection", path, "create", "--name", "Album"]);
    let ctx = icatalog_engine::Context::open_existing(path).unwrap();
    ctx.catalog().connection().execute_batch(
        "INSERT INTO asset(uid,name,path,format) VALUES('a','a.jpg','/a.jpg','JPEG'),('b','b.png','/b.png','PNG')"
    ).unwrap();
    let original = ctx.catalog().collection(1).unwrap().unwrap();
    drop(ctx);
    success(&["collection", path, "add", "--id", "1", "--asset", "1"]);
    let rules = r#"{"any":[{"field":"format","value":"PNG"},{"field":"min-rating","value":5}]}"#;
    success(&[
        "collection",
        path,
        "convert-smart",
        "--id",
        "1",
        "--rules-json",
        rules,
    ]);
    let show = || success(&["collection", path, "show", "--id", "1"]);
    assert!(show().contains("b.png"));
    assert!(!show().contains("a.jpg"));
    success(&["edit", path, "--id", "1", "--rating", "5"]);
    assert!(show().contains("a.jpg"));
    let result = success(&["collection", path, "convert-manual", "--id", "1"]);
    assert!(result.contains("2 matching assets"), "{result}");
    success(&["edit", path, "--id", "1", "--rating", "1"]);
    assert!(show().contains("a.jpg"));
    success(&["collection", path, "remove", "--id", "1", "--asset", "2"]);
    assert!(!show().contains("b.png"));
    let ctx = icatalog_engine::Context::open_existing(path).unwrap();
    let after = ctx.catalog().collection(1).unwrap().unwrap();
    assert_eq!(after.uid, original.uid);
    assert_eq!(after.name, original.name);
    assert!(after.rules.is_none());
    drop(ctx);
    for args in [
        vec!["convert-smart", "--id", "1"],
        vec![
            "convert-smart",
            "--id",
            "1",
            "--rules-json",
            rules,
            "--text",
            "jpg",
        ],
        vec!["convert-manual", "--id", "1"],
    ] {
        let mut command = vec!["collection", path];
        command.extend(args);
        assert!(!cli(&command).status.success());
    }
    success(&[
        "collection",
        path,
        "convert-smart",
        "--id",
        "1",
        "--format",
        "PNG",
    ]);
    assert!(show().contains("b.png"));
    assert!(!show().contains("a.jpg"));
}
