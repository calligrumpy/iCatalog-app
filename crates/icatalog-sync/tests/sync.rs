//! Real HTTP v2 replication and recovery checks, with synthetic catalogues only.
#![cfg(test)]
use icatalog_engine::{
    Context, Outcome, Params, SyncChoice, SyncOutcome, SyncResolveResult, SyncValue,
};
use icatalog_sync::{
    client::{self, SyncAction},
    transport::{HttpResponse, Transport, UreqTransport},
};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::thread;

fn temp_dir(suffix: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("icat-v2-{suffix}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}
fn make_catalogue(dir: &Path, name: &str, id: &str, generation: i64) -> PathBuf {
    let path = dir.join(name);
    let mut c = Context::open(&path).unwrap();
    let mut p = Params::new();
    p.set("id", id);
    icatalog_engine::dispatch(&mut c, "init", &p).unwrap();
    c.catalog().set_generation(generation).unwrap();
    path
}
fn encode_recovery_path(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut bytes = vec![b'u'];
        bytes.extend_from_slice(path.as_os_str().as_bytes());
        bytes
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let mut bytes = vec![b'w'];
        for word in path.as_os_str().encode_wide() {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes
    }
}
fn command(c: &mut Context, id: &str, args: &[(&str, &str)]) {
    let mut p = Params::new();
    for (k, v) in args {
        p.set(*k, *v);
    }
    icatalog_engine::dispatch(c, id, &p).unwrap();
}
fn start_server(path: PathBuf) -> u16 {
    let s = icatalog_sync::server::bind("127.0.0.1:0").unwrap();
    let port = s.server_addr().to_ip().unwrap().port();
    // Finish opening before returning: a concurrent Windows CopyFile can
    // temporarily deny write sharing and make SQLite fall back to read-only.
    let mut c = Context::open(path).unwrap();
    assert!(!c
        .catalog()
        .connection()
        .is_readonly(rusqlite::DatabaseName::Main)
        .unwrap());
    thread::spawn(move || {
        let _ = icatalog_sync::server::serve_loop(s, &mut c);
    });
    port
}
fn seed(dir: &Path) -> (PathBuf, String) {
    let p = make_catalogue(dir, "server.sqlite", "test", 0);
    let c = Context::open(&p).unwrap();
    c.catalog().connection().execute_batch("INSERT INTO asset(id,uid,name,path,format) VALUES (1,'one','One.jpg','/synthetic/One.jpg','JPEG'),(2,'two','Two.jpg','/synthetic/Two.jpg','JPEG'); INSERT INTO collection(id,name) VALUES(1,'Manual'),(2,'Smart');").unwrap();
    c.catalog()
        .set_smart_rules(
            2,
            &icatalog_catalog::SmartRules {
                min_rating: Some(4),
                ..Default::default()
            },
        )
        .unwrap();
    drop(c);
    let url = format!("http://127.0.0.1:{}", start_server(p.clone()));
    (p, url)
}
fn copy_live_server(server: &Path, destination: &Path) {
    // Seed a manual copy using a shared-read handle. Windows CopyFile imposes
    // different sharing restrictions while the live server holds its handle.
    let mut source = std::fs::File::open(server).unwrap();
    let mut destination = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .unwrap();
    std::io::copy(&mut source, &mut destination).unwrap();
    destination.sync_all().unwrap();
}
fn replica(server: &Path, name: &str, url: &str) -> Context {
    let p = server.with_file_name(name);
    copy_live_server(server, &p);
    let mut c = Context::open(p).unwrap();
    let r = client::sync_once(&mut c, &UreqTransport::new(), url).unwrap();
    assert!(matches!(r.action, SyncAction::Pulled { .. }));
    assert!(r.backup.is_some());
    c
}
fn sync(c: &mut Context, url: &str) -> icatalog_sync::client::SyncReport {
    client::sync_once(c, &UreqTransport::new(), url).unwrap()
}

#[test]
fn collection_deletion_retry_requires_matching_tombstone_and_never_reuses_uid() {
    use icatalog_sync::delta::{Change, Value};
    let dir = temp_dir("deletion-tombstone");
    let path = make_catalogue(&dir, "server.sqlite", "test", 0);
    let server = Context::open(&path).unwrap();
    server
        .catalog()
        .connection()
        .execute("INSERT INTO collection(name) VALUES('Manual')", [])
        .unwrap();
    let state = server.catalog().collection_states().unwrap().remove(0);
    let deletion = Change {
        base_revision: Some(state.revision),
        value: Value::CollectionDeletion {
            uid: state.uid.clone(),
            revision: state.revision,
        },
    };
    let generation =
        icatalog_sync::server::apply_edits(&server, "test", std::slice::from_ref(&deletion))
            .unwrap()
            .0;
    assert!(server
        .catalog()
        .collection_id_by_uid(&state.uid)
        .unwrap()
        .is_none());
    assert_eq!(
        server
            .catalog()
            .collection_tombstone_revision(&state.uid)
            .unwrap(),
        Some(state.revision)
    );
    let retry =
        icatalog_sync::server::apply_edits(&server, "test", std::slice::from_ref(&deletion))
            .unwrap();
    assert_eq!(retry, (generation, Vec::new()));
    let mut wrong = deletion.clone();
    wrong.base_revision = Some(state.revision + 1);
    assert_eq!(
        icatalog_sync::server::apply_edits(&server, "test", &[wrong])
            .unwrap()
            .1,
        vec![deletion.key()]
    );
    assert!(server.catalog().apply_collection_state(&state).is_err());
    assert!(server
        .catalog()
        .collection_id_by_uid(&state.uid)
        .unwrap()
        .is_none());
    // Even if a damaged database bypasses the UID-reuse triggers, a stale
    // deletion retry must not remove the new row with the same revision.
    server
        .catalog()
        .connection()
        .execute_batch(
            "DROP TRIGGER collection_uid_no_reuse; DROP TRIGGER collection_uid_update_no_reuse;",
        )
        .unwrap();
    server
        .catalog()
        .connection()
        .execute(
            "INSERT INTO collection(name,uid) VALUES('Recreated',?1)",
            [&state.uid],
        )
        .unwrap();
    let recreated_id = server.catalog().collection_id_by_uid(&state.uid).unwrap();
    let (_, conflicts) = icatalog_sync::server::apply_edits(&server, "test", &[deletion]).unwrap();
    assert_eq!(conflicts, vec![format!("collection:{}", state.uid)]);
    assert_eq!(
        server.catalog().collection_id_by_uid(&state.uid).unwrap(),
        recreated_id
    );
}

#[test]
fn tombstoned_collection_recreation_conflicts_without_rolling_back_other_edits() {
    use icatalog_sync::delta::{Change, Value};
    let dir = temp_dir("deletion-recreate-batch");
    let path = make_catalogue(&dir, "server.sqlite", "test", 0);
    let server = Context::open(&path).unwrap();
    server.catalog().connection().execute_batch("INSERT INTO collection(name) VALUES('Manual'); INSERT INTO asset(uid,name,path) VALUES('one','One','/synthetic/one');").unwrap();
    let collection = server.catalog().collection_states().unwrap().remove(0);
    let deletion = Change {
        base_revision: Some(collection.revision),
        value: Value::CollectionDeletion {
            uid: collection.uid.clone(),
            revision: collection.revision,
        },
    };
    icatalog_sync::server::apply_edits(&server, "test", &[deletion]).unwrap();
    let annotation = server.catalog().annotation_states().unwrap().remove(0);
    let mut edited = annotation.clone();
    edited.rating = 5;
    let create = Change {
        base_revision: None,
        value: Value::Collection(Box::new(collection.clone())),
    };
    let update = Change {
        base_revision: Some(annotation.revision),
        value: Value::Annotation(edited),
    };
    let (_, conflicts) =
        icatalog_sync::server::apply_edits(&server, "test", &[create, update]).unwrap();
    assert_eq!(conflicts, vec![format!("collection:{}", collection.uid)]);
    assert_eq!(server.catalog().annotation(1).unwrap().unwrap().rating, 5);
    assert!(server
        .catalog()
        .collection_id_by_uid(&collection.uid)
        .unwrap()
        .is_none());
}

#[test]
fn replica_deletes_manual_and_smart_collections_with_lost_reply_retry() {
    let dir = temp_dir("deletion-retry");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "deleting.sqlite", &url);
    let mut b = replica(&server, "observing.sqlite", &url);
    command(&mut a, "collection", &[("action", "delete"), ("id", "1")]);
    command(&mut a, "collection", &[("action", "delete"), ("id", "2")]);
    let transport = LostReply {
        lost: Cell::new(false),
    };
    assert!(client::sync_once(&mut a, &transport, &url).is_err());
    let committed = generation(&server);
    assert!(Context::open(&server)
        .unwrap()
        .catalog()
        .all_collections()
        .unwrap()
        .is_empty());
    let report = client::sync_once(&mut a, &transport, &url).unwrap();
    assert!(report.conflicts.is_empty());
    assert_eq!(generation(&server), committed);
    assert!(a.catalog().all_collections().unwrap().is_empty());
    assert_eq!(sync(&mut a, &url).action, SyncAction::UpToDate);
    assert!(sync(&mut b, &url).conflicts.is_empty());
    assert!(b.catalog().all_collections().unwrap().is_empty());
}

#[test]
fn replica_conversions_preserve_uid_and_frozen_members_after_a_lost_reply() {
    let dir = temp_dir("convert-retry");
    let (server, url) = seed(&dir);
    let mut nas = Context::open_existing(&server).unwrap();
    command(&mut nas, "edit", &[("id", "1"), ("rating", "5")]);
    nas.catalog().add_to_collection(1, 1).unwrap();
    let mut local = replica(&server, "converting.sqlite", &url);
    let mut other = replica(&server, "observer.sqlite", &url);
    let before = local.catalog().all_collections().unwrap();
    let rules =
        r#"{"any":[{"field":"min-rating","value":4},{"field":"keyword","value":"painting"}]}"#;
    command(
        &mut local,
        "collection",
        &[
            ("action", "convert-smart"),
            ("id", "1"),
            ("rules-json", rules),
        ],
    );
    command(
        &mut local,
        "collection",
        &[("action", "convert-manual"), ("id", "2")],
    );
    // Rule matches now differ on the server. The frozen list still names
    // the actual assets selected at conversion on the replica.
    command(&mut nas, "edit", &[("id", "1"), ("rating", "1")]);
    command(&mut nas, "edit", &[("id", "2"), ("rating", "5")]);
    let lost = LostReply {
        lost: Cell::new(false),
    };
    assert!(client::sync_once(&mut local, &lost, &url).is_err());
    let committed = generation(&server);
    assert!(sync(&mut local, &url).conflicts.is_empty());
    assert_eq!(generation(&server), committed);
    assert!(sync(&mut other, &url).conflicts.is_empty());
    for ctx in [&local, &other, &nas] {
        for original in &before {
            let current = ctx.catalog().collection(original.id).unwrap().unwrap();
            assert_eq!(original.uid, current.uid);
            assert_eq!(original.name, current.name);
            assert!(current.revision > original.revision);
            assert_eq!(current.rules.is_some(), original.id == 1);
        }
        assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![2]);
        assert_eq!(ctx.catalog().collection_assets(2).unwrap(), vec![1]);
    }
    assert_eq!(sync(&mut local, &url).action, SyncAction::UpToDate);
}

#[test]
fn type_choice_replaces_the_complete_definition_but_keeps_the_reviewed_name() {
    let dir = temp_dir("convert-conflict");
    let (server, url) = seed(&dir);
    let mut nas = Context::open_existing(&server).unwrap();
    command(&mut nas, "edit", &[("id", "1"), ("rating", "5")]);
    let mut local = replica(&server, "draft.sqlite", &url);
    command(
        &mut local,
        "collection",
        &[
            ("action", "convert-smart"),
            ("id", "1"),
            ("keyword", "local"),
        ],
    );
    command(
        &mut local,
        "collection",
        &[("action", "convert-manual"), ("id", "2")],
    );
    for id in ["1", "2"] {
        let name = format!("Renamed {id}");
        command(
            &mut nas,
            "collection",
            &[("action", "rename"), ("id", id), ("name", &name)],
        );
    }
    nas.catalog().add_to_collection(1, 2).unwrap();
    let draft = local.catalog().collection_states().unwrap();
    let report = sync(&mut local, &url);
    assert_eq!(report.conflicts.len(), 2);
    let backup = Context::open_read_only(report.backup.unwrap()).unwrap();
    assert_eq!(backup.catalog().collection_states().unwrap(), draft);
    let listed = resolve(&mut local, &[("action", "list")]).unwrap();
    for item in &listed.conflicts {
        assert_eq!(item.fields.len(), 2);
        let field = item.fields.iter().find(|f| f.field == "type").unwrap();
        let (manual, smart) = if item.display_name == "Manual" {
            (&field.server, &field.local)
        } else {
            (&field.local, &field.server)
        };
        assert!(
            matches!(manual,SyncValue::Text(text) if text.contains("Manual") && (text.contains("one") || text.contains("two")))
        );
        assert!(matches!(smart,SyncValue::Rules(r) if r.summary.contains("Smart")));
        let (action, id) = if item.display_name == "Manual" {
            ("convert-smart", "1")
        } else {
            ("convert-manual", "2")
        };
        let mut params = Params::new();
        params.set("action", action).set("id", id);
        if id == "1" {
            params.set("min-rating", "2");
        }
        let error =
            icatalog_engine::dispatch_guarded(&mut local, "collection", &params).unwrap_err();
        assert!(
            error.to_string().contains("finish sync recovery"),
            "{error}"
        );
    }
    // Legacy type and membership decisions did not cover the complete
    // definition. A new review must leave them unselected.
    let journal = rusqlite::Connection::open(local.sync_state_path().unwrap()).unwrap();
    journal
        .execute_batch(
            "INSERT INTO sync_choice SELECT key,'type','server' FROM sync_conflict;
         INSERT INTO sync_choice SELECT key,'members','local' FROM sync_conflict;",
        )
        .unwrap();
    drop(journal);
    let listed = resolve(&mut local, &[("action", "list")]).unwrap();
    for item in &listed.conflicts {
        assert!(item.fields.iter().all(|f| f.choice.is_none()));
        sync_command(
            &mut local,
            "sync-resolve",
            &[
                ("action", "choose"),
                ("key", &item.key),
                ("field", "name"),
                ("choice", "server"),
            ],
        );
    }
    let current = resolve(&mut local, &[("action", "list")]).unwrap();
    let session = current.session_id.unwrap();
    assert!(!current.all_choices_made);
    assert!(resolve(
        &mut local,
        &[("action", "apply"), ("session-id", &session), ("url", &url)]
    )
    .is_err());
    for (field, choice) in [("members", "local"), ("type", "combined")] {
        assert!(resolve(
            &mut local,
            &[
                ("action", "choose"),
                ("session-id", &session),
                ("key", &listed.conflicts[0].key),
                ("field", field),
                ("choice", choice)
            ]
        )
        .is_err());
    }
    for item in &listed.conflicts {
        sync_command(
            &mut local,
            "sync-resolve",
            &[
                ("action", "choose"),
                ("key", &item.key),
                ("field", "type"),
                ("choice", "local"),
            ],
        );
    }
    let path = local.path().to_owned();
    drop(local);
    let mut local = Context::open_existing(path).unwrap();
    let reviewed = resolve(&mut local, &[("action", "list")]).unwrap();
    assert!(reviewed.all_choices_made);
    assert!(resolve(
        &mut local,
        &[("action", "apply"), ("session-id", &session), ("url", &url)]
    )
    .is_err());
    let saved = reviewed.session_id.unwrap();
    assert!(
        resolve(
            &mut local,
            &[("action", "apply"), ("session-id", &saved), ("url", &url)]
        )
        .unwrap()
        .applied
    );
    for ctx in [&local, &nas] {
        for original in &draft {
            let id = ctx
                .catalog()
                .collection_id_by_uid(&original.uid)
                .unwrap()
                .unwrap();
            let current = ctx.catalog().collection(id).unwrap().unwrap();
            assert_eq!(current.name, format!("Renamed {id}"));
            assert_eq!(current.rules, original.rules);
        }
        assert_eq!(ctx.catalog().collection_assets(2).unwrap(), vec![1]);
    }
}

#[test]
fn a_later_legacy_choice_requires_reviewing_the_whole_definition_again() {
    let dir = temp_dir("convert-interleaved");
    let (server, url) = seed(&dir);
    let nas = Context::open_existing(&server).unwrap();
    let mut local = replica(&server, "review.sqlite", &url);
    command(
        &mut local,
        "collection",
        &[
            ("action", "convert-smart"),
            ("id", "1"),
            ("min-rating", "3"),
        ],
    );
    nas.catalog().add_to_collection(1, 2).unwrap();
    let report = sync(&mut local, &url);
    let key = &report.conflicts[0];
    let choose = |ctx: &mut Context, session: &str| {
        resolve(
            ctx,
            &[
                ("action", "choose"),
                ("session-id", session),
                ("key", key),
                ("field", "type"),
                ("choice", "local"),
            ],
        )
        .unwrap()
    };
    let initial = resolve(&mut local, &[("action", "list")]).unwrap();
    let mut saved = choose(&mut local, initial.session_id.as_deref().unwrap());
    let state = local.sync_state_path().unwrap();
    for legacy in ["type", "members"] {
        // Simulate the old resolver writing to the same companion.
        rusqlite::Connection::open(&state)
            .unwrap()
            .execute(
                "INSERT INTO sync_choice(key,field,choice) VALUES(?1,?2,'server')",
                [key.as_str(), legacy],
            )
            .unwrap();
        let current = resolve(&mut local, &[("action", "list")]).unwrap();
        assert_ne!(current.session_id, saved.session_id);
        assert!(!current.all_choices_made);
        assert_eq!(current.conflicts[0].fields[0].choice, None);
        let session = current.session_id.unwrap();
        let error = resolve(
            &mut local,
            &[("action", "apply"), ("session-id", &session), ("url", &url)],
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("choose a value for type"),
            "{error}"
        );
        for ctx in [&local, &nas] {
            assert!(ctx.catalog().smart_rules(1).unwrap().is_none());
            assert_eq!(ctx.catalog().collection_assets(1).unwrap(), vec![2]);
        }
        // Reselect the same value. Removing the legacy row is a durable change.
        saved = choose(&mut local, &session);
        assert!(saved.all_choices_made);
        assert_ne!(saved.session_id.as_deref(), Some(session.as_str()));
        let reloaded = resolve(&mut local, &[("action", "list")]).unwrap();
        assert_eq!(reloaded.session_id, saved.session_id);
        assert_eq!(
            reloaded.conflicts[0].fields[0].choice,
            Some(SyncChoice::Local)
        );
    }
    assert!(
        resolve(
            &mut local,
            &[
                ("action", "apply"),
                ("session-id", saved.session_id.as_deref().unwrap()),
                ("url", &url)
            ]
        )
        .unwrap()
        .applied
    );
    assert!(nas.catalog().smart_rules(1).unwrap().is_some());
}

#[test]
fn conversion_with_a_missing_member_can_keep_the_server_definition() {
    let dir = temp_dir("convert-missing-member");
    let (server, url) = seed(&dir);
    let mut nas = Context::open_existing(&server).unwrap();
    command(&mut nas, "edit", &[("id", "1"), ("rating", "5")]);
    let mut local = replica(&server, "manual.sqlite", &url);
    command(
        &mut local,
        "collection",
        &[("action", "convert-manual"), ("id", "2")],
    );
    nas.catalog().delete_asset(1).unwrap();
    let before = generation(&server);
    let report = sync(&mut local, &url);
    let key = &report.conflicts[0];
    let mut session = resolve(&mut local, &[("action", "list")])
        .unwrap()
        .session_id
        .unwrap();
    for choice in ["local", "server"] {
        session = resolve(
            &mut local,
            &[
                ("action", "choose"),
                ("session-id", &session),
                ("key", key),
                ("field", "type"),
                ("choice", choice),
            ],
        )
        .unwrap()
        .session_id
        .unwrap();
        let result = resolve(
            &mut local,
            &[("action", "apply"), ("session-id", &session), ("url", &url)],
        );
        if choice == "local" {
            assert!(result.unwrap_err().to_string().contains("server type"));
        } else {
            assert!(result.unwrap().applied);
        }
        assert!(local.catalog().smart_rules(2).unwrap().is_some());
        assert_eq!(generation(&server), before);
    }
    let backup = Context::open_read_only(report.backup.unwrap()).unwrap();
    assert!(backup.catalog().smart_rules(2).unwrap().is_none());
    assert_eq!(backup.catalog().collection_assets(2).unwrap(), vec![1]);
}

