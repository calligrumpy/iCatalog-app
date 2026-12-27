//! Real widgets and real HTTP commands over synthetic catalogues.
use super::*;

fn server(path: PathBuf) -> String {
    let server = icatalog_sync::server::bind("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        let mut ctx = Context::open(path).unwrap();
        let _ = icatalog_sync::server::serve_loop(server, &mut ctx);
    });
    format!("http://127.0.0.1:{port}")
}

fn catalogue_id(path: &Path) -> String {
    Context::open(path)
        .unwrap()
        .catalog()
        .catalogue()
        .unwrap()
        .unwrap()
        .id
}

fn menu(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label("Server").click();
    settle(h);
    h.get_by_label(label).click();
    settle(h);
}

fn connect(h: &mut Harness<'_, App>, url: &str, path: PathBuf) {
    menu(h, "Connect to Server…");
    h.get_by_label("Server address").type_text(url);
    // The native save picker supplies a PathBuf; emulate that result headlessly.
    h.state_mut().sync_dialog.as_mut().unwrap().destination = Some(path);
    settle(h);
    h.get_by_label("Clone").click();
    settle(h);
}

fn sync_now(h: &mut Harness<'_, App>) {
    menu(h, "Sync…");
    h.get_by_label("Sync now").click();
    settle(h);
}

#[test]
fn persisted_required_sync_latch_blocks_commands_and_cannot_be_dismissed() {
    let fixture = Fixture::new();
    Context::open(fixture.path())
        .unwrap()
        .set_sync_required(true)
        .unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    settle(&mut h);
    h.state_mut()
        .run_command("edit", &edit_params(1, "rating", "5"));
    settle(&mut h);
    assert!(h.state().worker.is_none());
    assert!(h.state().status.contains("read-only"));
    assert!(h
        .get_by_label("New Collection…")
        .accesskit_node()
        .is_disabled());
    assert!(h
        .get_by_label("Read-only: sync with the server before editing.")
        .rect()
        .is_positive());
    assert!(h.state().ctx.sync_required().unwrap());
}

#[test]
fn corrupt_sync_latch_fails_closed_and_keeps_an_actionable_banner() {
    let fixture = Fixture::new();
    let context = Context::open(fixture.path()).unwrap();
    let state_path = context.sync_state_path().unwrap();
    drop(context);
    std::fs::write(state_path, b"not a sync state database").unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    settle(&mut h);
    h.state_mut()
        .run_command("edit", &edit_params(1, "rating", "5"));
    settle(&mut h);
    assert!(h.state().worker.is_none());
    assert!(h.state().sync_read_only);
    assert!(h.state().sync_latch_error.is_some());
    assert!(h
        .get_by_label("New Collection…")
        .accesskit_node()
        .is_disabled());
    let banner = h
        .get_by_label("Read-only: the sync status could not be verified.")
        .rect();
    assert!(banner.is_positive());
}

#[test]
fn failed_opening_check_without_prior_latch_fails_closed_with_retry_and_details() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().sync_url = "https://server.invalid/catalogue".into();
    h.state_mut()
        .finish_opening_check(Err(icatalog_engine::EngineError::Internal(
            "certificate validation failed".into(),
        )));
    h.run_steps(2);
    assert!(!h.state().ctx.sync_required().unwrap());
    assert_eq!(
        h.state().catalogue_access_state(),
        CatalogueAccessState::CheckFailed
    );
    assert!(!h.state().can_edit_catalogue());
    assert!(h
        .get_by_label("Read-only: the sync status could not be verified.")
        .rect()
        .is_positive());
    h.get(
        By::new()
            .label("Details")
            .role(egui::accesskit::Role::DisclosureTriangle),
    )
    .click();
    settle(&mut h);
    assert!(h
        .get_by_label("internal error: certificate validation failed")
        .rect()
        .is_positive());
    assert!(h.get_by_label("Retry check").rect().is_positive());
    h.get_by_label("Connection settings…").click();
    settle(&mut h);
    assert!(h.state().settings_dialog.is_some());
}

#[test]
fn interrupted_recovery_phases_keep_edits_disabled_and_offer_safe_action() {
    let fixture = Fixture::new();
    let phases = [
        ("snapshot_ready", "Resume interrupted sync"),
        ("retry", "Sync now…"),
        ("applied", "Sync now…"),
        ("applying", "Apply saved choices and sync…"),
    ];
    for (phase, action) in phases {
        let mut h = fixture.harness([800.0, 600.0]);
        h.state_mut()
            .finish_local_recovery(Ok(icatalog_engine::Outcome::Sync(
                icatalog_engine::SyncOutcome::Resolve(icatalog_engine::SyncResolveResult {
                    conflicts: vec![],
                    applied: false,
                    recovery_backup: None,
                    session_id: Some("session-1".into()),
                    total_conflicts: 0,
                    page: 0,
                    page_size: 25,
                    all_choices_made: true,
                    recovery_phase: Some(phase.into()),
                    recovery_pending: true,
                    recovered: false,
                }),
            )));
        h.run_steps(2);
        assert_eq!(
            h.state().catalogue_access_state(),
            CatalogueAccessState::RecoveryRequired
        );
        assert!(!h.state().can_edit_catalogue());
        assert!(h.get_by_label(action).rect().is_positive());
    }
}

#[test]
fn failed_interrupted_recovery_reopens_catalogue_without_old_reader() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut()
        .finish_local_recovery(Ok(icatalog_engine::Outcome::Sync(
            icatalog_engine::SyncOutcome::Resolve(icatalog_engine::SyncResolveResult {
                conflicts: vec![],
                applied: false,
                recovery_backup: None,
                session_id: None,
                total_conflicts: 0,
                page: 0,
                page_size: 25,
                all_choices_made: false,
                recovery_phase: Some("snapshot_ready".into()),
                recovery_pending: true,
                recovered: false,
            }),
        )));
    h.run_steps(2);
    h.get_by_label("Resume interrupted sync").click();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        h.run_steps(2);
        if h.state().worker.is_none() && !h.state().recovering_snapshot {
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(h.state().ctx.path(), fixture.path());
    assert!(h.state().ctx.catalog().catalogue().unwrap().is_some());
    assert!(h.state().sync_read_only);
    assert!(!h.state().can_edit_catalogue());
}

#[test]
fn successful_recovery_reopens_context_and_persists_a_following_edit() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state().ctx.set_sync_required(false).unwrap();
    h.state_mut().ctx = Context::for_destination(fixture.path()).unwrap();
    h.state_mut().recovering_snapshot = true;
    h.state_mut().sync_read_only = true;
    h.state_mut().recovery_pending = true;
    h.state_mut().recovery_phase = Some("snapshot_ready".into());
    h.state_mut()
        .finish_sync_recovery(Ok(icatalog_engine::Outcome::Sync(
            icatalog_engine::SyncOutcome::Resolve(icatalog_engine::SyncResolveResult {
                conflicts: vec![],
                applied: false,
                recovery_backup: None,
                session_id: None,
                total_conflicts: 0,
                page: 0,
                page_size: 25,
                all_choices_made: false,
                recovery_phase: None,
                recovery_pending: false,
                recovered: true,
            }),
        )));
    assert_eq!(h.state().ctx.path(), fixture.path());
    assert!(h.state().can_edit_catalogue());
    h.state_mut()
        .run_command("edit", &edit_params(1, "rating", "5"));
    settle(&mut h);
    drop(h);
    assert_eq!(
        Context::open_existing(fixture.path())
            .unwrap()
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        5
    );
}

