#![cfg(test)]

use icatalog_catalog::{AssetQuery, Catalog, SmartRules};

fn fixture() -> Catalog {
    let c = Catalog::open_in_memory().unwrap();
    c.insert_catalogue("smart-test", "t").unwrap();
    c.connection().execute_batch("INSERT INTO asset(id,uid,name,path,format) VALUES
        (1,'one','One.jpg','/synthetic/One.jpg','JPEG'),(2,'two','Two.nef','/synthetic/Two.nef','NEF'),(3,'three','Three.jpg','/synthetic/Three.jpg','JPEG');
        INSERT INTO annotation(asset_id,rating,label) VALUES (1,5,2),(2,4,2);
        INSERT INTO asset_meta(asset_id,captured_local,make,model,lens) VALUES
        (1,'2024-02-29T23:59:59','Example','Camera','24-70 mm'),(2,'2024-03-01T00:00:00','Other','Camera','50 mm');
        INSERT INTO keyword(id,name) VALUES (1,'Keep'); INSERT INTO asset_keyword(asset_id,keyword_id) VALUES (1,1),(2,1);").unwrap();
    c
}

fn smart(c: &Catalog, rules: SmartRules) -> i64 {
    let id = c.insert_collection("Smart").unwrap();
    c.set_smart_rules(id, &rules).unwrap();
    id
}

#[test]
fn format_alternatives_share_preview_membership_counts_and_query_semantics() {
    let c = fixture();
    c.connection()
        .execute_batch(
            "INSERT INTO asset(id,uid,name,path,format) VALUES
        (4,'four','Four.tif','/four.tif','TIFF'),
        (5,'five','Five.png','/five.png','PNG'),
        (6,'six','Unknown.jpg','/unknown.jpg',NULL);",
        )
        .unwrap();
    let id = c.insert_collection("Formats").unwrap();
    // Older versions accepted these literals. They must remain readable and
    // editable, including through collection enumeration used by UI and sync.
    c.set_smart_rules(
        id,
        &SmartRules {
            format: Some("., ;".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(c.smart_rules(id).unwrap().is_some());
    assert_eq!(c.all_collections().unwrap().len(), 1);
    assert_eq!(c.collection_states().unwrap().len(), 1);
    assert!(c.collection_assets(id).unwrap().is_empty());
    for (format, expected) in [
        ("JPEG", vec![1, 3]),
        ("jpeg, NEF", vec![1, 2, 3]),
        (".JpG; .nEf .tif", vec![1, 2, 3, 4]),
        ("jpe, TIFF, jpeg,", vec![1, 3, 4]),
        ("NE, JP, %", vec![]),
        ("PNG, unknown", vec![5]),
        (", ; ", vec![]),
        (".", vec![]),
        ("JPEG, .", vec![1, 3]),
    ] {
        let rules = SmartRules {
            format: Some(format.into()),
            ..Default::default()
        };
        c.set_smart_rules(id, &rules).unwrap();
        assert_eq!(c.smart_rules(id).unwrap(), Some(rules.clone()));
        assert_eq!(
            c.count_smart_matches(&rules).unwrap(),
            expected.len() as i64
        );
        assert_eq!(c.collection_assets(id).unwrap(), expected, "{format}");
        assert_eq!(
            c.collection_asset_counts().unwrap(),
            vec![(id, expected.len() as i64)]
        );
        let query = AssetQuery {
            collection_id: Some(id),
            ..Default::default()
        };
        let mut ids: Vec<_> = c
            .query_assets(&query)
            .unwrap()
            .iter()
            .map(|a| a.id)
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, expected);
    }
    let rules = SmartRules {
        format: Some("jpg,nef".into()),
        min_rating: Some(5),
        ..Default::default()
    };
    c.set_smart_rules(id, &rules).unwrap();
    assert_eq!(c.count_smart_matches(&rules).unwrap(), 1);
    assert_eq!(c.collection_assets(id).unwrap(), vec![1]);
    for invalid in ["".to_owned(), "x".repeat(1025), "jpg\nnef".into()] {
        let bad = SmartRules {
            format: Some(invalid),
            ..Default::default()
        };
        assert!(c.set_smart_rules(id, &bad).is_err());
        assert!(c.count_smart_matches(&bad).is_err());
        assert_eq!(c.smart_rules(id).unwrap(), Some(rules.clone()));
    }
}

#[test]
fn saving_identical_smart_rules_and_name_does_not_advance_sync_state() {
    let c = fixture();
    let rules = SmartRules {
        keyword: Some("Keep".into()),
        max_rating: Some(4),
        ..Default::default()
    };
    let id = smart(&c, rules.clone());
    let state = || {
        let generation = c.generation().unwrap().unwrap();
        let revision: i64 = c
            .connection()
            .query_row(
                "SELECT revision FROM sync_revision WHERE kind='collection' AND entity_id=?1",
                [id],
                |row| row.get(0),
            )
            .unwrap();
        (generation, revision)
    };
    let original = state();
    c.set_smart_rules(id, &rules).unwrap();
    c.rename_collection(id, "Smart").unwrap();
    assert_eq!(state(), original);
    let changed = SmartRules {
        max_rating: None,
        ..rules
    };
    c.set_smart_rules(id, &changed).unwrap();
    assert!(state().0 > original.0);
    assert!(state().1 > original.1);
}

#[test]
fn unicode_case_variants_match_smart_text_camera_and_lens() {
    let c = Catalog::open_in_memory().unwrap();
    c.insert_catalogue("unicode-smart", "t").unwrap();
    c.connection()
        .execute_batch(
            "INSERT INTO asset(id,uid,name,path) VALUES (1,'a','café.jpg','/Été/café.jpg');
        INSERT INTO asset_meta(asset_id,make,model,lens) VALUES (1,'NIKON','Élite','Étoile');",
        )
        .unwrap();
    let id = smart(
        &c,
        SmartRules {
            text: Some("CAFÉ".into()),
            camera: Some("élite".into()),
            lens: Some("éTOILE".into()),
            ..Default::default()
        },
    );
    assert_eq!(c.collection_assets(id).unwrap(), vec![1]);
    assert_eq!(
        c.count_smart_matches(&c.smart_rules(id).unwrap().unwrap())
            .unwrap(),
        1
    );
}

#[test]
fn live_rules_counts_memberships_union_and_paging_share_the_same_results() {
    let c = fixture();
    let id = smart(
        &c,
        SmartRules {
            format: Some("jpeg".into()),
            captured_from: Some("2024-02-29".into()),
            captured_to: Some("2024-02-29".into()),
            camera: Some("example camera".into()),
            lens: Some("70".into()),
            min_rating: Some(5),
            max_rating: Some(5),
            label: Some(2),
            keyword: Some("Keep".into()),
            text: Some("ONE".into()),
            expression: None,
        },
    );
    assert_eq!(c.collection_assets(id).unwrap(), vec![1]);
    assert_eq!(c.collection_asset_counts().unwrap(), vec![(id, 1)]);
    assert_eq!(c.asset_collection_ids(1).unwrap(), vec![id]);
    assert_eq!(c.collection_memberships(&[3, 1, 1]).unwrap(), vec![(1, id)]);
    let album = c.insert_collection("Manual").unwrap();
    c.add_to_collection(album, 1).unwrap();
    c.add_to_collection(album, 2).unwrap();
    let q = AssetQuery {
        collection_ids: Some(vec![id, album, id]),
        limit: Some(1),
        offset: Some(1),
        ..Default::default()
    };
    assert_eq!(
        c.query_assets(&q)
            .unwrap()
            .iter()
            .map(|a| a.id)
            .collect::<Vec<_>>(),
        vec![2]
    );
    let q = AssetQuery {
        collection_id: Some(id),
        text_like: Some("absent".into()),
        ..Default::default()
    };
    assert!(c.query_assets(&q).unwrap().is_empty());
    c.connection()
        .execute("UPDATE annotation SET rating=3 WHERE asset_id=1", [])
        .unwrap();
    assert!(c.collection_assets(id).unwrap().is_empty());
    assert!(c.asset_collection_ids(1).unwrap().contains(&album));
    assert_eq!(
        c.collection_asset_counts()
            .unwrap()
            .into_iter()
            .find(|(i, _)| *i == id),
        Some((id, 0))
    );
    assert!(c.add_to_collection(id, 2).is_err());
    assert!(c.remove_from_collection(id, 1).is_err());
    assert!(c
        .connection()
        .execute("INSERT INTO collection_asset VALUES (?1,2)", [id])
        .is_err());
    c.connection()
        .execute("DELETE FROM collection WHERE id=?1", [id])
        .unwrap();
    assert!(c.smart_rules(id).unwrap().is_none());
    assert_eq!(c.stats().unwrap().assets, 3);
}

#[test]
fn missing_metadata_zero_annotations_and_literal_text_are_explicit() {
    let c = fixture();
    let id = smart(
        &c,
        SmartRules {
            label: Some(0),
            ..Default::default()
        },
    );
    assert_eq!(c.collection_assets(id).unwrap(), vec![3]);
    for rules in [
        SmartRules {
            min_rating: Some(0),
            ..Default::default()
        },
        SmartRules {
            format: Some("JPEG".into()),
            ..Default::default()
        },
    ] {
        c.set_smart_rules(id, &rules).unwrap();
        assert!(c.collection_assets(id).unwrap().contains(&3));
    }
    for rules in [
        SmartRules {
            lens: Some("mm".into()),
            ..Default::default()
        },
        SmartRules {
            captured_to: Some("2025-01-01".into()),
            ..Default::default()
        },
    ] {
        c.set_smart_rules(id, &rules).unwrap();
        assert_eq!(c.collection_assets(id).unwrap(), vec![1, 2]);
    }
    for text in ["%", "_", "' OR 1=1 --", "🦀"] {
        c.set_smart_rules(
            id,
            &SmartRules {
                text: Some(text.into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(c.collection_assets(id).unwrap().is_empty());
    }
    c.set_smart_rules(
        id,
        &SmartRules {
            keyword: Some("keep".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(c.collection_assets(id).unwrap().is_empty()); // exact keyword case
}

#[test]
fn individual_rules_follow_new_assets_metadata_and_keywords() {
    let c = fixture();
    let id = smart(
        &c,
        SmartRules {
            format: Some("NEF".into()),
            ..Default::default()
        },
    );
    for (rules, expected) in [
        (
            SmartRules {
                camera: Some("OTHER".into()),
                ..Default::default()
            },
            vec![2],
        ),
        (
            SmartRules {
                lens: Some("50".into()),
                ..Default::default()
            },
            vec![2],
        ),
        (
            SmartRules {
                format: Some("NEF".into()),
                ..Default::default()
            },
            vec![2],
        ),
        (
            SmartRules {
                captured_to: Some("2024-02-29".into()),
                ..Default::default()
            },
            vec![1],
        ),
        (
            SmartRules {
                captured_from: Some("2024-03-01".into()),
                ..Default::default()
            },
            vec![2],
        ),
        (
            SmartRules {
                label: Some(2),
                ..Default::default()
            },
            vec![1, 2],
        ),
        (
            SmartRules {
                min_rating: Some(5),
                ..Default::default()
            },
            vec![1],
        ),
        (
            SmartRules {
                keyword: Some("Keep".into()),
                ..Default::default()
            },
            vec![1, 2],
        ),
        (
            SmartRules {
                text: Some("TWO.NEF".into()),
                ..Default::default()
            },
            vec![2],
        ),
    ] {
        assert_eq!(
            c.count_smart_matches(&rules).unwrap(),
            expected.len() as i64
        );
        c.set_smart_rules(id, &rules).unwrap();
        assert_eq!(c.collection_assets(id).unwrap(), expected);
    }
    c.set_smart_rules(
        id,
        &SmartRules {
            lens: Some("50".into()),
            ..Default::default()
        },
    )
    .unwrap();
    c.connection()
        .execute_batch("INSERT INTO asset_meta(asset_id,lens) VALUES (3,'50 mm');")
        .unwrap();
    assert_eq!(c.collection_assets(id).unwrap(), vec![2, 3]);
    c.connection()
        .execute("UPDATE asset_meta SET lens=NULL WHERE asset_id=2", [])
        .unwrap();
    assert_eq!(c.collection_assets(id).unwrap(), vec![3]);
    c.set_smart_rules(
        id,
        &SmartRules {
            format: Some("JPEG".into()),
            ..Default::default()
        },
    )
    .unwrap();
    c.connection().execute_batch("INSERT INTO asset(id,uid,name,path,format) VALUES(4,'four','Four','/synthetic/Four','jpeg');").unwrap();
    assert_eq!(c.collection_assets(id).unwrap(), vec![1, 3, 4]);
    c.set_smart_rules(
        id,
        &SmartRules {
            keyword: Some("Keep".into()),
            ..Default::default()
        },
    )
    .unwrap();
    c.add_asset_keyword(4, 1).unwrap();
    c.remove_asset_keyword(1, 1).unwrap();
    assert_eq!(c.collection_assets(id).unwrap(), vec![2, 4]);
}

#[test]
fn rule_validation_is_bounded_and_rejects_invalid_dates_and_ranges() {
    for date in [
        "",
        "0000-01-01",
        "2023-02-29",
        "1900-02-29",
        "2024-04-31",
        "2024-13-01",
        "2024-01-00",
        "2024-1-01",
        "2024-01-01T00:00:00",
        "😺-01-01",
        "999999999999999999",
    ] {
        assert!(
            SmartRules {
                captured_from: Some(date.into()),
                ..Default::default()
            }
            .validate()
            .is_err(),
            "{date}"
        );
    }
    for date in ["2000-02-29", "2024-02-29", "2024-12-31"] {
        assert!(SmartRules {
            captured_from: Some(date.into()),
            ..Default::default()
        }
        .validate()
        .is_ok());
    }
    for rules in [
        SmartRules::default(),
        SmartRules {
            text: Some("x".repeat(1025)),
            ..Default::default()
        },
        SmartRules {
            text: Some("bad\0text".into()),
            ..Default::default()
        },
        SmartRules {
            min_rating: Some(i64::MAX),
            ..Default::default()
        },
        SmartRules {
            label: Some(-1),
            ..Default::default()
        },
        SmartRules {
            captured_from: Some("2025-01-01".into()),
            captured_to: Some("2024-01-01".into()),
            ..Default::default()
        },
    ] {
        assert!(rules.validate().is_err());
    }
}

#[test]
fn migration_from_v5_preserves_manual_membership_and_asset_identity() {
    // Construct the actual preceding schema, then use the normal opener.
    let path = std::env::temp_dir().join(format!(
        "icat-smart-migration-{}.sqlite",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_utc TEXT NOT NULL);").unwrap();
        for (index, sql) in [
            include_str!("../src/v1.sql"),
            include_str!("../src/v2.sql"),
            include_str!("../src/v3.sql"),
            include_str!("../src/v4.sql"),
            include_str!("../src/v5.sql"),
        ]
        .into_iter()
        .enumerate()
        {
            c.execute_batch(sql).unwrap();
            c.execute("INSERT INTO schema_migrations VALUES(?1,'t')", [index + 1])
                .unwrap();
        }
        c.execute_batch("INSERT INTO catalogue VALUES ('legacy',0,'t',5); INSERT INTO asset(id,uid,name,path) VALUES(1,'stable','One','/one'); INSERT INTO collection VALUES(1,'Manual'); INSERT INTO collection_asset VALUES(1,1);").unwrap();
    }
    let c = Catalog::open(&path).unwrap();
    assert_eq!(c.schema_version().unwrap(), 12);
    assert_eq!(c.collection_assets(1).unwrap(), vec![1]);
    assert_eq!(c.asset(1).unwrap().unwrap().uid, "stable");
    assert!(c.collection(1).unwrap().unwrap().rules.is_none());
    let rules = SmartRules {
        text: Some("One".into()),
        ..Default::default()
    };
    let id = smart(&c, rules.clone());
    drop(c);
    let c = Catalog::open(&path).unwrap();
    assert_eq!(c.smart_rules(id).unwrap(), Some(rules));
    assert_eq!(c.collection_assets(id).unwrap(), vec![1]);
    drop(c);
    let _ = std::fs::remove_file(path);
}

#[test]
fn conversion_keeps_identity_and_freezes_the_complete_grouped_match_set() {
    let c = fixture();
    let id = c.insert_collection("Album").unwrap();
    let other = c.insert_collection("Album").unwrap();
    c.add_to_collection(id, 2).unwrap();
    c.add_to_collection(other, 2).unwrap();
    let before = c.collection(id).unwrap().unwrap();
    let generation = c.generation().unwrap();
    let rules = SmartRules::from_json(r#"{"any":[{"all":[{"field":"keyword","value":"Keep"},{"field":"min-rating","value":5}]},{"field":"text","value":"Three"}]}"#).unwrap();
    c.convert_to_smart(id, &rules).unwrap();
    let smart = c.collection(id).unwrap().unwrap();
    assert_eq!(smart.uid, before.uid);
    assert_eq!(smart.name, before.name);
    assert!(smart.revision > before.revision);
    assert!(c.generation().unwrap() > generation);
    assert_eq!(smart.rules.as_ref(), Some(&rules));
    assert_eq!(c.collection_assets(id).unwrap(), [1, 3]);
    assert!(c.add_to_collection(id, 2).is_err());
    assert_eq!(c.asset_collection_ids(2).unwrap(), [other]);
    c.connection()
        .execute("UPDATE annotation SET rating=5 WHERE asset_id=2", [])
        .unwrap();
    assert_eq!(c.count_smart_matches(&rules).unwrap(), 3);
    let generation = c.generation().unwrap();
    assert_eq!(c.convert_to_manual(id).unwrap(), 3);
    let manual = c.collection(id).unwrap().unwrap();
    assert_eq!(manual.uid, before.uid);
    assert_eq!(manual.name, before.name);
    assert!(manual.revision > smart.revision);
    assert!(c.generation().unwrap() > generation);
    assert!(manual.rules.is_none());
    assert_eq!(c.collection_tombstone_revision(&manual.uid).unwrap(), None);
    c.connection()
        .execute("UPDATE annotation SET rating=0", [])
        .unwrap();
    assert_eq!(c.collection_assets(id).unwrap(), [1, 2, 3]);
    c.remove_from_collection(id, 2).unwrap();
    assert_eq!(c.collection_assets(id).unwrap(), [1, 3]);
    assert_eq!(c.collection_assets(other).unwrap(), [2]);
    assert_eq!(c.asset(2).unwrap().unwrap().name, "Two.nef");
}

#[test]
fn conversions_roll_back_removed_members_rules_and_counters_on_write_failure() {
    let c = fixture();
    let id = c.insert_collection("Draft").unwrap();
    c.add_to_collection(id, 2).unwrap();
    let rules = SmartRules {
        format: Some("jpeg".into()),
        ..Default::default()
    };
    let before = c.collection_states().unwrap();
    let generation = c.generation().unwrap();
    c.connection()
        .execute_batch(
            "CREATE TRIGGER stop_rule BEFORE INSERT ON smart_rule_node
        WHEN NEW.ordinal=1 BEGIN SELECT RAISE(ABORT,'stop rule'); END;",
        )
        .unwrap();
    assert!(c.convert_to_smart(id, &rules).is_err());
    assert_eq!(c.collection_states().unwrap(), before);
    assert_eq!(c.generation().unwrap(), generation);
    assert!(c.connection().is_autocommit());
    c.connection()
        .execute_batch("DROP TRIGGER stop_rule")
        .unwrap();
    c.convert_to_smart(id, &rules).unwrap();
    let before = c.collection_states().unwrap();
    let generation = c.generation().unwrap();
    c.connection()
        .execute_batch(
            "CREATE TRIGGER stop_member BEFORE INSERT ON collection_asset
        WHEN NEW.asset_id=3 BEGIN SELECT RAISE(FAIL,'stop member'); END;",
        )
        .unwrap();
    assert!(c.convert_to_manual(id).is_err());
    assert_eq!(c.collection_states().unwrap(), before);
    assert_eq!(c.generation().unwrap(), generation);
    assert_eq!(c.collection_assets(id).unwrap(), [1, 3]);
    assert!(c.connection().is_autocommit());
}

#[test]
fn conversion_handles_empty_sets_and_more_than_one_desktop_page() {
    let c = fixture();
    let id = c.insert_collection("Large").unwrap();
    let rules = SmartRules {
        format: Some("PNG".into()),
        ..Default::default()
    };
    c.convert_to_smart(id, &rules).unwrap();
    assert_eq!(c.convert_to_manual(id).unwrap(), 0);
    assert!(c.collection_assets(id).unwrap().is_empty());
    c.convert_to_smart(id, &rules).unwrap();
    c.connection().execute_batch("WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<1025)
        INSERT INTO asset(uid,name,path,format) SELECT 'png-'||i,i||'.png','/synthetic/'||i,'PNG' FROM seq").unwrap();
    let expected = c.collection_assets(id).unwrap();
    assert_eq!(c.convert_to_manual(id).unwrap(), 1025);
    assert_eq!(c.collection_assets(id).unwrap(), expected);
}

#[test]
fn conversion_refuses_hidden_manual_members_in_a_damaged_smart_collection() {
    let c = fixture();
    let id = smart(
        &c,
        SmartRules {
            format: Some("JPEG".into()),
            ..Default::default()
        },
    );
    c.connection()
        .execute_batch("DROP TRIGGER smart_no_manual_members")
        .unwrap();
    c.connection()
        .execute("INSERT INTO collection_asset VALUES(?1,2)", [id])
        .unwrap();
    let before = c.collection(id).unwrap();
    let generation = c.generation().unwrap();
    assert_eq!(c.collection_assets(id).unwrap(), [1, 3]);
    let mut incoming = c.collection_states().unwrap().remove(0);
    incoming.rules = None;
    incoming.name = "Remote".into();
    assert!(c.apply_collection_state(&incoming).is_err());
    assert!(c.convert_to_manual(id).is_err());
    assert_eq!(c.collection(id).unwrap(), before);
    assert_eq!(c.generation().unwrap(), generation);
    let member = c
        .connection()
        .query_row(
            "SELECT asset_id FROM collection_asset WHERE collection_id=?1",
            [id],
            |row| row.get::<_, i64>(0),
        )
        .unwrap();
    assert_eq!(member, 2);
}

#[test]
fn conversion_preserves_orphaned_rule_nodes_for_repair() {
    let c = fixture();
    let id = c.insert_collection("Manual").unwrap();
    c.add_to_collection(id, 1).unwrap();
    c.connection()
        .execute_batch(
            "PRAGMA foreign_keys=OFF;
        INSERT INTO smart_rule_node(collection_id,ordinal,kind) VALUES(1,0,0);
        PRAGMA foreign_keys=ON;",
        )
        .unwrap();
    let generation = c.generation().unwrap();
    let rules = SmartRules {
        text: Some("Two".into()),
        ..Default::default()
    };
    assert!(c.convert_to_smart(id, &rules).is_err());
    assert_eq!(c.collection_assets(id).unwrap(), [1]);
    assert_eq!(c.generation().unwrap(), generation);
    assert!(c.smart_rules(id).unwrap().is_none());
}