#[test]
fn concurrent_collection_edit_and_deletion_offer_durable_existence_choice() {
    let dir = temp_dir("deletion-conflict");
    let (server, url) = seed(&dir);
    {
        let mut server_ctx = Context::open(&server).unwrap();
        command(
            &mut server_ctx,
            "collection",
            &[("action", "add"), ("id", "1"), ("asset", "1")],
        );
    }
    for (choice, suffix) in [("server", "keep"), ("local", "delete")] {
        let server_name = format!("Server edited {suffix}");
        let mut editor = replica(&server, &format!("editor-{suffix}.sqlite"), &url);
        let mut deleting = replica(&server, &format!("deleting-{suffix}.sqlite"), &url);
        command(
            &mut editor,
            "collection",
            &[("action", "rename"), ("id", "1"), ("name", &server_name)],
        );
        assert!(sync(&mut editor, &url).conflicts.is_empty());
        command(
            &mut deleting,
            "collection",
            &[("action", "delete"), ("id", "1")],
        );
        let report = sync(&mut deleting, &url);
        assert_eq!(report.conflicts.len(), 1);
        assert!(Context::open(report.backup.unwrap())
            .unwrap()
            .catalog()
            .collection(1)
            .unwrap()
            .is_none());
        let result = sync_command(&mut deleting, "sync-resolve", &[("action", "list")]);
        let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(result)) = result
        else {
            panic!("expected conflict")
        };
        let conflict = result.conflicts.first().unwrap();
        assert_eq!(conflict.display_name, server_name);
        assert_eq!(conflict.fields.len(), 1);
        assert_eq!(conflict.fields[0].field, "existence");
        assert!(conflict
            .shared
            .iter()
            .any(|field| field.field == "member_count"
                && field.value == icatalog_engine::SyncValue::Integer(1)));
        assert!(conflict.shared.iter().any(|field| field.field == "members"
            && field.value == icatalog_engine::SyncValue::Set(vec!["one".into()])));
        sync_command(
            &mut deleting,
            "sync-resolve",
            &[
                ("action", "choose"),
                ("key", &conflict.key),
                ("field", "existence"),
                ("choice", choice),
            ],
        );
        sync_command(
            &mut deleting,
            "sync-resolve",
            &[("action", "apply"), ("url", &url)],
        );
        let kept = Context::open(&server)
            .unwrap()
            .catalog()
            .collection(1)
            .unwrap()
            .is_some();
        assert_eq!(kept, choice == "server");
        assert_eq!(deleting.catalog().collection(1).unwrap().is_some(), kept);
        assert_eq!(sync(&mut deleting, &url).action, SyncAction::UpToDate);
        if choice == "local" {
            break;
        }
    }
}

#[test]
fn rejected_offline_collection_requires_a_verified_draft_and_explicit_acceptance() {
    let dir = temp_dir("offline-missing-member");
    let (server, url) = seed(&dir);
    let nas = Context::open_existing(&server).unwrap();
    let mut local = replica(&server, "offline.sqlite", &url);
    command(
        &mut local,
        "collection",
        &[("action", "create"), ("name", "Trip")],
    );
    for asset in ["1", "2"] {
        command(
            &mut local,
            "collection",
            &[("action", "add"), ("id", "3"), ("asset", asset)],
        );
    }
    let draft = local
        .catalog()
        .collection_states()
        .unwrap()
        .into_iter()
        .find(|c| c.name == "Trip")
        .unwrap();
    let key = format!("collection:{}", draft.uid);
    let path = local.path().to_owned();
    let original = std::fs::read(&path).unwrap();
    nas.catalog().delete_asset(1).unwrap();
    let before = generation(&server);
    let report = sync(&mut local, &url);
    assert_eq!(report.conflicts, [key.as_str()]);
    let backup = report.backup.unwrap();
    assert_eq!(std::fs::read(&backup).unwrap(), original);
    drop(local);

    let mut local = Context::open_existing(&path).unwrap();
    assert!(local.sync_required().unwrap());
    let list = resolve(&mut local, &[("action", "list")]).unwrap();
    let item = &list.conflicts[0];
    assert_eq!(item.key, key);
    assert_eq!(item.display_name, "Trip");
    assert_eq!(item.fields.len(), 1);
    assert_eq!(item.fields[0].field, "existence");
    assert_eq!(item.fields[0].server, SyncValue::Text("absent".into()));
    assert!(item
        .absent_server_draft
        .as_ref()
        .unwrap()
        .iter()
        .any(|field| field.field == "members"
            && field.value == SyncValue::Set(draft.members.clone())));
    let session = list.session_id.unwrap();
    let choose = |choice| {
        [
            ("action", "choose"),
            ("session-id", &session),
            ("key", &key),
            ("field", "existence"),
            ("choice", choice),
        ]
    };
    let apply = |id| [("action", "apply"), ("session-id", id), ("url", &url)];
    assert!(resolve(&mut local, &apply(&session)).is_err());
    for choice in ["local", "combined"] {
        assert!(resolve(&mut local, &choose(choice)).is_err());
    }
    let chosen = resolve(&mut local, &choose("server")).unwrap();
    assert!(chosen.all_choices_made);
    assert!(resolve(&mut local, &apply(&session)).is_err());
    let args = apply(chosen.session_id.as_deref().unwrap());

    // Same catalogue and UID, wrong contents. Losing just one member must
    // prevent Apply from clearing the journal.
    Context::open_existing(&backup)
        .unwrap()
        .catalog()
        .remove_from_collection(3, 2)
        .unwrap();
    let error = resolve(&mut local, &args).unwrap_err();
    assert!(error.to_string().contains("saved draft"), "{error}");
    assert!(local.sync_required().unwrap());
    std::fs::write(&backup, &original).unwrap();

    // Another writer introduced this exact UID after review. The baseline
    // still matches, so the check against the active catalogue matters.
    local
        .catalog()
        .connection()
        .execute(
            "INSERT INTO collection(name,uid) VALUES('Unexpected',?1)",
            [&draft.uid],
        )
        .unwrap();
    assert!(resolve(&mut local, &args).is_err());
    assert_eq!(
        local.catalog().collection(3).unwrap().unwrap().name,
        "Unexpected"
    );
    assert!(nas
        .catalog()
        .collection_id_by_uid(&draft.uid)
        .unwrap()
        .is_none());
    local.catalog().delete_collection(3).unwrap();
    let applied = resolve(&mut local, &args).unwrap();
    assert!(applied.applied);
    assert_eq!(applied.recovery_backup, Some(backup.clone()));
    assert_eq!(std::fs::read(backup).unwrap(), original);
    assert_eq!(generation(&server), before);
    assert!(!local.sync_required().unwrap());
    assert_eq!(sync(&mut local, &url).action, SyncAction::UpToDate);
}

#[test]
fn smart_collection_removed_after_accepted_post_is_reviewed_before_sync_finishes() {
    struct DeleteAfterPost(Context);
    impl Transport for DeleteAfterPost {
        fn get(&self, url: &str) -> icatalog_sync::Result<HttpResponse> {
            UreqTransport::new().get(url)
        }
        fn post(&self, url: &str, body: &[u8]) -> icatalog_sync::Result<HttpResponse> {
            let reply = UreqTransport::new().post(url, body)?;
            if !url.ends_with("/annotations") {
                return Ok(reply);
            }
            assert!(self
                .0
                .catalog()
                .smart_rules(2)
                .unwrap()
                .unwrap()
                .summary()
                .contains("painting"));
            self.0.catalog().delete_collection(2).unwrap();
            Ok(reply)
        }
    }
    let dir = temp_dir("removed-after-post");
    let (server, url) = seed(&dir);
    let mut local = replica(&server, "smart.sqlite", &url);
    let rules =
        r#"{"any":[{"field":"format","value":"JPEG"},{"field":"keyword","value":"painting"}]}"#;
    command(
        &mut local,
        "collection",
        &[("action", "set-rules"), ("id", "2"), ("rules-json", rules)],
    );
    let expected = local.catalog().smart_rules(2).unwrap().unwrap();
    let transport = DeleteAfterPost(Context::open_existing(&server).unwrap());
    let report = client::sync_once(&mut local, &transport, &url).unwrap();
    assert_eq!(report.conflicts.len(), 1);
    let listed = resolve(&mut local, &[("action", "list")]).unwrap();
    let item = &listed.conflicts[0];
    assert_eq!(item.display_name, "Smart");
    assert!(item.absent_server_draft.as_ref().unwrap().iter().any(
        |field| matches!(&field.value, SyncValue::Rules(r) if r.summary == expected.summary())
    ));
    sync_command(
        &mut local,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", &item.key),
            ("field", "existence"),
            ("choice", "server"),
        ],
    );
    let path = local.path().to_owned();
    drop(local);
    let mut local = Context::open_existing(path).unwrap();
    let listed = resolve(&mut local, &[("action", "list")]).unwrap();
    assert!(listed.all_choices_made);
    let applied = resolve(
        &mut local,
        &[
            ("action", "apply"),
            ("session-id", listed.session_id.as_deref().unwrap()),
            ("url", &url),
        ],
    )
    .unwrap();
    assert!(applied.applied);
    for ctx in [&local, &transport.0] {
        assert!(ctx.catalog().collection(2).unwrap().is_none());
    }
    assert_eq!(
        Context::open_read_only(report.backup.unwrap())
            .unwrap()
            .catalog()
            .smart_rules(2)
            .unwrap(),
        Some(expected)
    );
}

#[test]
fn both_clients_deleted_different_revisions_of_the_same_collection() {
    let dir = temp_dir("both-delete");
    let (server, url) = seed(&dir);
    let mut local = replica(&server, "delete.sqlite", &url);
    let mut nas = Context::open_existing(&server).unwrap();
    command(
        &mut local,
        "collection",
        &[("action", "delete"), ("id", "2")],
    );
    command(
        &mut nas,
        "collection",
        &[("action", "rename"), ("id", "2"), ("name", "Changed")],
    );
    command(&mut nas, "collection", &[("action", "delete"), ("id", "2")]);
    command(
        &mut nas,
        "collection",
        &[("action", "create"), ("name", "Replacement")],
    );
    let before = generation(&server);
    let report = sync(&mut local, &url);
    assert!(report.conflicts.is_empty());
    assert!(matches!(report.action, SyncAction::Pulled { .. }));
    assert_eq!(generation(&server), before);
    assert_eq!(
        local.catalog().collection(2).unwrap().unwrap().name,
        "Replacement"
    );
    assert_eq!(
        local.catalog().collection_states().unwrap(),
        nas.catalog().collection_states().unwrap()
    );
    assert_eq!(sync(&mut local, &url).action, SyncAction::UpToDate);
}

#[test]
fn deletion_conflicts_show_complete_smart_rules_and_label_member_preview() {
    let dir = temp_dir("deletion-conflict-details");
    let (server, url) = seed(&dir);
    {
        let ctx = Context::open(&server).unwrap();
        for id in 3..=53 {
            ctx.catalog()
                .connection()
                .execute(
                    "INSERT INTO asset(id,uid,name,path) VALUES(?1,?2,?3,?4)",
                    rusqlite::params![
                        id,
                        format!("asset-{id}"),
                        format!("Asset {id}"),
                        format!("/synthetic/{id}")
                    ],
                )
                .unwrap();
            ctx.catalog().add_to_collection(1, id).unwrap();
        }
    }
    let mut editor = replica(&server, "details-editor.sqlite", &url);
    let mut deleting = replica(&server, "details-deleting.sqlite", &url);
    command(
        &mut editor,
        "collection",
        &[
            ("action", "rename"),
            ("id", "1"),
            ("name", "New server name"),
        ],
    );
    let long_text = format!("{}ENDMARK", "x".repeat(1017));
    editor
        .catalog()
        .set_smart_rules(
            2,
            &icatalog_catalog::SmartRules {
                text: Some(long_text),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(sync(&mut editor, &url).conflicts.is_empty());
    command(
        &mut deleting,
        "collection",
        &[("action", "delete"), ("id", "1")],
    );
    command(
        &mut deleting,
        "collection",
        &[("action", "delete"), ("id", "2")],
    );
    assert_eq!(sync(&mut deleting, &url).conflicts.len(), 2);
    let result = sync_command(&mut deleting, "sync-resolve", &[("action", "list")]);
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(result)) = result
    else {
        panic!("expected conflict details")
    };
    let manual = result
        .conflicts
        .iter()
        .find(|conflict| conflict.display_name == "New server name")
        .unwrap();
    assert!(manual.shared.iter().any(|field| {
        field.field == "members (first 50 of 51)"
            && matches!(&field.value, icatalog_engine::SyncValue::Set(values) if values.len() == 50)
    }));
    let smart = result
        .conflicts
        .iter()
        .find(|conflict| conflict.display_name == "Smart")
        .unwrap();
    assert!(smart.shared.iter().any(|field| {
        field.field == "rules"
            && matches!(&field.value, icatalog_engine::SyncValue::Rules(rules) if rules.summary.contains("ENDMARK"))
    }));
}

#[test]
fn interrupted_apply_after_committed_collection_deletion_resumes() {
    let dir = temp_dir("deletion-apply-restart");
    let (server, url) = seed(&dir);
    let mut editor = replica(&server, "editor.sqlite", &url);
    let mut deleting = replica(&server, "deleting.sqlite", &url);
    command(
        &mut editor,
        "collection",
        &[("action", "rename"), ("id", "1"), ("name", "Server newer")],
    );
    sync(&mut editor, &url);
    command(
        &mut deleting,
        "collection",
        &[("action", "delete"), ("id", "1")],
    );
    assert_eq!(sync(&mut deleting, &url).conflicts.len(), 1);
    sync_command(
        &mut deleting,
        "sync-resolve",
        &[
            ("action", "choose"),
            (
                "key",
                &format!(
                    "collection:{}",
                    editor
                        .catalog()
                        .collection_states()
                        .unwrap()
                        .iter()
                        .find(|c| c.name == "Server newer")
                        .unwrap()
                        .uid
                ),
            ),
            ("field", "existence"),
            ("choice", "local"),
        ],
    );
    // Simulate a crash after the prepared deletion committed but before the
    // companion journal advanced from applying to applied.
    let companion = deleting.sync_state_path().unwrap();
    let state = rusqlite::Connection::open(companion).unwrap();
    state.execute_batch("INSERT INTO sync_resolution(key,merged_record) SELECT key,local_record FROM sync_conflict; UPDATE sync_recovery SET phase='applying' WHERE singleton=1;").unwrap();
    drop(state);
    deleting.catalog().delete_collection(1).unwrap();
    let path = deleting.path().to_owned();
    drop(deleting);
    let mut deleting = Context::open_existing(path).unwrap();
    let result = sync_command(
        &mut deleting,
        "sync-resolve",
        &[("action", "apply"), ("url", &url)],
    );
    assert!(
        matches!(result, icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref result)) if result.applied)
    );
    assert!(deleting.catalog().collection(1).unwrap().is_none());
    assert!(Context::open(&server)
        .unwrap()
        .catalog()
        .collection(1)
        .unwrap()
        .is_none());
}

#[test]
fn server_rejects_a_readonly_catalogue_before_accepting_clients() {
    let dir = temp_dir("readonly-server");
    let path = make_catalogue(&dir, "server.sqlite", "test", 0);
    let mut ctx = Context::open_read_only(&path).unwrap();
    let server = icatalog_sync::server::bind("127.0.0.1:0").unwrap();
    // If the startup guard regresses, recv fails immediately instead of hanging.
    server.unblock();
    let error = icatalog_sync::server::serve_loop(server, &mut ctx).unwrap_err();
    assert!(
        error.to_string().contains("server catalogue is read-only"),
        "{error}"
    );
}

#[cfg(windows)]
#[test]
fn server_rejects_sqlite_readonly_fallback_from_a_windows_sharing_conflict() {
    use std::os::windows::fs::OpenOptionsExt;

    let dir = temp_dir("readonly-server-sharing");
    let path = make_catalogue(&dir, "server.sqlite", "test", 0);
    // FILE_SHARE_READ permits SQLite's fallback read-only open but denies its
    // requested read/write handle, reproducing a conflicting file operation.
    let blocker = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    let mut ctx = Context::open_existing(&path).unwrap();
    assert!(ctx
        .catalog()
        .connection()
        .is_readonly(rusqlite::DatabaseName::Main)
        .unwrap());
    drop(blocker);
    let server = icatalog_sync::server::bind("127.0.0.1:0").unwrap();
    server.unblock();
    let error = icatalog_sync::server::serve_loop(server, &mut ctx).unwrap_err();
    assert!(
        error.to_string().contains("server catalogue is read-only"),
        "{error}"
    );
    drop(ctx);
    let reopened = Context::open_existing(&path).unwrap();
    assert!(!reopened
        .catalog()
        .connection()
        .is_readonly(rusqlite::DatabaseName::Main)
        .unwrap());
}
fn generation(p: &Path) -> Option<i64> {
    Context::open(p).unwrap().catalog().generation().unwrap()
}
fn sync_params(url: &str) -> Params {
    let mut p = Params::new();
    p.set("url", url);
    p
}

fn sync_command(c: &mut Context, id: &str, args: &[(&str, &str)]) -> icatalog_engine::Outcome {
    let mut params = Params::new();
    for (key, value) in args {
        params.set(*key, *value);
    }
    if id == "sync-resolve" && params.get("action") != Some("list") {
        let mut list = Params::new();
        list.set("action", "list");
        if let Ok(icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(result))) =
            icatalog_sync::dispatch_guarded(c, id, &list)
        {
            if let Some(session) = result.session_id {
                params.set("session-id", session);
            }
        }
    }
    icatalog_sync::dispatch_guarded(c, id, &params).unwrap_or_else(|error| {
        panic!(
            "sync command {id} action {:?} failed: {error}",
            params.get("action")
        )
    })
}

#[test]
fn stalled_edit_body_does_not_block_other_sync_clients() {
    let dir = temp_dir("stalled-edit-body");
    let server = make_catalogue(&dir, "server.sqlite", "test", 0);
    let port = start_server(server);
    let mut stalled = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stalled
        .set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    stalled
        .write_all(b"POST /annotations HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2048\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n")
        .unwrap();
    // The interim response proves the server has begun reading this body.
    let mut interim = [0; 256];
    let n = stalled.read(&mut interim).unwrap();
    assert!(String::from_utf8_lossy(&interim[..n]).starts_with("HTTP/1.1 100"));
    let mut reader = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    reader
        .set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    reader
        .write_all(b"GET /info HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut bytes = [0; 256];
    let n = reader.read(&mut bytes).unwrap();
    assert!(
        String::from_utf8_lossy(&bytes[..n]).starts_with("HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&bytes[..n])
    );
    let mut editor = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    editor
        .set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    editor
        .write_all(b"POST /annotations HTTP/1.1\r\nHost: localhost\r\nContent-Length: 7\r\nConnection: close\r\n\r\ninvalid")
        .unwrap();
    let n = editor.read(&mut bytes).unwrap();
    assert!(String::from_utf8_lossy(&bytes[..n]).starts_with("HTTP/1.1 400"));
    let mut stalled_uploads = vec![stalled];
    for _ in 1..4 {
        let mut upload = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        upload
            .set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        upload
            .write_all(b"POST /annotations HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2048\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n")
            .unwrap();
        let n = upload.read(&mut interim).unwrap();
        assert!(String::from_utf8_lossy(&interim[..n]).starts_with("HTTP/1.1 100"));
        stalled_uploads.push(upload);
    }
    let mut overflow = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    overflow
        .set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    overflow
        .write_all(b"POST /annotations HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2048\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n")
        .unwrap();
    let n = overflow.read(&mut interim).unwrap();
    assert!(String::from_utf8_lossy(&interim[..n]).starts_with("HTTP/1.1 503"));
    drop(stalled_uploads);
}

#[test]
fn maximum_rating_rules_round_trip_conflict_and_clear_over_real_http() {
    let dir = temp_dir("maximum-rating");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "a.sqlite", &url);
    let mut b = replica(&server, "b.sqlite", &url);
    command(
        &mut a,
        "collection",
        &[
            ("action", "set-rules"),
            ("id", "2"),
            ("min-rating", "0"),
            ("max-rating", "4"),
        ],
    );
    command(
        &mut b,
        "collection",
        &[
            ("action", "set-rules"),
            ("id", "2"),
            ("min-rating", "0"),
            ("max-rating", "3"),
        ],
    );
    assert!(sync(&mut a, &url).conflicts.is_empty());
    let report = sync(&mut b, &url);
    assert_eq!(report.conflicts.len(), 1);
    let resolver = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(resolver)) = resolver
    else {
        panic!("expected resolver data for Smart Collection conflict")
    };
    let smart = resolver.conflicts.first().unwrap();
    assert_eq!(smart.display_name, "Smart");
    assert!(smart.fields.iter().any(|field| field.field == "max_rating"));
    for field in ["captured_from", "captured_to", "camera", "lens", "text"] {
        assert!(
            smart.shared.iter().any(|shared| shared.field == field),
            "expected identical Smart Collection field {field}"
        );
    }
    let backup = Context::open(report.backup.unwrap()).unwrap();
    assert_eq!(
        backup.catalog().smart_rules(2).unwrap().unwrap().max_rating,
        Some(3)
    );
    assert_eq!(
        b.catalog().smart_rules(2).unwrap().unwrap().max_rating,
        Some(4)
    );
    // A later ordinary sync must not discard the unresolved Smart draft.
    sync_command(
        &mut b,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", &smart.key),
            ("field", "max_rating"),
            ("choice", "server"),
        ],
    );
    sync_command(
        &mut b,
        "sync-resolve",
        &[("action", "apply"), ("url", &url)],
    );
    command(
        &mut b,
        "collection",
        &[
            ("action", "create-smart"),
            ("name", "Unrated"),
            ("max-rating", "0"),
        ],
    );
    assert!(sync(&mut b, &url).conflicts.is_empty());
    assert!(sync(&mut a, &url).conflicts.is_empty());
    let created = a
        .catalog()
        .all_collections()
        .unwrap()
        .into_iter()
        .find(|v| v.name == "Unrated")
        .unwrap();
    assert_eq!(created.rules.unwrap().max_rating, Some(0));
    assert_eq!(
        a.catalog().collection_assets(created.id).unwrap(),
        vec![1, 2]
    );
    command(
        &mut a,
        "collection",
        &[("action", "set-rules"), ("id", "2"), ("min-rating", "0")],
    );
    sync(&mut a, &url);
    sync(&mut b, &url);
    assert_eq!(
        b.catalog().smart_rules(2).unwrap().unwrap().max_rating,
        None
    );
    assert_eq!(
        Context::open(server)
            .unwrap()
            .catalog()
            .smart_rules(2)
            .unwrap()
            .unwrap()
            .max_rating,
        None
    );
}

