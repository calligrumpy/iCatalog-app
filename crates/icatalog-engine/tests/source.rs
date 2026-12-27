#![cfg(test)]

use icatalog_engine::{dispatch, Context, EngineError, Outcome, Params};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

struct Fixture {
    _dir: tempfile::TempDir,
    ctx: Context,
    old: std::path::PathBuf,
    new: std::path::PathBuf,
    id: i64,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        std::fs::create_dir_all(old.join("nested")).unwrap();
        for (path, shade) in [("a.png", 20), ("nested/b.png", 50)] {
            image::RgbImage::from_pixel(8, 8, image::Rgb([shade, 3, 9]))
                .save(old.join(path))
                .unwrap();
        }
        let mut ctx = Context::open(dir.path().join("test.icatalog")).unwrap();
        dispatch(&mut ctx, "init", &Params::new()).unwrap();
        dispatch(
            &mut ctx,
            "import",
            Params::new().set("path", old.to_str().unwrap()),
        )
        .unwrap();
        let id = ctx.catalog().all_sources().unwrap()[0].id;
        std::fs::rename(&old, &new).unwrap();
        Self {
            _dir: dir,
            ctx,
            old,
            new,
            id,
        }
    }

    fn relink(&self) -> Params {
        let mut params = Params::new();
        params
            .set("action", "relink")
            .set("id", self.id.to_string())
            .set("path", self.new.to_str().unwrap());
        params
    }

    fn assert_original_paths(&self) {
        let catalogue = self.ctx.catalog();
        let source = catalogue.source(self.id).unwrap().unwrap();
        assert_eq!(source.last_mount_path.as_deref(), self.old.to_str());
        let assets = catalogue.source_assets_after(self.id, None).unwrap();
        assert_eq!(assets.len(), 2);
        assert!(assets
            .iter()
            .all(|asset| Path::new(&asset.path).starts_with(&self.old) && !asset.missing));
    }
}

fn field(report: &Outcome, key: &str) -> Option<String> {
    match report {
        Outcome::Table { rows, .. } => rows.iter().find_map(|row| {
            if row.first().is_some_and(|name| name == key) {
                row.get(1).cloned()
            } else {
                None
            }
        }),
        _ => None,
    }
}

#[test]
fn stale_relink_confirmation_rolls_back_even_with_the_same_counts() {
    let mut fixture = Fixture::new();
    let mut params = fixture.relink();
    let first = fixture.new.join("a.png");
    let second = fixture.new.join("nested/b.png");
    let saved = fixture.new.join("saved");
    let other = fixture.new.join("other");
    std::fs::rename(&first, &saved).unwrap();
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    assert_eq!(field(&preview, "verified").as_deref(), Some("1"));
    assert_eq!(field(&preview, "absent").as_deref(), Some("1"));
    params.set("confirm", field(&preview, "confirm").unwrap());
    std::fs::rename(&saved, &first).unwrap();
    std::fs::rename(&second, &other).unwrap();
    let before = fixture.ctx.catalog().catalogue().unwrap();
    let error = dispatch(&mut fixture.ctx, "source", &params).unwrap_err();
    assert!(error.to_string().contains("confirmation is stale"));
    assert_eq!(fixture.ctx.catalog().catalogue().unwrap(), before);
    fixture.assert_original_paths();
}

#[test]
fn relink_cancellation_after_first_write_leaves_the_old_source_intact() {
    let mut fixture = Fixture::new();
    let mut params = fixture.relink();
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    params.set("confirm", field(&preview, "confirm").unwrap());
    let cancel = Arc::new(AtomicBool::new(false));
    fixture.ctx.set_cancel_flag(Some(cancel.clone()));
    fixture
        .ctx
        .set_scan_progress_sink(Some(Arc::new(move |progress| {
            if progress.completed == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        })));
    let before = fixture.ctx.catalog().catalogue().unwrap();
    assert!(matches!(
        dispatch(&mut fixture.ctx, "source", &params),
        Err(EngineError::Cancelled)
    ));
    assert_eq!(fixture.ctx.catalog().catalogue().unwrap(), before);
    fixture.assert_original_paths();
}

