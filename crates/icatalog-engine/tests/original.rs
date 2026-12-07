use icatalog_engine::{dispatch_guarded, Context, Outcome, Params};

#[test]
fn original_requires_an_accessible_regular_file_and_ignores_stale_missing_flag() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("original image.jpg");
    std::fs::write(&file, b"synthetic").unwrap();
    let mut ctx = Context::open_in_memory().unwrap();
    dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
    ctx.catalog()
        .connection()
        .execute(
            "INSERT INTO asset(id,uid,name,path,missing) VALUES(1,'test','original',?1,1)",
            [file.to_str().unwrap()],
        )
        .unwrap();
    let mut params = Params::new();
    params.set("id", "1");
    assert_eq!(
        dispatch_guarded(&mut ctx, "original", &params).unwrap(),
        Outcome::Text(file.to_str().unwrap().into())
    );
    params.set("uid", "old-asset");
    assert!(dispatch_guarded(&mut ctx, "original", &params)
        .unwrap_err()
        .to_string()
        .contains("different asset"));
    params.set("uid", "test");
    std::fs::remove_file(&file).unwrap();
    assert!(dispatch_guarded(&mut ctx, "original", &params)
        .unwrap_err()
        .to_string()
        .contains("Cannot access original"));
    ctx.catalog()
        .connection()
        .execute(
            "UPDATE asset SET path=?1 WHERE id=1",
            [dir.path().to_str().unwrap()],
        )
        .unwrap();
    assert!(dispatch_guarded(&mut ctx, "original", &params).is_err());
    ctx.catalog()
        .connection()
        .execute("UPDATE asset SET path='relative.jpg' WHERE id=1", [])
        .unwrap();
    assert!(dispatch_guarded(&mut ctx, "original", &params).is_err());
    params.set("id", "999");
    assert!(dispatch_guarded(&mut ctx, "original", &params).is_err());
    params.set("id", "0");
    assert!(dispatch_guarded(&mut ctx, "original", &params).is_err());
}