#[test]
fn old_server_rejection_keeps_maximum_rating_drafts_and_baseline_intact() {
    struct RejectExtended {
        posted: Cell<bool>,
    }
    impl Transport for RejectExtended {
        fn get(&self, url: &str) -> icatalog_sync::Result<HttpResponse> {
            UreqTransport::new().get(url)
        }
        fn post(&self, _: &str, _: &[u8]) -> icatalog_sync::Result<HttpResponse> {
            self.posted.set(true);
            Ok(HttpResponse {
                status: 400,
                headers: Default::default(),
                body: b"unsupported collection kind; update server".to_vec(),
            })
        }
    }
    let dir = temp_dir("maximum-rating-old-server");
    let (server, url) = seed(&dir);
    let mut c = replica(&server, "local.sqlite", &url);
    command(
        &mut c,
        "collection",
        &[("action", "set-rules"), ("id", "2"), ("max-rating", "2")],
    );
    let before = std::fs::read(c.path()).unwrap();
    let transport = RejectExtended {
        posted: Cell::new(false),
    };
    assert!(client::sync_once(&mut c, &transport, &url).is_err());
    assert!(transport.posted.get());
    assert_eq!(std::fs::read(c.path()).unwrap(), before);
    assert_eq!(
        c.catalog().smart_rules(2).unwrap().unwrap().max_rating,
        Some(2)
    );
}
fn temp_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|s| s == "tmp"))
        .collect()
}

#[cfg(unix)]
#[test]
fn sync_refuses_a_catalogue_symlink_without_splitting_the_replica() {
    use std::os::unix::fs::symlink;

    let dir = temp_dir("symlink-sync");
    let (server, url) = seed(&dir);
    let target = dir.join("target.sqlite");
    copy_live_server(&server, &target);
    let link = dir.join("link.sqlite");
    symlink(&target, &link).unwrap();
    let original = std::fs::read(&target).unwrap();
    let mut replica = Context::open(&link).unwrap();

    let error = client::sync_once(&mut replica, &UreqTransport::new(), &url).unwrap_err();
    assert!(error.to_string().contains("symlink"), "{error}");
    let hash = format!("sha256:{}", "0".repeat(64));
    let error = client::fetch_preview(&replica, &UreqTransport::new(), &url, &hash).unwrap_err();
    assert!(error.to_string().contains("symlink"), "{error}");
    assert!(link.is_symlink());
    assert_eq!(std::fs::read(&target).unwrap(), original);
}

#[cfg(any(unix, windows))]
#[test]
fn sync_refuses_a_catalogue_hard_link_without_splitting_the_replica() {
    let dir = temp_dir("hardlink-sync");
    let (server, url) = seed(&dir);
    let target = dir.join("target.sqlite");
    copy_live_server(&server, &target);
    let alias = dir.join("alias.sqlite");
    std::fs::hard_link(&target, &alias).unwrap();
    let original = std::fs::read(&target).unwrap();
    let mut replica = Context::open(&alias).unwrap();

    let error = client::sync_once(&mut replica, &UreqTransport::new(), &url).unwrap_err();
    assert!(error.to_string().contains("hard links"), "{error}");
    let hash = format!("sha256:{}", "0".repeat(64));
    let error = client::fetch_preview(&replica, &UreqTransport::new(), &url, &hash).unwrap_err();
    assert!(error.to_string().contains("hard links"), "{error}");
    assert_eq!(std::fs::read(&alias).unwrap(), original);
    assert_eq!(std::fs::read(&target).unwrap(), original);
}

#[test]
fn different_asset_edits_merge_and_idle_sync_has_no_upload_or_generation_change() {
    let dir = temp_dir("independent");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "a.sqlite", &url);
    let mut b = replica(&server, "b.sqlite", &url);
    let initial = generation(&server);
    let r = sync(&mut a, &url);
    assert_eq!(r.action, SyncAction::UpToDate);
    assert_eq!(r.bytes, 0);
    assert_eq!(r.sent_bytes, 0);
    assert_eq!(generation(&server), initial);
    command(
        &mut a,
        "edit",
        &[
            ("id", "1"),
            ("rating", "5"),
            ("label", "3"),
            ("keyword", "new keyword"),
        ],
    );
    command(&mut b, "edit", &[("id", "2"), ("rating", "4")]);
    let r = sync(&mut a, &url);
    assert_eq!(r.action, SyncAction::Pushed);
    assert!(r.sent_bytes < 1024);
    assert!(r.conflicts.is_empty());
    let r = sync(&mut b, &url);
    assert!(r.conflicts.is_empty());
    assert_eq!(b.catalog().annotation(1).unwrap().unwrap().rating, 5);
    assert_eq!(b.catalog().annotation(2).unwrap().unwrap().rating, 4);
    assert_eq!(
        b.catalog().asset_keywords(1).unwrap()[0].name,
        "new keyword"
    );
    assert_eq!(b.catalog().collection_assets(2).unwrap(), vec![1, 2]);
    assert_eq!(sync(&mut b, &url).action, SyncAction::UpToDate);
    let nas = Context::open(&server).unwrap();
    assert_eq!(
        nas.catalog().asset(1).unwrap().unwrap().path,
        "/synthetic/One.jpg"
    );
    assert!(!nas.catalog().is_replica().unwrap());
}

#[test]
fn multiple_format_rules_round_trip_between_replicas() {
    let dir = temp_dir("multiple-formats");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "a.sqlite", &url);
    let mut b = replica(&server, "b.sqlite", &url);
    command(
        &mut a,
        "collection",
        &[
            ("action", "set-rules"),
            ("id", "2"),
            ("format", ".jpg, NEF"),
        ],
    );
    assert!(sync(&mut a, &url).conflicts.is_empty());
    assert!(sync(&mut b, &url).conflicts.is_empty());
    let rules = b.catalog().smart_rules(2).unwrap().unwrap();
    assert_eq!(rules.format.as_deref(), Some(".jpg, NEF"));
    assert_eq!(b.catalog().collection_assets(2).unwrap(), vec![1, 2]);
    assert_eq!(b.catalog().count_smart_matches(&rules).unwrap(), 2);
    assert_eq!(sync(&mut b, &url).action, SyncAction::UpToDate);
    let nas = Context::open(server).unwrap();
    assert_eq!(nas.catalog().smart_rules(2).unwrap(), Some(rules));
    assert_eq!(nas.catalog().collection_assets(2).unwrap(), vec![1, 2]);
}

#[test]
fn grouped_rules_round_trip_and_conflict_choices_survive_restart() {
    let dir = temp_dir("grouped-rules");
    let (server, url) = seed(&dir);
    let mut nas = Context::open(&server).unwrap();
    nas.catalog()
        .connection()
        .execute("UPDATE asset SET format='PTG' WHERE id=1", [])
        .unwrap();
    command(
        &mut nas,
        "edit",
        &[("id", "2"), ("keyword-exact", "painting")],
    );
    drop(nas);
    let mut a = replica(&server, "group-a.sqlite", &url);
    let mut b = replica(&server, "group-b.sqlite", &url);
    let painting = r#"{"any":[{"field":"format","value":"PTG, REB, CLIP"},{"field":"keyword","value":"painting"}]}"#;
    let highly_rated = format!(r#"{{"all":[{painting},{{"field":"min-rating","value":4}}]}}"#);
    command(
        &mut a,
        "collection",
        &[
            ("action", "set-rules"),
            ("id", "2"),
            ("rules-json", painting),
        ],
    );
    assert_eq!(a.catalog().collection_assets(2).unwrap(), vec![1, 2]);
    assert!(sync(&mut a, &url).conflicts.is_empty());
    assert!(sync(&mut b, &url).conflicts.is_empty());
    let expected = icatalog_catalog::SmartRules::from_json(painting).unwrap();
    assert_eq!(b.catalog().smart_rules(2).unwrap(), Some(expected.clone()));
    assert_eq!(b.catalog().collection_assets(2).unwrap(), vec![1, 2]);
    assert!(matches!(sync(&mut b, &url).action, SyncAction::UpToDate));

    command(
        &mut a,
        "collection",
        &[
            ("action", "set-rules"),
            ("id", "2"),
            ("name", "Server paintings"),
            ("rules-json", &highly_rated),
        ],
    );
    let drawing =
        r#"{"any":[{"field":"keyword","value":"painting"},{"field":"keyword","value":"drawing"}]}"#;
    command(
        &mut b,
        "collection",
        &[
            ("action", "set-rules"),
            ("id", "2"),
            ("name", "My paintings"),
            ("rules-json", drawing),
        ],
    );
    assert!(sync(&mut a, &url).conflicts.is_empty());
    let report = sync(&mut b, &url);
    assert_eq!(report.conflicts.len(), 1);
    let key = report.conflicts.first().unwrap();
    let listed = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(listed)) = listed
    else {
        panic!("expected grouped conflict")
    };
    let conflict = listed.conflicts.first().unwrap();
    assert_eq!(
        conflict
            .fields
            .iter()
            .map(|f| f.field.as_str())
            .collect::<Vec<_>>(),
        vec!["name", "rules"]
    );
    let rules_field = conflict.fields.iter().find(|f| f.field == "rules").unwrap();
    assert!(
        matches!(&rules_field.local, icatalog_engine::SyncValue::Rules(rules) if rules.summary.contains("OR"))
    );
    assert!(
        matches!(&rules_field.server, icatalog_engine::SyncValue::Rules(rules) if rules.summary.contains("AND") && rules.summary.contains("OR"))
    );
    let initial = listed.session_id.clone();
    let backup = Context::open_existing(report.backup.unwrap()).unwrap();
    assert_eq!(
        backup.catalog().smart_rules(2).unwrap(),
        Some(icatalog_catalog::SmartRules::from_json(drawing).unwrap())
    );
    sync_command(
        &mut b,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", key),
            ("field", "name"),
            ("choice", "server"),
        ],
    );
    let chosen = sync_command(
        &mut b,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", key),
            ("field", "rules"),
            ("choice", "local"),
        ],
    );
    let Outcome::Sync(SyncOutcome::Resolve(chosen)) = chosen else {
        panic!("expected saved choice")
    };
    let session = chosen.session_id;
    assert_ne!(session, initial);
    let path = b.path().to_owned();
    drop(b);
    let mut b = Context::open_existing(path).unwrap();
    let reopened = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    assert!(
        matches!(reopened, icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref result)) if result.session_id == session && result.all_choices_made)
    );
    let applied = sync_command(
        &mut b,
        "sync-resolve",
        &[("action", "apply"), ("url", &url)],
    );
    assert!(
        matches!(applied, icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref result)) if result.applied)
    );
    assert_eq!(
        b.catalog().collection(2).unwrap().unwrap().name,
        "Server paintings"
    );
    assert_eq!(
        b.catalog().smart_rules(2).unwrap(),
        Some(icatalog_catalog::SmartRules::from_json(drawing).unwrap())
    );
    assert_eq!(b.catalog().collection_assets(2).unwrap(), vec![2]);
    assert!(sync(&mut a, &url).conflicts.is_empty());
    assert_eq!(
        a.catalog().smart_rules(2).unwrap(),
        b.catalog().smart_rules(2).unwrap()
    );
}

#[test]
fn old_server_rejection_preserves_grouped_drafts_and_baseline() {
    struct OldServer;
    impl Transport for OldServer {
        fn get(&self, url: &str) -> icatalog_sync::Result<HttpResponse> {
            UreqTransport::new().get(url)
        }
        fn post(&self, _: &str, body: &[u8]) -> icatalog_sync::Result<HttpResponse> {
            // This fixture stands in for an older decoder that rejects kind 4
            // before attempting the complete batch, including annotation edits.
            let (_, changes) = icatalog_sync::delta::decode(body).unwrap();
            assert!(changes.iter().any(|change| matches!(&change.value, icatalog_sync::delta::Value::Collection(collection) if collection.rules.as_ref().is_some_and(|r| r.legacy_rules().is_none()))));
            Ok(HttpResponse {
                status: 400,
                headers: Default::default(),
                body: b"unsupported collection kind; update server".to_vec(),
            })
        }
    }
    let dir = temp_dir("grouped-old-server");
    let (server, url) = seed(&dir);
    let mut local = replica(&server, "grouped-local.sqlite", &url);
    command(&mut local, "edit", &[("id", "1"), ("rating", "5")]);
    command(
        &mut local,
        "collection",
        &[
            ("action", "set-rules"),
            ("id", "2"),
            (
                "rules-json",
                r#"{"any":[{"field":"format","value":"PTG"},{"field":"keyword","value":"painting"}]}"#,
            ),
        ],
    );
    let before = std::fs::read(local.path()).unwrap();
    let server_before = std::fs::read(&server).unwrap();
    assert!(client::sync_once(&mut local, &OldServer, &url).is_err());
    assert_eq!(std::fs::read(local.path()).unwrap(), before);
    assert_eq!(std::fs::read(&server).unwrap(), server_before);
    assert_eq!(local.catalog().annotation(1).unwrap().unwrap().rating, 5);
    assert!(local
        .catalog()
        .smart_rules(2)
        .unwrap()
        .unwrap()
        .legacy_rules()
        .is_none());
}

#[test]
fn legacy_rule_field_choices_remain_applicable_after_reopening() {
    let dir = temp_dir("legacy-rules-recovery");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "legacy-a.sqlite", &url);
    let mut b = replica(&server, "legacy-b.sqlite", &url);
    command(
        &mut a,
        "collection",
        &[
            ("action", "set-rules"),
            ("id", "2"),
            ("min-rating", "0"),
            ("max-rating", "2"),
        ],
    );
    command(
        &mut b,
        "collection",
        &[
            ("action", "set-rules"),
            ("id", "2"),
            ("min-rating", "3"),
            ("max-rating", "4"),
        ],
    );
    sync(&mut a, &url);
    let report = sync(&mut b, &url);
    let key = report.conflicts.first().unwrap();
    for field in ["min_rating", "max_rating"] {
        sync_command(
            &mut b,
            "sync-resolve",
            &[
                ("action", "choose"),
                ("key", key),
                ("field", field),
                ("choice", "local"),
            ],
        );
    }
    // The journal retains the old kind-3 wire representation and field names;
    // no record or choice migration is required to resume an older session.
    let companion = rusqlite::Connection::open(b.sync_state_path().unwrap()).unwrap();
    let record: Vec<u8> = companion
        .query_row(
            "SELECT local_record FROM sync_conflict WHERE key=?1",
            [key],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(record.get(18), Some(&3)); // ICAD2 + u32 + "test" + u32.
    drop(companion);
    let path = b.path().to_owned();
    drop(b);
    let mut b = Context::open_existing(path).unwrap();
    let listed = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    assert!(
        matches!(listed, icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref result)) if result.all_choices_made && result.conflicts[0].fields.len() == 2)
    );
    let applied = sync_command(
        &mut b,
        "sync-resolve",
        &[("action", "apply"), ("url", &url)],
    );
    assert!(
        matches!(applied, icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref result)) if result.applied)
    );
    let rules = b.catalog().smart_rules(2).unwrap().unwrap();
    assert_eq!((rules.min_rating, rules.max_rating), (Some(3), Some(4)));
}

#[test]
fn collection_names_rules_members_and_concurrent_creations_sync_by_uid() {
    let dir = temp_dir("collections");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "a.sqlite", &url);
    let mut b = replica(&server, "b.sqlite", &url);
    command(
        &mut a,
        "collection",
        &[("action", "rename"), ("id", "1"), ("name", "Trip")],
    );
    command(
        &mut a,
        "collection",
        &[("action", "add"), ("id", "1"), ("asset", "1")],
    );
    command(
        &mut b,
        "collection",
        &[
            ("action", "set-rules"),
            ("id", "2"),
            ("name", "Top"),
            ("min-rating", "5"),
        ],
    );
    command(
        &mut a,
        "collection",
        &[("action", "create"), ("name", "From A")],
    );
    command(
        &mut b,
        "collection",
        &[("action", "create"), ("name", "From B")],
    );
    // Both new rows have local id 3, but unrelated stable identities.
    let auid = a
        .catalog()
        .collection_states()
        .unwrap()
        .into_iter()
        .find(|c| c.name == "From A")
        .unwrap()
        .uid;
    let buid = b
        .catalog()
        .collection_states()
        .unwrap()
        .into_iter()
        .find(|c| c.name == "From B")
        .unwrap()
        .uid;
    assert_ne!(auid, buid);
    assert!(sync(&mut a, &url).conflicts.is_empty());
    assert!(sync(&mut b, &url).conflicts.is_empty());
    sync(&mut a, &url);
    assert_eq!(a.catalog().collection_assets(1).unwrap(), vec![1]);
    assert_eq!(a.catalog().collection(1).unwrap().unwrap().name, "Trip");
    assert_eq!(
        a.catalog().smart_rules(2).unwrap().unwrap().min_rating,
        Some(5)
    );
    assert_eq!(a.catalog().collection(2).unwrap().unwrap().name, "Top");
    let rows = a.catalog().collection_states().unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().any(|c| c.uid == auid));
    assert!(rows.iter().any(|c| c.uid == buid));
}

#[test]
fn same_asset_and_collection_conflicts_preserve_local_work_and_apply_independent_changes() {
    let dir = temp_dir("conflicts");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "a.sqlite", &url);
    let mut b = replica(&server, "b.sqlite", &url);
    command(&mut a, "edit", &[("id", "1"), ("rating", "5")]);
    command(
        &mut a,
        "collection",
        &[("action", "rename"), ("id", "1"), ("name", "A wins")],
    );
    command(&mut b, "edit", &[("id", "1"), ("rating", "2")]);
    command(&mut b, "edit", &[("id", "2"), ("rating", "4")]);
    command(
        &mut b,
        "collection",
        &[("action", "rename"), ("id", "1"), ("name", "B draft")],
    );
    sync(&mut a, &url);
    let r = sync(&mut b, &url);
    assert!(matches!(r.action, SyncAction::Resynced { .. }));
    assert_eq!(r.conflicts.len(), 2);
    assert!(r.conflicts.contains(&"asset:one".to_owned()));
    let backup = Context::open(r.backup.unwrap()).unwrap();
    assert_eq!(backup.catalog().annotation(1).unwrap().unwrap().rating, 2);
    assert_eq!(
        backup.catalog().collection(1).unwrap().unwrap().name,
        "B draft"
    );
    assert_eq!(b.catalog().annotation(1).unwrap().unwrap().rating, 5);
    assert_eq!(b.catalog().annotation(2).unwrap().unwrap().rating, 4);
    assert_eq!(b.catalog().collection(1).unwrap().unwrap().name, "A wins");
}

#[test]
fn readonly_check_reports_delta_without_touching_catalogue_and_latches_required_sync() {
    let dir = temp_dir("sync-check-readonly");
    let (server, url) = seed(&dir);
    let mut local = replica(&server, "checked.sqlite", &url);
    command(&mut local, "edit", &[("id", "1"), ("rating", "3")]);
    let path = local.path().to_path_buf();
    drop(local);
    let before = std::fs::read(&path).unwrap();
    let mut readonly = Context::open_read_only(&path).unwrap();
    let outcome = sync_command(&mut readonly, "sync-check", &[("url", &url)]);
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Check(result)) = outcome
    else {
        panic!("expected typed check result")
    };
    assert_eq!(result.status, icatalog_engine::SyncCheckStatus::Reachable);
    assert_eq!(result.catalogue_id, "test");
    assert!(result.baseline_generation.is_some());
    assert!(result.sync_required);
    assert_eq!(result.pending.len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(readonly.sync_required().unwrap());
    drop(readonly);
    let reopened = Context::open_existing(&path).unwrap();
    assert!(reopened.sync_required().unwrap());
}

