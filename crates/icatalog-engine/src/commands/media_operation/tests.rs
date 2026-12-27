use super::*;
use crate::dispatch_guarded;

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    ctx: Context,
    source: i64,
    dest: i64,
}

impl Fixture {
    fn new(second_name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap().join("originals");
        for name in ["a", "b", "target"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        for (relative, color) in [
            ("a/first.png".into(), 11),
            (format!("b/{second_name}"), 22),
            ("target/existing.png".into(), 33),
        ] {
            image::RgbImage::from_pixel(8, 8, image::Rgb([color, 20, 10]))
                .save(root.join(relative))
                .unwrap();
        }
        let mut ctx = Context::open(dir.path().join("library.icatalog")).unwrap();
        dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
        dispatch_guarded(
            &mut ctx,
            "import",
            Params::new().set("path", root.to_str().unwrap()),
        )
        .unwrap();
        let source = ctx.catalog().all_sources().unwrap().first().unwrap().id;
        let dest = ctx
            .catalog()
            .folder_by_source_path(source, "target")
            .unwrap()
            .unwrap()
            .id;
        Self {
            _dir: dir,
            root,
            ctx,
            source,
            dest,
        }
    }

    fn asset_id(&self, path: &str) -> i64 {
        let path: PathBuf = self.root.join(path).components().collect();
        self.ctx
            .catalog()
            .asset_by_path(path.to_str().unwrap())
            .unwrap()
            .unwrap()
            .id
    }

    fn params(&self, ids: &str) -> Params {
        let mut params = Params::new();
        params
            .set("action", "move")
            .set("parent", self.dest.to_string())
            .set("assets", ids);
        params
    }

    fn pending(&mut self, action: &str) -> Result<Outcome> {
        let mut params = Params::new();
        params.set("action", action);
        if matches!(action, "recover" | "cancel") {
            params.set("operation", reviewed_operation(&mut self.ctx));
        }
        dispatch_guarded(&mut self.ctx, "folder", &params)
    }
}

#[test]
fn interrupted_batch_verifies_every_destination_and_only_resumes_when_writable() {
    let mut f = Fixture::new("second.png");
    let path = f.ctx.path().to_owned();
    let id = require_catalogue(&f.ctx).unwrap().id;
    let first = f.asset_id("a/first.png");
    let second = f.asset_id("b/second.png");
    let request = request("move", &f.params(&format!("{first},{second}"))).unwrap();
    let root = Root::open(&f.ctx, f.source).unwrap();
    let journal = prepare(&f.ctx, id, root, request).unwrap();
    write_journal(&f.ctx, &journal, false).unwrap();
    fs::rename(f.root.join("a/first.png"), f.root.join("target/first.png")).unwrap();
    f.ctx = Context::open_existing(path).unwrap();
    assert!(f.ctx.media_operation_pending().unwrap());
    assert!(f.pending("pending").unwrap().render().contains("first.png"));

    f.ctx.set_media_read_only(true);
    assert!(f
        .pending("recover")
        .unwrap_err()
        .to_string()
        .contains("originals are protected"));
    f.ctx.set_media_read_only(false);
    assert!(f.pending("cancel").is_err());
    assert!(dispatch_guarded(&mut f.ctx, "update", &Params::new())
        .unwrap_err()
        .to_string()
        .contains("file operation is pending"));

    let collision = f.root.join("target/second.png");
    fs::write(&collision, b"new arrival").unwrap();
    assert!(f
        .pending("recover")
        .unwrap_err()
        .to_string()
        .contains("ambiguous"));
    assert_eq!(fs::read(&collision).unwrap(), b"new arrival");
    assert!(f.root.join("b/second.png").is_file());
    fs::remove_file(collision).unwrap();

    let before = f.ctx.catalog().asset(first).unwrap().unwrap();
    let collection = f.ctx.catalog().insert_collection("Retain").unwrap();
    f.ctx
        .catalog()
        .add_to_collection(collection, before.id)
        .unwrap();
    dispatch_guarded(
        &mut f.ctx,
        "edit",
        Params::new()
            .set("id", first.to_string())
            .set("rating", "4"),
    )
    .unwrap();
    f.pending("recover").unwrap();
    dispatch_guarded(&mut f.ctx, "update", &Params::new()).unwrap();
    let after = f.ctx.catalog().asset(first).unwrap().unwrap();
    assert_eq!(before.uid, after.uid);
    assert_eq!(after.folder_id, Some(f.dest));
    assert_eq!(
        f.ctx.catalog().annotation(first).unwrap().unwrap().rating,
        4
    );
    assert_eq!(
        f.ctx.catalog().collection_assets(collection).unwrap(),
        [first]
    );
    assert!(!f.ctx.media_operation_pending().unwrap());
    assert!(f.root.join("target/second.png").is_file());
    assert!(!f.root.join("b/second.png").exists());
}

#[test]
fn failed_commit_keeps_moved_file_and_recovery_journal() {
    let mut f = Fixture::new("second.png");
    let first = f.asset_id("a/first.png");
    let before = f.ctx.catalog().asset(first).unwrap().unwrap();
    f.ctx.catalog().connection().execute_batch(
        "CREATE TABLE delayed_failure (id INTEGER REFERENCES asset(id) DEFERRABLE INITIALLY DEFERRED);
         CREATE TRIGGER fail_location_commit AFTER UPDATE OF path ON asset
         BEGIN INSERT INTO delayed_failure VALUES (-1); END;",
    ).unwrap();

    let params = f.params(&first.to_string());
    let error = dispatch_guarded(&mut f.ctx, "folder", &params).unwrap_err();
    assert!(error.to_string().contains("FOREIGN KEY"));
    assert_eq!(f.ctx.catalog().asset(first).unwrap(), Some(before));
    assert!(!f.root.join("a/first.png").exists());
    assert!(f.root.join("target/first.png").is_file());
    assert!(f.ctx.media_operation_pending().unwrap());

    f.ctx
        .catalog()
        .connection()
        .execute_batch("DROP TRIGGER fail_location_commit")
        .unwrap();
    f.pending("recover").unwrap();
    assert!(!f.ctx.media_operation_pending().unwrap());
    assert_eq!(
        f.ctx.catalog().asset(first).unwrap().unwrap().folder_id,
        Some(f.dest)
    );
}

#[test]
fn rejects_folded_destination_collision_and_replaced_original_before_journalling() {
    let mut f = Fixture::new("FIRST.PNG");
    let first = f.asset_id("a/first.png");
    let second = f.asset_id("b/FIRST.PNG");
    let params = f.params(&format!("{first},{second}"));
    assert!(dispatch_guarded(&mut f.ctx, "folder", &params)
        .unwrap_err()
        .to_string()
        .contains("multiple selected files"));
    fs::write(f.root.join("a/first.png"), b"file edited after import").unwrap();
    let params = f.params(&first.to_string());
    assert!(dispatch_guarded(&mut f.ctx, "folder", &params)
        .unwrap_err()
        .to_string()
        .contains("refresh it before moving"));
    assert!(!f.ctx.media_operation_pending().unwrap());
    assert!(f.root.join("a/first.png").is_file());
    assert!(!f.root.join("target/first.png").exists());
}

#[cfg(unix)]
#[test]
fn permission_failure_can_be_cancelled_without_touching_originals() {
    use std::os::unix::fs::PermissionsExt;
    let mut f = Fixture::new("second.png");
    let first = f.asset_id("a/first.png");
    let target = f.root.join("target");
    let permissions = fs::metadata(&target).unwrap().permissions();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o555)).unwrap();
    // A test runner with privileged filesystem access cannot exercise EACCES.
    if fs::write(target.join("permission-test"), b"test").is_ok() {
        return;
    }
    let params = f.params(&first.to_string());
    let error = dispatch_guarded(&mut f.ctx, "folder", &params).unwrap_err();
    assert!(error.to_string().contains("Permission denied"));
    assert!(f.ctx.media_operation_pending().unwrap());
    f.pending("cancel").unwrap();
    assert!(!f.ctx.media_operation_pending().unwrap());
    assert!(f.root.join("a/first.png").is_file());
    assert!(!target.join("first.png").exists());
    fs::set_permissions(&target, permissions).unwrap();
}

