#![cfg(test)]

use std::process::{Command, Output};

fn icatalog(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_icatalog"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn update_check_is_listed_and_rejects_extra_arguments() {
    let help = icatalog(&["--help"]);
    assert!(s(&help.stdout).contains("check-updates  check for a newer iCatalog release"));
    let rejected = icatalog(&["check-updates", "unexpected.icatalog"]);
    assert!(!rejected.status.success());
    assert!(s(&rejected.stderr).contains("takes no arguments"));
}

#[test]
fn description_flags_and_read_only_inspection_reach_the_engine() {
    let help = icatalog(&["--help"]);
    assert!(s(&help.stdout).contains("smolvlm (default)"));
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("test.icatalog");
    let name = path.to_str().unwrap();
    assert!(icatalog(&["init", name]).status.success());
    let before = std::fs::read(&path).unwrap();
    let find = icatalog(&["find", name, "dog", "--description-only"]);
    assert!(find.status.success(), "{}", s(&find.stderr));
    let missing = icatalog(&["describe", name, "show", "--id", "1"]);
    assert!(s(&missing.stderr).contains("no such asset"));
    let batch = icatalog(&["describe", name, "generate", "--all"]);
    if cfg!(feature = "descriptions") {
        assert!(batch.status.success(), "{}", s(&batch.stderr));
        assert!(
            icatalog(&["describe", name, "generate", "--regenerate", "--all"])
                .status
                .success()
        );
        for model in ["blip", "florence2", "smolvlm", "unknown"] {
            let result = icatalog(&["describe", name, "generate", "--all", "--model", model]);
            assert_eq!(
                result.status.success(),
                model != "unknown",
                "{}",
                s(&result.stderr)
            );
        }
    } else {
        assert!(s(&batch.stderr).contains("descriptions feature"));
    }
    let show = icatalog(&["describe", name, "show", "--id", "1", "--model", "blip"]);
    assert!(s(&show.stderr).contains("show requires only"));
    let show = icatalog(&["describe", name, "show", "--id", "1", "--regenerate"]);
    assert!(s(&show.stderr).contains("show requires only"));
    assert!(
        !icatalog(&["describe", name, "generate", "--all", "--assets", "1"])
            .status
            .success()
    );
    assert_eq!(before, std::fs::read(path).unwrap());
}

#[test]
fn preview_command_validates_ids_without_creating_or_changing_catalogues() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preview.icatalog");
    let name = path.to_str().unwrap();
    assert!(!icatalog(&["preview", name, "--id", "1"]).status.success());
    assert!(!path.exists());
    assert!(icatalog(&["init", name]).status.success());
    let before = std::fs::read(&path).unwrap();
    for args in [
        vec!["preview", name],
        vec!["preview", name, "--id", "0"],
        vec!["preview", name, "--id", "1"],
    ] {
        let output = icatalog(&args);
        assert!(!output.status.success());
        assert!(!s(&output.stderr).contains("unknown command"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn sync_security_options_reject_bad_files_without_touching_catalogues() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("local.icatalog");
    let destination = dir.path().join("clone.icatalog");
    let invalid = dir.path().join("invalid.pem");
    let secret = "private-fixture-content-must-not-appear-in-errors";
    std::fs::write(&invalid, secret).unwrap();
    let local_name = local.to_str().unwrap();
    let invalid_name = invalid.to_str().unwrap();
    assert!(icatalog(&["init", local_name]).status.success());
    let before = std::fs::read(&local).unwrap();
    let missing_token = dir.path().join("missing-token");
    for args in [
        vec![
            "sync",
            local_name,
            "--url",
            "https://127.0.0.1:1",
            "--ca-file",
            invalid_name,
        ],
        vec![
            "clone",
            destination.to_str().unwrap(),
            "--url",
            "https://127.0.0.1:1",
            "--ca-file",
            invalid_name,
        ],
        vec![
            "sync",
            local_name,
            "--url",
            "https://127.0.0.1:1",
            "--token-file",
            missing_token.to_str().unwrap(),
        ],
        vec![
            "serve",
            local_name,
            "--port",
            "1",
            "--tls-cert",
            invalid_name,
            "--tls-key",
            invalid_name,
        ],
    ] {
        let result = icatalog(&args);
        assert!(!result.status.success(), "{args:?}");
        let error = s(&result.stderr);
        assert!(!error.contains("unknown option"), "{error}");
        assert!(!error.contains("panicked"), "{error}");
        assert!(!error.contains(secret), "{error}");
        assert_eq!(std::fs::read(&local).unwrap(), before);
        assert!(!destination.exists());
    }
    let help = s(&icatalog(&["--help"]).stdout);
    for option in ["--token-file", "--ca-file", "--tls-cert", "--tls-key"] {
        assert!(help.contains(option), "missing {option}");
    }
}

#[test]
fn sync_check_on_untracked_catalogue_does_not_write_or_contact_server() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("local.icatalog");
    let local_name = local.to_str().unwrap();
    assert!(icatalog(&["init", local_name]).status.success());
    let before = std::fs::read(&local).unwrap();
    let result = icatalog(&["sync-check", local_name, "--url", "http://127.0.0.1:1"]);
    assert!(result.status.success(), "{}", s(&result.stderr));
    assert!(s(&result.stdout).contains("first sync"));
    assert_eq!(std::fs::read(&local).unwrap(), before);
    assert!(!local.with_extension("icatalog.sync-state.sqlite").exists());
}

#[test]
fn init_treats_sqlite_uri_syntax_as_a_literal_filename() {
    let dir = tempfile::tempdir().unwrap();
    let name = "file:requested.sqlite?mode=memory";
    let created = Command::new(env!("CARGO_BIN_EXE_icatalog"))
        .current_dir(dir.path())
        .args(["init", name])
        .output()
        .unwrap();
    assert!(created.status.success(), "{}", s(&created.stderr));
    assert!(dir.path().join(name).is_file());
    assert!(!dir.path().join("requested.sqlite").exists());
    let reopened = Command::new(env!("CARGO_BIN_EXE_icatalog"))
        .current_dir(dir.path())
        .args(["status", name])
        .output()
        .unwrap();
    assert!(reopened.status.success(), "{}", s(&reopened.stderr));
    for special in [":memory:", ""] {
        let output = Command::new(env!("CARGO_BIN_EXE_icatalog"))
            .current_dir(dir.path())
            .args(["init", special])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{special}");
    }
}

#[test]
fn init_can_retry_after_invalid_id_left_an_uninitialized_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("retry.icatalog");
    let name = path.to_str().unwrap();
    let invalid = icatalog(&["init", name, "--id", " bad"]);
    assert!(!invalid.status.success());
    assert!(path.is_file());
    let retry = icatalog(&["init", name, "--id", "recovered"]);
    assert!(retry.status.success(), "{}", s(&retry.stderr));
    let opened = icatalog(&["open", name]);
    assert!(opened.status.success(), "{}", s(&opened.stderr));
}