#[test]
fn sync_check_rejects_backwards_server_generation_without_writing_local_state() {
    let dir = temp_dir("sync-check-backwards-generation");
    let (server, url) = seed(&dir);
    let server_ctx = Context::open(&server).unwrap();
    server_ctx.catalog().set_generation(20).unwrap();
    drop(server_ctx);

    let local = replica(&server, "backwards-check.sqlite", &url);
    let path = local.path().to_path_buf();
    let companion = local.sync_state_path().unwrap();
    drop(local);

    let server_ctx = Context::open(&server).unwrap();
    server_ctx.catalog().set_generation(0).unwrap();
    drop(server_ctx);

    let main_before = std::fs::read(&path).unwrap();
    let companion_before = std::fs::read(&companion).unwrap();
    let mut readonly = Context::open_read_only(&path).unwrap();
    let mut params = Params::new();
    params.set("url", &url);
    let result = icatalog_sync::dispatch_guarded(&mut readonly, "sync-check", &params);
    assert!(result.is_err(), "backwards generation must be rejected");
    assert!(!readonly.sync_required().unwrap());
    drop(readonly);
    assert_eq!(std::fs::read(&path).unwrap(), main_before);
    assert_eq!(std::fs::read(&companion).unwrap(), companion_before);
}

#[test]
fn zero_conflict_interrupted_snapshot_is_reported_read_only_and_recovered_explicitly() {
    let dir = temp_dir("zero-conflict-recovery");
    let path = make_catalogue(&dir, "local.sqlite", "zero-recovery", 0);
    let stage = dir.join(".download.icatalog-sync-zero-conflict");
    let local = Context::open_existing(&path).unwrap();
    let baseline = icatalog_sync::delta::encode(
        "zero-recovery",
        &icatalog_sync::delta::current(local.catalog()).unwrap(),
    )
    .unwrap();
    local.catalog().set_replica_base(0, &baseline).unwrap();
    let companion = local.sync_state_path().unwrap();
    local.set_sync_required(true).unwrap();
    drop(local);

    std::fs::copy(&path, &stage).unwrap();
    let staged = Context::open_existing(&stage).unwrap();
    staged.catalog().set_generation(1).unwrap();
    let staged_state = icatalog_sync::delta::encode(
        "zero-recovery",
        &icatalog_sync::delta::current(staged.catalog()).unwrap(),
    )
    .unwrap();
    staged.catalog().set_replica_base(1, &staged_state).unwrap();
    drop(staged);
    let backup = icatalog_sync::util::backup_local(&path).unwrap().unwrap();
    let digest = icatalog_sync::util::sha256_file(&stage).unwrap();

    let state = rusqlite::Connection::open(&companion).unwrap();
    state
        .execute_batch(
            "CREATE TABLE sync_conflict(key TEXT PRIMARY KEY, local_record BLOB NOT NULL, server_record BLOB NOT NULL);
             CREATE TABLE sync_choice(key TEXT NOT NULL, field TEXT NOT NULL, choice TEXT NOT NULL, PRIMARY KEY(key,field));
             CREATE TABLE sync_resolution(key TEXT PRIMARY KEY, merged_record BLOB NOT NULL);
             CREATE TABLE sync_recovery(singleton INTEGER PRIMARY KEY, phase TEXT NOT NULL, backup_path BLOB, staged_path TEXT, local_generation INTEGER, server_generation INTEGER, expected_digest TEXT);
             CREATE TABLE sync_session(singleton INTEGER PRIMARY KEY, session_id TEXT NOT NULL);",
        )
        .unwrap();
    state
        .execute(
            "INSERT INTO sync_recovery(singleton,phase,backup_path,staged_path,local_generation,server_generation,expected_digest) VALUES(1,'snapshot_ready',?1,?2,0,1,?3)",
            rusqlite::params![encode_recovery_path(&backup), stage.file_name().unwrap().to_str().unwrap(), digest],
        )
        .unwrap();
    drop(state);

    let main_before = std::fs::read(&path).unwrap();
    let mut readonly = Context::open_read_only(&path).unwrap();
    let mut list = Params::new();
    list.set("action", "list");
    let outcome = icatalog_sync::dispatch_guarded(&mut readonly, "sync-resolve", &list).unwrap();
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(result)) = outcome
    else {
        panic!("expected resolver recovery status")
    };
    assert_eq!(result.recovery_phase.as_deref(), Some("snapshot_ready"));
    assert!(result.recovery_pending);
    assert!(!result.recovered);
    assert!(readonly.sync_required().unwrap());
    let error = icatalog_sync::dispatch_guarded(
        &mut readonly,
        "sync-check",
        &sync_params("http://127.0.0.1:1"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("sync-resolve --action recover"));
    drop(readonly);
    assert_eq!(std::fs::read(&path).unwrap(), main_before);

    let oversized = "p".repeat(40_000);
    let state = rusqlite::Connection::open(&companion).unwrap();
    state
        .execute(
            "UPDATE sync_recovery SET phase=?1 WHERE singleton=1",
            [&oversized],
        )
        .unwrap();
    drop(state);
    let mut readonly = Context::open_read_only(&path).unwrap();
    let error = icatalog_sync::dispatch_guarded(&mut readonly, "sync-resolve", &list).unwrap_err();
    assert!(error.to_string().contains("phase exceeds its size limit"));
    drop(readonly);
    assert_eq!(std::fs::read(&path).unwrap(), main_before);
    let state = rusqlite::Connection::open(&companion).unwrap();
    state
        .execute(
            "UPDATE sync_recovery SET phase='snapshot_ready' WHERE singleton=1",
            [],
        )
        .unwrap();
    state
        .execute(
            "UPDATE sync_recovery SET backup_path=?1 WHERE singleton=1",
            [vec![b'x'; 40_000]],
        )
        .unwrap();
    drop(state);
    let mut readonly = Context::open_read_only(&path).unwrap();
    let error = icatalog_sync::dispatch_guarded(&mut readonly, "sync-resolve", &list).unwrap_err();
    assert!(error.to_string().contains("backup path in recovery state"));
    drop(readonly);
    let state = rusqlite::Connection::open(&companion).unwrap();
    state
        .execute(
            "UPDATE sync_recovery SET backup_path=?1 WHERE singleton=1",
            [encode_recovery_path(&backup)],
        )
        .unwrap();
    drop(state);

    let state = rusqlite::Connection::open(&companion).unwrap();
    let oversized_name = "x".repeat(40_000);
    state
        .execute(
            "UPDATE sync_recovery SET staged_path=?1 WHERE singleton=1",
            [&oversized_name],
        )
        .unwrap();
    drop(state);
    let mut writable = Context::open_existing(&path).unwrap();
    let mut recover = Params::new();
    recover.set("action", "recover");
    let error =
        icatalog_sync::dispatch_guarded(&mut writable, "sync-resolve", &recover).unwrap_err();
    assert!(error.to_string().contains("staged snapshot name"));
    assert_eq!(std::fs::read(&path).unwrap(), main_before);
    drop(writable);
    let state = rusqlite::Connection::open(&companion).unwrap();
    state
        .execute(
            "UPDATE sync_recovery SET staged_path=?1 WHERE singleton=1",
            [stage.file_name().unwrap().to_str().unwrap()],
        )
        .unwrap();
    drop(state);

    let mut writable = Context::open_existing(&path).unwrap();
    let outcome = icatalog_sync::dispatch_guarded(&mut writable, "sync-resolve", &recover).unwrap();
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(result)) = outcome
    else {
        panic!("expected resolver recovery result")
    };
    assert!(result.recovered);
    assert!(!result.recovery_pending);
    assert_eq!(result.recovery_phase, None);
    assert!(!writable.sync_required().unwrap());
    assert_eq!(writable.catalog().replica_base().unwrap().unwrap().0, 1);
}

#[test]
fn untracked_check_preserves_a_latched_marker_and_rejects_corrupt_companion_state() {
    let dir = temp_dir("untracked-marker");
    let path = make_catalogue(&dir, "standalone.sqlite", "untracked", 0);
    let mut ctx = Context::open_existing(&path).unwrap();
    ctx.set_sync_required(true).unwrap();
    let before = std::fs::read(&path).unwrap();
    let result = sync_command(&mut ctx, "sync-check", &[("url", "http://127.0.0.1:1")]);
    assert!(
        matches!(result,icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Check(ref r)) if r.status==icatalog_engine::SyncCheckStatus::Untracked && r.sync_required)
    );
    assert!(ctx.sync_required().unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let companion = ctx.sync_state_path().unwrap();
    drop(ctx);
    std::fs::write(&companion, b"not a companion database").unwrap();
    let mut ctx = Context::open_existing(&path).unwrap();
    let mut params = Params::new();
    params.set("url", "http://127.0.0.1:1");
    assert!(icatalog_sync::dispatch_guarded(&mut ctx, "sync-check", &params).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn conflict_fields_can_be_chosen_independently_and_applied_with_sync() {
    let dir = temp_dir("field-conflict-resolution");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "field-a.sqlite", &url);
    let mut b = replica(&server, "field-b.sqlite", &url);
    command(
        &mut a,
        "edit",
        &[("id", "1"), ("rating", "5"), ("label", "10")],
    );
    command(
        &mut b,
        "edit",
        &[("id", "1"), ("rating", "2"), ("label", "8")],
    );
    sync(&mut a, &url);
    let report = sync(&mut b, &url);
    assert_eq!(report.conflicts, vec!["asset:one"]);
    let listed = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(result)) = listed
    else {
        panic!("expected resolver DTO")
    };
    let conflict = result.conflicts.first().unwrap();
    assert_eq!(conflict.display_name, "One.jpg");
    assert!(!result.all_choices_made);
    assert!(!result.all_choices_made);
    assert!(conflict.fields.iter().any(|f| f.field == "rating"));
    assert!(conflict.fields.iter().any(|f| f.field == "label"));
    assert!(conflict.shared.iter().any(|f| f.field == "keywords"));
    assert!(result.session_id.is_some());
    sync_command(
        &mut b,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", "asset:one"),
            ("field", "rating"),
            ("choice", "local"),
        ],
    );
    sync_command(
        &mut b,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", "asset:one"),
            ("field", "label"),
            ("choice", "server"),
        ],
    );
    let selected = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    assert!(matches!(
        selected,
        icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref result))
            if result.all_choices_made
    ));
    let selected = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    assert!(matches!(
        selected,
        icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref result))
            if result.all_choices_made
    ));
    let outcome = sync_command(
        &mut b,
        "sync-resolve",
        &[("action", "apply"), ("url", &url)],
    );
    assert!(matches!(
        outcome,
        icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(
            icatalog_engine::SyncResolveResult { applied: true, .. }
        ))
    ));
    assert_eq!(b.catalog().annotation(1).unwrap().unwrap().rating, 2);
    assert_eq!(b.catalog().annotation(1).unwrap().unwrap().label, 10);
    command(
        &mut b,
        "collection",
        &[
            ("action", "create-smart"),
            ("name", "Gray"),
            ("label", "10"),
        ],
    );
    assert!(sync(&mut b, &url).conflicts.is_empty());
    assert!(sync(&mut a, &url).conflicts.is_empty());
    let gray = a
        .catalog()
        .all_collections()
        .unwrap()
        .into_iter()
        .find(|collection| collection.name == "Gray")
        .unwrap();
    assert_eq!(gray.rules.unwrap().label, Some(10));
    assert_eq!(a.catalog().collection_assets(gray.id).unwrap(), vec![1]);
    assert!(!b.sync_required().unwrap());
    assert!(
        matches!(sync_command(&mut b,"sync-resolve",&[("action","list")]),icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref r)) if r.conflicts.is_empty())
    );
}

#[test]
fn resolver_list_is_paginated_and_stale_session_ids_are_rejected() {
    let dir = temp_dir("resolver-pagination-session");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "page-a.sqlite", &url);
    let mut b = replica(&server, "page-b.sqlite", &url);
    command(&mut a, "edit", &[("id", "1"), ("rating", "5")]);
    command(
        &mut a,
        "collection",
        &[("action", "rename"), ("id", "1"), ("name", "Server name")],
    );
    command(&mut b, "edit", &[("id", "1"), ("rating", "2")]);
    command(
        &mut b,
        "collection",
        &[("action", "rename"), ("id", "1"), ("name", "Local name")],
    );
    sync(&mut a, &url);
    sync(&mut b, &url);

    let first = sync_command(
        &mut b,
        "sync-resolve",
        &[("action", "list"), ("page-size", "1")],
    );
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(first)) = first else {
        panic!("expected resolver list page")
    };
    assert_eq!(first.total_conflicts, 2);
    assert_eq!(first.page, 0);
    assert_eq!(first.page_size, 1);
    assert_eq!(first.conflicts.len(), 1);
    let session = first.session_id.unwrap();
    let backup = first.recovery_backup.unwrap();
    assert!(backup.is_file());

    let second = sync_command(
        &mut b,
        "sync-resolve",
        &[("action", "list"), ("page", "1"), ("page-size", "1")],
    );
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(second)) = second
    else {
        panic!("expected second resolver list page")
    };
    assert_eq!(second.session_id.as_deref(), Some(session.as_str()));
    assert_eq!(second.conflicts.len(), 1);
    assert_ne!(first.conflicts[0].key, second.conflicts[0].key);

    let mut invalid = Params::new();
    invalid.set("action", "list").set("page-size", "201");
    assert!(icatalog_sync::dispatch_guarded(&mut b, "sync-resolve", &invalid).is_err());

    let connection = rusqlite::Connection::open(b.sync_state_path().unwrap()).unwrap();
    connection
        .execute("UPDATE sync_session SET session_id='rotated-session'", [])
        .unwrap();
    drop(connection);
    let mut stale = Params::new();
    stale
        .set("action", "show")
        .set("key", &first.conflicts[0].key)
        .set("session-id", &session);
    let error = icatalog_sync::dispatch_guarded(&mut b, "sync-resolve", &stale).unwrap_err();
    assert!(error.to_string().contains("session changed"));

    let local_bytes = std::fs::read(b.path()).unwrap();
    std::fs::remove_file(&backup).unwrap();
    let mut list = Params::new();
    list.set("action", "list");
    let error = icatalog_sync::dispatch_guarded(&mut b, "sync-resolve", &list).unwrap_err();
    assert!(error.to_string().contains("recovery backup is unavailable"));
    assert_eq!(std::fs::read(b.path()).unwrap(), local_bytes);
}

#[test]
fn stale_apply_preserves_server_collection_after_another_controller_changes_a_choice() {
    let dir = tempfile::tempdir().unwrap();
    let (server, url) = seed(dir.path());
    let mut local = replica(&server, "deleting.sqlite", &url);
    let mut canonical = Context::open_existing(&server).unwrap();
    command(
        &mut canonical,
        "collection",
        &[("action", "rename"), ("id", "1"), ("name", "New name")],
    );
    command(&mut canonical, "edit", &[("id", "1"), ("rating", "5")]);
    command(
        &mut local,
        "collection",
        &[("action", "delete"), ("id", "1")],
    );
    command(&mut local, "edit", &[("id", "1"), ("rating", "2")]);
    let report = sync(&mut local, &url);
    assert_eq!(report.conflicts.len(), 2);
    let backup = report.backup.unwrap();
    let draft = std::fs::read(&backup).unwrap();
    let key = format!(
        "collection:{}",
        canonical
            .catalog()
            .collection_uid_by_id(1)
            .unwrap()
            .unwrap()
    );
    sync_command(
        &mut local,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", &key),
            ("field", "existence"),
            ("choice", "server"),
        ],
    );
    sync_command(
        &mut local,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", "asset:one"),
            ("field", "rating"),
            ("choice", "server"),
        ],
    );
    let reviewed = resolve(&mut local, &[("action", "list"), ("page-size", "1")]).unwrap();
    assert_eq!(reviewed.conflicts[0].key, "asset:one");
    assert!(reviewed.all_choices_made);
    let session = reviewed.session_id.unwrap();
    let mut other = Context::open_existing(local.path()).unwrap();
    let changed = resolve(
        &mut other,
        &[
            ("action", "choose"),
            ("session-id", &session),
            ("key", &key),
            ("field", "existence"),
            ("choice", "local"),
        ],
    )
    .unwrap();
    assert_ne!(changed.session_id.as_deref(), Some(session.as_str()));
    for request in [
        vec![
            ("action", "list"),
            ("session-id", &session),
            ("page", "1"),
            ("page-size", "1"),
        ],
        vec![
            ("action", "choose"),
            ("session-id", &session),
            ("key", "asset:one"),
            ("field", "rating"),
            ("choice", "local"),
        ],
        vec![("action", "apply"), ("session-id", &session), ("url", &url)],
    ] {
        let error = resolve(&mut local, &request).unwrap_err();
        assert!(error.to_string().contains("session changed"), "{error}");
    }
    for ctx in [&local, &canonical] {
        assert_eq!(
            ctx.catalog().collection(1).unwrap().unwrap().name,
            "New name"
        );
        assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap().rating, 5);
    }
    assert_eq!(std::fs::read(backup).unwrap(), draft);
    let latest = resolve(&mut local, &[("action", "list")]).unwrap();
    assert_eq!(latest.session_id, changed.session_id);
    assert_eq!(
        latest.conflicts[0].fields[0].choice,
        Some(SyncChoice::Server)
    );
    assert_eq!(
        latest.conflicts[1].fields[0].choice,
        Some(SyncChoice::Local)
    );
}

#[test]
fn conflict_apply_refuses_catalogue_edits_made_after_review() {
    let dir = temp_dir("stale-conflict-review");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "stale-a.sqlite", &url);
    let mut b = replica(&server, "stale-b.sqlite", &url);
    command(&mut a, "edit", &[("id", "1"), ("rating", "5")]);
    command(&mut b, "edit", &[("id", "1"), ("rating", "2")]);
    sync(&mut a, &url);
    sync(&mut b, &url);
    sync_command(
        &mut b,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", "asset:one"),
            ("field", "rating"),
            ("choice", "local"),
        ],
    );
    let error = icatalog_engine::dispatch_guarded(
        &mut b,
        "edit",
        Params::new().set("assets", "2,1").set("rating", "4"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("finish sync recovery"));
    assert!(b.catalog().annotation(2).unwrap().is_none());
    // Simulate a client predating the engine guard to exercise Apply's
    // independent check of the reviewed value and revision.
    b.catalog()
        .connection()
        .execute("UPDATE annotation SET rating=4 WHERE asset_id=1", [])
        .unwrap();
    let listed = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(listed)) = listed
    else {
        panic!("expected resolver list")
    };
    let session = listed.session_id.unwrap();
    let error = {
        let mut params = Params::new();
        params
            .set("action", "apply")
            .set("url", &url)
            .set("session-id", &session);
        icatalog_sync::dispatch_guarded(&mut b, "sync-resolve", &params).unwrap_err()
    };
    assert!(error
        .to_string()
        .contains("changed since the conflict was reviewed"));
    assert_eq!(b.catalog().annotation(1).unwrap().unwrap().rating, 4);
    let listed = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    assert!(
        matches!(listed,icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref r)) if r.conflicts.iter().any(|c|c.key=="asset:one"))
    );
}

#[test]
fn conflict_apply_checks_values_after_waiting_for_catalogue_writer() {
    thread_local! {
        static WRITER: RefCell<Option<rusqlite::Connection>> = const { RefCell::new(None) };
    }

    let dir = temp_dir("conflict-apply-writer");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "writer-a.sqlite", &url);
    let mut b = replica(&server, "writer-b.sqlite", &url);
    command(&mut a, "edit", &[("id", "1"), ("rating", "5")]);
    command(&mut b, "edit", &[("id", "1"), ("rating", "2")]);
    sync(&mut a, &url);
    let backup = sync(&mut b, &url).backup.unwrap();
    let listed = sync_command(
        &mut b,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", "asset:one"),
            ("field", "rating"),
            ("choice", "local"),
        ],
    );
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(listed)) = listed
    else {
        panic!("expected saved choice")
    };
    let mut params = Params::new();
    params
        .set("action", "apply")
        .set("url", &url)
        .set("session-id", listed.session_id.unwrap());

    let writer = rusqlite::Connection::open(b.path()).unwrap();
    writer
        .execute_batch("BEGIN IMMEDIATE; UPDATE annotation SET rating=4 WHERE asset_id=1")
        .unwrap();
    WRITER.set(Some(writer));
    b.catalog()
        .connection()
        .busy_handler(Some(|_| {
            WRITER
                .take()
                .is_some_and(|writer| writer.execute_batch("COMMIT").is_ok())
        }))
        .unwrap();
    let result = icatalog_sync::dispatch_guarded(&mut b, "sync-resolve", &params);
    assert!(WRITER.take().is_none(), "Apply must contend for the writer");
    let error = result.unwrap_err();
    assert!(error
        .to_string()
        .contains("changed since the conflict was reviewed"));
    assert_eq!(b.catalog().annotation(1).unwrap().unwrap().rating, 4);
    assert_eq!(
        Context::open_read_only(backup)
            .unwrap()
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        2
    );
    let listed = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    assert!(
        matches!(listed,icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref r)) if r.recovery_phase.as_deref()==Some("conflicts"))
    );
}