#[test]
fn changed_file_blocks_relink_and_absent_library_has_no_token() {
    let mut fixture = Fixture::new();
    let params = fixture.relink();
    let changed = fixture.new.join("a.png");
    std::fs::write(&changed, b"different contents").unwrap();
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    assert!(field(&preview, "problem")
        .unwrap()
        .contains("does not match"));
    assert!(field(&preview, "confirm").is_none());
    std::fs::remove_file(changed).unwrap();
    std::fs::remove_file(fixture.new.join("nested/b.png")).unwrap();
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    assert!(field(&preview, "problem")
        .unwrap()
        .contains("at least one original"));
    assert!(field(&preview, "confirm").is_none());
    fixture.assert_original_paths();
}

#[cfg(unix)]
#[test]
fn relink_rejects_a_symlink_even_when_it_points_to_the_matching_bytes() {
    let mut fixture = Fixture::new();
    let params = fixture.relink();
    let moved = fixture._dir.path().join("outside.png");
    let link = fixture.new.join("a.png");
    std::fs::rename(&link, &moved).unwrap();
    std::os::unix::fs::symlink(moved, link).unwrap();
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    assert!(field(&preview, "problem")
        .unwrap()
        .contains("not a regular file"));
    assert!(field(&preview, "confirm").is_none());
    fixture.assert_original_paths();
}

#[test]
fn forget_token_cannot_switch_modes_or_survive_source_rename() {
    let mut fixture = Fixture::new();
    let mut params = Params::new();
    params
        .set("action", "forget")
        .set("id", fixture.id.to_string())
        .set("assets", "keep");
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    params
        .set("confirm", field(&preview, "confirm").unwrap())
        .set("assets", "remove");
    assert!(dispatch(&mut fixture.ctx, "source", &params).is_err());
    dispatch(
        &mut fixture.ctx,
        "source",
        Params::new()
            .set("action", "rename")
            .set("id", fixture.id.to_string())
            .set("name", "Renamed"),
    )
    .unwrap();
    params.set("assets", "keep");
    assert!(dispatch(&mut fixture.ctx, "source", &params).is_err());
    fixture.assert_original_paths();
}

#[cfg(unix)]
#[test]
fn relink_detects_an_unassigned_destination_through_a_root_alias() {
    let mut fixture = Fixture::new();
    let target = fixture._dir.path().join("existing");
    let alias = fixture._dir.path().join("alias");
    std::fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, &alias).unwrap();
    let existing = target.join("a.png");
    image::RgbImage::from_pixel(8, 8, image::Rgb([220, 3, 9]))
        .save(&existing)
        .unwrap();
    dispatch(
        &mut fixture.ctx,
        "import",
        Params::new().set("path", target.to_str().unwrap()),
    )
    .unwrap();
    let existing_id = fixture
        .ctx
        .catalog()
        .source_by_identity(target.to_str().unwrap())
        .unwrap()
        .unwrap()
        .id;
    fixture
        .ctx
        .catalog()
        .forget_source(existing_id, false)
        .unwrap();
    std::fs::copy(fixture.new.join("a.png"), existing).unwrap();

    let mut params = fixture.relink();
    params.set("path", alias.to_str().unwrap());
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    assert!(field(&preview, "problem")
        .unwrap()
        .contains("another asset uses"));
    assert!(field(&preview, "confirm").is_none());
    fixture.assert_original_paths();
}

#[test]
fn relink_rejects_case_alias_of_an_unassigned_original() {
    let mut fixture = Fixture::new();
    let target = fixture._dir.path().join("existing-case");
    std::fs::create_dir(&target).unwrap();
    let upper = target.join("A.png");
    image::RgbImage::from_pixel(8, 8, image::Rgb([220, 3, 9]))
        .save(&upper)
        .unwrap();
    if !target.join("a.png").exists() {
        return;
    }
    dispatch(
        &mut fixture.ctx,
        "import",
        Params::new().set("path", target.to_str().unwrap()),
    )
    .unwrap();
    let source = fixture
        .ctx
        .catalog()
        .source_by_identity(target.to_str().unwrap())
        .unwrap()
        .unwrap();
    fixture
        .ctx
        .catalog()
        .forget_source(source.id, false)
        .unwrap();
    std::fs::copy(fixture.new.join("a.png"), &upper).unwrap();
    let mut params = fixture.relink();
    params.set("path", target.to_str().unwrap());
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    assert!(field(&preview, "problem")
        .unwrap()
        .contains("another asset uses"));
    assert!(field(&preview, "confirm").is_none());
    fixture.assert_original_paths();
}