#[cfg(unix)]
#[test]
fn non_utf8_catalogue_path_is_byte_exact_and_text_arguments_fail_cleanly() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join(OsString::from_vec(b"library-\xff.sqlite".to_vec()));
    let binary = env!("CARGO_BIN_EXE_icatalog");
    // Linux usually accepts arbitrary filename bytes; macOS APFS may not.
    // Neither outcome may panic or create a replacement-character catalogue.
    let supported = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => {
            drop(file);
            std::fs::remove_file(&path).unwrap();
            true
        }
        Err(_) => false,
    };
    let init = Command::new(binary)
        .arg("init")
        .arg(&path)
        .output()
        .unwrap();
    assert!(!s(&init.stderr).contains("panicked"));
    if supported {
        assert!(init.status.success(), "{}", s(&init.stderr));
        let status = Command::new(binary)
            .arg("--read-only-media")
            .arg("status")
            .arg(&path)
            .output()
            .unwrap();
        assert!(status.status.success(), "{}", s(&status.stderr));
        assert!(s(&status.stdout).contains("assets"));
    } else {
        assert!(!init.status.success());
        assert!(s(&init.stderr).contains("non-UTF-8 bytes"));
        assert!(!path.exists());
    }
    assert!(!dir.path().join("library-�.sqlite").exists());

    let invalid = OsString::from_vec(b"bad-\xff".to_vec());
    let valid_path = dir.path().join("valid.sqlite");
    assert!(Command::new(binary)
        .arg("init")
        .arg(&valid_path)
        .output()
        .unwrap()
        .status
        .success());
    let bad_value = Command::new(binary)
        .arg("list")
        .arg(&valid_path)
        .arg("--limit")
        .arg(&invalid)
        .output()
        .unwrap();
    assert_eq!(bad_value.status.code(), Some(2));
    assert!(s(&bad_value.stderr).contains("UTF-8"));
    assert!(!s(&bad_value.stderr).contains("panicked"));

    let bad_source = Command::new(binary)
        .arg("import")
        .arg(&valid_path)
        .arg("--path")
        .arg(&invalid)
        .output()
        .unwrap();
    assert_eq!(bad_source.status.code(), Some(2));
    assert!(s(&bad_source.stderr).contains("option '--path' must be valid UTF-8"));
    assert!(!s(&bad_source.stderr).contains("panicked"));

    let bad_positional = Command::new(binary)
        .arg("find")
        .arg(&valid_path)
        .arg(&invalid)
        .output()
        .unwrap();
    assert_eq!(bad_positional.status.code(), Some(2));
    assert!(s(&bad_positional.stderr).contains("valid UTF-8"));
    assert!(!s(&bad_positional.stderr).contains("panicked"));

    let bad_command = Command::new(binary).arg(invalid).output().unwrap();
    assert_eq!(bad_command.status.code(), Some(2));
    assert!(s(&bad_command.stderr).contains("UTF-8"));
    assert!(!s(&bad_command.stderr).contains("panicked"));
}