#[test]
fn prepared_conflict_resolution_rejects_choice_changes_until_retry_finishes() {
    let dir = temp_dir("pending-resolution-choice");
    let (server, url) = seed(&dir);
    let mut a = replica(&server, "pending-a.sqlite", &url);
    let mut b = replica(&server, "pending-b.sqlite", &url);
    command(&mut a, "edit", &[("id", "1"), ("rating", "5")]);
    command(&mut b, "edit", &[("id", "1"), ("rating", "2")]);
    sync(&mut a, &url);
    sync(&mut b, &url);
    sync_command(
        &mut b,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", "asset:one"),
            ("field", "rating"),
            ("choice", "local"),
        ],
    );
    let state = rusqlite::Connection::open(b.sync_state_path().unwrap()).unwrap();
    state
        .execute(
            "UPDATE sync_recovery SET phase='applying' WHERE singleton=1",
            [],
        )
        .unwrap();
    drop(state);
    let listed = sync_command(&mut b, "sync-resolve", &[("action", "list")]);
    let icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(listed)) = listed
    else {
        panic!("expected resolver list")
    };
    let mut params = Params::new();
    params
        .set("action", "choose")
        .set("key", "asset:one")
        .set("field", "rating")
        .set("choice", "server")
        .set("session-id", listed.session_id.unwrap());
    let error = icatalog_sync::dispatch_guarded(&mut b, "sync-resolve", &params).unwrap_err();
    assert!(error.to_string().contains("retry apply before changing"));
    let listed = sync_command(
        &mut b,
        "sync-resolve",
        &[("action", "show"), ("key", "asset:one")],
    );
    assert!(
        matches!(listed,icatalog_engine::Outcome::Sync(icatalog_engine::SyncOutcome::Resolve(ref r)) if r.conflicts[0].fields[0].choice==Some(icatalog_engine::SyncChoice::Local))
    );
}

#[test]
fn sync_progress_reports_download_chunks_and_completion() {
    let dir = temp_dir("sync-progress");
    let (server, url) = seed(&dir);
    let mut local = replica(&server, "progress.sqlite", &url);
    let mut server_ctx = Context::open(&server).unwrap();
    command(&mut server_ctx, "edit", &[("id", "1"), ("rating", "4")]);
    drop(server_ctx);
    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = events.clone();
    local.set_progress_sink(Some(std::sync::Arc::new(move |event| {
        sink.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(event);
    })));
    sync(&mut local, &url);
    let events = events
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let downloaded = events
        .iter()
        .find(|event| {
            event.phase == icatalog_engine::SyncPhase::Downloading && event.completed.is_some()
        })
        .expect("download byte progress");
    assert!(downloaded.total.is_none_or(|total| {
        downloaded
            .completed
            .is_some_and(|completed| completed <= total)
    }));
    assert!(events
        .iter()
        .any(|event| event.phase == icatalog_engine::SyncPhase::Complete
            && event.completed == event.total));
}

#[test]
fn transport_reports_content_length_and_rejects_oversized_response() {
    fn serve_once(body: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request).unwrap();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        });
        format!("http://{address}/info")
    }
    let url = serve_once(b"hello".to_vec());
    let mut progress = Vec::new();
    let response = UreqTransport::new()
        .get_with_progress(&url, &mut |done, total| progress.push((done, total)))
        .unwrap();
    assert_eq!(response.body, b"hello");
    assert!(progress.contains(&(5, Some(5))));

    let url = serve_once(vec![b'x'; 8193]);
    assert!(matches!(
        UreqTransport::new().get_with_progress(&url, &mut |_, _| {}),
        Err(icatalog_sync::SyncError::Protocol(_))
    ));

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 1024];
        let _ = stream.read(&mut request).unwrap();
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: unusable\r\nConnection: close\r\n\r\nhello",
            )
            .unwrap();
    });
    let mut progress = Vec::new();
    let response = UreqTransport::new()
        .get_with_progress(&format!("http://{address}/snapshot"), &mut |done, total| {
            progress.push((done, total));
        })
        .unwrap();
    assert_eq!(response.body, b"hello");
    assert_eq!(response.header("Content-Length"), None);
    assert!(progress.contains(&(5, None)));
}

struct LostReply {
    lost: Cell<bool>,
}
impl Transport for LostReply {
    fn get(&self, url: &str) -> icatalog_sync::Result<HttpResponse> {
        UreqTransport::new().get(url)
    }
    fn post(&self, url: &str, body: &[u8]) -> icatalog_sync::Result<HttpResponse> {
        let r = UreqTransport::new().post(url, body)?;
        if !self.lost.replace(true) {
            return Err(icatalog_sync::SyncError::Unreachable(
                "lost reply after commit".into(),
            ));
        }
        Ok(r)
    }
}
#[test]
fn retry_after_lost_commit_response_is_idempotent_and_preserves_pending_work() {
    let dir = temp_dir("retry");
    let (server, url) = seed(&dir);
    let mut c = replica(&server, "c.sqlite", &url);
    command(&mut c, "edit", &[("id", "1"), ("rating", "5")]);
    let t = LostReply {
        lost: Cell::new(false),
    };
    assert!(client::sync_once(&mut c, &t, &url).is_err());
    let committed = generation(&server);
    assert_eq!(c.catalog().annotation(1).unwrap().unwrap().rating, 5);
    let r = client::sync_once(&mut c, &t, &url).unwrap();
    assert!(r.conflicts.is_empty());
    assert_eq!(generation(&server), committed);
    assert_eq!(sync(&mut c, &url).action, SyncAction::UpToDate);
}

#[test]
fn lost_upload_reply_then_undo_survives_reopen_and_another_failed_retry() {
    let dir = temp_dir("undo-after-post");
    let (server, url) = seed(&dir);
    let mut c = replica(&server, "c.sqlite", &url);
    command(&mut c, "edit", &[("id", "1"), ("rating", "5")]);
    let t = LostReply {
        lost: Cell::new(false),
    };
    assert!(matches!(
        client::sync_once(&mut c, &t, &url),
        Err(icatalog_sync::SyncError::Unreachable(_))
    ));
    drop(c);
    let mut c = Context::open_existing(dir.join("c.sqlite")).unwrap();
    command(&mut c, "edit", &[("id", "1"), ("rating", "0")]);
    command(&mut c, "edit", &[("id", "2"), ("rating", "3")]);
    t.lost.set(false);
    assert!(client::sync_once(&mut c, &t, &url).is_err());
    let committed = generation(&server);
    let Outcome::Sync(SyncOutcome::Check(check)) =
        sync_command(&mut c, "sync-check", &[("url", &url)])
    else {
        panic!("expected pending edits")
    };
    assert_eq!(check.pending.len(), 2);
    let Outcome::Sync(SyncOutcome::Run(run)) = sync_command(&mut c, "sync", &[("url", &url)])
    else {
        panic!("expected sync result")
    };
    assert_eq!(generation(&server), committed);
    assert_eq!(run.conflicts.len(), 1);
    assert_eq!(run.conflicts[0].key, "asset:one");
    let field = &run.conflicts[0].fields[0];
    assert_eq!(field.field, "rating");
    assert_eq!(field.local, SyncValue::Integer(0));
    assert_eq!(field.server, SyncValue::Integer(5));
    let backup = Context::open_read_only(run.backup.unwrap()).unwrap();
    assert_eq!(backup.catalog().annotation(1).unwrap().unwrap().rating, 0);
    assert_eq!(c.catalog().annotation(1).unwrap().unwrap().rating, 5);
    sync_command(
        &mut c,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", "asset:one"),
            ("field", "rating"),
            ("choice", "local"),
        ],
    );
    let choices = resolve(&mut c, &[("action", "list")]).unwrap();
    assert!(choices.all_choices_made);
    let err = client::sync_once(&mut c, &t, &url).unwrap_err();
    assert!(err.to_string().contains("unresolved sync conflicts"));
    assert_eq!(choices, resolve(&mut c, &[("action", "list")]).unwrap());
    sync_command(
        &mut c,
        "sync-resolve",
        &[("action", "apply"), ("url", &url)],
    );
    let server = Context::open_read_only(server).unwrap();
    assert_eq!(server.catalog().annotation(1).unwrap().unwrap().rating, 0);
    assert_eq!(server.catalog().annotation(2).unwrap().unwrap().rating, 3);
    assert_eq!(sync(&mut c, &url).action, SyncAction::UpToDate);
}

#[test]
fn deleting_a_new_collection_after_lost_reply_requires_an_explicit_choice() {
    let dir = temp_dir("undo-created-collection");
    let (server, url) = seed(&dir);
    let mut c = replica(&server, "c.sqlite", &url);
    command(
        &mut c,
        "collection",
        &[("action", "create"), ("name", "Temporary")],
    );
    let t = LostReply {
        lost: Cell::new(false),
    };
    assert!(client::sync_once(&mut c, &t, &url).is_err());
    command(&mut c, "collection", &[("action", "delete"), ("id", "3")]);
    // Reuse the numeric ID locally. Only the original UID is in dispute.
    command(
        &mut c,
        "collection",
        &[("action", "create"), ("name", "Replacement")],
    );
    assert_eq!(
        c.catalog().collection(3).unwrap().unwrap().name,
        "Replacement"
    );
    let report = sync(&mut c, &url);
    assert_eq!(report.conflicts.len(), 1);
    let list = resolve(&mut c, &[("action", "list")]).unwrap();
    let conflict = &list.conflicts[0];
    assert_eq!(conflict.display_name, "Temporary");
    assert_eq!(conflict.fields[0].field, "existence");
    assert_eq!(c.catalog().all_collections().unwrap().len(), 4);
    sync_command(
        &mut c,
        "sync-resolve",
        &[
            ("action", "choose"),
            ("key", &conflict.key),
            ("field", "existence"),
            ("choice", "local"),
        ],
    );
    sync_command(
        &mut c,
        "sync-resolve",
        &[("action", "apply"), ("url", &url)],
    );
    let collections = Context::open_read_only(server)
        .unwrap()
        .catalog()
        .all_collections()
        .unwrap();
    assert!(collections.iter().any(|c| c.name == "Replacement"));
    assert!(!collections.iter().any(|c| c.name == "Temporary"));
}

#[test]
fn uncommitted_upload_then_undo_needs_no_choice_and_clears_retry_keys() {
    struct BeforePost;
    impl Transport for BeforePost {
        fn get(&self, url: &str) -> icatalog_sync::Result<HttpResponse> {
            UreqTransport::new().get(url)
        }
        fn post(&self, _: &str, _: &[u8]) -> icatalog_sync::Result<HttpResponse> {
            Err(icatalog_sync::SyncError::Unreachable(
                "before commit".into(),
            ))
        }
    }
    let dir = temp_dir("undo-before-post");
    let (server, url) = seed(&dir);
    let mut c = replica(&server, "c.sqlite", &url);
    let before = generation(&server);
    command(&mut c, "edit", &[("id", "1"), ("rating", "5")]);
    assert!(client::sync_once(&mut c, &BeforePost, &url).is_err());
    command(&mut c, "edit", &[("id", "1"), ("rating", "0")]);
    let report = sync(&mut c, &url);
    assert!(report.conflicts.is_empty());
    assert_eq!(report.sent_bytes, 0);
    assert_eq!(generation(&server), before);
    assert_eq!(sync(&mut c, &url).action, SyncAction::UpToDate);
}

struct ScriptedTransport {
    queue: RefCell<VecDeque<HttpResponse>>,
}
impl Transport for ScriptedTransport {
    fn get(&self, _: &str) -> icatalog_sync::Result<HttpResponse> {
        self.queue
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| icatalog_sync::SyncError::Protocol("unexpected GET".into()))
    }
    fn post(&self, _: &str, _: &[u8]) -> icatalog_sync::Result<HttpResponse> {
        panic!("an unbased client must never upload")
    }
}
fn response(id: &str, generation: i64, body: Vec<u8>) -> HttpResponse {
    HttpResponse {
        status: 200,
        headers: [
            ("x-catalogue-id".into(), id.into()),
            ("x-generation".into(), generation.to_string()),
        ]
        .into(),
        body,
    }
}
fn info_response(id: &str, generation: i64) -> HttpResponse {
    HttpResponse {
        status: 200,
        headers: Default::default(),
        body: format!("protocol=2\nid={id}\ngeneration={generation}\n").into_bytes(),
    }
}

#[test]
fn invalid_snapshot_or_header_leaves_local_untouched_and_removes_temporary_files() {
    let dir = temp_dir("bad-download");
    let local = make_catalogue(&dir, "local.sqlite", "test", 0);
    let good = make_catalogue(&dir, "download.sqlite", "test", 1);
    for body in [b"not sqlite".to_vec(), std::fs::read(good).unwrap()] {
        let t = ScriptedTransport {
            queue: RefCell::new(vec![info_response("test", 2), response("test", 2, body)].into()),
        };
        let mut c = Context::open(&local).unwrap();
        assert!(client::sync_once(&mut c, &t, "http://example").is_err());
        assert_eq!(c.catalog().generation().unwrap(), Some(0));
        assert!(!c.catalog().is_replica().unwrap());
        assert!(temp_files(&dir).is_empty());
    }
}
#[test]
fn first_sync_preserves_unknown_local_edits_and_never_uploads_media() {
    let dir = temp_dir("bootstrap");
    let (server, url) = seed(&dir);
    let local = server.with_file_name("local.sqlite");
    copy_live_server(&server, &local);
    let mut c = Context::open(&local).unwrap();
    c.catalog()
        .connection()
        .execute_batch(
            "INSERT INTO asset(uid,name,path) VALUES('private','Private','/synthetic/private');",
        )
        .unwrap();
    command(&mut c, "edit", &[("id", "1"), ("rating", "3")]);
    let r = sync(&mut c, &url);
    assert_eq!(r.sent_bytes, 0);
    let backup = Context::open(r.backup.unwrap()).unwrap();
    assert!(backup.catalog().asset_by_uid("private").unwrap().is_some());
    assert_eq!(backup.catalog().annotation(1).unwrap().unwrap().rating, 3);
    assert!(c.catalog().asset_by_uid("private").unwrap().is_none());
    let nas = Context::open(server).unwrap();
    assert!(nas.catalog().asset_by_uid("private").unwrap().is_none());
    assert!(c
        .catalog()
        .connection()
        .execute(
            "INSERT INTO asset(uid,name,path) VALUES('blocked','B','/b')",
            []
        )
        .is_err());
}

#[test]
fn snapshot_uploads_are_retired_and_wrong_ids_and_invalid_batches_do_not_write() {
    let dir = temp_dir("retired");
    let (server, url) = seed(&dir);
    let before = generation(&server);
    let t = UreqTransport::new();
    assert_eq!(
        t.post(&format!("{url}/catalogue?expected=0"), b"hostile")
            .unwrap()
            .status,
        405
    );
    assert_eq!(
        t.post(&format!("{url}/annotations"), b"hostile")
            .unwrap()
            .status,
        400
    );
    let body = icatalog_sync::delta::encode("wrong", &[]).unwrap();
    assert_eq!(
        t.post(&format!("{url}/annotations"), &body).unwrap().status,
        400
    );
    assert_eq!(generation(&server), before);
}

#[test]
fn offline_is_deferred_not_fatal() {
    // A port with nothing listening.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let dir = temp_dir("offline");
    let local = make_catalogue(&dir, "local.sqlite", "cat-offline", 0);
    let mut ctx = Context::open(&local).unwrap();
    let url = format!("http://127.0.0.1:{port}");
    let out = icatalog_sync::dispatch_guarded(&mut ctx, "sync", &sync_params(&url)).unwrap();
    assert!(out.render().contains("deferred"), "{}", out.render());
    assert_eq!(ctx.catalog().generation().unwrap(), Some(0));
}

#[test]
fn hostile_params_never_panic() {
    let dir = temp_dir("hostile");
    let local = make_catalogue(&dir, "local.sqlite", "cat-hostile", 0);
    let mut ctx = Context::open(&local).unwrap();

    let mut urls: Vec<String> = [
        "",
        " ",
        "http://",
        "ftp://nas",
        "https://127.0.0.1:1",
        "http://127.0.0.1:1",
        "http://127.0.0.1:0",
        "file:///etc/passwd",
        "http://exa mple.com",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    urls.push("http://127.0.0.1\0:80".to_owned());
    urls.push("http://127.0.0.1\n:80".to_owned());
    urls.push("h".repeat(4096));

    for url in &urls {
        let p = sync_params(url);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            icatalog_sync::dispatch_guarded(&mut ctx, "sync", &p)
        }));
        assert!(r.is_ok(), "panicked on url {url:?}");
        let destination = dir.join("hostile-clone.sqlite");
        let mut clone = Context::for_destination(&destination).unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            icatalog_sync::dispatch_guarded(&mut clone, "clone", &p)
        }));
        assert!(result.is_ok(), "clone panicked on URL {url:?}");
        assert!(result.unwrap().is_err());
        assert!(!destination.exists());
    }

    // Only invalid ports reach binding; a valid port would block, so avoid it.
    for port in ["", " ", "abc", "0", "-1", "65536", "999999999999", "1e9"] {
        let mut p = Params::new();
        p.set("port", port);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            icatalog_sync::dispatch_guarded(&mut ctx, "serve", &p)
        }));
        assert!(r.is_ok(), "panicked on port {port:?}");
        assert!(r.unwrap().is_err(), "port {port:?} should be rejected");
    }
    assert!(icatalog_sync::dispatch_guarded(&mut ctx, "serve", &Params::new()).is_err());
}

fn start_block_fixture(dir: &Path, count: usize) -> (PathBuf, String) {
    let server = make_catalogue(dir, "server.sqlite", "test", 0);
    let c = Context::open(&server).unwrap();
    c.catalog().connection().execute_batch(&format!("BEGIN; WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<{count}) INSERT INTO asset(uid,path,name) SELECT 'scale-'||x,'/synthetic/'||x,'image-'||x FROM n; INSERT INTO thumbnail(asset_id,size_class,format,bytes,source,orientation_applied,width,height,generator_version) SELECT id,256,'jpeg',zeroblob(1024),'synthetic',0,8,8,1 FROM asset; COMMIT;")).unwrap();
    drop(c);
    let url = format!("http://127.0.0.1:{}", start_server(server.clone()));
    (server, url)
}

struct FullPull;
impl Transport for FullPull {
    fn get(&self, url: &str) -> icatalog_sync::Result<HttpResponse> {
        let mut resp = UreqTransport::new().get(url)?;
        if url.ends_with("/info") {
            let body = std::str::from_utf8(&resp.body).unwrap();
            resp.body = body
                .lines()
                .filter(|line| !line.starts_with("incremental="))
                .collect::<Vec<_>>()
                .join("\n")
                .into_bytes();
        } else {
            assert!(url.ends_with("/catalogue"));
        }
        Ok(resp)
    }

    fn post(&self, url: &str, body: &[u8]) -> icatalog_sync::Result<HttpResponse> {
        UreqTransport::new().post(url, body)
    }
}

#[test]
#[ignore = "10,000-asset snapshot and annotation round trip; run task test:scale"]
fn large_snapshot_round_trip() {
    let dir = temp_dir("scale");
    let (server, url) = start_block_fixture(&dir, 10_000);
    let mut a = replica(&server, "a.sqlite", &url);
    let mut b = replica(&server, "b.sqlite", &url);
    let mut legacy = replica(&server, "legacy.sqlite", &url);
    command(&mut a, "edit", &[("id", "1"), ("rating", "5")]);
    let r = sync(&mut a, &url);
    assert!(r.sent_bytes < 1024);
    let now = std::time::Instant::now();
    let incremental = sync(&mut b, &url);
    let elapsed = now.elapsed();
    let now = std::time::Instant::now();
    let full = client::sync_once(&mut legacy, &FullPull, &url).unwrap();
    println!(
        "Incremental {} bytes in {elapsed:?}. Full {} bytes in {:?}.",
        incremental.bytes,
        full.bytes,
        now.elapsed()
    );
    assert!(incremental.incremental && !full.incremental);
    assert_eq!(incremental.snapshot_bytes, full.bytes);
    assert!(incremental.bytes * 10 <= full.bytes);
    assert_eq!(b.catalog().stats().unwrap().assets, 10000);
    assert_eq!(b.catalog().annotation(1).unwrap().unwrap().rating, 5);
    assert_eq!(
        b.catalog().replica_base().unwrap(),
        legacy.catalog().replica_base().unwrap()
    );
    let idle = sync(&mut b, &url);
    assert_eq!(idle.action, SyncAction::UpToDate);
    assert_eq!(idle.bytes, 0);
}

