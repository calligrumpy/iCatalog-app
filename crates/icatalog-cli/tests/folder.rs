//! Exercise media protection and physical folder operations through the CLI.
#![allow(clippy::unwrap_used)]

use icatalog_engine::Context;
use std::path::Path;
use std::process::{Command, Output};

const PROTECTION_ENV: &str = "ICATALOG_READ_ONLY_MEDIA";

fn run(args: &[&str], protection: Option<&str>) -> Output {
    let mut cli = Command::new(env!("CARGO_BIN_EXE_icatalog"));
    cli.args(args).env_remove(PROTECTION_ENV);
    if let Some(value) = protection {
        cli.env(PROTECTION_ENV, value);
    }
    cli.output().unwrap()
}

#[track_caller]
fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[track_caller]
fn protected(output: Output) {
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .to_lowercase()
            .contains("originals are protected"),
        "{output:?}"
    );
}

fn bmp(path: &Path, shade: u8) {
    let mut bytes = [0; 58];
    bytes[..2].copy_from_slice(b"BM");
    bytes[2..6].copy_from_slice(&58u32.to_le_bytes());
    bytes[10..14].copy_from_slice(&54u32.to_le_bytes());
    bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
    bytes[18..22].copy_from_slice(&1u32.to_le_bytes());
    bytes[22..26].copy_from_slice(&1u32.to_le_bytes());
    bytes[26..28].copy_from_slice(&1u16.to_le_bytes());
    bytes[28..30].copy_from_slice(&24u16.to_le_bytes());
    bytes[34..38].copy_from_slice(&4u32.to_le_bytes());
    bytes[54] = shade;
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn media_protection_allows_catalogue_writes_and_refuses_folder_writes() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("originals");
    std::fs::create_dir(&root).unwrap();
    bmp(&root.join("one.bmp"), 70);
    let catalogue = scratch.path().join("library.icatalog");
    let cat = catalogue.to_str().unwrap();
    success(run(&["--read-only-media", "init", cat], None));
    success(run(
        &["import", cat, "--path", root.to_str().unwrap()],
        Some("true"),
    ));
    success(run(
        &[
            "--read-only-media",
            "edit",
            cat,
            "--id",
            "1",
            "--rating",
            "4",
        ],
        None,
    ));
    assert!(success(run(&["folder", cat, "list"], Some("true"))).contains("originals"));

    let args = ["folder", cat, "create", "--parent", "1", "--name", "new"];
    let mut flag_args = vec!["--read-only-media"];
    flag_args.extend(args);
    protected(run(&flag_args, Some("false")));
    protected(run(&args, Some("true")));
    let invalid = run(&args, Some("invalid"));
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains(PROTECTION_ENV));
    assert!(!root.join("new").exists());
    assert!(root.join("one.bmp").is_file());
    assert_eq!(
        Context::open_read_only(&catalogue)
            .unwrap()
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        4
    );
}

#[test]
fn folder_cli_moves_and_renames_without_changing_asset_identity_on_update() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("originals");
    std::fs::create_dir(&root).unwrap();
    bmp(&root.join("one.bmp"), 70);
    bmp(&root.join("two.bmp"), 170);
    let catalogue = scratch.path().join("library.icatalog");
    let cat = catalogue.to_str().unwrap();
    success(run(&["init", cat], None));
    success(run(
        &["import", cat, "--path", root.to_str().unwrap()],
        None,
    ));
    let before: Vec<_> = {
        let ctx = Context::open_read_only(&catalogue).unwrap();
        (1..=2)
            .map(|id| ctx.catalog().asset(id).unwrap().unwrap())
            .collect()
    };
    success(run(
        &["folder", cat, "create", "--parent", "1", "--name", "new"],
        None,
    ));
    protected(run(
        &["folder", cat, "move", "--parent", "2", "--assets", "1,2"],
        Some("true"),
    ));
    assert_eq!(std::fs::read_dir(root.join("new")).unwrap().count(), 0);
    success(run(
        &["folder", cat, "move", "--parent", "2", "--assets", "1,2"],
        None,
    ));
    protected(run(
        &["folder", cat, "rename", "--id", "2", "--name", "renamed"],
        Some("true"),
    ));
    assert!(root.join("new").is_dir());
    success(run(
        &["folder", cat, "rename", "--id", "2", "--name", "renamed"],
        None,
    ));
    success(run(&["update", cat], Some("true")));
    let ctx = Context::open_read_only(&catalogue).unwrap();
    assert_eq!(ctx.catalog().stats().unwrap().assets, 2);
    for original in before {
        let moved = ctx.catalog().asset(original.id).unwrap().unwrap();
        assert_eq!(moved.uid, original.uid);
        assert_eq!(moved.folder_id, Some(2));
        assert!(!moved.missing);
    }
    for name in ["one.bmp", "two.bmp"] {
        assert!(root.join("renamed").join(name).is_file());
        assert!(!root.join(name).exists());
    }
    assert!(!root.join("new").exists());
}
