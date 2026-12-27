//! Exercise source management through the installed command surface.
#![cfg(test)]

use icatalog_engine::Context;
use std::path::Path;
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_icatalog"))
        .args(args)
        .output()
        .unwrap()
}

fn ok(args: &[&str]) -> String {
    let output = run(args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn field<'a>(table: &'a str, key: &str) -> &'a str {
    table
        .lines()
        .filter_map(|line| line.split_once("  "))
        .find_map(|(name, value)| (name == key).then_some(value.trim_start()))
        .unwrap()
}

fn bmp(path: &Path, shade: u8) {
    let mut bytes = [0; 246];
    bytes[..2].copy_from_slice(b"BM");
    bytes[2..6].copy_from_slice(&246u32.to_le_bytes());
    bytes[10..14].copy_from_slice(&54u32.to_le_bytes());
    bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
    bytes[18..22].copy_from_slice(&8u32.to_le_bytes());
    bytes[22..26].copy_from_slice(&8u32.to_le_bytes());
    bytes[26..28].copy_from_slice(&1u16.to_le_bytes());
    bytes[28..30].copy_from_slice(&24u16.to_le_bytes());
    bytes[54..].fill(shade);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn source_cli_relinks_partial_library_and_supports_both_forget_modes() {
    let dir = tempfile::tempdir().unwrap();
    let catalogue = dir.path().join("library.icatalog");
    let cat = catalogue.to_str().unwrap();
    let old = dir.path().join("old");
    let new = dir.path().join("new");
    let second = new.join("another source");
    std::fs::create_dir_all(old.join("nested")).unwrap();
    bmp(&old.join("nested").join("keep.bmp"), 80);
    bmp(&old.join("absent.bmp"), 90);
    ok(&["init", cat]);
    ok(&["import", cat, "--path", old.to_str().unwrap()]);
    ok(&["previews", cat, "generate"]);

    let context = Context::open_read_only(&catalogue).unwrap();
    let source = context.catalog().all_sources().unwrap().remove(0);
    let asset = context
        .catalog()
        .asset_by_path(old.join("nested").join("keep.bmp").to_str().unwrap())
        .unwrap()
        .unwrap();
    let preview = context.catalog().preview(asset.id).unwrap().unwrap().hash;
    let source_id = source.id.to_string();
    let asset_id = asset.id.to_string();
    drop(context);
    ok(&["edit", cat, "--id", &asset_id, "--rating", "5"]);
    ok(&["collection", cat, "create", "--name", "Selections"]);
    ok(&["collection", cat, "add", "--id", "1", "--asset", &asset_id]);
    ok(&[
        "source", cat, "rename", "--id", &source_id, "--name", "Trip",
    ]);
    assert!(ok(&["source", cat, "list"]).contains("Trip"));

    std::fs::rename(&old, &new).unwrap();
    std::fs::rename(new.join("absent.bmp"), dir.path().join("absent.bmp")).unwrap();
    let new_root = new.to_str().unwrap();
    let before = std::fs::read(&catalogue).unwrap();
    let relink = [
        "source", cat, "relink", "--id", &source_id, "--path", new_root,
    ];
    let report = ok(&relink);
    assert_eq!(std::fs::read(&catalogue).unwrap(), before);
    assert_eq!(field(&report, "verified"), "1");
    assert_eq!(field(&report, "absent"), "1");
    let mut apply = relink.to_vec();
    apply.extend(["--confirm", field(&report, "confirm")]);
    ok(&apply);
    assert_eq!(
        Path::new(ok(&["original", cat, "--id", &asset_id]).trim())
            .canonicalize()
            .unwrap(),
        new.join("nested").join("keep.bmp").canonicalize().unwrap()
    );

    // Use the stored spelling for the scoped import/update commands and verify
    // that the asset and its source still retain their existing identities.
    let detail = ok(&["source", cat, "show", "--id", &source_id]);
    let root = field(&detail, "root");
    ok(&["import", cat, "--path", root]);
    ok(&["update", cat, "--path", root]);
    {
        let context = Context::open_read_only(&catalogue).unwrap();
        assert_eq!(context.catalog().all_sources().unwrap().len(), 1);
        assert_eq!(
            context.catalog().source(source.id).unwrap().unwrap().label,
            "Trip"
        );
        assert_eq!(context.catalog().stats().unwrap().assets, 2);
        let moved = context.catalog().asset(asset.id).unwrap().unwrap();
        assert_eq!(moved.uid, asset.uid);
        assert_eq!(moved.folder_id, asset.folder_id);
        assert_eq!(
            context
                .catalog()
                .annotation(asset.id)
                .unwrap()
                .unwrap()
                .rating,
            5
        );
        assert_eq!(
            context.catalog().collection_assets(1).unwrap(),
            vec![asset.id]
        );
        assert_eq!(
            context.catalog().preview(asset.id).unwrap().unwrap().hash,
            preview
        );
        assert!(
            context
                .catalog()
                .asset_by_path(Path::new(root).join("absent.bmp").to_str().unwrap())
                .unwrap()
                .unwrap()
                .missing
        );
    }

    // A nested source belongs to its own source record despite sharing the
    // filesystem prefix of the source being forgotten.
    std::fs::create_dir(&second).unwrap();
    bmp(&second.join("remove.bmp"), 180);
    ok(&["import", cat, "--path", second.to_str().unwrap()]);
    let keep = [
        "source", cat, "forget", "--id", &source_id, "--assets", "keep",
    ];
    let report = ok(&keep);
    assert_eq!(field(&report, "assets"), "2");
    let before = std::fs::read(&catalogue).unwrap();
    let wrong_mode = run(&[
        "source",
        cat,
        "forget",
        "--id",
        &source_id,
        "--assets",
        "remove",
        "--confirm",
        field(&report, "confirm"),
    ]);
    assert!(!wrong_mode.status.success());
    assert_eq!(std::fs::read(&catalogue).unwrap(), before);
    let mut apply = keep.to_vec();
    apply.extend(["--confirm", field(&report, "confirm")]);
    ok(&apply);
    let context = Context::open_read_only(&catalogue).unwrap();
    let second_id = context
        .catalog()
        .all_sources()
        .unwrap()
        .remove(0)
        .id
        .to_string();
    assert!(context.catalog().source(source.id).unwrap().is_none());
    assert_eq!(
        context
            .catalog()
            .asset(asset.id)
            .unwrap()
            .unwrap()
            .folder_id,
        None
    );
    assert_eq!(context.catalog().stats().unwrap().assets, 3);
    drop(context);
    let remove = [
        "source", cat, "forget", "--id", &second_id, "--assets", "remove",
    ];
    let report = ok(&remove);
    assert_eq!(field(&report, "assets"), "1");
    let mut apply = remove.to_vec();
    apply.extend(["--confirm", field(&report, "confirm")]);
    ok(&apply);
    let context = Context::open_read_only(&catalogue).unwrap();
    assert!(context.catalog().all_sources().unwrap().is_empty());
    assert_eq!(context.catalog().stats().unwrap().assets, 2);
    assert_eq!(
        context.catalog().collection_assets(1).unwrap(),
        vec![asset.id]
    );
    assert_eq!(
        context
            .catalog()
            .annotation(asset.id)
            .unwrap()
            .unwrap()
            .rating,
        5
    );
    assert_eq!(
        context.catalog().preview(asset.id).unwrap().unwrap().hash,
        preview
    );
    assert!(new.join("nested").join("keep.bmp").is_file());
    assert!(dir.path().join("absent.bmp").is_file());
    assert!(second.join("remove.bmp").is_file());
}

#[test]
fn forget_refuses_a_replaced_copy_with_the_same_generation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.icatalog");
    let copy = dir.path().join("copy.icatalog");
    let current = path.to_str().unwrap();
    ok(&["init", current]);
    std::fs::copy(&path, &copy).unwrap();
    for (file, name, shade) in [(&path, "first", 90), (&copy, "second", 110)] {
        let root = dir.path().join(name);
        std::fs::create_dir(&root).unwrap();
        bmp(&root.join("pic.bmp"), shade);
        ok(&[
            "import",
            file.to_str().unwrap(),
            "--path",
            root.to_str().unwrap(),
        ]);
        ok(&["edit", file.to_str().unwrap(), "--id", "1", "--rating", "4"]);
    }
    let args = [
        "source", current, "forget", "--id", "1", "--assets", "remove",
    ];
    let preview = ok(&args);
    // Import stores the platform-native spelling and asset_by_path matches it exactly.
    let original = dir.path().join("second").join("pic.bmp");
    let original_path = original.to_str().unwrap();
    let expected = Context::open_read_only(&copy)
        .unwrap()
        .catalog()
        .asset_by_path(original_path)
        .unwrap()
        .unwrap();
    std::fs::rename(&path, dir.path().join("old.icatalog")).unwrap();
    std::fs::rename(&copy, &path).unwrap();
    let mut confirm = args.to_vec();
    confirm.extend(["--confirm", field(&preview, "confirm")]);
    let result = run(&confirm);
    assert!(ok(&["source", current, "list"]).contains("second"));
    let replacement = Context::open_read_only(&path).unwrap();
    assert_eq!(
        replacement.catalog().annotation(1).unwrap().unwrap().rating,
        4
    );
    let retained = replacement
        .catalog()
        .asset_by_path(original_path)
        .unwrap()
        .unwrap();
    assert_eq!(retained.uid, expected.uid);
    assert!(original.is_file());
    assert!(!result.status.success());
}