#[test]
fn maximum_rating_cli_previews_saves_and_rejects_inverted_ranges() {
    let path =
        std::env::temp_dir().join(format!("icat-cli-max-rating-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());
    {
        let c = icatalog_engine::Context::open(&path).unwrap();
        c.catalog().connection().execute_batch("INSERT INTO asset(id,uid,name,path) VALUES(1,'a','a','/a'),(2,'b','b','/b'); INSERT INTO annotation(asset_id,rating) VALUES(1,5);").unwrap();
    }
    let preview = icatalog(&["collection", p, "preview-smart", "--max-rating", "0"]);
    assert!(preview.status.success(), "{}", s(&preview.stderr));
    assert!(s(&preview.stdout).contains("1 matching item\nRating is at most 0 out of 5"));
    assert!(icatalog(&[
        "collection",
        p,
        "create-smart",
        "--name",
        "Unrated",
        "--max-rating",
        "0"
    ])
    .status
    .success());
    assert!(s(&icatalog(&["collection", p, "rules", "--id", "1"]).stdout).contains("max-rating"));
    let invalid = icatalog(&[
        "collection",
        p,
        "set-rules",
        "--id",
        "1",
        "--name",
        "Bad",
        "--min-rating",
        "4",
        "--max-rating",
        "3",
    ]);
    assert!(!invalid.status.success());
    assert!(s(&invalid.stderr).contains("minimum rating must not exceed maximum rating"));
    let c = icatalog_engine::Context::open(&path).unwrap();
    assert_eq!(c.catalog().collection(1).unwrap().unwrap().name, "Unrated");
    assert_eq!(c.catalog().collection_assets(1).unwrap(), vec![2]);
    drop(c);
    std::fs::remove_file(path).unwrap();
}

fn s(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn unknown_long_option_rejects_edit_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unknown-option.sqlite");
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());
    let catalogue = icatalog_engine::Context::open(&path).unwrap();
    catalogue
        .catalog()
        .connection()
        .execute_batch("INSERT INTO asset(id,uid,name,path) VALUES(1,'a','a','/a')")
        .unwrap();
    drop(catalogue);

    let result = icatalog(&["edit", p, "--id", "1", "--rating", "5", "--raiting", "1"]);
    assert_eq!(result.status.code(), Some(2));
    assert!(s(&result.stderr).contains("unknown option '--raiting'"));
    let catalogue = icatalog_engine::Context::open(&path).unwrap();
    assert!(catalogue.catalog().annotation(1).unwrap().is_none());
}

#[test]
fn edit_assets_option_updates_multiple_assets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("batch-edit.sqlite");
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());
    let catalogue = icatalog_engine::Context::open(&path).unwrap();
    catalogue
        .catalog()
        .connection()
        .execute_batch(
            "INSERT INTO asset(id,uid,name,path) VALUES
             (1,'a','a','/a'),(2,'b','b','/b')",
        )
        .unwrap();
    drop(catalogue);

    let output = icatalog(&[
        "edit",
        p,
        "--assets",
        "1,2",
        "--rating",
        "4",
        "--keyword-exact",
        "Paris, France",
    ]);
    assert!(output.status.success(), "{}", s(&output.stderr));
    let catalogue = icatalog_engine::Context::open(&path).unwrap();
    for id in [1, 2] {
        assert_eq!(
            catalogue.catalog().annotation(id).unwrap().unwrap().rating,
            4
        );
        let keywords = catalogue.catalog().asset_keywords(id).unwrap();
        assert_eq!(keywords.len(), 1);
        assert_eq!(keywords[0].name, "Paris, France");
    }
}

#[test]
fn version_and_help() {
    let o = icatalog(&["--version"]);
    assert!(o.status.success());
    assert!(s(&o.stdout).contains("icatalog"));
    let o = icatalog(&["--help"]);
    assert!(o.status.success());
    let out = s(&o.stdout);
    assert!(out.contains("Usage") && out.contains("init"));
    assert!(out.contains("--read-only-media") && out.contains("ICATALOG_READ_ONLY_MEDIA"));
    // The sync registry is merged into the shell's listing.
    assert!(out.contains("sync") && out.contains("serve") && out.contains("clone"));
}

#[test]
fn commands_lists_sync_and_serve() {
    let o = icatalog(&["commands"]);
    assert!(o.status.success());
    let out = s(&o.stdout);
    assert!(
        out.contains("sync") && out.contains("serve") && out.contains("clone"),
        "{out}"
    );
}