#[test]
fn opted_in_open_check_prompts_once_and_browse_choice_is_read_only() {
    let fixture = Fixture::new();
    let server_path = fixture.dir.path().join("startup-server.sqlite");
    std::fs::copy(fixture.path(), &server_path).unwrap();
    let url = server(server_path);
    // Automatic opening checks are reserved for established replicas.
    {
        let mut h = fixture.harness([800.0, 600.0]);
        menu(&mut h, "Sync…");
        h.get_by_label("Server address").type_text(&url);
        settle(&mut h);
        h.get_by_label("Use server state and preserve my current catalogue in a backup")
            .click();
        settle(&mut h);
        h.get_by_label("Sync now").click();
        settle(&mut h);
        assert!(h.state().replica, "{}", h.state().status);
    }
    let server_ctx = Context::open(fixture.dir.path().join("startup-server.sqlite")).unwrap();
    server_ctx
        .catalog()
        .insert_collection("Server change")
        .unwrap();
    drop(server_ctx);
    let catalogue_id = catalogue_id(&fixture.path());
    sync_ui::save_preferences(
        &fixture.path(),
        &sync_ui::SyncPreferences {
            catalogue_id,
            url,
            check_on_open: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    settle(&mut h);
    assert!(h.state().sync_decision.is_some(), "{}", h.state().status);
    assert!(h.state().sync_read_only);
    assert!(h
        .get_by_label("Server changes are available")
        .rect()
        .is_positive());
    h.get_by_label("Browse read-only").click_accesskit();
    settle(&mut h);
    assert!(h.state().sync_decision.is_none());
    assert!(h.state().sync_read_only);
    assert!(h
        .get_by_label("Read-only: sync with the server before editing.")
        .rect()
        .is_positive());
    assert!(h.state().ctx.sync_required().unwrap());
}

#[test]
fn dismissing_opening_consent_with_escape_keeps_catalogue_read_only() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().sync_decision = Some(icatalog_engine::SyncCheckResult {
        status: icatalog_engine::SyncCheckStatus::Reachable,
        catalogue_id: catalogue_id(&fixture.path()),
        baseline_generation: Some(0),
        local_generation: Some(0),
        server_generation: Some(1),
        replica: true,
        sync_required: true,
        pending: Vec::new(),
        conflicts: Vec::new(),
        recovery_backup: None,
    });
    h.state_mut().sync_read_only = true;
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(h.state().sync_decision.is_none());
    assert_eq!(
        h.state().catalogue_access_state(),
        CatalogueAccessState::SyncRequired
    );
    assert!(!h.state().can_edit_catalogue());
}

fn choose_client_folder(h: &mut Harness<'_, App>, answer: craft_dialogs::Answer) {
    let ctx = h.ctx.clone();
    h.state_mut().pickers.override_answer(&ctx, answer);
    h.get_by_label("Choose client folder…").click_accesskit();
    settle(h);
    assert!(!h.state().pickers.pending());
    assert!(h.state().worker.is_none());
}

fn client_folder(fixture: &Fixture) -> (PathBuf, PathBuf, PathBuf) {
    let folder = fixture.dir.path().join("client");
    std::fs::create_dir(&folder).unwrap();
    let token = folder.join("sync.token");
    let ca = folder.join("ca.pem");
    std::fs::write(&token, "synthetic-token").unwrap();
    std::fs::write(&ca, "synthetic-ca").unwrap();
    (folder, token, ca)
}

#[test]
fn connect_and_sync_select_both_client_files_or_keep_the_previous_draft() {
    use craft_dialogs::Answer;

    let fixture = Fixture::new();
    let (folder, token, ca) = client_folder(&fixture);
    let incomplete = fixture.dir.path().join("incomplete");
    std::fs::create_dir(&incomplete).unwrap();
    std::fs::write(incomplete.join("sync.token"), "different-token").unwrap();
    for clone in [true, false] {
        let mut h = fixture.harness([800.0, 600.0]);
        h.state_mut().open_sync_dialog(clone);
        settle(&mut h);
        h.get_by_label("Server address")
            .type_text("https://nas:8443");
        settle(&mut h);
        h.get_by_label("Security settings").click();
        settle(&mut h);
        choose_client_folder(&mut h, Answer::Paths(vec![folder.clone()]));
        assert!(h.state().sync_dialog.as_ref().unwrap().error.is_none());
        choose_client_folder(&mut h, Answer::Cancelled);
        choose_client_folder(&mut h, Answer::Paths(vec![incomplete.clone()]));
        let dialog = h.state().sync_dialog.as_ref().unwrap();
        assert!(dialog.error.as_ref().unwrap().contains("ca.pem"));
        assert_eq!(dialog.token_file.as_ref(), Some(&token));
        assert_eq!(dialog.ca_file.as_ref(), Some(&ca));
        assert!(!dialog.remember_security_files);
        assert_eq!(dialog.url, "https://nas:8443");
        assert!(h.state().sync_preferences.token_file.is_none());
        choose_client_folder(&mut h, Answer::Paths(vec![folder.clone()]));
        assert!(h.state().sync_dialog.as_ref().unwrap().error.is_none());
        h.get_by_label("Server address").click();
        settle(&mut h);
        h.get_by_label("Server address").type_text(".changed");
        settle(&mut h);
        let dialog = h.state().sync_dialog.as_ref().unwrap();
        assert!(dialog.token_file.is_none() && dialog.ca_file.is_none());
    }
}

#[test]
fn settings_client_folder_stays_session_only_without_consent() {
    use craft_dialogs::Answer;

    let fixture = Fixture::new();
    let (folder, token, ca) = client_folder(&fixture);
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().open_connection_settings();
    settle(&mut h);
    h.get_by_label("Server address")
        .type_text("https://nas:8443");
    settle(&mut h);
    choose_client_folder(&mut h, Answer::Paths(vec![folder.clone()]));
    choose_client_folder(&mut h, Answer::Paths(vec![fixture.dir.path().into()]));
    let dialog = h.state().settings_dialog.as_ref().unwrap();
    assert!(dialog.error.as_ref().unwrap().contains("ca.pem"));
    assert_eq!(dialog.token_file.as_ref(), Some(&token));
    assert_eq!(dialog.ca_file.as_ref(), Some(&ca));
    assert!(!dialog.remember_security_files);
    assert!(h.state().sync_preferences.token_file.is_none());
    choose_client_folder(&mut h, Answer::Paths(vec![folder]));
    h.get_by_label("Save connection settings").click_accesskit();
    settle(&mut h);
    assert!(h.state().settings_dialog.as_ref().unwrap().saved);
    let session = &h.state().sync_preferences;
    assert_eq!(session.token_file.as_deref(), token.to_str());
    assert_eq!(session.ca_file.as_deref(), ca.to_str());
    let saved = sync_ui::load_preferences(&fixture.path(), &catalogue_id(&fixture.path())).unwrap();
    assert!(saved.token_file.is_none() && saved.ca_file.is_none());
}

#[test]
fn remembered_security_paths_are_opt_in_and_restore_without_storing_contents() {
    let fixture = Fixture::new();
    for (theme, scale) in [(egui::Theme::Dark, 1.0), (egui::Theme::Light, 2.0)] {
        let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
        h.state_mut().open_settings();
        settle(&mut h);
        h.get_by_label("Sync — current catalogue").click();
        settle(&mut h);
        let token = fixture.dir.path().join("security/token.txt");
        let ca = fixture.dir.path().join("security/ca.pem");
        let marker = "synthetic-settings-check-token-0123456789abcdef";
        std::fs::create_dir_all(fixture.dir.path().join("security")).unwrap();
        std::fs::write(&token, marker).unwrap();
        assert_eq!(std::fs::read_to_string(&token).unwrap(), marker);
        {
            let dialog = h.state_mut().settings_dialog.as_mut().unwrap();
            dialog.token_file = Some(token.clone());
            dialog.ca_file = Some(ca.clone());
        }
        assert!(h
            .get_by_label("Remember token and CA file paths on this computer")
            .rect()
            .is_positive());
        h.state_mut()
            .settings_dialog
            .as_mut()
            .unwrap()
            .remember_security_files = true;
        h.get_by_label("Save connection settings").click_accesskit();
        settle(&mut h);
        assert!(
            h.state().sync_preferences.remember_security_files,
            "{} / {:?}",
            h.state().status,
            h.state()
                .settings_dialog
                .as_ref()
                .and_then(|dialog| dialog.error.clone())
        );
        h.get_by_label("Close").click();
        settle(&mut h);
        h.state_mut().open_sync_dialog(false);
        settle(&mut h);
        let dialog = h.state().sync_dialog.as_ref().unwrap();
        assert_eq!(dialog.token_file.as_ref(), Some(&token));
        assert_eq!(dialog.ca_file.as_ref(), Some(&ca));
        assert!(dialog.remember_security_files);
        let prefs =
            sync_ui::load_preferences(&fixture.path(), &catalogue_id(&fixture.path())).unwrap();
        assert_eq!(prefs.token_file.as_deref(), token.to_str());
        assert_eq!(prefs.ca_file.as_deref(), ca.to_str());
        let stored = std::fs::read_to_string({
            let mut name = fixture.path().as_os_str().to_os_string();
            name.push(".sync.toml");
            PathBuf::from(name)
        })
        .unwrap();
        assert!(!stored.contains(marker));
        assert_eq!(std::fs::read_to_string(&token).unwrap(), marker);
        h.get_by_label("Cancel").click();
        settle(&mut h);
    }
}

#[test]
fn repeated_settings_saves_preserve_synthetic_tokens_and_follow_path_opt_in() {
    let fixture = Fixture::new();
    let security = fixture.dir.path().join("security");
    std::fs::create_dir(&security).unwrap();
    let mut name = fixture.path().as_os_str().to_os_string();
    name.push(".sync.toml");
    let settings = PathBuf::from(name);
    let id = catalogue_id(&fixture.path());
    let mut files = Vec::new();
    for round in 0..40 {
        let remember = round % 2 == 0;
        let (theme, scale) = if round % 4 < 2 {
            (egui::Theme::Dark, 1.0)
        } else {
            (egui::Theme::Light, 2.0)
        };
        let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
        h.state_mut().open_settings();
        settle(&mut h);
        h.get_by_label("Sync — current catalogue").click();
        settle(&mut h);
        let token = security.join(format!("choice-{round}.txt"));
        let length = match (round / 4) % 3 {
            0 => 32,
            1 => 128,
            _ => 4096,
        };
        let marker = format!("synthetic-only-{round:02}");
        let value = format!("{marker}{}", "x".repeat(length - marker.len()));
        std::fs::write(&token, &value).unwrap();
        files.push((token.clone(), value));
        {
            let draft = h.state_mut().settings_dialog.as_mut().unwrap();
            draft.url = "https://catalogue.example".into();
            draft.token_file = Some(token.clone());
            draft.remember_security_files = remember;
        }
        settle(&mut h);
        h.get_by_label("Save connection settings").click_accesskit();
        settle(&mut h);
        assert!(h.state().settings_dialog.as_ref().unwrap().saved);
        h.get_by_label("Close").click();
        settle(&mut h);
        h.state_mut().open_sync_dialog(false);
        settle(&mut h);
        let current = h.state().sync_dialog.as_ref().unwrap();
        assert_eq!(current.token_file.as_ref(), Some(&token));
        assert_eq!(current.remember_security_files, remember);
        let saved = sync_ui::load_preferences(&fixture.path(), &id).unwrap();
        assert_eq!(saved.remember_security_files, remember);
        assert_eq!(
            saved.token_file.as_deref(),
            remember.then(|| token.to_str().unwrap())
        );
        let stored = std::fs::read_to_string(&settings).unwrap();
        assert!(!stored.contains("synthetic-only-"));
        for (path, original) in &files {
            assert_eq!(&std::fs::read_to_string(path).unwrap(), original);
            assert_eq!(
                stored.contains(path.file_name().unwrap().to_str().unwrap()),
                remember && path == &token
            );
        }
    }
}

#[test]
fn changing_sync_draft_address_clears_credentials_without_changing_saved_preferences() {
    let fixture = Fixture::new();
    let id = catalogue_id(&fixture.path());
    let old = sync_ui::SyncPreferences {
        catalogue_id: id.clone(),
        url: "https://old.example/catalogue".into(),
        check_on_open: true,
        remember_security_files: true,
        token_file: Some(fixture.dir.path().join("token").to_str().unwrap().into()),
        ca_file: Some(fixture.dir.path().join("ca.pem").to_str().unwrap().into()),
    };
    sync_ui::save_preferences(&fixture.path(), &old).unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    // Check on open starts a worker. Sync cannot open until that worker finishes.
    settle(&mut h);
    h.state_mut().open_sync_dialog(false);
    settle(&mut h);
    let dialog = h.state().sync_dialog.as_ref().unwrap();
    assert_eq!(dialog.url, old.url);
    assert!(dialog.token_file.is_some() && dialog.ca_file.is_some());
    assert!(dialog.remember_security_files);
    h.get_by_label("Server address").type_text(" ");
    settle(&mut h);
    let dialog = h.state().sync_dialog.as_ref().unwrap();
    assert!(dialog.token_file.is_none() && dialog.ca_file.is_none());
    assert!(!dialog.remember_security_files);
    assert_eq!(h.state().sync_preferences, old);
    assert_eq!(
        sync_ui::load_preferences(&fixture.path(), &id).unwrap(),
        old
    );
}

#[test]
fn conflict_resolver_exposes_field_choices_and_combines_only_list_values() {
    let fixture = Fixture::new();
    for (theme, scale) in [(egui::Theme::Dark, 1.0), (egui::Theme::Light, 2.0)] {
        let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
        h.state_mut().conflict_dialog = Some(sync_ui::ConflictDialog {
            conflicts: vec![icatalog_engine::SyncConflict {
                key: "asset-uid-red".into(),
                kind: icatalog_engine::SyncEntityKind::Asset,
                display_name: "Red.bmp".into(),
                fields: vec![
                    icatalog_engine::SyncFieldConflict {
                        field: "keywords".into(),
                        local: icatalog_engine::SyncValue::Set(vec!["local tag".into()]),
                        server: icatalog_engine::SyncValue::Set(vec!["server tag".into()]),
                        choice: None,
                    },
                    icatalog_engine::SyncFieldConflict {
                        field: "rating".into(),
                        local: icatalog_engine::SyncValue::Integer(4),
                        server: icatalog_engine::SyncValue::Integer(5),
                        choice: None,
                    },
                ],
                shared: vec![icatalog_engine::SyncSharedField {
                    field: "label".into(),
                    value: icatalog_engine::SyncValue::Integer(2),
                }],
                absent_server_draft: None,
            }],
            session_id: Some("session-1".into()),
            total_conflicts: 30,
            page: 0,
            page_size: 25,
            selected_conflict: 0,
            all_choices_made: false,
            error: None,
            recovery_backup: None,
            url: "https://nas:8443".into(),
            token_file: None,
            ca_file: None,
            remember_security_files: false,
        });
        h.run_steps(4);
        let title = h.get_by_label("Resolve sync conflicts").rect();
        let local = h.get_by_label("Keep your saved edits for keywords").rect();
        let server = h.get_by_label("Keep server version for rating").rect();
        let combine = h.get_by_label("Combine both lists for keywords").rect();
        assert!(title.top() >= 0.0 && title.bottom() < 600.0);
        assert!(local.left() >= 0.0 && local.right() < 800.0);
        assert!(server.left() >= 0.0 && server.right() < 800.0);
        assert!(combine.left() >= 0.0 && combine.right() < 800.0);
        assert!(h.get_by_label("Red.bmp").rect().is_positive());
        assert!(h
            .get_by_label("Combining makes a union of both lists; duplicate entries are removed.")
            .rect()
            .is_positive());
        assert!(h
            .get_by_label("Apply choices and sync")
            .accesskit_node()
            .is_disabled());
        assert!(!h
            .get_by_label("Next conflicts")
            .accesskit_node()
            .is_disabled());
        h.state_mut().finish_conflict_page(
            1,
            Ok(icatalog_engine::Outcome::Sync(
                icatalog_engine::SyncOutcome::Resolve(icatalog_engine::SyncResolveResult {
                    conflicts: vec![icatalog_engine::SyncConflict {
                        key: "asset-uid-blue".into(),
                        kind: icatalog_engine::SyncEntityKind::Asset,
                        display_name: "Blue.bmp".into(),
                        fields: vec![],
                        shared: vec![],
                        absent_server_draft: None,
                    }],
                    applied: false,
                    recovery_backup: None,
                    session_id: Some("session-1".into()),
                    total_conflicts: 30,
                    page: 1,
                    page_size: 25,
                    all_choices_made: false,
                    recovery_phase: None,
                    recovery_pending: false,
                    recovered: false,
                }),
            )),
        );
        h.run_steps(3);
        assert!(h.get_by_label("Blue.bmp").rect().is_positive());
        assert!(h.get_by_label("Conflict 26 of 30").rect().is_positive());
    }
}

#[test]
fn collection_deletion_conflict_names_the_two_outcomes() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().conflict_dialog = Some(sync_ui::ConflictDialog {
        conflicts: vec![icatalog_engine::SyncConflict {
            key: "collection:album".into(),
            kind: icatalog_engine::SyncEntityKind::Collection,
            display_name: "Album".into(),
            fields: vec![icatalog_engine::SyncFieldConflict {
                field: "existence".into(),
                local: icatalog_engine::SyncValue::Text("deleted".into()),
                server: icatalog_engine::SyncValue::Text("present".into()),
                choice: None,
            }],
            shared: vec![],
            absent_server_draft: None,
        }],
        session_id: Some("session-1".into()),
        total_conflicts: 1,
        page: 0,
        page_size: 50,
        selected_conflict: 0,
        all_choices_made: false,
        error: None,
        recovery_backup: None,
        url: "https://nas:8443".into(),
        token_file: None,
        ca_file: None,
        remember_security_files: false,
    });
    h.run_steps(4);
    assert!(h
        .get_by_label("Delete Collection and server changes")
        .rect()
        .is_positive());
    assert!(h
        .get_by_label("Keep server Collection")
        .rect()
        .is_positive());
    assert!(h
        .query_by_label("Combine both lists for existence")
        .is_none());
}