#[test]
fn relink_rejects_missing_case_alias_of_an_unassigned_original() {
    let mut fixture = Fixture::new();
    let target = fixture._dir.path().join("missing-case");
    std::fs::create_dir_all(target.join("nested")).unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([220, 3, 9]))
        .save(target.join("A.png"))
        .unwrap();
    dispatch(
        &mut fixture.ctx,
        "import",
        Params::new().set("path", target.to_str().unwrap()),
    )
    .unwrap();
    let source = fixture
        .ctx
        .catalog()
        .source_by_identity(target.to_str().unwrap())
        .unwrap()
        .unwrap();
    fixture
        .ctx
        .catalog()
        .forget_source(source.id, false)
        .unwrap();
    std::fs::remove_file(target.join("A.png")).unwrap();
    std::fs::copy(
        fixture.new.join("nested/b.png"),
        target.join("nested/b.png"),
    )
    .unwrap();
    let mut params = fixture.relink();
    params.set("path", target.to_str().unwrap());
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    assert!(field(&preview, "problem")
        .unwrap()
        .contains("another asset uses"));
    assert!(field(&preview, "confirm").is_none());
    fixture.assert_original_paths();
}

#[test]
fn relink_rejects_alias_under_missing_parent() {
    let mut fixture = Fixture::new();
    let target = fixture._dir.path().join("missing-parent");
    std::fs::create_dir_all(target.join("nested")).unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([220, 3, 9]))
        .save(target.join("nested/B.png"))
        .unwrap();
    dispatch(
        &mut fixture.ctx,
        "import",
        Params::new().set("path", target.to_str().unwrap()),
    )
    .unwrap();
    let source = fixture
        .ctx
        .catalog()
        .source_by_identity(target.to_str().unwrap())
        .unwrap()
        .unwrap();
    fixture
        .ctx
        .catalog()
        .forget_source(source.id, false)
        .unwrap();
    std::fs::remove_dir_all(target.join("nested")).unwrap();
    std::fs::copy(fixture.new.join("a.png"), target.join("a.png")).unwrap();
    let mut params = fixture.relink();
    params.set("path", target.to_str().unwrap());
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    assert!(field(&preview, "problem")
        .unwrap()
        .contains("another asset uses"));
    assert!(field(&preview, "confirm").is_none());
}

#[test]
fn relink_rejects_case_equivalent_missing_destinations_in_one_source() {
    let mut fixture = Fixture::new();
    let duplicate = fixture.old.join("A.png");
    fixture
        .ctx
        .catalog()
        .connection()
        .execute(
            "INSERT INTO asset (uid, folder_id, path, name)
         SELECT 'synthetic-duplicate', folder_id, ?1, 'A.png'
         FROM asset WHERE path = ?2",
            rusqlite::params![
                duplicate.to_str().unwrap(),
                fixture.old.join("a.png").to_str().unwrap()
            ],
        )
        .unwrap();
    std::fs::remove_file(fixture.new.join("a.png")).unwrap();
    let params = fixture.relink();
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    assert!(field(&preview, "problem")
        .unwrap()
        .contains("multiple assets"));
    assert!(field(&preview, "confirm").is_none());
    let assets = fixture
        .ctx
        .catalog()
        .source_assets_after(fixture.id, None)
        .unwrap();
    assert_eq!(assets.len(), 3);
    assert!(assets
        .iter()
        .all(|asset| Path::new(&asset.path).starts_with(&fixture.old)));
}