#[test]
fn a_staged_sync_blocks_folder_writes_from_an_older_context() {
    let mut f = Fixture::new("second.png");
    let first = f.asset_id("a/first.png");
    let id = require_catalogue(&f.ctx).unwrap().id;
    let state = icatalog_catalog::sync_state::SyncStateDb::open(f.ctx.path(), &id, true).unwrap();
    state
        .connection()
        .execute_batch(
            "CREATE TABLE sync_recovery (singleton INTEGER PRIMARY KEY, phase TEXT NOT NULL);
         INSERT INTO sync_recovery VALUES (1, 'snapshot_ready');",
        )
        .unwrap();
    assert!(!f.ctx.migrations_deferred());
    let params = f.params(&first.to_string());
    let error = dispatch_guarded(&mut f.ctx, "folder", &params).unwrap_err();
    assert!(error.to_string().contains("interrupted sync snapshot"));
    assert!(!f.ctx.media_operation_pending().unwrap());
    assert!(f.root.join("a/first.png").is_file());
}

#[test]
fn a_missing_case_alias_blocks_moves_and_a_nested_source_blocks_its_ancestor() {
    let mut f = Fixture::new("second.png");
    let first = f.asset_id("a/first.png");
    let alias = f.root.join("target/FIRST.PNG");
    image::RgbImage::from_pixel(8, 8, image::Rgb([44, 20, 10]))
        .save(&alias)
        .unwrap();
    dispatch_guarded(&mut f.ctx, "update", &Params::new()).unwrap();
    fs::remove_file(&alias).unwrap();
    let params = f.params(&first.to_string());
    assert!(dispatch_guarded(&mut f.ctx, "folder", &params)
        .unwrap_err()
        .to_string()
        .contains("already catalogued"));

    let nested = f.root.join("a");
    dispatch_guarded(
        &mut f.ctx,
        "import",
        Params::new().set("path", nested.to_str().unwrap()),
    )
    .unwrap();
    let folder = f
        .ctx
        .catalog()
        .folder_by_source_path(f.source, "a")
        .unwrap()
        .unwrap();
    assert!(dispatch_guarded(
        &mut f.ctx,
        "folder",
        Params::new()
            .set("action", "rename")
            .set("id", folder.id.to_string())
            .set("name", "other")
    )
    .unwrap_err()
    .to_string()
    .contains("source or catalogue boundary"));
    assert!(nested.join("first.png").is_file());
    assert!(!f.ctx.media_operation_pending().unwrap());
}