#[test]
fn successful_resolution_clears_page_and_restores_editing() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state().ctx.set_sync_required(false).unwrap();
    h.state_mut().sync_read_only = true;
    h.state_mut().recovery_conflicts = vec![icatalog_engine::SyncConflict {
        key: "asset:red".into(),
        kind: icatalog_engine::SyncEntityKind::Asset,
        display_name: "Red.bmp".into(),
        fields: vec![],
        shared: vec![],
        absent_server_draft: None,
    }];
    h.state_mut().sync_job = Some(sync_ui::SyncJob {
        path: fixture.path(),
        url: "https://server.invalid".into(),
        clone: false,
        untracked: false,
        selected_collections: None,
        selected_assets: None,
    });
    h.state_mut().finish_sync(Ok(icatalog_engine::Outcome::Sync(
        icatalog_engine::SyncOutcome::Resolve(icatalog_engine::SyncResolveResult {
            conflicts: vec![],
            applied: true,
            recovery_backup: None,
            session_id: None,
            total_conflicts: 0,
            page: 0,
            page_size: 25,
            all_choices_made: true,
            recovery_phase: None,
            recovery_pending: false,
            recovered: false,
        }),
    )));
    assert!(h.state().recovery_conflicts.is_empty());
    assert_eq!(
        h.state().catalogue_access_state(),
        CatalogueAccessState::Editable
    );
    assert!(h.state().can_edit_catalogue());
}

#[test]
fn ordinary_sync_after_applied_recovery_clears_cached_conflicts() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state().ctx.set_sync_required(false).unwrap();
    h.state_mut().sync_read_only = true;
    h.state_mut().recovery_conflicts = vec![icatalog_engine::SyncConflict {
        key: "asset:red".into(),
        kind: icatalog_engine::SyncEntityKind::Asset,
        display_name: "Red.bmp".into(),
        fields: vec![],
        shared: vec![],
        absent_server_draft: None,
    }];
    h.state_mut().sync_job = Some(sync_ui::SyncJob {
        path: fixture.path(),
        url: "https://server.invalid".into(),
        clone: false,
        untracked: false,
        selected_collections: None,
        selected_assets: None,
    });
    h.state_mut().finish_sync(Ok(icatalog_engine::Outcome::Sync(
        icatalog_engine::SyncOutcome::Run(icatalog_engine::SyncRunResult {
            text: "Sync complete".into(),
            conflicts: vec![],
            backup: None,
        }),
    )));
    assert!(h.state().recovery_conflicts.is_empty());
    assert_eq!(
        h.state().catalogue_access_state(),
        CatalogueAccessState::Editable
    );
}