#[test]
fn rejected_block_transfer_preserves_local_draft_and_stale_manifest_falls_back() {
    let dir = temp_dir("block-retry");
    let (server, url) = start_block_fixture(&dir, 512);
    let mut local = replica(&server, "client.sqlite", &url);
    command(&mut local, "edit", &[("id", "1"), ("rating", "5")]);
    let baseline = local.catalog().replica_base().unwrap();
    let original = std::fs::read(local.path()).unwrap();

    enum Fault<'a> {
        Corrupt,
        Interrupted,
        Superseded(&'a Path),
    }

    impl Transport for Fault<'_> {
        fn get(&self, url: &str) -> icatalog_sync::Result<HttpResponse> {
            UreqTransport::new().get(url)
        }
        fn post(&self, url: &str, body: &[u8]) -> icatalog_sync::Result<HttpResponse> {
            let http = UreqTransport::new();
            let Some(base) = url.strip_suffix("/catalogue/blocks") else {
                return http.post(url, body);
            };
            match self {
                Self::Corrupt => {
                    let mut resp = http.post(url, body)?;
                    assert_eq!(resp.status, 200);
                    *resp.body.first_mut().unwrap() ^= 1;
                    Ok(resp)
                }
                Self::Interrupted => {
                    Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into())
                }
                Self::Superseded(server) => {
                    let mut nas = Context::open(server).unwrap();
                    command(&mut nas, "edit", &[("id", "2"), ("rating", "4")]);
                    assert_eq!(http.get(&format!("{base}/catalogue/manifest"))?.status, 200);
                    let resp = http.post(url, body)?;
                    assert_eq!(resp.status, 409);
                    Ok(resp)
                }
            }
        }
    }

    for fault in [Fault::Corrupt, Fault::Interrupted] {
        assert!(client::sync_once(&mut local, &fault, &url).is_err());
        assert_eq!(std::fs::read(local.path()).unwrap(), original);
        assert_eq!(local.catalog().replica_base().unwrap(), baseline);
        assert_eq!(local.catalog().annotation(1).unwrap().unwrap().rating, 5);
    }
    let report = client::sync_once(&mut local, &Fault::Superseded(&server), &url).unwrap();
    assert!(!report.incremental);
    assert!(report.bytes > report.snapshot_bytes);
    assert_eq!(local.catalog().annotation(1).unwrap().unwrap().rating, 5);
    assert_eq!(local.catalog().annotation(2).unwrap().unwrap().rating, 4);
    assert_eq!(std::fs::read(report.backup.unwrap()).unwrap(), original);
}

#[test]
fn low_block_reuse_uses_full_snapshot() {
    let dir = temp_dir("low-block-reuse");
    let (server, url) = start_block_fixture(&dir, 1);
    let mut local = replica(&server, "client.sqlite", &url);
    let nas = Context::open(&server).unwrap();
    nas.catalog()
        .connection()
        .execute(
            "UPDATE thumbnail SET bytes=randomblob(2097152) WHERE asset_id=1",
            [],
        )
        .unwrap();

    let report = sync(&mut local, &url);
    assert!(!report.incremental);
    assert!(
        report.bytes > report.snapshot_bytes,
        "includes manifest bytes"
    );
    let bytes: i64 = local
        .catalog()
        .connection()
        .query_row(
            "SELECT length(bytes) FROM thumbnail WHERE asset_id=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(bytes, 2_097_152);
}

#[cfg(unix)]
#[test]
fn incremental_pull_rechecks_path_before_writing_backup() {
    use std::sync::Arc;

    let dir = temp_dir("incremental-path-race");
    let (server, url) = start_block_fixture(&dir, 512);
    let path = dir.join("local.sqlite");
    let saved = dir.join("saved.sqlite");
    let replacement = make_catalogue(&dir, "replacement.sqlite", "test", 0);
    let replacement_bytes = std::fs::read(&replacement).unwrap();
    let mut local = Context::for_destination(&path).unwrap();
    icatalog_sync::clone_catalogue(&mut local, &UreqTransport::new(), &url).unwrap();
    let original = std::fs::read(&path).unwrap();
    let mut nas = Context::open(&server).unwrap();
    command(&mut nas, "edit", &[("id", "1"), ("rating", "5")]);
    local.set_progress_sink(Some(Arc::new({
        let path = path.clone();
        let saved = saved.clone();
        move |progress| {
            if progress.phase == icatalog_engine::SyncPhase::Comparing {
                std::fs::rename(&path, &saved).unwrap();
                std::fs::rename(&replacement, &path).unwrap();
            }
        }
    })));
    let error = client::sync_once(&mut local, &UreqTransport::new(), &url).unwrap_err();
    assert!(
        error.to_string().contains("local catalogue file changed"),
        "{error}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), replacement_bytes);
    assert_eq!(std::fs::read(&saved).unwrap(), original);
    assert!(!local.sync_state_path().unwrap().exists());
    assert!(temp_files(&dir).is_empty());
    assert!(!std::fs::read_dir(&dir).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".rejected-")
    }));
}

fn bmp() -> Vec<u8> {
    let mut b = vec![0; 246];
    b[0..2].copy_from_slice(b"BM");
    b[2..6].copy_from_slice(&246u32.to_le_bytes());
    b[10..14].copy_from_slice(&54u32.to_le_bytes());
    b[14..18].copy_from_slice(&40u32.to_le_bytes());
    b[18..22].copy_from_slice(&8u32.to_le_bytes());
    b[22..26].copy_from_slice(&8u32.to_le_bytes());
    b[26..28].copy_from_slice(&1u16.to_le_bytes());
    b[28..30].copy_from_slice(&24u16.to_le_bytes());
    b[54..].fill(90);
    b
}

fn apply_source(context: &mut Context, args: &[(&str, &str)]) {
    let mut params = Params::new();
    for (name, value) in args {
        params.set(*name, *value);
    }
    let preview = icatalog_engine::dispatch(context, "source", &params).unwrap();
    let icatalog_engine::Outcome::Table { rows, .. } = preview else {
        panic!("expected source change preview");
    };
    let token = rows
        .iter()
        .find(|row| row.first().is_some_and(|key| key == "confirm"))
        .and_then(|row| row.get(1))
        .unwrap();
    params.set("confirm", token);
    icatalog_engine::dispatch(context, "source", &params).unwrap();
}

fn resolve(
    context: &mut Context,
    args: &[(&str, &str)],
) -> icatalog_engine::Result<SyncResolveResult> {
    let mut params = Params::new();
    for (name, value) in args {
        params.set(*name, *value);
    }
    let Outcome::Sync(SyncOutcome::Resolve(result)) =
        icatalog_sync::dispatch_guarded(context, "sync-resolve", &params)?
    else {
        panic!("expected resolver outcome");
    };
    Ok(result)
}

#[test]
fn canonical_source_changes_replicate_and_removal_preserves_a_conflicting_edit() {
    let dir = temp_dir("canonical-source-management");
    let path = make_catalogue(&dir, "server.sqlite", "test", 0);
    let old = dir.join("old");
    let new = dir.join("new");
    std::fs::create_dir(&old).unwrap();
    std::fs::write(old.join("generated.bmp"), bmp()).unwrap();
    let mut server = Context::open(&path).unwrap();
    command(&mut server, "import", &[("path", old.to_str().unwrap())]);
    let asset = server.catalog().asset(1).unwrap().unwrap();
    let url = format!("http://127.0.0.1:{}", start_server(path.clone()));
    let mut local = Context::for_destination(dir.join("replica.sqlite")).unwrap();
    icatalog_sync::clone_catalogue(&mut local, &UreqTransport::new(), &url).unwrap();

    command(&mut local, "source", &[("action", "list")]);
    command(&mut local, "source", &[("action", "show"), ("id", "1")]);
    let before = std::fs::read(local.path()).unwrap();
    for (action, option, value) in [
        ("rename", "name", "Replica name"),
        ("relink", "path", old.to_str().unwrap()),
        ("forget", "assets", "remove"),
    ] {
        let mut params = Params::new();
        params
            .set("action", action)
            .set("id", "1")
            .set(option, value);
        if action != "rename" {
            params.set("confirm", "0".repeat(64));
        }
        let error = icatalog_engine::dispatch(&mut local, "source", &params).unwrap_err();
        assert!(error.to_string().contains("replica"), "{error}");
    }
    assert_eq!(std::fs::read(local.path()).unwrap(), before);

    command(
        &mut server,
        "source",
        &[("action", "rename"), ("id", "1"), ("name", "Moved source")],
    );
    std::fs::rename(old, &new).unwrap();
    apply_source(
        &mut server,
        &[
            ("action", "relink"),
            ("id", "1"),
            ("path", new.to_str().unwrap()),
        ],
    );
    let report = sync(&mut local, &url);
    assert!(matches!(report.action, SyncAction::Pulled { .. }));
    assert!(report.conflicts.is_empty());
    let source = local.catalog().source(1).unwrap().unwrap();
    assert_eq!(source.label, "Moved source");
    let moved = local.catalog().asset(asset.id).unwrap().unwrap();
    assert_eq!(moved.uid, asset.uid);
    assert_eq!(
        Path::new(&moved.path).canonicalize().unwrap(),
        new.join("generated.bmp").canonicalize().unwrap()
    );

    command(
        &mut local,
        "edit",
        &[
            ("id", "1"),
            ("rating", "5"),
            ("label", "3"),
            ("keyword", "offline"),
        ],
    );
    let local_path = local.path().to_path_buf();
    let draft = std::fs::read(&local_path).unwrap();
    apply_source(
        &mut server,
        &[("action", "forget"), ("id", "1"), ("assets", "remove")],
    );
    let key = format!("asset:{}", asset.uid);

    // A journal write failure must leave the catalogue that owns the draft in place.
    local.set_sync_required(true).unwrap();
    let companion = local.sync_state_path().unwrap();
    let journal = rusqlite::Connection::open(&companion).unwrap();
    journal
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS sync_conflict(
                key TEXT PRIMARY KEY, local_record BLOB NOT NULL, server_record BLOB NOT NULL
             );
             CREATE TRIGGER fail_conflict_insert BEFORE INSERT ON sync_conflict
             BEGIN SELECT RAISE(ABORT, 'failed to save reviewed draft'); END;",
        )
        .unwrap();
    drop(journal);
    let error = client::sync_once(&mut local, &UreqTransport::new(), &url).unwrap_err();
    assert!(
        error.to_string().contains("failed to save reviewed draft"),
        "{error}"
    );
    assert_eq!(std::fs::read(&local_path).unwrap(), draft);
    let journal = rusqlite::Connection::open(&companion).unwrap();
    journal
        .execute_batch("DROP TRIGGER fail_conflict_insert;")
        .unwrap();
    drop(journal);

    let report = sync(&mut local, &url);
    assert_eq!(report.conflicts, [key.as_str()]);
    let backup = report.backup.unwrap();
    assert_eq!(std::fs::read(&backup).unwrap(), draft);
    drop(local);

    // Recreate both filesystem states on either side of the atomic swap.
    let journal = rusqlite::Connection::open(&companion).unwrap();
    let stage_name: String = journal
        .query_row("SELECT staged_path FROM sync_recovery", [], |row| {
            row.get(0)
        })
        .unwrap();
    let stage = dir.join(stage_name);
    std::fs::copy(&local_path, &stage).unwrap();
    std::fs::write(&local_path, &draft).unwrap();
    for installed in [false, true] {
        journal
            .execute("UPDATE sync_recovery SET phase='snapshot_ready'", [])
            .unwrap();
        let mut local = Context::open_existing(&local_path).unwrap();
        assert_eq!(
            local.catalog().asset_by_uid(&asset.uid).unwrap().is_none(),
            installed
        );
        assert_eq!(
            resolve(&mut local, &[("action", "list")])
                .unwrap()
                .recovery_phase
                .as_deref(),
            Some("snapshot_ready")
        );
        let recovered = resolve(&mut local, &[("action", "recover")]).unwrap();
        assert!(recovered.recovered);
        assert_eq!(recovered.recovery_phase.as_deref(), Some("conflicts"));
        assert_eq!(recovered.conflicts[0].key, key);
        assert!(local.sync_required().unwrap());
        assert!(local.catalog().asset_by_uid(&asset.uid).unwrap().is_none());
    }
    drop(journal);

    let mut local = Context::open_existing(&local_path).unwrap();
    assert!(local.catalog().asset_by_uid(&asset.uid).unwrap().is_none());
    assert!(local.sync_required().unwrap());
    let listed = resolve(&mut local, &[("action", "list")]).unwrap();
    assert_eq!(listed.recovery_backup.as_deref(), Some(backup.as_path()));
    let session = listed.session_id.unwrap();
    let details = resolve(
        &mut local,
        &[("action", "show"), ("session-id", &session), ("key", &key)],
    )
    .unwrap();
    let [conflict] = details.conflicts.as_slice() else {
        panic!("expected one deleted asset conflict");
    };
    assert_eq!(conflict.key, key);
    assert_eq!(conflict.display_name, "generated.bmp");
    assert_eq!(conflict.fields.len(), 1);
    assert_eq!(conflict.fields[0].field, "existence");
    assert_eq!(conflict.fields[0].choice, None);
    let values: Vec<_> = conflict
        .absent_server_draft
        .as_ref()
        .unwrap()
        .iter()
        .map(|field| (field.field.as_str(), field.value.clone()))
        .collect();
    assert!(values.contains(&("rating", SyncValue::Integer(5))));
    assert!(values.contains(&("label", SyncValue::Integer(3))));
    assert!(values.contains(&("keywords", SyncValue::Set(vec!["offline".into()]))));

    let apply = [
        ("action", "apply"),
        ("session-id", session.as_str()),
        ("url", &url),
    ];
    assert!(resolve(&mut local, &apply).is_err());
    assert!(resolve(
        &mut local,
        &[
            ("action", "apply"),
            ("session-id", "stale-session"),
            ("url", &url)
        ]
    )
    .is_err());
    for (session_id, field, choice) in [
        ("stale-session", "existence", "server"),
        (&session, "existence", "local"),
        (&session, "existence", "combined"),
        (&session, "rating", "server"),
    ] {
        assert!(resolve(
            &mut local,
            &[
                ("action", "choose"),
                ("session-id", session_id),
                ("key", &key),
                ("field", field),
                ("choice", choice),
            ],
        )
        .is_err());
    }
    let _ = client::sync_once(&mut local, &UreqTransport::new(), &url);
    let listed = resolve(&mut local, &[("action", "list")]).unwrap();
    assert_eq!(listed.session_id.as_deref(), Some(session.as_str()));
    assert!(!listed.all_choices_made);
    assert!(local.sync_required().unwrap());
    let chosen = resolve(
        &mut local,
        &[
            ("action", "choose"),
            ("session-id", &session),
            ("key", &key),
            ("field", "existence"),
            ("choice", "server"),
        ],
    )
    .unwrap();
    assert_eq!(
        chosen.conflicts[0].fields[0].choice,
        Some(SyncChoice::Server)
    );
    assert!(chosen.all_choices_made);
    let session = chosen.session_id.unwrap();
    let apply = [
        ("action", "apply"),
        ("session-id", session.as_str()),
        ("url", &url),
    ];

    // A structurally valid backup of the same catalogue is insufficient if it
    // lacks the reviewed annotation draft.
    let modified = Context::open_existing(&backup).unwrap();
    let mut rating = modified.catalog().annotation(1).unwrap().unwrap();
    rating.rating = 4;
    modified.catalog().set_annotation(&rating).unwrap();
    drop(modified);
    assert!(resolve(&mut local, &apply).is_err());
    assert!(local.sync_required().unwrap());
    assert!(local.catalog().asset_by_uid(&asset.uid).unwrap().is_none());
    std::fs::write(&backup, &draft).unwrap();
    assert!(resolve(&mut local, &apply).unwrap().applied);
    assert!(!local.sync_required().unwrap());
    assert!(resolve(&mut local, &[("action", "list")])
        .unwrap()
        .conflicts
        .is_empty());
    assert_eq!(std::fs::read(&backup).unwrap(), draft);
    assert!(server.catalog().asset(asset.id).unwrap().is_none());
    assert!(server.catalog().all_sources().unwrap().is_empty());
    assert_eq!(std::fs::read(new.join("generated.bmp")).unwrap(), bmp());
}

#[test]
fn offline_edit_cannot_overwrite_a_reimported_asset_at_the_same_revision() {
    let dir = temp_dir("reimported-asset-identity");
    let path = make_catalogue(&dir, "server.sqlite", "test", 0);
    let media = dir.join("media");
    std::fs::create_dir(&media).unwrap();
    std::fs::write(media.join("generated.bmp"), bmp()).unwrap();
    let mut server = Context::open_existing(&path).unwrap();
    let import = [("path", media.to_str().unwrap())];
    command(&mut server, "import", &import);
    command(&mut server, "edit", &[("id", "1"), ("rating", "2")]);
    let original = server.catalog().annotation_states().unwrap().remove(0);
    let url = format!("http://127.0.0.1:{}", start_server(path.clone()));
    let mut local = Context::for_destination(dir.join("replica.sqlite")).unwrap();
    icatalog_sync::clone_catalogue(&mut local, &UreqTransport::new(), &url).unwrap();
    command(&mut local, "edit", &[("id", "1"), ("rating", "5")]);
    let draft = std::fs::read(local.path()).unwrap();

    apply_source(
        &mut server,
        &[("action", "forget"), ("id", "1"), ("assets", "remove")],
    );
    command(&mut server, "import", &import);
    command(&mut server, "edit", &[("id", "1"), ("rating", "3")]);
    let replacement = server.catalog().annotation_states().unwrap().remove(0);
    assert_eq!(replacement.revision, original.revision);

    let key = format!("asset:{}", original.uid);
    let report = sync(&mut local, &url);
    assert_eq!(report.conflicts, [key.as_str()]);
    assert_ne!(original.uid, replacement.uid);
    // A replica from before the upgrade may still refer to the content hash,
    // or to a hash with a numeric suffix, after its row has been forgotten.
    assert!(!replacement.uid.starts_with("sha256:"));
    assert_eq!(std::fs::read(report.backup.unwrap()).unwrap(), draft);
    assert_eq!(
        local.catalog().annotation_states().unwrap().as_slice(),
        std::slice::from_ref(&replacement)
    );
    let session = resolve(&mut local, &[("action", "list")])
        .unwrap()
        .session_id
        .unwrap();
    let session = resolve(
        &mut local,
        &[
            ("action", "choose"),
            ("session-id", &session),
            ("key", &key),
            ("field", "existence"),
            ("choice", "server"),
        ],
    )
    .unwrap()
    .session_id
    .unwrap();
    assert!(
        resolve(
            &mut local,
            &[("action", "apply"), ("session-id", &session), ("url", &url)],
        )
        .unwrap()
        .applied
    );
    assert!(local
        .catalog()
        .asset_by_uid(&original.uid)
        .unwrap()
        .is_none());
    assert_eq!(
        local.catalog().annotation_states().unwrap().as_slice(),
        std::slice::from_ref(&replacement)
    );
    assert_eq!(server.catalog().annotation_states().unwrap(), [replacement]);
    assert_eq!(std::fs::read(media.join("generated.bmp")).unwrap(), bmp());
}

#[test]
fn deleted_asset_and_annotation_conflicts_finish_together_after_an_offline_apply() {
    let dir = temp_dir("deleted-asset-mixed-conflict");
    let (server_path, url) = seed(&dir);
    let mut server = Context::open_existing(&server_path).unwrap();
    let mut local = replica(&server_path, "mixed.sqlite", &url);
    command(&mut local, "edit", &[("id", "1"), ("rating", "5")]);
    command(&mut local, "edit", &[("id", "2"), ("rating", "2")]);
    command(&mut server, "edit", &[("id", "2"), ("rating", "4")]);
    for (context, asset) in [(&mut local, "1"), (&mut server, "2")] {
        command(
            context,
            "collection",
            &[("action", "add"), ("id", "1"), ("asset", asset)],
        );
    }
    server
        .catalog()
        .connection()
        .execute("DELETE FROM asset WHERE uid='one'", [])
        .unwrap();

    let report = sync(&mut local, &url);
    assert_eq!(report.conflicts.len(), 3);
    let backup = report.backup.unwrap();
    let listed = resolve(&mut local, &[("action", "list")]).unwrap();
    assert_eq!(listed.total_conflicts, 3);
    let collection_key = listed
        .conflicts
        .iter()
        .find(|conflict| conflict.display_name == "Manual")
        .unwrap()
        .key
        .clone();
    let mut session = listed.session_id.unwrap();
    let choose =
        |session: &mut String, context: &mut Context, key: &str, field: &str, choice: &str| {
            let saved = resolve(
                context,
                &[
                    ("action", "choose"),
                    ("session-id", session),
                    ("key", key),
                    ("field", field),
                    ("choice", choice),
                ],
            )
            .unwrap();
            *session = saved.session_id.unwrap();
            saved.all_choices_made
        };
    assert!(!choose(
        &mut session,
        &mut local,
        "asset:one",
        "existence",
        "server"
    ));
    assert!(!choose(
        &mut session,
        &mut local,
        "asset:two",
        "rating",
        "local"
    ));
    assert!(choose(
        &mut session,
        &mut local,
        &collection_key,
        "members",
        "local"
    ));
    assert!(resolve(
        &mut local,
        &[("action", "apply"), ("session-id", &session), ("url", &url)]
    )
    .is_err());
    assert_eq!(local.catalog().annotation(2).unwrap().unwrap().rating, 4);
    assert!(choose(
        &mut session,
        &mut local,
        &collection_key,
        "members",
        "server"
    ));
    assert!(resolve(
        &mut local,
        &[
            ("action", "apply"),
            ("session-id", &session),
            ("url", "http://127.0.0.1:1"),
        ],
    )
    .is_err());
    assert!(local.sync_required().unwrap());
    assert_eq!(local.catalog().annotation(2).unwrap().unwrap().rating, 2);
    assert_eq!(server.catalog().annotation(2).unwrap().unwrap().rating, 4);
    let local_path = local.path().to_path_buf();
    drop(local);

    let mut local = Context::open_existing(&local_path).unwrap();
    let pending = resolve(&mut local, &[("action", "list")]).unwrap();
    assert_eq!(pending.session_id.as_deref(), Some(session.as_str()));
    assert!(pending.all_choices_made);
    assert_eq!(pending.recovery_backup.as_deref(), Some(backup.as_path()));
    assert!(sync(&mut local, &url).conflicts.is_empty());
    assert!(!local.sync_required().unwrap());
    assert!(local.catalog().asset_by_uid("one").unwrap().is_none());
    assert_eq!(server.catalog().annotation(2).unwrap().unwrap().rating, 2);
    let manual = local
        .catalog()
        .collection_states()
        .unwrap()
        .into_iter()
        .find(|collection| collection.name == "Manual")
        .unwrap();
    assert_eq!(manual.members, ["two"]);
    let backup = Context::open_read_only(backup).unwrap();
    assert_eq!(backup.catalog().annotation(1).unwrap().unwrap().rating, 5);
    assert_eq!(backup.catalog().annotation(2).unwrap().unwrap().rating, 2);
}