#[test]
fn sync_requires_url_and_serve_requires_port() {
    let path =
        std::env::temp_dir().join(format!("icatalog-cli-sync-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());

    let o = icatalog(&["sync", p]);
    assert!(!o.status.success());
    assert!(s(&o.stderr).contains("url"));

    let o = icatalog(&["serve", p]);
    assert!(!o.status.success());
    assert!(s(&o.stderr).contains("port"));

    let _ = std::fs::remove_file(&path);
}

#[test]
fn serve_requires_an_existing_file_without_creating_a_catalogue() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.sqlite");
    for path in [
        missing.to_str().unwrap(),
        dir.path().to_str().unwrap(),
        ":memory:",
        "",
    ] {
        let o = icatalog(&["serve", path, "--port", "0"]);
        assert!(!o.status.success(), "{}", s(&o.stdout));
        assert!(s(&o.stderr).contains("existing file"), "{}", s(&o.stderr));
        assert!(!missing.exists());
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

    // The explicit creation command still works; existing catalogues reach the
    // serve command's parameter validation rather than the opening guard.
    assert!(icatalog(&["init", missing.to_str().unwrap()])
        .status
        .success());
    let o = icatalog(&["serve", missing.to_str().unwrap(), "--port", "0"]);
    assert!(!o.status.success());
    assert!(s(&o.stderr).contains("port"), "{}", s(&o.stderr));
    assert!(!s(&o.stderr).contains("existing file"));
}

#[test]
fn commands_other_than_init_refuse_missing_catalogues_without_creating_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing.sqlite");
    let p = path.to_str().unwrap();
    for (command, tail) in [
        ("open", &[][..]),
        ("list", &[][..]),
        ("find", &["photo"][..]),
        ("status", &[][..]),
        ("collection", &["list"][..]),
        ("previews", &["status"][..]),
        ("update", &[][..]),
        ("edit", &["--id", "1", "--rating", "5"][..]),
    ] {
        let mut args = vec![command, p];
        args.extend_from_slice(tail);
        let output = icatalog(&args);
        assert!(!output.status.success(), "{command}: {}", s(&output.stdout));
        assert!(s(&output.stderr).contains("existing file"));
        assert!(!path.exists(), "{command} created a catalogue");
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    assert!(icatalog(&["init", p]).status.success());
    assert!(icatalog(&["open", p]).status.success());
}

#[test]
fn unknown_command_fails() {
    let o = icatalog(&["frobnicate"]);
    assert!(!o.status.success());
    assert!(s(&o.stderr).contains("unknown command"));
}

#[test]
fn end_to_end() {
    let path = std::env::temp_dir().join(format!("icatalog-cli-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());
    let o = icatalog(&["status", p]);
    assert!(o.status.success());
    assert!(s(&o.stdout).contains("assets"));
    assert!(icatalog(&["list", p]).status.success());
    let o = icatalog(&["find", p]);
    assert!(!o.status.success());
    assert!(s(&o.stderr).contains("query"));
    let o = icatalog(&["find", p, "x", "--rating", "abc"]);
    assert!(!o.status.success());
    assert!(!o.stderr.is_empty());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn find_supports_all_category_ids_including_unannotated_assets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalogue.sqlite");
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());
    let ctx = icatalog_engine::Context::open(&path).unwrap();
    ctx.catalog()
        .connection()
        .execute_batch(
            "INSERT INTO asset(id,uid,path,name) VALUES
             (1,'rated','/synthetic/RatedPhoto.jpg','RatedPhoto.jpg'),
             (2,'zero','/synthetic/ZeroPhoto.jpg','ZeroPhoto.jpg'),
             (3,'missing','/synthetic/MissingPhoto.jpg','MissingPhoto.jpg');
             INSERT INTO annotation(asset_id,rating,label) VALUES (1,5,2),(2,0,0);",
        )
        .unwrap();
    drop(ctx);

    let rating = icatalog(&["find", p, "Photo", "--rating", "0"]);
    assert!(rating.status.success(), "{}", s(&rating.stderr));
    for name in ["RatedPhoto", "ZeroPhoto", "MissingPhoto"] {
        assert!(s(&rating.stdout).contains(name));
    }
    for category in ["8", "9", "10"] {
        let edited = icatalog(&["edit", p, "--id", "1", "--label", category]);
        assert!(edited.status.success(), "{}", s(&edited.stderr));
        let matched = icatalog(&["find", p, "Photo", "--label", category]);
        assert!(matched.status.success(), "{}", s(&matched.stderr));
        let output = s(&matched.stdout);
        assert!(output.contains("RatedPhoto"));
        assert!(!output.contains("ZeroPhoto") && !output.contains("MissingPhoto"));
    }
    let label = icatalog(&["find", p, "Photo", "--label", "0"]);
    assert!(label.status.success(), "{}", s(&label.stderr));
    assert!(!s(&label.stdout).contains("RatedPhoto"));
    for name in ["ZeroPhoto", "MissingPhoto"] {
        assert!(s(&label.stdout).contains(name));
    }
}

#[test]
fn missing_keyword_value_cannot_be_saved_as_an_option_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalogue.sqlite");
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());
    let ctx = icatalog_engine::Context::open(&path).unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "INSERT INTO asset(id,uid,path,name) VALUES (1,'photo','/photo.jpg','photo.jpg')",
            [],
        )
        .unwrap();
    drop(ctx);

    let output = icatalog(&["edit", p, "--id", "1", "--keyword", "--label"]);
    assert!(!output.status.success());
    assert!(s(&output.stderr).contains("needs a value"));
    let ctx = icatalog_engine::Context::open_existing(&path).unwrap();
    let keywords: i64 = ctx
        .catalog()
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM asset_keyword WHERE asset_id=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(keywords, 0);
}

