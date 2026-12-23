use icatalog_engine::{dispatch, Context, Params};

#[test]
fn read_only_context_does_not_migrate_or_write_catalogue_bytes() {
    let path =
        std::env::temp_dir().join(format!("icatalog-read-only-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut writable = Context::open(&path).unwrap();
    dispatch(&mut writable, "init", &Params::new()).unwrap();
    drop(writable);

    let before = std::fs::read(&path).unwrap();
    let readonly = Context::open_read_only(&path).unwrap();
    assert!(readonly.is_read_only());
    assert!(readonly.catalog().catalogue().unwrap().is_some());
    assert!(readonly
        .catalog()
        .connection()
        .execute("UPDATE catalogue SET generation=generation+1", [])
        .is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let _ = std::fs::remove_file(path);
}

#[test]
fn reopen_after_interrupted_write_with_sync_companion() {
    const CHILD: &str = "ICATALOG_REVIEW_SPILL_DIRECTORY";
    if let Some(dir) = std::env::var_os(CHILD) {
        let path = std::path::PathBuf::from(dir)
            .join("review")
            .join("spill.icatalog");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        let mut ctx = Context::open(&path).unwrap();
        icatalog_engine::dispatch(&mut ctx, "init", &Params::new()).unwrap();
        ctx.set_sync_required(true).unwrap();
        ctx.catalog().insert_collection("committed").unwrap();
        let state = rusqlite::Connection::open(ctx.sync_state_path().unwrap()).unwrap();
        for (connection, edit) in [
            (
                ctx.catalog().connection(),
                "UPDATE collection SET name='uncommitted'",
            ),
            (&state, "DELETE FROM state"),
        ] {
            connection
                .execute_batch("PRAGMA cache_size=5; BEGIN IMMEDIATE")
                .unwrap();
            connection.execute(edit, []).unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE spill(x); INSERT INTO spill VALUES(zeroblob(1000000));",
                )
                .unwrap();
        }
        // Bypass Connection::drop to simulate process loss during an open transaction.
        std::process::exit(0);
    }
    let dir = tempfile::tempdir().unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "reopen_after_interrupted_write_with_sync_companion",
        ])
        .env(CHILD, dir.path())
        .status()
        .unwrap();
    assert!(child.success());
    assert!(dir.path().join("review/spill.icatalog-journal").exists());
    let path = dir.path().join("review/spill.icatalog");
    assert!(Context::open_read_only(&path).is_err());
    assert!(dir
        .path()
        .join("review/spill.icatalog.sync-state.sqlite-journal")
        .exists());
    let reopened = Context::open_existing(&path).unwrap();
    assert!(!reopened.migrations_deferred());
    assert_eq!(
        reopened.catalog().collection(1).unwrap().unwrap().name,
        "committed"
    );
    assert!(reopened.sync_required().unwrap());
}