#[test]
fn reopening_conflicts_reloads_saved_page_before_apply() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().recovery_conflicts = vec![icatalog_engine::SyncConflict {
        key: "asset:red".into(),
        kind: icatalog_engine::SyncEntityKind::Asset,
        display_name: "Red.bmp".into(),
        fields: vec![],
        shared: vec![],
        absent_server_draft: None,
    }];
    h.state_mut().recovery_page = 1;
    h.state_mut().recovery_total_conflicts = 26;
    h.state_mut().recovery_all_choices_made = true;
    h.state_mut().show_conflict_resolution();
    assert_eq!(h.state().conflict_page_pending, Some(1));
    let dialog = h.state().conflict_dialog.as_ref().unwrap();
    assert!(dialog.conflicts.is_empty());
    assert!(!dialog.all_choices_made);
}

#[test]
fn reopen_after_sync_keeps_missing_and_empty_catalogues_as_errors() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().ctx = Context::for_destination(&path).unwrap();

    std::fs::remove_file(&path).unwrap();
    h.state_mut().reopen_after_sync();
    assert!(!path.exists());
    assert!(h.state().catalogue_error.is_some());

    std::fs::write(&path, b"").unwrap();
    h.state_mut().reopen_after_sync();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
    assert!(h.state().catalogue_error.is_some());

    std::fs::remove_file(&path).unwrap();
    drop(Context::open(&path).unwrap());
    h.state_mut().reopen_after_sync();
    assert!(h.state().catalogue_error.is_some());
}

#[test]
fn completed_sync_reports_an_error_if_its_catalogue_disappears_before_reopen() {
    let fixture = Fixture::new();
    let url = server(fixture.path());
    let client = fixture.dir.path().join("reopen-race.sqlite");
    let mut h = fixture.harness([800.0, 600.0]);
    connect(&mut h, &url, client.clone());
    h.get_by_label("Close").click();
    settle(&mut h);

    h.get(By::new().label("Red.bmp").role(egui::Role::Button))
        .click();
    settle(&mut h);
    h.get_by_label("Add keyword").scroll_to_me();
    settle(&mut h);
    h.get_by_label("Add keyword").click();
    h.get_by_label("Add keyword")
        .type_text("unfinished keyword");
    settle(&mut h);
    assert_eq!(h.state().keyword_input, "unfinished keyword");
    let blocker = Context::open(&client).unwrap();
    blocker
        .catalog()
        .connection()
        .execute_batch("BEGIN IMMEDIATE")
        .unwrap();
    menu(&mut h, "Sync…");
    h.get_by_label("Sync now").click();
    h.run_steps(3);
    assert!(h.state().sync_job.is_some());
    blocker
        .catalog()
        .connection()
        .execute_batch("ROLLBACK")
        .unwrap();
    drop(blocker);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let result = loop {
        if let Some(result) = h.state_mut().worker.as_mut().unwrap().poll() {
            break result;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert!(result.is_ok());
    h.state_mut().worker = None;
    std::fs::remove_file(&client).unwrap();
    h.state_mut().finish_sync(result);

    assert!(!client.exists());
    assert!(h.state().catalogue_error.is_some());
    assert!(h.state().status.contains("Cannot reopen"));
    let dialog = h.state().sync_dialog.as_ref().unwrap();
    assert!(dialog.result.is_none());
    assert!(dialog.error.as_ref().unwrap().contains("Cannot reopen"));

    settle(&mut h);
    h.get_by_label("Cancel").click();
    settle(&mut h);
    h.get_by_label("Close catalogue").click();
    settle(&mut h);
    assert_eq!(h.state().keyword_input, "unfinished keyword");
    assert!(!h.state().close_catalogue_requested);
    assert!(
        h.query_by_label("Copy keyword").is_some() && h.query_by_label("Discard draft").is_some(),
        "{}",
        h.state().status
    );
    h.get_by_label("Discard draft").click();
    settle(&mut h);
    h.get_by_label("Close catalogue").click();
    settle(&mut h);
    assert!(h.state().keyword_input.is_empty());
    assert!(h.state().close_catalogue_requested);
}

#[test]
fn desktop_clone_first_edits_push_pull_and_idle_refresh_the_live_session() {
    let fixture = Fixture::new();
    let server_path = fixture.dir.path().join("server.sqlite");
    std::fs::copy(fixture.path(), &server_path).unwrap();
    let url = server(server_path.clone());
    let client_path = fixture.dir.path().join("client.sqlite");
    let original_bytes = std::fs::read(fixture.path()).unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    connect(&mut h, &url, client_path.clone());
    assert_eq!(h.state().path, client_path);
    assert!(h.state().replica);
    assert!(h
        .state()
        .sync_dialog
        .as_ref()
        .unwrap()
        .result
        .as_ref()
        .unwrap()
        .contains("local replica ready"));
    assert_eq!(std::fs::read(fixture.path()).unwrap(), original_bytes);
    h.get_by_label("Close").click();
    settle(&mut h);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    h.get_by_label("Rating 5").click();
    settle(&mut h);
    h.get_by_label("New Collection…").click();
    settle(&mut h);
    h.get_by_label("Name").type_text("From desktop");
    h.get_by_label("Create").click();
    settle(&mut h);
    sync_now(&mut h);
    assert!(
        h.state().status.contains("push: accepted"),
        "{}",
        h.state().status
    );
    assert_eq!(
        h.state()
            .ctx
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        5
    );
    let canonical = Context::open(&server_path).unwrap();
    assert_eq!(
        canonical.catalog().annotation(1).unwrap().unwrap().rating,
        5
    );
    let collections = canonical.catalog().all_collections().unwrap();
    assert_eq!(collections.len(), 1);
    canonical
        .catalog()
        .rename_collection(collections[0].id, "Changed on server")
        .unwrap();
    assert!(!h.get_by_label("Sync now").accesskit_node().is_disabled());
    let rect_before = h.get_by_label("Sync now").rect();
    h.get_by_label("Sync now").click();
    settle(&mut h);
    assert_eq!(
        h.state().collections[0].name,
        "Changed on server",
        "status: {}; dialog: {:?}; rect: {:?} -> {:?}",
        h.state().status,
        h.state()
            .sync_dialog
            .as_ref()
            .and_then(|d| d.error.as_ref()),
        rect_before,
        h.get_by_label("Sync now").rect()
    );
    h.get_by_label("Sync now").click();
    settle(&mut h);
    assert!(h.state().status.contains("already up to date"));
    assert_eq!(canonical.catalog().all_collections().unwrap().len(), 1);
    h.get_by_label("Close").click();
    settle(&mut h);
    assert_eq!(
        sync_ui::load_url(&client_path, &catalogue_id(&client_path)).unwrap(),
        url
    );
    let (_, receiver) = std::sync::mpsc::channel();
    let reopened = App::with_menu(
        Context::open(&client_path).unwrap(),
        client_path,
        None,
        receiver,
    );
    assert_eq!(reopened.sync_url, url);
    assert!(reopened.sync_dialog.is_none()); // no automatic startup sync
}

#[test]
fn clone_failure_preserves_current_catalogue_and_inputs_for_retry() {
    let fixture = Fixture::new();
    let url = server(fixture.path());
    let mut h = fixture.harness([800.0, 600.0]);
    let sentinel = fixture.dir.path().join("existing.sqlite");
    std::fs::write(&sentinel, b"preserve me").unwrap();
    connect(&mut h, &url, sentinel.clone());
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"preserve me");
    assert_eq!(h.state().path, fixture.path());
    let d = h.state().sync_dialog.as_ref().unwrap();
    assert_eq!(d.url, url);
    assert!(d.error.as_ref().unwrap().contains("already exists"));
    assert!(h.state().sync_url.is_empty());
    let new = fixture.dir.path().join("retry.sqlite");
    h.state_mut().sync_dialog.as_mut().unwrap().destination = Some(new.clone());
    settle(&mut h);
    h.get_by_label("Clone").click();
    settle(&mut h);
    assert_eq!(h.state().path, new);
    assert!(h.state().replica);
    h.get_by_label("Close").click();
    settle(&mut h);
}

#[test]
fn first_sync_requires_acknowledgement_and_keeps_previous_edits_in_backup() {
    let fixture = Fixture::new();
    let server_path = fixture.dir.path().join("server.sqlite");
    std::fs::copy(fixture.path(), &server_path).unwrap();
    let url = server(server_path);
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut()
        .run_command("edit", &edit_params(1, "rating", "4"));
    settle(&mut h);
    menu(&mut h, "Sync…");
    h.get_by_label("Server address").type_text(&url);
    settle(&mut h);
    assert!(h.get_by_label("Sync now").accesskit_node().is_disabled());
    h.get_by_label("Use server state and preserve my current catalogue in a backup")
        .click();
    settle(&mut h);
    h.get_by_label("Sync now").click();
    settle(&mut h);
    assert!(h.state().replica);
    assert_eq!(
        h.state()
            .ctx
            .catalog()
            .annotation(1)
            .unwrap()
            .map(|a| a.rating)
            .unwrap_or(0),
        0
    );
    let result = h
        .state()
        .sync_dialog
        .as_ref()
        .unwrap()
        .result
        .as_ref()
        .unwrap();
    assert!(result.contains("earlier local edits") && result.contains("backup:"));
    let backup = std::fs::read_dir(fixture.dir.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .contains(".rejected-")
        })
        .unwrap();
    assert_eq!(
        Context::open(backup)
            .unwrap()
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        4
    );
    assert!(h.get_by_label("Close").rect().bottom() < 600.0);
}