#[test]
fn collection_cli_round_trip_and_argument_errors() {
    let path =
        std::env::temp_dir().join(format!("icat-cli-collection-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());
    let ctx = icatalog_engine::Context::open(&path).unwrap();
    ctx.catalog().connection().execute_batch(
        "INSERT INTO asset(id,uid,path,name) VALUES (7,'synthetic','/synthetic/Photo.jpg','Photo.jpg'), (8,'other','/synthetic/Other.jpg','Other.jpg');"
    ).unwrap();
    drop(ctx);
    let created = icatalog(&["collection", p, "create", "--name", "Holiday favourites"]);
    assert!(created.status.success(), "{}", s(&created.stderr));
    assert!(s(&created.stdout).contains("Holiday favourites"));
    assert!(s(&icatalog(&["collection", p, "list"]).stdout).contains("Holiday favourites"));
    for _ in 0..2 {
        assert!(
            icatalog(&["collection", p, "add", "--id", "1", "--asset", "7"])
                .status
                .success()
        );
    }
    for args in [
        vec!["collection", p, "show", "--id", "1"],
        vec!["list", p, "--collection", "1"],
        vec!["find", p, "Photo", "--collection", "1"],
    ] {
        let out = icatalog(&args);
        assert!(out.status.success(), "{}", s(&out.stderr));
        assert!(s(&out.stdout).contains("Photo.jpg"));
    }
    assert!(
        icatalog(&["collection", p, "remove", "--id", "1", "--asset", "7"])
            .status
            .success()
    );
    assert!(!s(&icatalog(&["collection", p, "show", "--id", "1"]).stdout).contains("Photo.jpg"));
    assert!(
        icatalog(&["collection", p, "add", "--id", "1", "--assets", "7,8"])
            .status
            .success()
    );
    let members = icatalog(&["collection", p, "show", "--id", "1"]);
    assert!(s(&members.stdout).contains("Photo.jpg") && s(&members.stdout).contains("Other.jpg"));
    assert!(
        icatalog(&["collection", p, "remove", "--id", "1", "--assets", "7,8"])
            .status
            .success()
    );
    assert!(!s(&icatalog(&["collection", p, "show", "--id", "1"]).stdout).contains(".jpg"));
    for args in [
        vec!["collection", p],
        vec!["collection", p, "list", "extra"],
        vec!["collection", p, "add", "--id", "1", "--asset", "999"],
    ] {
        assert!(!icatalog(&args).status.success());
    }
    let _ = std::fs::remove_file(path);
}

#[test]
fn smart_collection_cli_create_browse_rules_edit_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("smart.sqlite");
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());
    let c = icatalog_engine::Context::open(&path).unwrap();
    c.catalog().connection().execute_batch("INSERT INTO asset(id,uid,name,path,format) VALUES(1,'one','One.jpg','/one.jpg','JPEG'),(2,'two','Two.nef','/two.nef','NEF');").unwrap();
    drop(c);
    let preview = icatalog(&["collection", p, "preview-smart", "--format", "jpeg"]);
    assert!(preview.status.success(), "{}", s(&preview.stderr));
    assert!(s(&preview.stdout).contains("1 matching item\nFormat is \"jpeg\""));
    let o = icatalog(&[
        "collection",
        p,
        "create-smart",
        "--name",
        "JPEGs",
        "--format",
        "jpeg",
    ]);
    assert!(o.status.success(), "{}", s(&o.stderr));
    let list = icatalog(&["collection", p, "list"]);
    assert!(s(&list.stdout).contains("smart"));
    for args in [
        vec!["collection", p, "show", "--id", "1"],
        vec!["list", p, "--collection", "1"],
    ] {
        let o = icatalog(&args);
        assert!(o.status.success());
        let text = s(&o.stdout);
        assert!(text.contains("One.jpg"));
        assert!(!text.contains("Two.nef"));
    }
    let o = icatalog(&[
        "collection",
        p,
        "set-rules",
        "--id",
        "1",
        "--format",
        "NEF",
        "--name",
        "RAW files",
    ]);
    assert!(o.status.success(), "{}", s(&o.stderr));
    let o = icatalog(&["collection", p, "rules", "--id", "1"]);
    assert!(s(&o.stdout).contains("NEF"));
    let o = icatalog(&["find", p, "Two", "--collection", "1"]);
    assert!(s(&o.stdout).contains("Two.nef"));
    assert!(
        !icatalog(&["collection", p, "add", "--id", "1", "--asset", "1"])
            .status
            .success()
    );
    assert!(
        !icatalog(&["collection", p, "create-smart", "--name", "Empty"])
            .status
            .success()
    );
    let c = icatalog_engine::Context::open(&path).unwrap();
    assert_eq!(c.catalog().collection_assets(1).unwrap(), vec![2]);
    assert_eq!(
        c.catalog().collection(1).unwrap().unwrap().name,
        "RAW files"
    );
}

#[test]
fn rename_both_collection_kinds_through_cli() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rename.sqlite");
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());
    assert!(icatalog(&["collection", p, "create", "--name", "Album"])
        .status
        .success());
    assert!(icatalog(&[
        "collection",
        p,
        "create-smart",
        "--name",
        "Picks",
        "--min-rating",
        "4"
    ])
    .status
    .success());
    for id in ["1", "2"] {
        let out = icatalog(&[
            "collection",
            p,
            "rename",
            "--id",
            id,
            "--name",
            "  New name  ",
        ]);
        assert!(out.status.success(), "{}", s(&out.stderr));
        assert!(
            !icatalog(&["collection", p, "rename", "--id", id, "--name", ""])
                .status
                .success()
        );
    }
    let out = icatalog(&["collection", p, "list"]);
    let text = s(&out.stdout);
    assert!(text.contains("New name") && !text.contains("Album") && !text.contains("Picks"));
    let ctx = icatalog_engine::Context::open(&path).unwrap();
    for id in [1, 2] {
        assert_eq!(
            ctx.catalog().collection(id).unwrap().unwrap().name,
            "New name"
        );
    }
    assert_eq!(
        ctx.catalog().smart_rules(2).unwrap().unwrap().min_rating,
        Some(4)
    );
}

#[test]
fn previews_generate_accepts_selected_assets_and_retains_cli_summary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selected.icatalog");
    let name = path.to_str().unwrap();
    assert!(icatalog(&["init", name]).status.success());
    let ctx = icatalog_engine::Context::open_existing(&path).unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "INSERT INTO asset(id,uid,path,name) VALUES(1,'one',?1,'one'),(2,'two',?2,'two')",
            [
                dir.path().join("one").to_str().unwrap(),
                dir.path().join("two").to_str().unwrap(),
            ],
        )
        .unwrap();
    let id = ctx.catalog().catalogue().unwrap().unwrap().id;
    let result = icatalog(&[
        "previews",
        name,
        "generate",
        "--assets",
        "2",
        "--asset-uids",
        r#"["two"]"#,
        "--expected-catalogue-id",
        &id,
    ]);
    assert!(result.status.success(), "{}", s(&result.stderr));
    assert_eq!(
        s(&result.stdout).trim(),
        "previews: generated 0; cached 0; unavailable, changed or unsupported 1 (run update for changed media)"
    );
    let all = icatalog(&["previews", name, "generate"]);
    assert!(all.status.success());
    assert!(s(&all.stdout).contains("unavailable, changed or unsupported 2"));
    for action in ["status", "external", "embed"] {
        assert!(!icatalog(&["previews", name, action, "--assets", "1"])
            .status
            .success());
    }
    assert_eq!(ctx.catalog().preview_mode().unwrap(), "embedded");
}

