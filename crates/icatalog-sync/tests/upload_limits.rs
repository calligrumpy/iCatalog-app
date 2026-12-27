use icatalog_catalog::{CollectionState, MAX_SYNC_ROWS};
use icatalog_engine::Context;
use icatalog_sync::{
    delta::{Change, Value},
    server::apply_edits,
};

#[test]
fn upload_at_collection_limit_rolls_back_the_entire_batch() {
    let ctx = Context::open_in_memory().unwrap();
    let catalog = ctx.catalog();
    catalog.insert_catalogue("test", "2026-12-23").unwrap();
    catalog
        .connection()
        .execute(
            "WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n<?1)
         INSERT INTO collection(name,uid) SELECT 'name'||n, 'collection:'||n FROM numbers",
            [MAX_SYNC_ROWS],
        )
        .unwrap();
    let generation = catalog.generation().unwrap();
    let entry = |uid: &str, base_revision| Change {
        base_revision,
        value: Value::Collection(Box::new(CollectionState {
            uid: uid.into(),
            revision: 0,
            name: "Updated".into(),
            rules: None,
            members: vec![],
        })),
    };
    let reply = apply_edits(
        &ctx,
        "test",
        &[
            entry("collection:1", Some(0)),
            entry("collection:extra", None),
        ],
    );
    assert!(reply
        .unwrap_err()
        .to_string()
        .contains("100000 collections"));
    assert_eq!(catalog.generation().unwrap(), generation);
    assert_eq!(catalog.collection(1).unwrap().unwrap().name, "name1");
    assert!(catalog
        .collection_id_by_uid("collection:extra")
        .unwrap()
        .is_none());
}