struct GetOnly {
    gets: Cell<usize>,
}
impl Transport for GetOnly {
    fn get(&self, url: &str) -> icatalog_sync::Result<HttpResponse> {
        self.gets.set(self.gets.get() + 1);
        UreqTransport::new().get(url)
    }
    fn post(&self, _: &str, _: &[u8]) -> icatalog_sync::Result<HttpResponse> {
        panic!("preview retrieval must never upload")
    }
}
#[test]
fn previews_are_external_pull_only_verified_and_cached_without_original_media() {
    let dir = temp_dir("previews");
    let server = make_catalogue(&dir, "server.sqlite", "test", 0);
    let media = dir.join("media");
    std::fs::create_dir(&media).unwrap();
    std::fs::write(media.join("generated.bmp"), bmp()).unwrap();
    let mut nas = Context::open(&server).unwrap();
    command(&mut nas, "import", &[("path", media.to_str().unwrap())]);
    command(&mut nas, "previews", &[("action", "external")]);
    command(&mut nas, "previews", &[("action", "generate")]);
    let hash = nas.catalog().preview(1).unwrap().unwrap().hash;
    drop(nas);
    let url = format!("http://127.0.0.1:{}", start_server(server.clone()));
    let client_dir = dir.join("client");
    std::fs::create_dir(&client_dir).unwrap();
    let client_path = client_dir.join("replica.sqlite");
    copy_live_server(&server, &client_path);
    let mut c = Context::open(client_path).unwrap();
    sync(&mut c, &url);
    assert!(
        icatalog_engine::previews::read(c.catalog(), c.path(), &hash)
            .unwrap()
            .is_none()
    );
    let corrupt = ScriptedTransport {
        queue: RefCell::new(vec![response("test", 0, b"corrupt preview".to_vec())].into()),
    };
    assert!(client::fetch_preview(&c, &corrupt, &url, &hash).is_err());
    assert!(
        icatalog_engine::previews::read(c.catalog(), c.path(), &hash)
            .unwrap()
            .is_none()
    );
    let t = GetOnly { gets: Cell::new(0) };
    assert!(client::fetch_preview(&c, &t, &url, &hash).unwrap());
    assert!(!client::fetch_preview(&c, &t, &url, &hash).unwrap());
    assert_eq!(t.gets.get(), 1);
    assert!(client_dir
        .join("previews")
        .join(format!("{hash}.jpg"))
        .exists());
    let bytes = icatalog_engine::previews::read(c.catalog(), c.path(), &hash)
        .unwrap()
        .unwrap();
    assert_eq!(icatalog_engine::previews::hash(&bytes), hash);
    std::fs::write(
        client_dir.join("previews").join(format!("{hash}.jpg")),
        b"corrupt",
    )
    .unwrap();
    assert!(client::fetch_preview(&c, &t, &url, &hash).unwrap());
    assert_eq!(t.gets.get(), 2);
    assert_eq!(
        icatalog_engine::previews::read(c.catalog(), c.path(), &hash)
            .unwrap()
            .unwrap(),
        bytes
    );
    let r = UreqTransport::new()
        .get(&format!("{url}/preview/{}", "a".repeat(64)))
        .unwrap();
    assert_eq!(r.status, 404);
    assert!(client::fetch_preview(&c, &t, &url, "../private").is_err());
}

#[test]
fn server_batch_failure_rolls_back_earlier_user_edits() {
    let dir = temp_dir("rollback");
    let (server, _) = seed(&dir);
    let nas = Context::open(server).unwrap();
    let before = nas.catalog().generation().unwrap();
    let mut changes = icatalog_sync::delta::current(nas.catalog()).unwrap();
    changes.retain(|r| matches!(r.value, icatalog_sync::delta::Value::Annotation(_)));
    for r in &mut changes {
        if let icatalog_sync::delta::Value::Annotation(a) = &mut r.value {
            a.rating = 5;
        }
    }
    nas.catalog().connection().execute_batch("CREATE TRIGGER fail_second BEFORE INSERT ON annotation WHEN NEW.asset_id=2 BEGIN SELECT RAISE(FAIL,'synthetic failure'); END;").unwrap();
    assert!(icatalog_sync::server::apply_edits(&nas, "test", &changes).is_err());
    assert!(nas.catalog().annotation(1).unwrap().is_none());
    assert!(nas.catalog().annotation(2).unwrap().is_none());
    assert_eq!(nas.catalog().generation().unwrap(), before);
}

#[test]
fn local_writer_cannot_change_state_during_an_upload_or_download() {
    check_local_writer_reservation(false);
}

#[cfg(unix)]
#[test]
fn old_local_writer_cannot_write_to_the_replaced_file() {
    check_local_writer_reservation(true);
}

fn check_local_writer_reservation(retain_old_handle: bool) {
    let dir = temp_dir(if retain_old_handle {
        "local-lock-retained"
    } else {
        "local-lock"
    });
    let (server, url) = seed(&dir);
    let mut c = replica(&server, "client.sqlite", &url);
    command(&mut c, "edit", &[("id", "1"), ("rating", "5")]);
    struct Locked {
        writer: RefCell<Option<Context>>,
        retain_old_handle: bool,
        checked_upload: Cell<bool>,
        checked_download: Cell<bool>,
    }
    impl Locked {
        fn assert_reserved(&self) {
            assert!(self
                .writer
                .borrow()
                .as_ref()
                .unwrap()
                .catalog()
                .connection()
                .execute("UPDATE annotation SET rating=2 WHERE asset_id=1", [])
                .is_err());
        }
    }
    impl Locked {
        fn finish_download(&self) {
            self.assert_reserved();
            self.checked_download.set(true);
            // Windows needs the competing handle closed before replacement.
            if !self.retain_old_handle {
                self.writer.borrow_mut().take();
            }
        }
    }
    impl Transport for Locked {
        fn get(&self, url: &str) -> icatalog_sync::Result<HttpResponse> {
            self.assert_reserved();
            let response = UreqTransport::new().get(url)?;
            if url.ends_with("/catalogue") {
                self.finish_download();
            } else if url.ends_with("/catalogue/manifest") {
                self.assert_reserved();
            }
            Ok(response)
        }
        fn post(&self, url: &str, b: &[u8]) -> icatalog_sync::Result<HttpResponse> {
            self.assert_reserved();
            let response = UreqTransport::new().post(url, b)?;
            self.assert_reserved();
            if url.ends_with("/catalogue/blocks") {
                self.finish_download();
            } else {
                self.checked_upload.set(true);
            }
            Ok(response)
        }
    }
    let writer = Context::open(c.path()).unwrap();
    writer
        .catalog()
        .connection()
        .busy_timeout(std::time::Duration::ZERO)
        .unwrap();
    let transport = Locked {
        writer: RefCell::new(Some(writer)),
        retain_old_handle,
        checked_upload: Cell::new(false),
        checked_download: Cell::new(false),
    };
    client::sync_once(&mut c, &transport, &url).unwrap();
    assert!(transport.checked_upload.get());
    assert!(transport.checked_download.get());
    assert_eq!(c.catalog().annotation(1).unwrap().unwrap().rating, 5);
    if let Some(writer) = transport.writer.into_inner() {
        assert!(
            writer
                .catalog()
                .connection()
                .execute("UPDATE annotation SET rating=2 WHERE asset_id=1", [])
                .is_err(),
            "an old connection must not successfully write to the replaced file"
        );
    }
}

#[test]
fn legacy_servers_and_broken_foreign_key_downloads_are_refused_before_replacement() {
    let dir = temp_dir("old-and-fk");
    let local = make_catalogue(&dir, "local.sqlite", "test", 0);
    let old = ScriptedTransport {
        queue: RefCell::new(
            vec![HttpResponse {
                status: 200,
                headers: Default::default(),
                body: b"id=test\ngeneration=0\n".to_vec(),
            }]
            .into(),
        ),
    };
    let mut c = Context::open(&local).unwrap();
    assert!(client::sync_once(&mut c, &old, "http://old").is_err());
    assert!(!c.catalog().is_replica().unwrap());
    let broken = make_catalogue(&dir, "broken.sqlite", "test", 1);
    let db = Context::open(&broken).unwrap();
    db.catalog().connection().execute_batch("PRAGMA foreign_keys=OFF; INSERT INTO asset(uid,name,path,folder_id) VALUES('broken','Broken','/broken',999);").unwrap();
    let generation = db.catalog().generation().unwrap().unwrap();
    drop(db);
    let t = ScriptedTransport {
        queue: RefCell::new(
            vec![
                info_response("test", generation),
                response("test", generation, std::fs::read(broken).unwrap()),
            ]
            .into(),
        ),
    };
    assert!(client::sync_once(&mut c, &t, "http://broken").is_err());
    assert_eq!(c.catalog().stats().unwrap().assets, 0);
    assert!(temp_files(&dir).is_empty());
}

#[test]
fn clone_downloads_a_ready_replica_and_the_first_edit_is_uploaded() {
    let dir = temp_dir("clone-ready");
    let (server, url) = seed(&dir);
    let destination = dir.join("cloned.sqlite");
    let before = generation(&server);
    let mut c = Context::for_destination(&destination).unwrap();
    assert!(!destination.exists());
    let report = icatalog_sync::clone_catalogue(&mut c, &UreqTransport::new(), &url).unwrap();
    assert_eq!(report.catalogue_id, "test");
    assert_eq!(Some(report.generation), before);
    assert!(report.bytes > 0);
    assert!(c.catalog().is_replica().unwrap());
    assert_eq!(c.catalog().stats().unwrap().assets, 2);
    assert_eq!(
        c.catalog().collection_states().unwrap(),
        Context::open(&server)
            .unwrap()
            .catalog()
            .collection_states()
            .unwrap()
    );
    assert_eq!(sync(&mut c, &url).action, SyncAction::UpToDate);
    assert!(!std::fs::read_dir(&dir).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".rejected-")
    }));
    command(&mut c, "edit", &[("id", "1"), ("rating", "5")]);
    let r = sync(&mut c, &url);
    assert_eq!(r.action, SyncAction::Pushed);
    assert!(!r.initial);
    assert_eq!(
        Context::open(server)
            .unwrap()
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        5
    );
    #[cfg(unix)]
    assert!(temp_files(&dir).is_empty());
}

fn server_with_external_preview(dir: &Path, id: &str) -> (PathBuf, Context) {
    let server = make_catalogue(dir, "server.sqlite", id, 0);
    let media = dir.join("media");
    std::fs::create_dir(&media).unwrap();
    std::fs::write(media.join("generated.bmp"), bmp()).unwrap();
    let mut nas = Context::open(&server).unwrap();
    command(&mut nas, "import", &[("path", media.to_str().unwrap())]);
    command(&mut nas, "previews", &[("action", "external")]);
    command(&mut nas, "previews", &[("action", "generate")]);
    (server, nas)
}

#[test]
fn embeddings_follow_clone_and_incremental_pull_without_external_preview_bytes() {
    use icatalog_catalog::EMBEDDING_DIMENSIONS;

    const MODEL: &str = "fixture-v1";
    let dir = temp_dir("embeddings");
    let (server, nas) = server_with_external_preview(&dir, "embeddings");
    let uid = nas.catalog().asset(1).unwrap().unwrap().uid;
    let preview = nas.catalog().preview(1).unwrap().unwrap();
    let store = |ctx: &Context, vector: &[f32]| {
        ctx.catalog()
            .store_embedding(1, &uid, &preview.source_hash, &preview.hash, MODEL, vector)
    };
    let check = |ctx: &Context, expected: &[f32]| {
        let mut count = 0;
        ctx.catalog()
            .visit_embeddings(MODEL, |id, _, vector| {
                assert_eq!(id, 1);
                assert_eq!(vector, expected);
                count += 1;
                true
            })
            .unwrap();
        assert_eq!(count, 1);
    };
    let mut original = [0.0; EMBEDDING_DIMENSIONS];
    original[0] = 1.0;
    let mut changed = [0.0; EMBEDDING_DIMENSIONS];
    changed[1] = 1.0;
    assert!(store(&nas, &original).unwrap());
    let url = format!("http://127.0.0.1:{}", start_server(server));
    let client_dir = dir.join("client");
    std::fs::create_dir(&client_dir).unwrap();
    let mut client = Context::for_destination(client_dir.join("client.sqlite")).unwrap();
    icatalog_sync::clone_catalogue(&mut client, &UreqTransport::new(), &url).unwrap();
    check(&client, &original);
    let (_, baseline) = client.catalog().replica_base().unwrap().unwrap();
    assert!(store(&client, &changed).is_err());
    assert!(!store(&nas, &original).unwrap());
    assert_eq!(sync(&mut client, &url).action, SyncAction::UpToDate);

    assert!(store(&nas, &changed).unwrap());
    let report = sync(&mut client, &url);
    assert!(matches!(report.action, SyncAction::Pulled { .. }));
    assert!(report.incremental);
    assert_eq!(report.sent_bytes, 0);
    let (_, updated_baseline) = client.catalog().replica_base().unwrap().unwrap();
    assert_eq!(updated_baseline, baseline);
    check(
        &Context::open_read_only(report.backup.unwrap()).unwrap(),
        &original,
    );
    let offline = Context::open_read_only(client.path()).unwrap();
    assert!(
        icatalog_engine::previews::read(offline.catalog(), offline.path(), &preview.hash)
            .unwrap()
            .is_none()
    );
    check(&offline, &changed);
    drop(offline);

    command(&mut client, "edit", &[("id", "1"), ("rating", "5")]);
    assert_eq!(sync(&mut client, &url).action, SyncAction::Pushed);
    check(&nas, &changed);
    check(&client, &changed);
}

#[test]
fn generated_descriptions_follow_catalogue_pulls_and_leave_annotation_edits_independent() {
    use icatalog_catalog::{AssetQuery, Description};

    let dir = temp_dir("descriptions");
    let (server, nas) = server_with_external_preview(&dir, "descriptions");
    nas.catalog()
        .connection()
        .execute(
            "INSERT INTO annotation(asset_id,caption) VALUES(1,'Existing caption')",
            [],
        )
        .unwrap();
    let preview = nas.catalog().preview(1).unwrap().unwrap();
    let description = Description {
        text: "a yellow boat".into(),
        model: "fixture-v1".into(),
        asset_uid: nas.catalog().asset(1).unwrap().unwrap().uid,
        source_hash: preview.source_hash,
        preview_hash: preview.hash,
    };
    let url = format!("http://127.0.0.1:{}", start_server(server));
    let client_dir = dir.join("client");
    std::fs::create_dir(&client_dir).unwrap();
    let mut client = Context::for_destination(client_dir.join("client.sqlite")).unwrap();
    icatalog_sync::clone_catalogue(&mut client, &UreqTransport::new(), &url).unwrap();
    assert_eq!(client.catalog().description(1).unwrap(), None);
    nas.catalog().store_description(1, &description).unwrap();

    let report = sync(&mut client, &url);
    assert!(matches!(report.action, SyncAction::Pulled { .. }));
    assert_eq!(report.sent_bytes, 0);
    assert!(!client_dir.join("previews").exists());
    let query = AssetQuery {
        text_like: Some("BOAT".into()),
        ..Default::default()
    };
    assert_eq!(client.catalog().count_assets(&query).unwrap(), 1);
    let mut invalid_edit = description.clone();
    invalid_edit.text = "replica edit".into();
    assert!(client
        .catalog()
        .store_description(1, &invalid_edit)
        .is_err());
    command(&mut client, "edit", &[("id", "1"), ("rating", "5")]);
    assert_eq!(sync(&mut client, &url).action, SyncAction::Pushed);
    for ctx in [&client, &nas] {
        let annotation = ctx.catalog().annotation(1).unwrap().unwrap();
        assert_eq!(annotation.caption.as_deref(), Some("Existing caption"));
        assert_eq!(annotation.rating, 5);
        assert_eq!(
            ctx.catalog().description(1).unwrap().as_ref(),
            Some(&description)
        );
    }
}

#[test]
fn captioned_clone_can_edit_rating_and_label_and_sync_without_changing_text() {
    let dir = temp_dir("captioned-clone");
    let server = make_catalogue(&dir, "server.sqlite", "captioned", 0);
    {
        let c = Context::open(&server).unwrap();
        c.catalog()
            .connection()
            .execute_batch("INSERT INTO asset(id,uid,name,path) VALUES(1,'captioned-photo','Photo.jpg','/synthetic/Photo.jpg')")
            .unwrap();
        c.catalog()
            .set_annotation(&icatalog_catalog::Annotation {
                asset_id: 1,
                rating: 0,
                label: 0,
                caption: Some("Original caption".into()),
                headline: Some("Original headline".into()),
                creator: Some("Original creator".into()),
                copyright: Some("Original copyright".into()),
                updated_utc: None,
            })
            .unwrap();
    }
    let url = format!("http://127.0.0.1:{}", start_server(server.clone()));
    let destination = dir.join("clone.sqlite");
    let mut clone = Context::for_destination(&destination).unwrap();
    icatalog_sync::clone_catalogue(&mut clone, &UreqTransport::new(), &url).unwrap();
    command(
        &mut clone,
        "edit",
        &[("id", "1"), ("rating", "5"), ("label", "3")],
    );
    let local = clone.catalog().annotation(1).unwrap().unwrap();
    assert_eq!(local.caption.as_deref(), Some("Original caption"));
    assert_eq!(local.headline.as_deref(), Some("Original headline"));
    assert_eq!(local.creator.as_deref(), Some("Original creator"));
    assert_eq!(local.copyright.as_deref(), Some("Original copyright"));

    let report = sync(&mut clone, &url);
    assert_eq!(report.action, SyncAction::Pushed);
    let received = Context::open(server)
        .unwrap()
        .catalog()
        .annotation(1)
        .unwrap()
        .unwrap();
    assert_eq!((received.rating, received.label), (5, 3));
    assert_eq!(received.caption, local.caption);
    assert_eq!(received.headline, local.headline);
    assert_eq!(received.creator, local.creator);
    assert_eq!(received.copyright, local.copyright);
}

struct NoCloneRequests;
impl Transport for NoCloneRequests {
    fn get(&self, _: &str) -> icatalog_sync::Result<HttpResponse> {
        panic!("clone must reject an existing destination before contacting the server")
    }
    fn post(&self, _: &str, _: &[u8]) -> icatalog_sync::Result<HttpResponse> {
        panic!("clone never uploads")
    }
}
#[test]
fn clone_refuses_existing_files_directories_and_orphan_sqlite_sidecars() {
    let dir = temp_dir("clone-existing");
    let file = dir.join("existing.sqlite");
    std::fs::write(&file, b"untouched user data").unwrap();
    let missing_parent = dir.join("missing").join("clone.sqlite");
    for path in [&file, &dir, &missing_parent] {
        let mut c = Context::for_destination(path).unwrap();
        assert!(
            icatalog_sync::clone_catalogue(&mut c, &NoCloneRequests, "http://example").is_err()
        );
    }
    assert_eq!(std::fs::read(&file).unwrap(), b"untouched user data");
    for suffix in ["-journal", "-wal", "-shm", ".sync.toml", ".sync-url"] {
        let path = dir.join(format!("new{suffix}.sqlite"));
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        std::fs::write(&sidecar, b"existing sidecar").unwrap();
        let mut c = Context::for_destination(&path).unwrap();
        assert!(
            icatalog_sync::clone_catalogue(&mut c, &NoCloneRequests, "http://example").is_err()
        );
        assert!(!path.exists());
        assert_eq!(std::fs::read(&sidecar).unwrap(), b"existing sidecar");
    }
    assert!(temp_files(&dir).is_empty());
}