#[test]
fn previews_remove_requires_explicit_scope_and_counts_asset_references() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("remove.icatalog");
    let name = path.to_str().unwrap();
    assert!(icatalog(&["init", name]).status.success());
    let ctx = icatalog_engine::Context::open_existing(&path).unwrap();
    ctx.catalog().connection().execute_batch(
        "INSERT INTO asset(id,uid,path,name) VALUES(1,'one','a','a'),(2,'two','b','b'),(3,'three','c','c');
         INSERT INTO preview_blob(hash) VALUES(lower(hex(zeroblob(32))));
         INSERT INTO preview(asset_id, hash, width, height, source_hash)
         SELECT id, hash, 1, 1, 'synthetic' FROM asset CROSS JOIN preview_blob;"
    ).unwrap();
    let generation = ctx.catalog().generation().unwrap().unwrap().to_string();
    for args in [
        vec!["remove"],
        vec!["remove", "--all", "false"],
        vec!["remove", "--all", "true", "--assets", "1"],
        vec!["remove", "--all", "true", "--asset-uids", "[]"],
        vec!["remove", "--assets", ""],
        vec!["remove", "--assets", "1,9"],
        vec![
            "remove",
            "--assets",
            "1",
            "--expected-generation",
            "invalid",
        ],
        vec!["generate", "--all", "true"],
        vec!["status", "--expected-generation", "1"],
        vec!["external", "--all", "true"],
        vec!["embed", "--expected-generation", "1"],
    ] {
        let mut command = vec!["previews", name];
        command.extend(args);
        assert!(!icatalog(&command).status.success(), "{command:?}");
    }
    let selected = icatalog(&[
        "previews",
        name,
        "remove",
        "--assets",
        "1",
        "--asset-uids",
        r#"["one"]"#,
        "--expected-generation",
        &generation,
    ]);
    assert!(selected.status.success(), "{}", s(&selected.stderr));
    assert_eq!(s(&selected.stdout).trim(), "Removed 1 preview.");
    assert!(ctx.catalog().preview(1).unwrap().is_none());
    assert!(ctx.catalog().preview(2).unwrap().is_some());
    let all = icatalog(&["previews", name, "remove", "--all", "true"]);
    assert!(all.status.success(), "{}", s(&all.stderr));
    assert_eq!(s(&all.stdout).trim(), "Removed 2 previews.");
    assert!(ctx.catalog().preview_hashes().unwrap().is_empty());
}