#[test]
fn recovery_after_commit_only_clears_the_journal() {
    let mut f = Fixture::new("second.png");
    let first = f.asset_id("a/first.png");
    let params = f.params(&first.to_string());
    f.ctx
        .catalog()
        .connection()
        .execute_batch("BEGIN IMMEDIATE")
        .unwrap();
    ManageFolders.run(&mut f.ctx, &params).unwrap();
    f.ctx
        .catalog()
        .connection()
        .execute_batch("COMMIT")
        .unwrap();
    let generation = require_catalogue(&f.ctx).unwrap().generation;
    assert!(f.ctx.media_operation_pending().unwrap());
    f.pending("recover").unwrap();
    assert_eq!(require_catalogue(&f.ctx).unwrap().generation, generation);
    assert_eq!(
        f.ctx.catalog().asset(first).unwrap().unwrap().folder_id,
        Some(f.dest)
    );
    assert!(f.root.join("target/first.png").is_file());
    assert!(!f.ctx.media_operation_pending().unwrap());
}

#[test]
fn a_subfolder_cannot_take_the_name_of_its_catalogue_journal() {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let mut ctx = Context::open(root.join("library.icatalog")).unwrap();
    dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
    dispatch_guarded(
        &mut ctx,
        "import",
        Params::new().set("path", root.to_str().unwrap()),
    )
    .unwrap();
    let source = ctx.catalog().all_sources().unwrap().first().unwrap().id;
    let folder = ctx
        .catalog()
        .folder_by_source_path(source, "")
        .unwrap()
        .unwrap()
        .id;

    let error = dispatch_guarded(
        &mut ctx,
        "folder",
        Params::new()
            .set("action", "create")
            .set("parent", folder.to_string())
            .set("name", "LIBRARY.icatalog.media-operation.json"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("catalogue boundary"));
    assert!(!ctx.media_operation_pending().unwrap());
}

fn reviewed_operation(ctx: &mut Context) -> String {
    let result = dispatch_guarded(ctx, "folder", Params::new().set("action", "pending")).unwrap();
    let Outcome::Table { columns, rows } = result else {
        panic!("expected pending table")
    };
    assert_eq!(columns, ["from", "to", "operation"]);
    rows[0][2].clone()
}

#[test]
fn recovery_accepts_a_legacy_journal_after_read_only_inspection() {
    let mut f = Fixture::new("second.png");
    let asset = f.asset_id("a/first.png");
    let request = request("move", &f.params(&asset.to_string())).unwrap();
    let root = Root::open(&f.ctx, f.source).unwrap();
    let id = require_catalogue(&f.ctx).unwrap().id;
    let mut journal = prepare(&f.ctx, id, root, request).unwrap();
    journal.version = 1;
    journal.operation = None;
    write_journal(&f.ctx, &journal, false).unwrap();
    let path = journal_path(&f.ctx).unwrap();
    let bytes = fs::read(&path).unwrap();
    let mut inspect = Context::open_read_only(f.ctx.path()).unwrap();
    let operation = reviewed_operation(&mut inspect);
    assert!(operation.starts_with("legacy-"));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    // Even an identical journal from another v1 writer is a different file.
    write_journal(&f.ctx, &journal, true).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let stale = dispatch_guarded(
        &mut f.ctx,
        "folder",
        Params::new()
            .set("action", "recover")
            .set("operation", &operation),
    );
    assert!(stale
        .unwrap_err()
        .to_string()
        .contains("reviewed file operation has changed"));
    assert!(f.root.join("a/first.png").is_file());
    let replacement = reviewed_operation(&mut inspect);
    assert_ne!(replacement, operation);
    dispatch_guarded(
        &mut f.ctx,
        "folder",
        Params::new()
            .set("action", "recover")
            .set("operation", replacement),
    )
    .unwrap();
    assert!(f.root.join("target/first.png").is_file());
    assert!(!f.ctx.media_operation_pending().unwrap());
}

#[test]
fn a_v2_journal_without_a_valid_id_cannot_be_reviewed_or_cleared() {
    let mut f = Fixture::new("second.png");
    let asset = f.asset_id("a/first.png");
    let request = request("move", &f.params(&asset.to_string())).unwrap();
    let root = Root::open(&f.ctx, f.source).unwrap();
    let id = require_catalogue(&f.ctx).unwrap().id;
    let mut journal = prepare(&f.ctx, id, root, request).unwrap();
    for malformed in [None, Some("invalid".into())] {
        journal.operation = malformed;
        write_journal(&f.ctx, &journal, true).unwrap();
        for action in ["pending", "recover", "cancel"] {
            let mut params = Params::new();
            params.set("action", action);
            if action != "pending" {
                params.set("operation", "invalid");
            }
            assert!(dispatch_guarded(&mut f.ctx, "folder", &params)
                .unwrap_err()
                .to_string()
                .contains("version or ID"));
        }
        assert!(f.ctx.media_operation_pending().unwrap());
        assert!(f.root.join("a/first.png").is_file());
    }
}

#[test]
fn folder_operations_protect_the_external_preview_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("previews")).unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([11, 20, 10]))
        .save(root.join("previews/preview.png"))
        .unwrap();
    let mut ctx = Context::open(root.join("library.icatalog")).unwrap();
    dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
    dispatch_guarded(
        &mut ctx,
        "import",
        Params::new().set("path", root.to_str().unwrap()),
    )
    .unwrap();
    let source = ctx.catalog().all_sources().unwrap()[0].id;
    let preview = ctx
        .catalog()
        .folder_by_source_path(source, "previews")
        .unwrap()
        .unwrap();
    let error = dispatch_guarded(
        &mut ctx,
        "folder",
        Params::new()
            .set("action", "rename")
            .set("id", preview.id.to_string())
            .set("name", "renamed"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("catalogue boundary"));
    assert!(root.join("previews/preview.png").is_file());
    assert!(!ctx.media_operation_pending().unwrap());
    let error = dispatch_guarded(
        &mut ctx,
        "folder",
        Params::new()
            .set("action", "create")
            .set("parent", preview.id.to_string())
            .set("name", "new"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("catalogue boundary"));
    assert!(!root.join("previews/new").exists());
}

#[test]
fn possible_external_preview_stores_and_ancestors_are_protected() {
    let dir = tempfile::tempdir().unwrap();
    let ancestor = dir.path().join("media");
    let store = ancestor.join("nested/previews");
    std::fs::create_dir_all(&store).unwrap();
    assert!(super::protects_possible_preview_store(dir.path(), &ancestor).unwrap());
    assert!(
        super::protects_possible_preview_store(dir.path(), &store.join("missing.jpg")).unwrap()
    );
    assert!(
        !super::protects_possible_preview_store(dir.path(), &dir.path().join("other")).unwrap()
    );
    let named_root = dir.path().join("previews");
    std::fs::create_dir(&named_root).unwrap();
    assert!(
        super::protects_possible_preview_store(&named_root, &named_root.join("ordinary")).unwrap()
    );
}

#[test]
fn external_preview_mode_protects_an_alias_store_ancestor() {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::create_dir_all(root.join("media/nested/previews")).unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([11, 20, 10]))
        .save(root.join("media/nested/previews/preview.png"))
        .unwrap();
    let mut ctx = Context::open(root.join("library.icatalog")).unwrap();
    dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
    dispatch_guarded(
        &mut ctx,
        "import",
        Params::new().set("path", root.join("media").to_str().unwrap()),
    )
    .unwrap();
    dispatch_guarded(
        &mut ctx,
        "previews",
        Params::new().set("action", "external"),
    )
    .unwrap();
    let source = ctx.catalog().all_sources().unwrap()[0].id;
    let folder = ctx
        .catalog()
        .folder_by_source_path(source, "nested")
        .unwrap()
        .unwrap();
    let error = dispatch_guarded(
        &mut ctx,
        "folder",
        Params::new()
            .set("action", "rename")
            .set("id", folder.id.to_string())
            .set("name", "renamed"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("catalogue boundary"));
    assert!(root.join("media/nested/previews/preview.png").is_file());
}

#[test]
fn folder_destinations_cannot_occupy_missing_asset_paths() {
    let mut f = Fixture::new("second.png");
    image::RgbImage::from_pixel(8, 8, image::Rgb([90, 20, 10]))
        .save(f.root.join("missing.png"))
        .unwrap();
    dispatch_guarded(
        &mut f.ctx,
        "import",
        Params::new().set("path", f.root.to_str().unwrap()),
    )
    .unwrap();
    let missing = f.asset_id("missing.png");
    fs::remove_file(f.root.join("missing.png")).unwrap();
    f.ctx.catalog().set_asset_missing(missing, true).unwrap();
    let asset = f.asset_id("a/first.png");
    fs::remove_file(f.root.join("a/first.png")).unwrap();
    f.ctx.catalog().set_asset_missing(asset, true).unwrap();
    let parent = f
        .ctx
        .catalog()
        .folder_by_source_path(f.source, "a")
        .unwrap()
        .unwrap()
        .id;
    for name in ["first.png", "FIRST.PNG"] {
        let error = dispatch_guarded(
            &mut f.ctx,
            "folder",
            Params::new()
                .set("action", "create")
                .set("parent", parent.to_string())
                .set("name", name),
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("already has an asset"),
            "{error}"
        );
        assert!(!f.root.join("a").join(name).exists());
    }
    let source_folder = f
        .ctx
        .catalog()
        .folder_by_source_path(f.source, "b")
        .unwrap()
        .unwrap()
        .id;
    let error = dispatch_guarded(
        &mut f.ctx,
        "folder",
        Params::new()
            .set("action", "rename")
            .set("id", source_folder.to_string())
            .set("name", "missing.png"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("already has an asset"));
    assert!(f.root.join("b/second.png").is_file());
    assert!(!f.ctx.media_operation_pending().unwrap());
}

#[cfg(unix)]
#[test]
fn folder_creation_rejects_missing_original_through_parent_alias() {
    let mut f = Fixture::new("second.png");
    let alias = f._dir.path().join("alias");
    std::os::unix::fs::symlink(&f.root, &alias).unwrap();
    let asset = f.asset_id("a/first.png");
    f.ctx
        .catalog()
        .connection()
        .execute(
            "UPDATE asset SET path = ?1 WHERE id = ?2",
            rusqlite::params![alias.join("a/first.png").to_str().unwrap(), asset],
        )
        .unwrap();
    fs::remove_file(f.root.join("a/first.png")).unwrap();
    let parent = f
        .ctx
        .catalog()
        .folder_by_source_path(f.source, "a")
        .unwrap()
        .unwrap()
        .id;
    let result = dispatch_guarded(
        &mut f.ctx,
        "folder",
        Params::new()
            .set("action", "create")
            .set("parent", parent.to_string())
            .set("name", "first.png"),
    );
    assert!(result.is_err());
    assert!(!f.root.join("a/first.png").exists());
}

#[cfg(unix)]
#[test]
fn folder_move_preserves_unassigned_destination_through_parent_alias() {
    let mut f = Fixture::new("second.png");
    let alias = f._dir.path().join("alias");
    std::os::unix::fs::symlink(&f.root, &alias).unwrap();
    let detached = f.asset_id("b/second.png");
    let reserved = alias.join("target/first.png");
    f.ctx
        .catalog()
        .connection()
        .execute(
            "UPDATE asset SET path = ?1, name = 'first.png', folder_id = NULL, missing = 1 WHERE id = ?2",
            rusqlite::params![reserved.to_str().unwrap(), detached],
        )
        .unwrap();
    let first = f.asset_id("a/first.png");
    let original = f.root.join("a/first.png");
    let bytes = fs::read(&original).unwrap();
    let params = f.params(&first.to_string());

    let error = dispatch_guarded(&mut f.ctx, "folder", &params).unwrap_err();
    assert!(error.to_string().contains("already catalogued"), "{error}");
    assert!(!f.ctx.media_operation_pending().unwrap());
    assert!(!reserved.exists());
    assert_eq!(fs::read(original).unwrap(), bytes);
    let asset = f.ctx.catalog().asset(detached).unwrap().unwrap();
    assert_eq!(Path::new(&asset.path), reserved);
    assert!(asset.missing);
    assert_eq!(asset.folder_id, None);
    assert_eq!(f.asset_id("a/first.png"), first);
}

#[cfg(unix)]
#[test]
fn folder_move_preserves_unassigned_original_through_parent_alias() {
    let mut f = Fixture::new("second.png");
    let alias = f._dir.path().join("alias");
    std::os::unix::fs::symlink(&f.root, &alias).unwrap();
    let detached = f.asset_id("b/second.png");
    let same_original = alias.join("a/first.png");
    f.ctx
        .catalog()
        .connection()
        .execute(
            "UPDATE asset SET path = ?1, name = 'first.png', folder_id = NULL WHERE id = ?2",
            rusqlite::params![same_original.to_str().unwrap(), detached],
        )
        .unwrap();
    let first = f.asset_id("a/first.png");
    let original = f.root.join("a/first.png");
    let bytes = fs::read(&original).unwrap();
    let params = f.params(&first.to_string());

    let error = dispatch_guarded(&mut f.ctx, "folder", &params).unwrap_err();
    assert!(error.to_string().contains("also catalogued"), "{error}");
    assert!(!f.ctx.media_operation_pending().unwrap());
    assert!(!f.root.join("target/first.png").exists());
    assert_eq!(fs::read(&same_original).unwrap(), bytes);
    let asset = f.ctx.catalog().asset(detached).unwrap().unwrap();
    assert_eq!(Path::new(&asset.path), same_original);
    assert_eq!(asset.folder_id, None);
    assert_eq!(f.asset_id("a/first.png"), first);
}

#[cfg(unix)]
#[test]
fn folder_rename_rejects_missing_descendant_through_parent_alias() {
    let mut f = Fixture::new("second.png");
    let alias = f._dir.path().join("alias");
    std::os::unix::fs::symlink(&f.root, &alias).unwrap();
    let asset = f.asset_id("b/second.png");
    f.ctx
        .catalog()
        .connection()
        .execute(
            "UPDATE asset SET path = ?1, folder_id = NULL WHERE id = ?2",
            rusqlite::params![alias.join("missing/first.png").to_str().unwrap(), asset],
        )
        .unwrap();
    let folder = f
        .ctx
        .catalog()
        .folder_by_source_path(f.source, "a")
        .unwrap()
        .unwrap()
        .id;
    let error = dispatch_guarded(
        &mut f.ctx,
        "folder",
        Params::new()
            .set("action", "rename")
            .set("id", folder.to_string())
            .set("name", "missing"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("destination already contains"));
    assert!(f.root.join("a/first.png").is_file());
    assert!(!f.root.join("missing").exists());
    assert!(!f.ctx.media_operation_pending().unwrap());
}

#[cfg(unix)]
#[test]
fn folder_rename_preserves_detached_original_in_aliased_subtree() {
    let mut f = Fixture::new("second.png");
    let alias = f._dir.path().join("alias");
    std::os::unix::fs::symlink(&f.root, &alias).unwrap();
    let detached = f.asset_id("b/second.png");
    let recorded = alias.join("a/second.png");
    let original = f.root.join("a/second.png");
    fs::rename(f.root.join("b/second.png"), &original).unwrap();
    let bytes = fs::read(&original).unwrap();
    f.ctx
        .catalog()
        .connection()
        .execute(
            "UPDATE asset SET path = ?1, folder_id = NULL WHERE id = ?2",
            rusqlite::params![recorded.to_str().unwrap(), detached],
        )
        .unwrap();
    let folder = f
        .ctx
        .catalog()
        .folder_by_source_path(f.source, "a")
        .unwrap()
        .unwrap();

    let error = dispatch_guarded(
        &mut f.ctx,
        "folder",
        Params::new()
            .set("action", "rename")
            .set("id", folder.id.to_string())
            .set("name", "renamed"),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("outside this folder tree"),
        "{error}"
    );
    assert!(!f.ctx.media_operation_pending().unwrap());
    assert!(!f.root.join("renamed").exists());
    assert!(f.root.join("a/first.png").is_file());
    assert_eq!(fs::read(&recorded).unwrap(), bytes);
    let asset = f.ctx.catalog().asset(detached).unwrap().unwrap();
    assert_eq!(Path::new(&asset.path), recorded);
    assert_eq!(asset.folder_id, None);
    assert_eq!(f.ctx.catalog().folder(folder.id).unwrap(), Some(folder));
}

#[cfg(unix)]
#[test]
fn folder_rename_refuses_unresolvable_catalogued_paths() {
    let mut f = Fixture::new("second.png");
    let loop_path = f._dir.path().join("loop");
    std::os::unix::fs::symlink(&loop_path, &loop_path).unwrap();
    let asset = f.asset_id("b/second.png");
    f.ctx
        .catalog()
        .connection()
        .execute(
            "UPDATE asset SET path = ?1, folder_id = NULL WHERE id = ?2",
            rusqlite::params![loop_path.join("first.png").to_str().unwrap(), asset],
        )
        .unwrap();
    let folder = f
        .ctx
        .catalog()
        .folder_by_source_path(f.source, "a")
        .unwrap()
        .unwrap()
        .id;
    assert!(dispatch_guarded(
        &mut f.ctx,
        "folder",
        Params::new()
            .set("action", "rename")
            .set("id", folder.to_string())
            .set("name", "missing"),
    )
    .is_err());
    assert!(f.root.join("a/first.png").is_file());
    assert!(!f.root.join("missing").exists());
}

#[test]
fn folder_selection_generation_rejects_replacement() {
    let mut f = Fixture::new("second.png");
    let folder = f
        .ctx
        .catalog()
        .folder_by_source_path(f.source, "a")
        .unwrap()
        .unwrap()
        .id;
    let generation = f.ctx.catalog().catalogue().unwrap().unwrap().generation;
    f.ctx.catalog().set_generation(generation + 1).unwrap();
    let error = dispatch_guarded(
        &mut f.ctx,
        "folder",
        Params::new()
            .set("action", "rename")
            .set("id", folder.to_string())
            .set("name", "renamed")
            .set("expected-generation", generation.to_string()),
    )
    .unwrap_err();
    assert!(error.to_string().contains("selected folder changed"));
    assert!(f.root.join("a/first.png").is_file());
    assert!(!f.root.join("renamed").exists());
}

#[test]
fn move_and_folder_rename_refuse_ambiguous_paths() {
    let mut f = Fixture::new("second.png");
    let id = f.asset_id("a/first.png");
    f.ctx
        .catalog()
        .connection()
        .execute("UPDATE asset SET path_raw=X'FF' WHERE id=?1", [id])
        .unwrap();
    let before = f.ctx.catalog().asset(id).unwrap();
    let params = f.params(&id.to_string());
    let result = dispatch_guarded(&mut f.ctx, "folder", &params);
    assert!(
        f.root.join("a/first.png").is_file(),
        "move returned {result:?}"
    );
    assert!(!f.root.join("target/first.png").exists());
    assert!(result.is_err());
    assert!(!f.ctx.media_operation_pending().unwrap());
    let folder = before.as_ref().unwrap().folder_id.unwrap();
    let err = dispatch_guarded(
        &mut f.ctx,
        "folder",
        Params::new()
            .set("action", "rename")
            .set("id", folder.to_string())
            .set("name", "renamed"),
    )
    .unwrap_err();
    assert!(err.to_string().contains("unambiguous"), "{err}");
    assert!(!f.ctx.media_operation_pending().unwrap());
    assert!(f.root.join("a/first.png").is_file());
    assert!(!f.root.join("renamed").exists());
    assert_eq!(f.ctx.catalog().asset(id).unwrap(), before);
}