#[test]
fn clone_refuses_orphan_recovery_state_before_contacting_server() {
    let dir = temp_dir("clone-orphan-recovery");
    let path = dir.join("replica.sqlite");
    let state = icatalog_catalog::sync_state::companion_path(&path).unwrap();
    std::fs::write(&state, b"existing recovery state").unwrap();
    let mut ctx = Context::for_destination(&path).unwrap();
    let err =
        icatalog_sync::clone_catalogue(&mut ctx, &NoCloneRequests, "http://example").unwrap_err();
    assert!(err
        .to_string()
        .contains("sync recovery state already exists"));
    assert!(!path.exists());
    assert_eq!(std::fs::read(&state).unwrap(), b"existing recovery state");
}

#[test]
fn clone_refuses_orphan_folder_operation_before_contacting_server() {
    let dir = temp_dir("clone-orphan-folder-operation");
    let path = dir.join("replica.sqlite");
    let journal = path.with_extension("sqlite.media-operation.json");
    let previous_operation = b"existing folder operation";
    std::fs::write(&journal, previous_operation).unwrap();
    let mut ctx = Context::for_destination(&path).unwrap();
    let err =
        icatalog_sync::clone_catalogue(&mut ctx, &NoCloneRequests, "http://example").unwrap_err();
    assert!(
        err.to_string().contains("folder operation journal"),
        "{err}"
    );
    assert!(!path.exists());
    assert_eq!(std::fs::read(&journal).unwrap(), previous_operation);
    assert!(temp_files(&dir).is_empty());
}

#[test]
fn clone_rejects_the_in_memory_path_before_contacting_the_server() {
    let path = std::path::Path::new(":memory:");
    assert!(!path.exists());
    let mut ctx = Context::for_destination(path).unwrap();
    let result = icatalog_sync::clone_catalogue(&mut ctx, &NoCloneRequests, "http://example");
    let message = result.unwrap_err().to_string();
    assert!(message.contains("on-disk filename"), "{message}");
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn clone_refuses_dangling_symlinks_and_handles_non_utf8_destination_paths() {
    let dir = temp_dir("clone-paths");
    let link = dir.join("dangling.sqlite");
    let absent = dir.join("absent.sqlite");
    std::os::unix::fs::symlink(&absent, &link).unwrap();
    let mut c = Context::for_destination(&link).unwrap();
    assert!(icatalog_sync::clone_catalogue(&mut c, &NoCloneRequests, "http://example").is_err());
    assert!(link.is_symlink());
    assert!(!absent.exists());
    use std::os::unix::ffi::OsStringExt;
    let destination = dir.join(std::ffi::OsString::from_vec(b"local-\xff.sqlite".to_vec()));
    // Linux filesystems commonly support arbitrary name bytes; macOS APFS
    // rejects these names with EILSEQ. Neither outcome may leave a partial clone.
    let supported = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
    {
        Ok(file) => {
            drop(file);
            std::fs::remove_file(&destination).unwrap();
            true
        }
        Err(_) => false,
    };
    let (_, url) = seed(&dir);
    let mut c = Context::for_destination(&destination).unwrap();
    let result = icatalog_sync::clone_catalogue(&mut c, &UreqTransport::new(), &url);
    if supported {
        result.unwrap();
        assert!(destination.exists());
        assert!(c.catalog().is_replica().unwrap());
    } else {
        assert!(result.is_err());
        assert!(!destination.exists());
        assert!(!c.catalog().is_replica().unwrap());
    }
    assert!(temp_files(&dir).is_empty());
}

#[test]
fn failed_clone_downloads_leave_no_destination_and_can_be_retried() {
    let dir = temp_dir("clone-invalid");
    let path = make_catalogue(&dir, "snapshot.sqlite", "test", 1);
    let good = std::fs::read(&path).unwrap();
    let replica = Context::open(&path).unwrap();
    replica
        .catalog()
        .set_replica_base(1, b"already a replica")
        .unwrap();
    drop(replica);
    let already_replica = std::fs::read(path).unwrap();
    let wal_path = make_catalogue(&dir, "wal.sqlite", "test", 1);
    let wal = Context::open(&wal_path).unwrap();
    wal.catalog()
        .connection()
        .execute_batch("PRAGMA journal_mode=WAL")
        .unwrap();
    drop(wal);
    let wal_bytes = std::fs::read(wal_path).unwrap();
    let cases = vec![
        vec![
            info_response("test", 1),
            response("test", 1, b"not sqlite".to_vec()),
        ],
        vec![info_response("test", 2), response("test", 1, good.clone())],
        vec![info_response("test", 1), response("wrong", 1, good.clone())],
        vec![info_response("test", 2), response("test", 2, good)],
        vec![
            info_response("test", 1),
            response("test", 1, already_replica),
        ],
        vec![info_response("test", 1), response("test", 1, wal_bytes)],
    ];
    for (index, responses) in cases.into_iter().enumerate() {
        let dest = dir.join(format!("failed-{index}.sqlite"));
        let mut c = Context::for_destination(&dest).unwrap();
        let t = ScriptedTransport {
            queue: RefCell::new(responses.into()),
        };
        assert!(icatalog_sync::clone_catalogue(&mut c, &t, "http://example").is_err());
        assert!(!dest.exists());
        assert!(!c.catalog().is_replica().unwrap());
        assert!(temp_files(&dir).is_empty());
    }
    let (server, url) = seed(&dir);
    let dest = dir.join("failed-0.sqlite");
    let mut c = Context::for_destination(&dest).unwrap();
    icatalog_sync::clone_catalogue(&mut c, &UreqTransport::new(), &url).unwrap();
    assert_eq!(
        c.catalog().catalogue().unwrap().unwrap().id,
        Context::open(server)
            .unwrap()
            .catalog()
            .catalogue()
            .unwrap()
            .unwrap()
            .id
    );
}

#[test]
fn clone_does_not_publish_over_a_destination_or_folder_journal_created_during_download() {
    let dir = temp_dir("clone-race");
    let path = make_catalogue(&dir, "snapshot.sqlite", "test", 1);
    let body = std::fs::read(path).unwrap();
    let destination = dir.join("raced.sqlite");
    struct Race {
        path: PathBuf,
        queue: RefCell<VecDeque<HttpResponse>>,
    }
    impl Transport for Race {
        fn get(&self, url: &str) -> icatalog_sync::Result<HttpResponse> {
            if url.ends_with("/catalogue") {
                std::fs::write(&self.path, b"concurrently created file").unwrap();
            }
            self.queue
                .borrow_mut()
                .pop_front()
                .ok_or_else(|| icatalog_sync::SyncError::Protocol("unexpected request".into()))
        }
        fn post(&self, _: &str, _: &[u8]) -> icatalog_sync::Result<HttpResponse> {
            panic!("clone never uploads")
        }
    }
    let journal = destination.with_extension("sqlite.media-operation.json");
    let prefs = destination.with_added_extension("sync.toml");
    let legacy = destination.with_added_extension("sync-url");
    for racing_path in [&journal, &prefs, &legacy, &destination] {
        let t = Race {
            path: racing_path.clone(),
            queue: RefCell::new(
                vec![info_response("test", 1), response("test", 1, body.clone())].into(),
            ),
        };
        let mut c = Context::for_destination(&destination).unwrap();
        let error = icatalog_sync::clone_catalogue(&mut c, &t, "http://example").unwrap_err();
        assert!(error.to_string().contains("already exists"), "{error}");
        assert_eq!(
            std::fs::read(racing_path).unwrap(),
            b"concurrently created file"
        );
        if racing_path != &destination {
            assert!(!destination.exists());
        }
        assert!(c.catalog().catalogue().unwrap().is_none());
        assert!(temp_files(&dir).is_empty());
        std::fs::remove_file(racing_path).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn moved_server_folder_returns_actionable_download_error_and_clone_can_retry() {
    let dir = temp_dir("moved-server-folder");
    let live = dir.join("live");
    let moved = dir.join("moved");
    std::fs::create_dir(&live).unwrap();
    let source = make_catalogue(&live, "server.sqlite", "test", 0);
    let url = format!("http://127.0.0.1:{}", start_server(source.clone()));
    let transport = UreqTransport::new();
    // Wait for the serving context to be opened before moving its directory.
    assert_eq!(client::info(&transport, &url).unwrap().id, "test");
    std::fs::rename(&live, &moved).unwrap();
    let response = transport.get(&format!("{url}/catalogue")).unwrap();
    assert_eq!(response.status, 500);
    let message = String::from_utf8(response.body).unwrap();
    assert!(message.contains("server catalogue and its folder") && message.contains("restart"));
    let destination = dir.join("client.sqlite");
    let mut ctx = Context::for_destination(&destination).unwrap();
    let error = icatalog_sync::clone_catalogue(&mut ctx, &transport, &url)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("HTTP 500") && error.contains("restart"),
        "{error}"
    );
    assert!(!destination.exists());
    assert!(temp_files(&dir).is_empty());
    assert!(temp_files(&moved).is_empty());
    std::fs::rename(&moved, &live).unwrap();
    icatalog_sync::clone_catalogue(&mut ctx, &transport, &url).unwrap();
    assert!(ctx.catalog().is_replica().unwrap());
    assert_eq!(ctx.catalog().catalogue().unwrap().unwrap().id, "test");
}

#[test]
fn failed_download_reports_status_including_empty_legacy_server_errors() {
    let dir = temp_dir("download-http-errors");
    for (index, (status, body)) in [
        (500, Vec::new()),
        (503, b"Catalogue temporarily unavailable".to_vec()),
        (404, vec![b'x'; 8192]),
    ]
    .into_iter()
    .enumerate()
    {
        let destination = dir.join(format!("failed-{index}.sqlite"));
        let mut ctx = Context::for_destination(&destination).unwrap();
        let t = ScriptedTransport {
            queue: RefCell::new(
                vec![
                    info_response("test", 0),
                    HttpResponse {
                        status,
                        headers: Default::default(),
                        body,
                    },
                ]
                .into(),
            ),
        };
        let message = icatalog_sync::clone_catalogue(&mut ctx, &t, "http://example")
            .unwrap_err()
            .to_string();
        assert!(
            message.contains(&format!("HTTP {status}")) && message.contains("server's terminal"),
            "{message}"
        );
        assert!(message.len() < 2300);
        assert!(!destination.exists());
    }
    assert!(temp_files(&dir).is_empty());
}

fn chosen_collection_conflict(label: &str, delete: bool) -> (PathBuf, String, Context, String) {
    let dir = temp_dir(label);
    let (server, url) = seed(&dir);
    let mut c = replica(&server, "review.sqlite", &url);
    let mut s = Context::open_existing(&server).unwrap();
    command(
        &mut s,
        "collection",
        &[("action", "rename"), ("id", "1"), ("name", "Server")],
    );
    if delete {
        command(&mut c, "collection", &[("action", "delete"), ("id", "1")]);
    } else {
        command(
            &mut c,
            "collection",
            &[("action", "rename"), ("id", "1"), ("name", "Local")],
        );
    }
    let key = sync(&mut c, &url).conflicts[0].clone();
    let session = resolve(&mut c, &[("action", "list")])
        .unwrap()
        .session_id
        .unwrap();
    let choice = resolve(
        &mut c,
        &[
            ("action", "choose"),
            ("key", &key),
            ("field", if delete { "existence" } else { "name" }),
            ("choice", "local"),
            ("session-id", &session),
        ],
    )
    .unwrap();
    (server, url, c, choice.session_id.unwrap())
}

#[test]
fn apply_preserves_an_untracked_replacement() {
    let (server, url, c, session) = chosen_collection_conflict("review-untracked", true);
    let path = c.path().to_owned();
    drop(c);
    std::fs::rename(&path, path.with_extension("saved")).unwrap();
    copy_live_server(&server, &path);
    let mut replacement = Context::open_existing(&path).unwrap();
    assert!(!replacement.catalog().is_replica().unwrap());
    let result = resolve(
        &mut replacement,
        &[("action", "apply"), ("session-id", &session), ("url", &url)],
    );
    assert!(
        replacement.catalog().collection(1).unwrap().is_some(),
        "{result:?}"
    );
    assert!(result.is_err());
}

#[test]
fn apply_preserves_a_newer_replica_and_server_revision() {
    let (server, url, c, session) = chosen_collection_conflict("review-newer", true);
    let path = c.path().to_owned();
    drop(c);
    let s = Context::open_existing(&server).unwrap();
    s.catalog().rename_collection(1, "Changed").unwrap();
    s.catalog().rename_collection(1, "Server").unwrap();
    let newer = replica(&server, "newer.sqlite", &url);
    let new_path = newer.path().to_owned();
    drop(newer);
    std::fs::rename(&path, path.with_extension("saved")).unwrap();
    std::fs::rename(new_path, &path).unwrap();
    let mut replacement = Context::open_existing(&path).unwrap();
    let result = resolve(
        &mut replacement,
        &[("action", "apply"), ("session-id", &session), ("url", &url)],
    );
    assert!(s.catalog().collection(1).unwrap().is_some(), "{result:?}");
    assert!(replacement.catalog().collection(1).unwrap().is_some());
    assert!(result.is_err());
}

#[test]
fn apply_checks_the_baseline_even_at_the_same_generation() {
    let (server, url, mut c, session) = chosen_collection_conflict("changed-base", true);
    let (generation, bytes) = c.catalog().replica_base().unwrap().unwrap();
    let mut altered = bytes.clone();
    *altered.last_mut().unwrap() ^= 1;
    c.catalog().set_replica_base(generation, &altered).unwrap();
    let apply = [
        ("action", "apply"),
        ("session-id", session.as_str()),
        ("url", url.as_str()),
    ];
    assert!(resolve(&mut c, &apply)
        .unwrap_err()
        .to_string()
        .contains("baseline changed"));
    assert!(c.catalog().collection(1).unwrap().is_some());
    assert!(Context::open_existing(&server)
        .unwrap()
        .catalog()
        .collection(1)
        .unwrap()
        .is_some());
    c.catalog().set_replica_base(generation, &bytes).unwrap();
    assert!(resolve(&mut c, &apply).unwrap().applied);
}

#[test]
fn legacy_conflict_session_checks_the_reviewed_revision() {
    let (_server, url, mut c, _session) = chosen_collection_conflict("legacy-apply", true);
    let state = rusqlite::Connection::open(c.sync_state_path().unwrap()).unwrap();
    state
        .execute("UPDATE sync_session SET session_id='old-session'", [])
        .unwrap();
    let session = resolve(&mut c, &[("action", "list")])
        .unwrap()
        .session_id
        .unwrap();
    let apply = [
        ("action", "apply"),
        ("session-id", session.as_str()),
        ("url", url.as_str()),
    ];
    let (generation, bytes) = c.catalog().replica_base().unwrap().unwrap();
    let (id, mut records) = icatalog_sync::delta::decode(&bytes).unwrap();
    for record in &mut records {
        if let icatalog_sync::delta::Value::Collection(row) = &mut record.value {
            row.revision += 1;
        }
    }
    let altered = icatalog_sync::delta::encode(&id, &records).unwrap();
    c.catalog().set_replica_base(generation, &altered).unwrap();
    assert!(resolve(&mut c, &apply)
        .unwrap_err()
        .to_string()
        .contains("baseline changed"));
    c.catalog().set_replica_base(generation, &bytes).unwrap();
    assert!(resolve(&mut c, &apply).unwrap().applied);
}

#[test]
fn retry_apply_preserves_a_newer_local_undo() {
    let (server, url, mut c, session) = chosen_collection_conflict("review-retry", false);
    let offline = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let offline_url = format!("http://{}", offline.local_addr().unwrap());
    drop(offline);
    assert!(resolve(
        &mut c,
        &[
            ("action", "apply"),
            ("session-id", &session),
            ("url", &offline_url)
        ]
    )
    .is_err());
    assert_eq!(c.catalog().collection(1).unwrap().unwrap().name, "Local");
    let undo = icatalog_engine::dispatch_guarded(
        &mut c,
        "collection",
        Params::new()
            .set("action", "rename")
            .set("id", "1")
            .set("name", "Server"),
    );
    undo.unwrap();
    let result = resolve(
        &mut c,
        &[("action", "apply"), ("session-id", &session), ("url", &url)],
    )
    .unwrap();
    assert!(result.applied);
    assert_eq!(c.catalog().collection(1).unwrap().unwrap().name, "Server");
    let canonical = Context::open_existing(&server).unwrap();
    assert_eq!(
        canonical.catalog().collection(1).unwrap().unwrap().name,
        "Server"
    );
}

#[test]
fn conflict_prevents_local_deletion_and_remains_resolvable() {
    let (server, url, mut c, session) = chosen_collection_conflict("review-blocked", false);
    for action in ["delete", "rename", "add"] {
        let mut params = Params::new();
        params.set("action", action).set("id", "1");
        if action == "rename" {
            params.set("name", "Unreviewed");
        }
        if action == "add" {
            params.set("asset", "1");
        }
        let error = icatalog_engine::dispatch_guarded(&mut c, "collection", &params).unwrap_err();
        assert!(error.to_string().contains("finish sync recovery"));
    }
    assert_eq!(c.catalog().collection(1).unwrap().unwrap().name, "Server");
    command(
        &mut c,
        "collection",
        &[("action", "rename"), ("id", "2"), ("name", "Other")],
    );
    let result = resolve(
        &mut c,
        &[("action", "apply"), ("session-id", &session), ("url", &url)],
    )
    .unwrap();
    assert!(result.applied);
    let canonical = Context::open_existing(&server).unwrap();
    for ctx in [&canonical, &c] {
        assert_eq!(ctx.catalog().collection(1).unwrap().unwrap().name, "Local");
        assert_eq!(ctx.catalog().collection(2).unwrap().unwrap().name, "Other");
    }
}

#[test]
fn failed_swap_protects_asset_and_collection_drafts_until_sync_retries() {
    let dir = temp_dir("retry-deleted-asset-draft");
    let (server, url) = seed(&dir);
    let mut c = replica(&server, "draft.sqlite", &url);
    command(&mut c, "edit", &[("id", "1"), ("rating", "4")]);
    command(
        &mut c,
        "collection",
        &[("action", "add"), ("id", "1"), ("asset", "1")],
    );
    let nas = Context::open_existing(&server).unwrap();
    nas.catalog().delete_collection(1).unwrap();
    nas.catalog().delete_asset(1).unwrap();
    let path = c.path().to_owned();
    let companion = c.sync_state_path().unwrap();
    let report = sync(&mut c, &url);
    assert_eq!(report.conflicts.len(), 2);
    let backup = report.backup.unwrap();
    drop(c);
    // Recreate the state after a failed replacement. The old local file
    // is still active and the journal holds its exact revision.
    std::fs::copy(&backup, &path).unwrap();
    rusqlite::Connection::open(companion)
        .unwrap()
        .execute("UPDATE sync_recovery SET phase='retry'", [])
        .unwrap();
    let mut c = Context::open_existing(&path).unwrap();
    let error = icatalog_engine::dispatch_guarded(
        &mut c,
        "edit",
        Params::new().set("id", "1").set("rating", "5"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("finish sync recovery"));
    assert_eq!(c.catalog().annotation(1).unwrap().unwrap().rating, 4);
    let error = icatalog_engine::dispatch_guarded(
        &mut c,
        "collection",
        Params::new().set("action", "delete").set("id", "1"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("finish sync recovery"));
    assert_eq!(c.catalog().collection_assets(1).unwrap(), vec![1]);
    assert_eq!(sync(&mut c, &url).conflicts, report.conflicts);
    assert!(c.catalog().asset(1).unwrap().is_none());
    assert!(c.catalog().collection(1).unwrap().is_none());
    let saved = Context::open_read_only(backup).unwrap();
    assert_eq!(saved.catalog().annotation(1).unwrap().unwrap().rating, 4);
    assert_eq!(saved.catalog().collection_assets(1).unwrap(), vec![1]);
}

#[cfg(unix)]
#[test]
fn server_after_catalogue_move() {
    let dir = temp_dir("server-copy");
    let (server, url) = seed(&dir);
    let http = UreqTransport::new();
    let manifest = format!("{url}/catalogue/manifest");
    assert_eq!(http.get(&manifest).unwrap().status, 200);
    let archived = dir.join("previous.sqlite");
    std::fs::rename(&server, &archived).unwrap();
    std::fs::copy(&archived, &server).unwrap();
    let mut active = Context::open_existing(&server).unwrap();
    command(&mut active, "edit", &[("id", "1"), ("rating", "5")]);
    let dest = dir.join("new-replica.sqlite");
    let mut ctx = Context::for_destination(&dest).unwrap();
    let edits = icatalog_sync::delta::encode("test", &[]).unwrap();
    for response in [
        http.get(&manifest).unwrap(),
        http.get(&format!("{url}/info")).unwrap(),
        http.get(&format!("{url}/preview/{}", "a".repeat(64)))
            .unwrap(),
        http.post(&format!("{url}/annotations"), &edits).unwrap(),
    ] {
        assert_eq!(response.status, 500);
        assert!(String::from_utf8_lossy(&response.body).contains("restart"));
    }
    let error = icatalog_sync::clone_catalogue(&mut ctx, &http, &url).unwrap_err();
    assert!(error.to_string().contains("restart"), "{error}");
    assert!(!dest.exists());
}