#[test]
fn first_sync_restores_asset_selection_by_uid_after_row_ids_change() {
    let fixture = Fixture::new();
    let server_path = fixture.dir.path().join("selection-server.sqlite");
    std::fs::copy(fixture.path(), &server_path).unwrap();
    let server_ctx = Context::open(&server_path).unwrap();
    let mut selected = server_ctx.catalog().asset(1).unwrap().unwrap();
    selected.folder_id = Some(2);
    server_ctx
        .catalog()
        .connection()
        .execute(
            "UPDATE asset SET uid='server-only', name='ServerOnly.bmp' WHERE id=1",
            [],
        )
        .unwrap();
    let new_id = server_ctx.catalog().insert_asset(&selected).unwrap();
    assert_ne!(new_id, 1);
    drop(server_ctx);

    let url = server(server_path);
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().folder_sel = FolderSelection::Folder(1);
    h.state_mut().dirty = true;
    settle(&mut h);
    h.state_mut().selection.focus(1);
    menu(&mut h, "Sync…");
    h.get_by_label("Server address").type_text(&url);
    h.get_by_label("Use server state and preserve my current catalogue in a backup")
        .click();
    settle(&mut h);
    h.get_by_label("Sync now").click();
    settle(&mut h);

    assert!(h.state().replica);
    assert_eq!(h.state().folder_sel, FolderSelection::All);
    assert_eq!(h.state().selection.primary, Some(new_id));
    assert_eq!(h.state().selection.ordered(&h.state().assets), vec![new_id]);
    assert_eq!(
        h.state().assets.iter().find(|a| a.id == 1).unwrap().uid,
        "server-only"
    );
}

#[test]
fn offline_first_sync_keeps_folder_navigation_without_replacement() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().folder_sel = FolderSelection::Folder(1);
    h.state_mut().dirty = true;
    settle(&mut h);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let offline = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    menu(&mut h, "Sync…");
    h.get_by_label("Server address").type_text(&offline);
    h.get_by_label("Use server state and preserve my current catalogue in a backup")
        .click();
    settle(&mut h);
    h.get_by_label("Sync now").click();
    settle(&mut h);
    assert!(h.state().status.starts_with("sync deferred:"));
    assert_eq!(h.state().folder_sel, FolderSelection::Folder(1));
    assert!(!h.state().replica);
}

#[test]
fn offline_sync_keeps_edits_and_reports_deferral_without_claiming_success() {
    let fixture = Fixture::new();
    let url = server(fixture.path());
    let mut h = fixture.harness([1100.0, 720.0]);
    connect(&mut h, &url, fixture.dir.path().join("offline.sqlite"));
    h.get_by_label("Close").click();
    settle(&mut h);
    h.state_mut()
        .run_command("edit", &edit_params(1, "rating", "4"));
    settle(&mut h);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let offline = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    h.state_mut().sync_url = offline.clone();
    sync_now(&mut h);
    assert!(h.state().status.starts_with("sync deferred:"));
    assert_eq!(
        h.state()
            .ctx
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        4
    );
    assert_eq!(
        sync_ui::load_url(&h.state().path, &catalogue_id(&h.state().path)).unwrap(),
        offline
    );
    assert!(h
        .state()
        .sync_dialog
        .as_ref()
        .unwrap()
        .result
        .as_ref()
        .unwrap()
        .starts_with("sync deferred:"));
    h.get_by_label("Close").click();
    settle(&mut h);
    h.state_mut().sync_url = url;
    sync_now(&mut h);
    assert!(h.state().status.contains("push: accepted"));
}

#[test]
fn conflicts_show_backup_and_keys_then_refresh_visible_annotations() {
    let fixture = Fixture::new();
    let url = server(fixture.path());
    let mut h = fixture.harness([800.0, 600.0]);
    connect(&mut h, &url, fixture.dir.path().join("conflict.sqlite"));
    h.get_by_label("Close").click();
    settle(&mut h);
    h.state_mut()
        .run_command("edit", &edit_params(1, "rating", "4"));
    settle(&mut h);
    let mut canonical = Context::open(fixture.path()).unwrap();
    dispatch_guarded(&mut canonical, "edit", &edit_params(1, "rating", "5")).unwrap();
    sync_now(&mut h);
    let resolver = h.state().conflict_dialog.as_ref().unwrap();
    assert_eq!(resolver.conflicts.len(), 1);
    assert_eq!(resolver.conflicts[0].key, "asset:red");
    assert!(resolver.recovery_backup.is_some());
    assert_eq!(
        h.state()
            .ctx
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        5
    );
    assert!(h.get_by_label("Resolve later").rect().bottom() < 600.0);
}