#[test]
fn relink_allows_distinct_existing_paths_on_case_sensitive_filesystems() {
    let mut fixture = Fixture::new();
    let other = fixture._dir.path().join("New");
    if other.exists() {
        return;
    }
    std::fs::create_dir(&other).unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([222, 3, 9]))
        .save(other.join("a.png"))
        .unwrap();
    dispatch(
        &mut fixture.ctx,
        "import",
        Params::new().set("path", other.to_str().unwrap()),
    )
    .unwrap();
    let other_source = fixture
        .ctx
        .catalog()
        .source_by_identity(other.to_str().unwrap())
        .unwrap()
        .unwrap();
    fixture
        .ctx
        .catalog()
        .forget_source(other_source.id, false)
        .unwrap();
    let params = fixture.relink();
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    assert!(field(&preview, "problem").is_none());
    assert!(field(&preview, "confirm").is_some());
}

#[cfg(unix)]
#[test]
fn relink_rejects_alias_parent_changed_during_verification() {
    use std::os::unix::fs::symlink;
    let mut fixture = Fixture::new();
    let alias = fixture._dir.path().join("late-alias");
    let recorded = alias.join("a.png");
    fixture
        .ctx
        .catalog()
        .connection()
        .execute(
            "INSERT INTO asset (uid, path, name) VALUES ('late-alias', ?1, 'a.png')",
            [recorded.to_str().unwrap()],
        )
        .unwrap();
    let created = Arc::new(AtomicBool::new(false));
    let flag = created.clone();
    let target = fixture.new.clone();
    fixture
        .ctx
        .set_scan_progress_sink(Some(Arc::new(move |progress| {
            if progress.completed == 1 && !flag.swap(true, Ordering::Relaxed) {
                symlink(&target, &alias).unwrap();
            }
        })));
    let params = fixture.relink();
    let error = dispatch(&mut fixture.ctx, "source", &params).unwrap_err();
    assert!(error
        .to_string()
        .contains("path changed during verification"));
    fixture.assert_original_paths();
}

#[cfg(unix)]
#[test]
fn relink_refuses_an_unresolvable_alias_without_replacing_source() {
    use std::os::unix::fs::symlink;
    let mut fixture = Fixture::new();
    let loop_path = fixture._dir.path().join("loop");
    symlink(&loop_path, &loop_path).unwrap();
    let original = loop_path.join("a.png");
    fixture
        .ctx
        .catalog()
        .connection()
        .execute(
            "INSERT INTO asset (uid, path, name) VALUES ('loop-alias', ?1, 'a.png')",
            [original.to_str().unwrap()],
        )
        .unwrap();
    let params = fixture.relink();
    let error = dispatch(&mut fixture.ctx, "source", &params).unwrap_err();
    assert!(!error.to_string().is_empty());
    fixture.assert_original_paths();
    assert!(std::fs::symlink_metadata(loop_path)
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn relink_normalizes_a_trailing_separator_so_import_reuses_the_source() {
    let mut fixture = Fixture::new();
    let mut params = fixture.relink();
    params.set(
        "path",
        format!(
            "{}{sep}",
            fixture.new.display(),
            sep = std::path::MAIN_SEPARATOR
        ),
    );
    let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
    params.set("confirm", field(&preview, "confirm").unwrap());
    dispatch(&mut fixture.ctx, "source", &params).unwrap();
    dispatch(
        &mut fixture.ctx,
        "import",
        Params::new().set("path", fixture.new.to_str().unwrap()),
    )
    .unwrap();
    assert_eq!(fixture.ctx.catalog().all_sources().unwrap().len(), 1);
    assert_eq!(fixture.ctx.catalog().stats().unwrap().assets, 2);
}

#[test]
fn confirmations_recheck_asset_identity_even_when_the_generation_matches() {
    let mut fixture = Fixture::new();
    let mut forget = Params::new();
    forget
        .set("action", "forget")
        .set("id", fixture.id.to_string())
        .set("assets", "remove");
    for mut params in [fixture.relink(), forget] {
        let preview = dispatch(&mut fixture.ctx, "source", &params).unwrap();
        params.set("confirm", field(&preview, "confirm").unwrap());
        let cat = fixture.ctx.catalog();
        let generation = cat.generation().unwrap().unwrap();
        cat.connection()
            .execute("UPDATE asset SET uid=uid || '-other' WHERE id=1", [])
            .unwrap();
        cat.set_generation(generation).unwrap();
        let error = dispatch(&mut fixture.ctx, "source", &params).unwrap_err();
        assert!(error.to_string().contains("confirmation is stale"));
        fixture.assert_original_paths();
    }
}