#[test]
fn previews_are_registered_and_validate_actions_through_the_cli() {
    let p = std::env::temp_dir().join(format!("icat-cli-previews-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&p);
    let path = p.to_str().unwrap();
    assert!(icatalog(&["init", path]).status.success());
    let status = icatalog(&["previews", path, "status"]);
    assert!(status.status.success());
    assert!(s(&status.stdout).contains("embedded"));
    assert!(icatalog(&["previews", path, "external"]).status.success());
    assert!(s(&icatalog(&["previews", path, "status"]).stdout).contains("external"));
    assert!(icatalog(&["previews", path, "embed"]).status.success());
    assert!(!icatalog(&["previews", path]).status.success());
    assert!(!icatalog(&["previews", path, "invalid"]).status.success());
    let _ = std::fs::remove_file(p);
}

#[test]
fn clone_errors_do_not_create_or_open_the_destination() {
    let dir = std::env::temp_dir().join(format!("icat-cli-clone-errors-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("new.sqlite");
    let p = path.to_str().unwrap();
    let missing = icatalog(&["clone", p]);
    assert!(!missing.status.success());
    assert!(s(&missing.stderr).contains("url"));
    assert!(!path.exists());
    let bad = icatalog(&["clone", p, "--url", "https://example"]);
    assert!(!bad.status.success());
    assert!(!path.exists());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let url = format!("http://127.0.0.1:{port}");
    let offline = icatalog(&["clone", p, "--url", &url]);
    assert!(!offline.status.success());
    assert!(!path.exists());
    std::fs::write(&path, b"existing non-SQLite file").unwrap();
    let existing = icatalog(&["clone", p, "--url", &url]);
    assert!(!existing.status.success());
    assert!(s(&existing.stderr).contains("already exists"));
    assert_eq!(std::fs::read(path).unwrap(), b"existing non-SQLite file");
}

#[test]
fn clone_initialises_a_client_through_the_cli_without_init_or_a_manual_copy() {
    let dir = std::env::temp_dir().join(format!("icat-cli-clone-success-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let server_path = dir.join("server.sqlite");
    let mut server = icatalog_engine::Context::open(&server_path).unwrap();
    icatalog_engine::dispatch(&mut server, "init", &icatalog_engine::Params::new()).unwrap();
    server.catalog().connection().execute_batch("INSERT INTO asset(uid,name,path) VALUES('clone-asset','Photo.jpg','/synthetic/Photo.jpg')").unwrap();
    let listener = icatalog_sync::server::bind("127.0.0.1:0").unwrap();
    let port = listener.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        let _ = icatalog_sync::server::serve_loop(listener, &mut server);
    });
    let path = dir.join("local.sqlite");
    let p = path.to_str().unwrap();
    let url = format!("http://127.0.0.1:{port}");
    let out = icatalog(&["clone", p, "--url", &url]);
    assert!(out.status.success(), "{}", s(&out.stderr));
    assert!(s(&out.stdout).contains("local replica ready"));
    assert!(s(&icatalog(&["list", p]).stdout).contains("Photo.jpg"));
    let idle = icatalog(&["sync", p, "--url", &url]);
    assert!(idle.status.success(), "{}", s(&idle.stderr));
    assert!(s(&idle.stdout).contains("up to date"));
    assert!(icatalog(&["edit", p, "--id", "1", "--rating", "5"])
        .status
        .success());
    let pushed = icatalog(&["sync", p, "--url", &url]);
    assert!(pushed.status.success(), "{}", s(&pushed.stderr));
    assert!(s(&pushed.stdout).contains("push: accepted"));
    let nas = icatalog_engine::Context::open(server_path).unwrap();
    assert_eq!(nas.catalog().annotation(1).unwrap().unwrap().rating, 5);
}

#[test]
fn cli_reviews_and_accepts_server_asset_and_collection_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let server_path = dir.path().join("server.icatalog");
    let mut server = icatalog_engine::Context::open(&server_path).unwrap();
    icatalog_engine::dispatch(&mut server, "init", &icatalog_engine::Params::new()).unwrap();
    server
        .catalog()
        .connection()
        .execute_batch(
            "INSERT INTO asset(uid,name,path) VALUES('deleted','Photo.jpg','/synthetic/Photo.jpg');
             INSERT INTO collection(uid,name) VALUES('album','Holiday')",
        )
        .unwrap();
    let listener = icatalog_sync::server::bind("127.0.0.1:0").unwrap();
    let port = listener.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        let _ = icatalog_sync::server::serve_loop(listener, &mut server);
    });
    let path = dir.path().join("local.icatalog");
    let name = path.to_str().unwrap();
    let url = format!("http://127.0.0.1:{port}");
    let run = |args: &[&str]| {
        let output = icatalog(args);
        assert!(output.status.success(), "{args:?}: {}", s(&output.stderr));
        s(&output.stdout)
    };
    run(&["clone", name, "--url", &url]);
    run(&[
        "edit",
        name,
        "--id",
        "1",
        "--rating",
        "5",
        "--label",
        "3",
        "--keyword-exact",
        "offline draft",
    ]);
    run(&["collection", name, "add", "--id", "1", "--asset", "1"]);
    let canonical = icatalog_engine::Context::open_existing(&server_path).unwrap();
    canonical.catalog().delete_collection(1).unwrap();
    canonical.catalog().delete_asset(1).unwrap();
    run(&["sync", name, "--url", &url]);
    let list = run(&["sync-resolve", name, "--action", "list"]);
    let session = list
        .lines()
        .find_map(|line| {
            line.strip_prefix("Session: ")
                .and_then(|value| value.split_whitespace().next())
        })
        .unwrap();
    let show = run(&[
        "sync-resolve",
        name,
        "--action",
        "show",
        "--session-id",
        session,
        "--key",
        "asset:deleted",
    ]);
    for value in [
        "Photo.jpg",
        "rating=5",
        "label=3",
        "keywords={offline draft}",
        "Accept server deletion",
    ] {
        assert!(show.contains(value), "{show}");
    }
    let backup_path = show
        .lines()
        .find_map(|line| line.strip_prefix("Recovery backup: "))
        .unwrap();
    let chosen = run(&[
        "sync-resolve",
        name,
        "--action",
        "choose",
        "--session-id",
        session,
        "--key",
        "asset:deleted",
        "--field",
        "existence",
        "--choice",
        "server",
    ]);
    let updated = chosen
        .lines()
        .find_map(|line| line.strip_prefix("Session: ")?.split_whitespace().next())
        .unwrap();
    assert_ne!(session, updated);
    let collection = run(&[
        "sync-resolve",
        name,
        "--action",
        "show",
        "--session-id",
        updated,
        "--key",
        "collection:album",
    ]);
    for field in [
        "Holiday",
        "type=\"manual\"",
        "member_count=1",
        "members={deleted}",
        "Accept server absence with --field existence --choice server",
    ] {
        assert!(collection.contains(field), "{collection}");
    }
    let accepted = run(&[
        "sync-resolve",
        name,
        "--action",
        "choose",
        "--session-id",
        updated,
        "--key",
        "collection:album",
        "--field",
        "existence",
        "--choice",
        "server",
    ]);
    let updated = accepted
        .lines()
        .find_map(|line| line.strip_prefix("Session: ")?.split_whitespace().next())
        .unwrap();
    // Leave the journal in place but substitute an untracked catalogue
    // with the same identity. The reviewed replica must remain recoverable.
    let saved = dir.path().join("saved.icatalog");
    std::fs::rename(&path, &saved).unwrap();
    std::fs::copy(&server_path, &path).unwrap();
    let refused = icatalog(&[
        "sync-resolve",
        name,
        "--action",
        "apply",
        "--session-id",
        updated,
        "--url",
        &url,
    ]);
    assert!(!refused.status.success());
    assert!(
        s(&refused.stderr).contains("baseline changed"),
        "{}",
        s(&refused.stderr)
    );
    std::fs::rename(&path, dir.path().join("untracked.icatalog")).unwrap();
    std::fs::rename(&saved, &path).unwrap();
    let applied = run(&[
        "sync-resolve",
        name,
        "--action",
        "apply",
        "--session-id",
        updated,
        "--url",
        &url,
    ]);
    assert!(
        applied.contains("applied and synced successfully"),
        "{applied}"
    );
    let backup = icatalog_engine::Context::open_read_only(backup_path).unwrap();
    assert_eq!(backup.catalog().annotation(1).unwrap().unwrap().rating, 5);
    assert_eq!(backup.catalog().collection_assets(1).unwrap(), vec![1]);
    assert!(canonical.catalog().all_collections().unwrap().is_empty());
    assert!(!run(&["list", name]).contains("Photo.jpg"));
}

#[test]
fn semantic_search_is_explicitly_indexed_and_text_search_works_without_it() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("test.icatalog");
    let name = path.to_str().unwrap();
    assert!(icatalog(&["init", name]).status.success());
    let before = std::fs::read(&path).unwrap();
    let search = icatalog(&["semantic", name, "search", "--query", "tree"]);
    assert!(!search.status.success());
    assert!(s(&search.stderr).contains("SigLIP 2"));
    for args in [
        vec!["semantic", name, "index", "--query", "oops"],
        vec!["semantic", name, "search"],
        vec!["semantic", name, "index", "--catalogue-id", "different"],
        vec!["find", name, "tree", "--text-only", "--description-only"],
    ] {
        assert!(!icatalog(&args).status.success());
    }
    let literal = icatalog(&["find", name, "tree", "--text-only"]);
    assert!(literal.status.success());
    assert_eq!(icatalog(&["find", name, "tree"]).stdout, literal.stdout);
    let index = icatalog(&["semantic", name, "index"]);
    assert_eq!(index.status.success(), cfg!(feature = "descriptions"));
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn search_score_options_validate_before_inference_and_explain_text_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("search.icatalog");
    let p = path.to_str().unwrap();
    assert!(icatalog(&["init", p]).status.success());
    let ctx = icatalog_engine::Context::open_existing(&path).unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "INSERT INTO asset(id,uid,path,name,content_hash) VALUES(1,'a','/Folder/Straße.jpg','Straße.jpg','source')",
            [],
        )
        .unwrap();
    let hash = "a".repeat(64);
    ctx.catalog().store_preview_blob(&hash, None).unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "INSERT INTO preview(asset_id,hash,width,height,source_hash) VALUES(1,?1,1,1,'source')",
            [&hash],
        )
        .unwrap();
    let description = format!(
        r#"{{"text":"Eine Straße","model":"test","asset_uid":"a","source_hash":"source","preview_hash":"{hash}"}}"#
    );
    ctx.catalog()
        .connection()
        .execute(
            "INSERT INTO metadata_raw VALUES(1,'description','v1',0,?1)",
            [description.as_bytes()],
        )
        .unwrap();
    drop(ctx);
    let before = std::fs::read(&path).unwrap();
    for invalid in ["NaN", "inf", "-inf", "-1.1", "1.01", "garbage", ""] {
        for args in [
            vec!["find", p, "x", "--min-similarity", invalid],
            vec![
                "semantic",
                p,
                "search",
                "--query",
                "x",
                "--min-similarity",
                invalid,
            ],
        ] {
            let out = icatalog(&args);
            assert!(!out.status.success());
            assert!(s(&out.stderr).contains("min-similarity"));
        }
    }
    for args in [
        vec!["semantic", p, "index", "--show-scores"],
        vec!["semantic", p, "index", "--min-similarity", "0.05"],
        vec!["find", p, "x", "--text-only", "--min-similarity", "0.05"],
        vec![
            "find",
            p,
            "x",
            "--description-only",
            "--min-similarity",
            "0.05",
        ],
        vec!["find", p, "x", "--min-similarity", "--show-scores"],
    ] {
        assert!(!icatalog(&args).status.success());
    }
    for value in ["-1", "0", "0.075", "1"] {
        let out = icatalog(&[
            "find",
            p,
            "STRASSE",
            "--min-similarity",
            value,
            "--show-scores",
        ]);
        assert!(out.status.success(), "{}", s(&out.stderr));
        let rendered = s(&out.stdout);
        assert!(
            rendered.contains("minimum") && rendered.contains("Filename + Generated description")
        );
    }
    let text = icatalog(&["find", p, "STRASSE", "--text-only", "--show-scores"]);
    assert!(s(&text.stdout).contains("Filename + Generated description"));
    let description = icatalog(&["find", p, "STRASSE", "--description-only", "--show-scores"]);
    assert!(s(&description.stdout).contains("Generated description"));
    assert!(!s(&description.stdout).contains("Filename"));
    let across = icatalog(&["find", p, "er/str", "--text-only", "--show-scores"]);
    assert!(s(&across.stdout).contains("Path"));
    assert!(!s(&icatalog(&["find", p, "Folder"]).stdout).contains("minimum"));
    assert!(
        s(&icatalog(&["find", p, "Folder", "--show-scores", "--text-only"]).stdout)
            .contains("Path")
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