#[test]
fn deleted_asset_conflict_can_be_reopened_and_accepted() {
    let fixture = Fixture::new();
    let url = server(fixture.path());
    let mut h = fixture.harness([800.0, 600.0]);
    connect(
        &mut h,
        &url,
        fixture.dir.path().join("deleted-asset.sqlite"),
    );
    h.get_by_label("Close").click();
    settle(&mut h);
    let mut params = edit_params(1, "rating", "4");
    params
        .set("label", "3")
        .set("keyword-exact", "offline draft");
    h.state_mut().run_command("edit", &params);
    settle(&mut h);
    let canonical = Context::open(fixture.path()).unwrap();
    canonical.catalog().delete_asset(1).unwrap();

    sync_now(&mut h);
    let backup_path = h
        .state()
        .conflict_dialog
        .as_ref()
        .unwrap()
        .recovery_backup
        .clone()
        .unwrap();
    assert!(h
        .get_all_by_label("Asset · Red.bmp")
        .any(|node| node.rect().is_positive()));
    assert!(h.get_by_label("offline draft").rect().is_positive());
    assert!(h
        .get_by_label("Your saved annotations in the recovery backup")
        .rect()
        .is_positive());
    assert!(h
        .query_by_label("Keep your saved edits for existence")
        .is_none());
    assert!(h
        .get_by_label("Apply choices and sync")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Resolve later").click();
    settle(&mut h);
    assert!(h.state().conflict_dialog.is_none());
    assert!(!h.state().can_edit_catalogue());
    h.state_mut().show_conflict_resolution();
    settle(&mut h);
    h.get_by_label("Accept server deletion").click();
    settle(&mut h);
    assert!(!h
        .get_by_label("Apply choices and sync")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Apply choices and sync").click();
    settle(&mut h);

    assert!(h.state().conflict_dialog.is_none());
    assert!(h.state().can_edit_catalogue());
    assert!(h
        .state()
        .ctx
        .catalog()
        .asset_by_uid("red")
        .unwrap()
        .is_none());
    let backup = Context::open_read_only(backup_path).unwrap();
    assert_eq!(backup.catalog().annotation(1).unwrap().unwrap().rating, 4);
}

#[test]
fn server_deleted_collection_keeps_the_draft_and_leaves_a_replacement_untouched() {
    check_absent_collection(true, egui::Theme::Dark, 1.0);
}

#[test]
fn offline_collection_with_a_removed_member_keeps_its_draft() {
    check_absent_collection(false, egui::Theme::Light, 1.5);
}

fn check_absent_collection(existing: bool, theme: egui::Theme, scale: f32) {
    let fixture = Fixture::new();
    let canonical = Context::open_existing(fixture.path()).unwrap();
    let server_id = existing.then(|| canonical.catalog().insert_collection("Album").unwrap());
    let url = server(fixture.path());
    let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
    connect(
        &mut h,
        &url,
        fixture.dir.path().join("absent-collection.sqlite"),
    );
    h.get_by_label("Close").click();
    settle(&mut h);
    let local = h.state().ctx.catalog();
    let id = if let Some(id) = server_id {
        local.rename_collection(id, "Offline album").unwrap();
        canonical.catalog().delete_collection(id).unwrap();
        id
    } else {
        canonical.catalog().delete_asset(1).unwrap();
        local.insert_collection("Offline album").unwrap()
    };
    local.add_to_collection(id, 1).unwrap();
    assert_eq!(
        canonical
            .catalog()
            .insert_collection("Replacement")
            .unwrap(),
        id
    );

    sync_now(&mut h);
    let backup_path = h
        .state()
        .conflict_dialog
        .as_ref()
        .unwrap()
        .recovery_backup
        .clone()
        .unwrap();
    assert!(h
        .get_by_label("Your saved Collection in the recovery backup")
        .rect()
        .is_positive());
    for value in ["Offline album", "manual", "red"] {
        assert!(h.get_by_label(value).rect().is_positive());
    }
    assert!(h
        .query_by_label("Delete Collection and server changes")
        .is_none());
    assert!(h.query_by_label("Keep server Collection").is_none());
    assert!(h
        .get_by_label("Apply choices and sync")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Accept server absence").focus();
    settle(&mut h);
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    h.get_by_label("Resolve later").click();
    settle(&mut h);
    assert!(h.state().conflict_dialog.is_none());
    assert!(!h.state().can_edit_catalogue());
    h.state_mut().show_conflict_resolution();
    settle(&mut h);
    assert!(!h
        .get_by_label("Apply choices and sync")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Apply choices and sync").focus();
    settle(&mut h);
    h.key_press(egui::Key::Enter);
    settle(&mut h);

    assert!(h.state().conflict_dialog.is_none(), "{}", h.state().status);
    assert!(
        h.state().can_edit_catalogue(),
        "{:?} {}",
        h.state().catalogue_access_state(),
        h.state().status
    );
    for catalog in [canonical.catalog(), h.state().ctx.catalog()] {
        assert_eq!(catalog.all_collections().unwrap().len(), 1);
        assert_eq!(catalog.collection(id).unwrap().unwrap().name, "Replacement");
        assert!(catalog.collection_assets(id).unwrap().is_empty());
    }
    let backup = Context::open_read_only(backup_path).unwrap();
    assert_eq!(
        backup.catalog().collection(id).unwrap().unwrap().name,
        "Offline album"
    );
    assert_eq!(backup.catalog().collection_assets(id).unwrap(), vec![1]);
}

#[test]
fn sync_dialog_cancel_validation_and_modal_guards_preserve_the_session() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    menu(&mut h, "Connect to Server…");
    assert!(h.get_by_label("Clone").accesskit_node().is_disabled());
    h.state_mut().open_sync_dialog(false);
    assert!(h.state().sync_dialog.as_ref().unwrap().clone);
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(h.state().sync_dialog.is_none());
    menu(&mut h, "Connect to Server…");
    h.get_by_label("Server address")
        .type_text("ftp://unsupported");
    h.state_mut().sync_dialog.as_mut().unwrap().destination =
        Some(fixture.dir.path().join("absent.sqlite"));
    settle(&mut h);
    h.get_by_label("Clone").click();
    settle(&mut h);
    assert!(!fixture.dir.path().join("absent.sqlite").exists());
    assert_eq!(h.state().path, fixture.path());
    assert!(h
        .state()
        .sync_dialog
        .as_ref()
        .unwrap()
        .error
        .as_ref()
        .unwrap()
        .to_ascii_lowercase()
        .contains("http"));
    h.get_by_label("Cancel").click();
    settle(&mut h);
    h.get_by_label("New Collection…").click();
    settle(&mut h);
    h.state_mut().open_sync_dialog(true);
    assert!(h.state().sync_dialog.is_none());
}

#[test]
fn pending_sync_disables_controls_and_blocks_escape_and_other_commands() {
    let fixture = Fixture::new();
    let url = server(fixture.path());
    let client = fixture.dir.path().join("pending.sqlite");
    let mut h = fixture.harness([800.0, 600.0]);
    connect(&mut h, &url, client.clone());
    h.get_by_label("Close").click();
    settle(&mut h);
    let blocker = Context::open(&client).unwrap();
    blocker
        .catalog()
        .connection()
        .execute_batch("BEGIN IMMEDIATE")
        .unwrap();
    menu(&mut h, "Sync…");
    h.get_by_label("Security settings").click();
    settle(&mut h);
    h.get_by_label("Sync now").click();
    h.run_steps(3);
    assert!(h
        .get_by_label("Choose client folder…")
        .accesskit_node()
        .is_disabled());
    assert!(h
        .get_by_label("Choose token file…")
        .accesskit_node()
        .is_disabled());
    assert!(h
        .get_by_label("Choose CA file…")
        .accesskit_node()
        .is_disabled());
    assert!(h.state().worker.is_some());
    assert!(h.state().sync_dialog.as_ref().unwrap().pending);
    assert!(h
        .get_by_label("Close dialog")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Close dialog").click();
    h.run_steps(2);
    assert!(h.state().sync_dialog.as_ref().unwrap().pending);
    assert!(h.get_by_label("Sync now").accesskit_node().is_disabled());
    assert!(h
        .get_by_label("Server address")
        .accesskit_node()
        .is_disabled());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().sync_dialog.is_some());
    h.state_mut().open_sync_dialog(true);
    assert!(!h.state().sync_dialog.as_ref().unwrap().clone);
    blocker
        .catalog()
        .connection()
        .execute_batch("ROLLBACK")
        .unwrap();
    settle(&mut h);
    assert!(h.state().status.contains("already up to date"));
}

#[test]
fn concurrent_collection_ids_restore_the_selected_collection_by_uid() {
    let fixture = Fixture::new();
    let url = server(fixture.path());
    let mut h = fixture.harness([1100.0, 720.0]);
    connect(&mut h, &url, fixture.dir.path().join("ids.sqlite"));
    h.get_by_label("Close").click();
    settle(&mut h);
    let mut p = Params::new();
    p.set("action", "create").set("name", "Local");
    h.state_mut().run_command("collection", &p);
    settle(&mut h);
    let local_uid = h
        .state()
        .ctx
        .catalog()
        .collection_uid_by_id(1)
        .unwrap()
        .unwrap();
    assert_eq!(
        h.state().ctx.catalog().collection_uid_by_id(99).unwrap(),
        None
    );
    h.state_mut().folder_sel = FolderSelection::Collections(vec![1]);
    let mut canonical = Context::open(fixture.path()).unwrap();
    p.set("name", "Server");
    dispatch_guarded(&mut canonical, "collection", &p).unwrap();
    sync_now(&mut h);
    let id = h
        .state()
        .ctx
        .catalog()
        .collection_id_by_uid(&local_uid)
        .unwrap()
        .unwrap();
    assert_ne!(id, 1);
    assert_eq!(h.state().folder_sel, FolderSelection::Collections(vec![id]));
    assert_eq!(
        h.state()
            .ctx
            .catalog()
            .collection(id)
            .unwrap()
            .unwrap()
            .name,
        "Local"
    );
}

#[test]
fn settings_errors_are_visible_and_do_not_turn_a_completed_sync_into_failure() {
    let fixture = Fixture::new();
    let mut settings = fixture.path().as_os_str().to_os_string();
    settings.push(".sync-url");
    std::fs::write(PathBuf::from(settings), b"invalid settings").unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    assert!(h.state().status.contains("Cannot read saved sync settings"));
    let url = server(fixture.path());
    let client = fixture.dir.path().join("settings.sqlite");
    connect(&mut h, &url, client.clone());
    h.get_by_label("Close").click();
    settle(&mut h);
    let mut settings = client.as_os_str().to_os_string();
    settings.push(".sync.toml");
    let settings = PathBuf::from(settings);
    std::fs::remove_file(&settings).unwrap();
    std::fs::create_dir(&settings).unwrap();
    sync_now(&mut h);
    let d = h.state().sync_dialog.as_ref().unwrap();
    assert!(d.error.is_none());
    let result = d.result.as_ref().unwrap();
    assert!(
        result.contains("already up to date") && result.contains("Cannot remember server address")
    );
    assert!(h.state().ctx.catalog().is_replica().unwrap());
    assert_eq!(h.state().sync_url, url);
}

#[test]
fn security_settings_fit_and_clear_selected_files_without_persisting_them() {
    let fixture = Fixture::new();
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scale in [1.0, 1.5, 2.0] {
            let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
            h.state_mut().open_sync_dialog(false);
            settle(&mut h);
            h.get_by_label("Security settings").click();
            settle(&mut h);
            let d = h.state_mut().sync_dialog.as_mut().unwrap();
            // Emulate native picker results, including long Unicode paths.
            d.token_file = Some("/synthetic/security/a long folder/旅行/token.txt".into());
            d.ca_file = Some("/synthetic/security/a long folder/旅行/ca.pem".into());
            d.error = Some("A long authentication error. ".repeat(100));
            settle(&mut h);
            assert!(h.get_by_label("Sync now").rect().bottom() < 600.0);
            let modal = h.state().sync_dialog.as_ref().unwrap().last_rect.unwrap();
            assert!(modal.top() > 0.0 && modal.bottom() < 600.0, "{modal:?}");
            h.get_by_label("Clear token file").click();
            settle(&mut h);
            assert!(h.state().sync_dialog.as_ref().unwrap().token_file.is_none());
            assert!(h.state().sync_dialog.as_ref().unwrap().ca_file.is_some());
            h.get_by_label("Clear CA file").click();
            settle(&mut h);
            assert!(h.state().sync_dialog.as_ref().unwrap().ca_file.is_none());
            h.state_mut().sync_dialog.as_mut().unwrap().token_file = Some("token.txt".into());
            settle(&mut h);
            h.get_by_label("Cancel").click();
            settle(&mut h);
            h.state_mut().open_sync_dialog(false);
            settle(&mut h);
            let d = h.state().sync_dialog.as_ref().unwrap();
            assert!(d.token_file.is_none() && d.ca_file.is_none());
            assert!(
                sync_ui::load_url(&fixture.path(), &catalogue_id(&fixture.path()))
                    .unwrap()
                    .is_empty()
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn security_paths_reject_non_utf8_and_oversized_values_before_releasing_catalogue() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let fixture = Fixture::new();
    let original = std::fs::read(fixture.path()).unwrap();
    for token in [true, false] {
        for path in [
            PathBuf::from(OsString::from_vec(b"/synthetic/bad-\xff".to_vec())),
            PathBuf::from("a".repeat(8193)),
        ] {
            let mut h = fixture.harness([800.0, 600.0]);
            menu(&mut h, "Sync…");
            let d = h.state_mut().sync_dialog.as_mut().unwrap();
            d.url = "http://127.0.0.1:1".into();
            d.acknowledge = true;
            if token {
                d.token_file = Some(path.clone());
            } else {
                d.ca_file = Some(path.clone());
            }
            settle(&mut h);
            h.get_by_label("Sync now").click();
            settle(&mut h);
            let d = h.state().sync_dialog.as_ref().unwrap();
            assert!(d.error.as_ref().unwrap().contains("path"));
            assert_eq!(
                if token {
                    d.token_file.as_ref()
                } else {
                    d.ca_file.as_ref()
                },
                Some(&path)
            );
            assert!(h.state().worker.is_none());
            assert!(h.state().ctx.catalog().catalogue().unwrap().is_some());
            assert_eq!(std::fs::read(fixture.path()).unwrap(), original);
        }
    }
}

#[test]
fn security_files_reach_clone_and_sync_workers_without_saving_credentials() {
    let fixture = Fixture::new();
    let token = "synthetic-ui-token-0123456789abcdef0123456789abcdef";
    let token_path = fixture.dir.path().join("token.txt");
    let wrong_path = fixture.dir.path().join("wrong-token.txt");
    let ca_path = fixture.dir.path().join("invalid-ca.pem");
    std::fs::write(&token_path, token).unwrap();
    std::fs::write(
        &wrong_path,
        "wrong-synthetic-token-0123456789abcdef0123456789",
    )
    .unwrap();
    std::fs::write(&ca_path, b"not a certificate").unwrap();
    let mut params = Params::new();
    params.set("token-file", token_path.to_str().unwrap());
    let mut security =
        icatalog_sync::security::ServerSecurity::from_params(&params, "127.0.0.1").unwrap();
    let server = icatalog_sync::server::bind_with_security("127.0.0.1:0", &mut security).unwrap();
    let url = format!(
        "http://127.0.0.1:{}",
        server.server_addr().to_ip().unwrap().port()
    );
    let server_path = fixture.path();
    std::thread::spawn(move || {
        let mut ctx = Context::open(server_path).unwrap();
        let _ = icatalog_sync::server::serve_loop_with_security(server, &mut ctx, security);
    });
    let client_path = fixture.dir.path().join("authenticated.sqlite");
    let original = std::fs::read(fixture.path()).unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    menu(&mut h, "Connect to Server…");
    let d = h.state_mut().sync_dialog.as_mut().unwrap();
    d.url = url.clone();
    d.destination = Some(client_path.clone());
    d.token_file = Some(wrong_path.clone());
    settle(&mut h);
    h.get_by_label("Clone").click();
    settle(&mut h);
    assert!(!client_path.exists());
    assert_eq!(h.state().path, fixture.path());
    let d = h.state().sync_dialog.as_ref().unwrap();
    assert!(d.error.as_ref().unwrap().contains("401"));
    assert_eq!(d.token_file.as_ref(), Some(&wrong_path));
    assert_eq!(std::fs::read(fixture.path()).unwrap(), original);

    // A selected CA path must reach the backend rather than being ignored.
    let d = h.state_mut().sync_dialog.as_mut().unwrap();
    d.url = "https://127.0.0.1:1".into();
    d.token_file = Some(token_path.clone());
    d.ca_file = Some(ca_path.clone());
    settle(&mut h);
    h.get_by_label("Clone").click();
    settle(&mut h);
    assert!(!client_path.exists());
    let d = h.state().sync_dialog.as_ref().unwrap();
    assert!(d.error.as_ref().unwrap().contains("CA"));
    assert_eq!(d.ca_file.as_ref(), Some(&ca_path));

    let d = h.state_mut().sync_dialog.as_mut().unwrap();
    d.url = url.clone();
    d.ca_file = None;
    settle(&mut h);
    h.get_by_label("Clone").click();
    settle(&mut h);
    assert_eq!(h.state().path, client_path);
    assert!(h.state().replica);
    let mut settings = client_path.as_os_str().to_os_string();
    settings.push(".sync.toml");
    let saved = sync_ui::load_preferences(&client_path, &catalogue_id(&client_path)).unwrap();
    assert_eq!(saved.url, url);
    assert!(!saved.remember_security_files);
    h.get_by_label("Close").click();
    settle(&mut h);
    h.state_mut()
        .run_command("edit", &edit_params(1, "rating", "4"));
    settle(&mut h);
    menu(&mut h, "Sync…");
    let d = h.state_mut().sync_dialog.as_mut().unwrap();
    assert_eq!(d.token_file.as_ref(), Some(&token_path));
    assert!(d.ca_file.is_none());
    d.token_file = Some(wrong_path.clone());
    settle(&mut h);
    h.get_by_label("Sync now").click();
    settle(&mut h);
    assert!(h
        .state()
        .sync_dialog
        .as_ref()
        .unwrap()
        .error
        .as_ref()
        .unwrap()
        .contains("401"));
    assert_eq!(
        h.state()
            .ctx
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        4
    );
    h.state_mut().sync_dialog.as_mut().unwrap().token_file = Some(token_path.clone());
    settle(&mut h);
    h.get_by_label("Sync now").click();
    settle(&mut h);
    assert!(
        h.state().status.contains("push: accepted"),
        "{}",
        h.state().status
    );
    assert!(!h.state().status.contains(token));
    assert_eq!(
        h.state().sync_preferences.token_file.as_deref(),
        token_path.to_str()
    );
    assert!(
        sync_ui::load_preferences(&client_path, &catalogue_id(&client_path))
            .unwrap()
            .token_file
            .is_none()
    );
    h.get_by_label("Close").click();
    settle(&mut h);
    h.state_mut().start_opening_sync_check();
    settle(&mut h);
    assert!(
        h.state().sync_check_error.is_none(),
        "{:?}",
        h.state().sync_check_error
    );
    assert_eq!(
        h.state().sync_preferences.token_file.as_deref(),
        token_path.to_str()
    );
    let canonical = Context::open(fixture.path()).unwrap();
    assert_eq!(
        canonical.catalog().annotation(1).unwrap().unwrap().rating,
        4
    );
}

#[test]
fn conflict_apply_requires_review_of_concurrently_changed_files() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    let token = fixture.dir.path().join("session-token.txt");
    let ca = fixture.dir.path().join("session-ca.pem");
    let prefs = &mut h.state_mut().sync_preferences;
    prefs.url = "https://127.0.0.1:1".into();
    prefs.remember_security_files = true;
    prefs.token_file = Some(token.to_str().unwrap().into());
    prefs.ca_file = Some(ca.to_str().unwrap().into());
    sync_ui::save_preferences(&fixture.path(), prefs).unwrap();
    let mut newer = prefs.clone();
    let replacement = fixture.dir.path().join("new-ca.pem");
    newer.ca_file = Some(replacement.to_str().unwrap().into());
    sync_ui::save_preferences(&fixture.path(), &newer).unwrap();
    h.state_mut().conflict_dialog = Some(sync_ui::ConflictDialog {
        conflicts: vec![],
        session_id: Some("synthetic-missing-session".into()),
        total_conflicts: 0,
        page: 0,
        page_size: 25,
        selected_conflict: 0,
        all_choices_made: true,
        error: None,
        recovery_backup: None,
        url: "https://127.0.0.1:1".into(),
        token_file: Some(token.clone()),
        ca_file: Some(ca.clone()),
        remember_security_files: true,
    });
    settle(&mut h);
    h.get_by_label("Apply choices and sync").click();
    settle(&mut h);

    let dialog = h.state().conflict_dialog.as_ref().unwrap();
    assert_eq!(dialog.ca_file.as_ref(), Some(&replacement));
    assert!(dialog.error.as_deref().unwrap().contains("Review them"));
    assert!(h.state().worker.is_none());
    assert!(h.state().sync_job.is_none());
}

#[test]
fn conflict_apply_preserves_session_security_paths_without_persisting_them() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    let token = fixture.dir.path().join("session-token.txt");
    let ca = fixture.dir.path().join("session-ca.pem");
    h.state_mut().conflict_dialog = Some(sync_ui::ConflictDialog {
        conflicts: vec![],
        session_id: Some("synthetic-missing-session".into()),
        total_conflicts: 0,
        page: 0,
        page_size: 25,
        selected_conflict: 0,
        all_choices_made: true,
        error: None,
        recovery_backup: None,
        url: "https://127.0.0.1:1".into(),
        token_file: Some(token.clone()),
        ca_file: Some(ca.clone()),
        remember_security_files: false,
    });
    settle(&mut h);
    h.get_by_label("Apply choices and sync").click();
    settle(&mut h);
    // Missing session/files make the operation fail normally; even a failed
    // Apply must retain the selected paths so the same session can retry.
    assert_eq!(
        h.state().sync_preferences.token_file.as_deref(),
        token.to_str()
    );
    assert_eq!(h.state().sync_preferences.ca_file.as_deref(), ca.to_str());
    let stored =
        sync_ui::load_preferences(&fixture.path(), &catalogue_id(&fixture.path())).unwrap();
    assert!(stored.token_file.is_none() && stored.ca_file.is_none());
    assert!(!stored.remember_security_files);
}

#[test]
fn conflict_address_change_clears_security_files() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().conflict_dialog = Some(sync_ui::ConflictDialog {
        conflicts: vec![],
        session_id: Some("session".into()),
        total_conflicts: 0,
        page: 0,
        page_size: 25,
        selected_conflict: 0,
        all_choices_made: false,
        recovery_backup: None,
        url: "https://first.invalid".into(),
        error: None,
        token_file: Some(fixture.path()),
        ca_file: Some(fixture.path()),
        remember_security_files: true,
    });
    settle(&mut h);
    h.get_by_label("Server address").click();
    h.get_by_label("Server address").type_text(" ");
    settle(&mut h);
    let dialog = h.state().conflict_dialog.as_ref().unwrap();
    assert!(dialog.token_file.is_none(), "url: {}", dialog.url);
    assert!(dialog.ca_file.is_none());
    assert!(!dialog.remember_security_files);
}

#[test]
fn manual_sync_requires_the_reviewed_replica() {
    for replace_file in [false, true] {
        if replace_file && !cfg!(unix) {
            continue;
        }
        let fixture = Fixture::new();
        let url = server(fixture.path());
        let mut h = fixture.harness([1100.0, 720.0]);
        let client = fixture.dir.path().join("client.sqlite");
        connect(&mut h, &url, client.clone());
        h.get_by_label("Close").click();
        settle(&mut h);
        menu(&mut h, "Sync…");
        if replace_file {
            let other = fixture.dir.path().join("standalone.sqlite");
            std::fs::copy(fixture.path(), &other).unwrap();
            std::fs::rename(other, &client).unwrap();
        } else {
            Context::open_existing(&client)
                .unwrap()
                .catalog()
                .connection()
                .execute("DELETE FROM replica_base", [])
                .unwrap();
        }
        dispatch_guarded(
            &mut Context::open_existing(&client).unwrap(),
            "edit",
            &edit_params(1, "rating", "4"),
        )
        .unwrap();
        assert!(h
            .query_by_label("Use server state and preserve my current catalogue in a backup")
            .is_none());
        h.get_by_label("Sync now").click();
        settle(&mut h);
        let after = Context::open_existing(&client).unwrap();
        assert!(!after.catalog().is_replica().unwrap());
        assert_eq!(after.catalog().annotation(1).unwrap().unwrap().rating, 4);
        let server = Context::open_existing(fixture.path()).unwrap();
        assert!(server.catalog().annotation(1).unwrap().is_none());
        let error = h
            .state()
            .sync_dialog
            .as_ref()
            .unwrap()
            .error
            .as_deref()
            .unwrap();
        assert!(
            error.contains(if replace_file {
                "changed at this path"
            } else {
                "requires an established replica"
            }),
            "{error}"
        );
    }
}

#[test]
fn conflict_apply_does_not_select_a_reused_collection_id() {
    let fixture = Fixture::new();
    let mut canonical = Context::open_existing(fixture.path()).unwrap();
    let id = canonical.catalog().insert_collection("Album").unwrap();
    canonical.catalog().add_to_collection(id, 1).unwrap();
    let url = server(fixture.path());
    let mut h = fixture.harness([1100.0, 720.0]);
    connect(&mut h, &url, fixture.dir.path().join("client.sqlite"));
    h.get_by_label("Close").click();
    settle(&mut h);
    h.state_mut().folder_sel = FolderSelection::Collections(vec![id]);
    h.state_mut()
        .run_command("edit", &edit_params(1, "rating", "4"));
    settle(&mut h);
    dispatch_guarded(&mut canonical, "edit", &edit_params(1, "rating", "5")).unwrap();
    sync_now(&mut h);
    h.get_by_label("Keep server version for rating").focus();
    settle(&mut h);
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().folder_sel, FolderSelection::Collections(vec![id]));
    canonical.catalog().delete_collection(id).unwrap();
    assert_eq!(
        canonical
            .catalog()
            .insert_collection("Replacement")
            .unwrap(),
        id
    );
    h.get_by_label("Apply choices and sync").click();
    settle(&mut h);
    assert!(h.state().conflict_dialog.is_none(), "{}", h.state().status);
    assert_eq!(
        h.state()
            .ctx
            .catalog()
            .collection(id)
            .unwrap()
            .unwrap()
            .name,
        "Replacement"
    );
    assert_eq!(h.state().folder_sel, FolderSelection::All);
}

#[test]
fn sync_uses_the_displayed_collection_after_local_id_reuse() {
    let fixture = Fixture::new();
    let canonical = Context::open_existing(fixture.path()).unwrap();
    let id = canonical.catalog().insert_collection("Album").unwrap();
    let url = server(fixture.path());
    let mut h = fixture.harness([1100.0, 720.0]);
    let client = fixture.dir.path().join("client.sqlite");
    connect(&mut h, &url, client.clone());
    h.get_by_label("Close").click();
    settle(&mut h);
    h.state_mut().folder_sel = FolderSelection::Collections(vec![id]);
    menu(&mut h, "Sync…");
    let other = Context::open_existing(&client).unwrap();
    other.catalog().delete_collection(id).unwrap();
    assert_eq!(
        other.catalog().insert_collection("Replacement").unwrap(),
        id
    );
    drop(other);
    h.get_by_label("Sync now").click();
    settle(&mut h);
    assert!(canonical
        .catalog()
        .all_collections()
        .unwrap()
        .iter()
        .any(|c| c.name == "Replacement"));
    assert_eq!(h.state().folder_sel, FolderSelection::All);
}

#[test]
fn conflict_apply_does_not_edit_an_untracked_catalogue() {
    let fixture = Fixture::new();
    let mut canonical = Context::open_existing(fixture.path()).unwrap();
    let url = server(fixture.path());
    let mut h = fixture.harness([1100.0, 720.0]);
    connect(&mut h, &url, fixture.dir.path().join("client.sqlite"));
    h.get_by_label("Close").click();
    settle(&mut h);
    h.state_mut()
        .run_command("edit", &edit_params(1, "rating", "4"));
    settle(&mut h);
    dispatch_guarded(&mut canonical, "edit", &edit_params(1, "rating", "5")).unwrap();
    sync_now(&mut h);
    h.get_by_label("Keep your saved edits for rating").focus();
    settle(&mut h);
    h.key_press(egui::Key::Enter);
    settle(&mut h);

    let other = Context::open_existing(&h.state().path).unwrap();
    other
        .catalog()
        .connection()
        .execute("DELETE FROM replica_base", [])
        .unwrap();
    drop(other);
    h.get_by_label("Apply choices and sync").click();
    settle(&mut h);
    assert!(h
        .state()
        .conflict_dialog
        .as_ref()
        .unwrap()
        .error
        .as_deref()
        .unwrap()
        .contains("baseline changed"));
    assert_eq!(
        h.state()
            .ctx
            .catalog()
            .annotation(1)
            .unwrap()
            .unwrap()
            .rating,
        5
    );
    assert_eq!(
        canonical.catalog().annotation(1).unwrap().unwrap().rating,
        5
    );
}

#[test]
fn clone_with_existing_preferences() {
    let fixture = Fixture::new();
    let url = server(fixture.path());
    let dest = fixture.dir.path().join("client.sqlite");
    let sidecar = dest.with_added_extension("sync.toml");
    let original = "version = 1\ncatalogue_id = 'previous'\nurl = 'http://127.0.0.1:5'\ncheck_on_open = false\n";
    std::fs::write(&sidecar, original).unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    connect(&mut h, &url, dest.clone());
    assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), original);
    assert!(!dest.exists());
}

#[test]
fn sync_keeps_newer_settings() {
    let fixture = Fixture::new();
    let url = server(fixture.path());
    let path = fixture.dir.path().join("client.sqlite");
    let mut h = fixture.harness([1100.0, 720.0]);
    connect(&mut h, &url, path.clone());
    h.get_by_label("Close").click();
    settle(&mut h);
    let id = catalogue_id(&path);
    let mut newer = sync_ui::load_preferences(&path, &id).unwrap();
    assert!(!newer.check_on_open);
    newer.check_on_open = true;
    sync_ui::save_preferences(&path, &newer).unwrap();
    sync_now(&mut h);
    assert_eq!(sync_ui::load_preferences(&path, &id).unwrap(), newer);
}

#[test]
fn conflict_server_changed() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().sync_preferences.url = "http://127.0.0.1:2".into();
    h.state_mut().sync_preferences.check_on_open = true;
    sync_ui::save_preferences(&fixture.path(), &h.state().sync_preferences).unwrap();
    h.state_mut().conflict_dialog = Some(sync_ui::ConflictDialog {
        conflicts: vec![],
        session_id: Some("synthetic-missing-session".into()),
        total_conflicts: 0,
        page: 0,
        page_size: 25,
        selected_conflict: 0,
        all_choices_made: true,
        error: None,
        recovery_backup: None,
        url: "http://127.0.0.1:1".into(),
        token_file: None,
        ca_file: None,
        remember_security_files: false,
    });
    settle(&mut h);
    h.get_by_label("Apply choices and sync").click();
    settle(&mut h);
    let stored =
        sync_ui::load_preferences(&fixture.path(), &catalogue_id(&fixture.path())).unwrap();
    assert_eq!(stored.url, "http://127.0.0.1:1");
    assert!(!stored.check_on_open);
}

#[test]
fn conversion_conflicts_offer_complete_rules_or_membership() {
    for local_smart in [false, true] {
        let fixture = Fixture::new();
        let mut server_ctx = Context::open_existing(fixture.path()).unwrap();
        let id = server_ctx.catalog().insert_collection("Trip").unwrap();
        let url = server(fixture.path());
        let mut h = fixture.harness([800.0, 600.0]);
        connect(&mut h, &url, fixture.dir.path().join("conversion.sqlite"));
        h.get_by_label("Close").click();
        settle(&mut h);
        let mut convert = Params::new();
        convert
            .set("action", "convert-smart")
            .set("id", id.to_string())
            .set("min-rating", "4");
        let mut add = Params::new();
        add.set("action", "add")
            .set("id", id.to_string())
            .set("asset", "1");
        let (local, remote) = if local_smart {
            (&convert, &add)
        } else {
            (&add, &convert)
        };
        h.state_mut().run_command("collection", local);
        settle(&mut h);
        dispatch_guarded(&mut server_ctx, "collection", remote).unwrap();
        sync_now(&mut h);
        let (local_label, server_label) = if local_smart {
            ("Keep your Smart rules", "Keep server manual membership")
        } else {
            ("Keep your manual membership", "Keep server Smart rules")
        };
        assert!(h.get_by_label(server_label).rect().is_positive());
        assert!(h.query_by_label("Combine both lists for type").is_none());
        assert!(h.query_by_label("Combine both lists for members").is_none());
        h.get_by_label(local_label).focus();
        settle(&mut h);
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        h.get_by_label("Apply choices and sync").focus();
        settle(&mut h);
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        assert!(h.state().conflict_dialog.is_none(), "{}", h.state().status);
        for catalog in [server_ctx.catalog(), h.state().ctx.catalog()] {
            assert_eq!(catalog.smart_rules(id).unwrap().is_some(), local_smart);
            assert_eq!(
                catalog.collection_assets(id).unwrap(),
                if local_smart { vec![] } else { vec![1] }
            );
        }
    }
}
