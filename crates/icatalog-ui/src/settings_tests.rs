use super::*;

fn open_sync_settings(h: &mut Harness<'_, App>) {
    h.state_mut().open_settings();
    settle(h);
    h.get_by_label("Sync — current catalogue").click();
    settle(h);
}

fn prefs(fixture: &Fixture) -> sync_ui::SyncPreferences {
    let id = open_catalogue(&fixture.path())
        .unwrap()
        .catalog()
        .catalogue()
        .unwrap()
        .unwrap()
        .id;
    sync_ui::load_preferences(&fixture.path(), &id).unwrap()
}

#[test]
fn settings_menu_shortcut_appearance_persistence_and_modal_guards() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    let appearance_path = fixture.dir.path().join("settings.json");
    h.state_mut().appearance = appearance::Controller::load(appearance_path.clone());
    h.get_by_label("File").click();
    settle(&mut h);
    h.get_by_label("Settings…").click();
    settle(&mut h);
    assert!(h.state().settings_dialog.is_some());
    assert!(!h.state().can_edit());
    assert!(!h.state().can_open_preview());
    assert!(h.state().workspace_blocked());
    h.state_mut().open_sync_dialog(false);
    assert!(h.state().sync_dialog.is_none());
    h.get_by_label("Light").click();
    settle(&mut h);
    assert_eq!(h.ctx.theme(), egui::Theme::Light);
    assert_eq!(
        appearance::Controller::load(appearance_path.clone()).preference(),
        appearance::Preference::Light
    );
    h.get_by_label("Dark").click();
    settle(&mut h);
    assert_eq!(h.ctx.theme(), egui::Theme::Dark);
    h.get_by_label("Close dialog").click();
    settle(&mut h);
    assert!(h.state().settings_dialog.is_none());
    assert!(h.state().can_edit());
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    settle(&mut h);
    assert!(h.state().settings_dialog.is_some());
    h.get_by_label("System").click();
    settle(&mut h);
    assert_eq!(
        appearance::Controller::load(appearance_path).preference(),
        appearance::Preference::System
    );
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(h.state().settings_dialog.is_none());
    h.state_mut().open_sync_dialog(false);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    settle(&mut h);
    assert!(h.state().settings_dialog.is_none());
}

#[test]
fn applications_settings_add_and_remove_preferred_apps() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().open_settings();
    settle(&mut h);
    h.get_by_label("Applications").click();
    settle(&mut h);
    let dialog = h.state_mut().settings_dialog.as_mut().unwrap();
    dialog.application_name = "Editor".into();
    dialog.application_path = Some(fixture.dir.path().join("Editor"));
    h.run();
    h.get_by_label("Add application").click();
    settle(&mut h);
    assert_eq!(h.state().applications.apps().len(), 1);
    h.get_by_label("Remove Editor").click();
    settle(&mut h);
    assert!(h.state().applications.apps().is_empty());
}

#[test]
fn applications_table_edits_and_cancels_without_losing_entries() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    let old = fixture.dir.path().join("old");
    let new = fixture.dir.path().join("new");
    h.state_mut()
        .applications
        .add("Editor".into(), old.clone())
        .unwrap();
    h.state_mut()
        .applications
        .add("Other".into(), fixture.dir.path().join("other"))
        .unwrap();
    h.state_mut().open_settings();
    settle(&mut h);
    h.get_by_label("Applications").click();
    settle(&mut h);
    assert!(h.query_by_label("Application path").is_some());
    h.get_by_label("Edit Editor").click();
    settle(&mut h);
    assert_eq!(
        h.state()
            .settings_dialog
            .as_ref()
            .unwrap()
            .application_path
            .as_deref(),
        Some(old.as_path())
    );
    h.state_mut()
        .settings_dialog
        .as_mut()
        .unwrap()
        .application_name = "Other".into();
    h.get_by_label("Save application").click();
    settle(&mut h);
    assert!(h.state().settings_dialog.as_ref().unwrap().error.is_some());
    assert_eq!(h.state().applications.apps()[0].name, "Editor");
    h.get_by_label("Cancel edit").click();
    settle(&mut h);
    assert_eq!(h.state().applications.apps()[0].path, old);
    h.get_by_label("Edit Editor").click();
    settle(&mut h);
    let dialog = h.state_mut().settings_dialog.as_mut().unwrap();
    dialog.application_name = "Revised".into();
    dialog.application_path = Some(new.clone());
    h.get_by_label("Save application").click();
    settle(&mut h);
    assert_eq!(h.state().applications.apps()[0].name, "Revised");
    assert_eq!(h.state().applications.apps()[0].path, new);
    assert!(h.query_by_label("Edit Revised").is_some());
}

#[test]
fn connection_save_is_explicit_local_and_never_starts_sync() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    let before = std::fs::read(fixture.path()).unwrap();
    let original = prefs(&fixture);
    open_sync_settings(&mut h);
    h.get_by_label("Server address")
        .type_text("https://nas.example");
    settle(&mut h);
    h.get_by_label("Check for updates when opening").click();
    settle(&mut h);
    assert_eq!(prefs(&fixture), original);
    h.get_by_label("Save connection settings").click();
    settle(&mut h);
    assert!(h.state().worker.is_none() && h.state().sync_job.is_none());
    assert!(h.state().settings_dialog.as_ref().unwrap().saved);
    let saved = prefs(&fixture);
    assert_eq!(saved.url, "https://nas.example");
    assert!(saved.check_on_open);
    assert_eq!(std::fs::read(fixture.path()).unwrap(), before);
    h.get_by_label("Server address").click();
    settle(&mut h);
    h.get_by_label("Server address").type_text(".changed");
    settle(&mut h);
    assert!(!h.state().settings_dialog.as_ref().unwrap().check_on_open);
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert_eq!(prefs(&fixture), saved);
    open_sync_settings(&mut h);
    assert_eq!(h.state().settings_dialog.as_ref().unwrap().url, saved.url);
    assert!(h.state().settings_dialog.as_ref().unwrap().check_on_open);
    // Another catalogue has its own connection preferences.
    assert!(prefs(&Fixture::new()).url.is_empty());
}

#[test]
fn two_connection_dialogs_merge_independent_edits_and_keep_a_conflicting_draft() {
    let fixture = Fixture::new();
    let mut saved = prefs(&fixture);
    saved.url = "https://nas.example".into();
    sync_ui::save_preferences(&fixture.path(), &saved).unwrap();
    let mut first = fixture.harness([800.0, 600.0]);
    let mut second = fixture.harness([800.0, 600.0]);
    open_sync_settings(&mut first);
    open_sync_settings(&mut second);
    first.get_by_label("Check for updates when opening").click();
    settle(&mut first);
    first.get_by_label("Save connection settings").click();
    settle(&mut first);
    let token = fixture.dir.path().join("token");
    second
        .state_mut()
        .settings_dialog
        .as_mut()
        .unwrap()
        .token_file = Some(token.clone());
    settle(&mut second);
    second.get_by_label("Save connection settings").click();
    settle(&mut second);
    let draft = second.state_mut().settings_dialog.as_mut().unwrap();
    assert!(draft.error.as_ref().unwrap().contains("another window"));
    assert_eq!(draft.token_file, Some(token.clone()));
    draft.remember_security_files = true;
    settle(&mut second);
    second.get_by_label("Save connection settings").click();
    settle(&mut second);
    let merged = prefs(&fixture);
    assert!(merged.check_on_open && merged.remember_security_files);
    assert_eq!(merged.token_file.as_deref(), token.to_str());
    assert_eq!(second.state().sync_preferences, merged);
    assert!(
        second
            .state()
            .settings_dialog
            .as_ref()
            .unwrap()
            .check_on_open
    );

    let draft = first.state_mut().settings_dialog.as_mut().unwrap();
    draft.url = "https://elsewhere.example".into();
    draft.check_on_open = false;
    first.get_by_label("Save connection settings").click();
    settle(&mut first);
    let draft = first.state().settings_dialog.as_ref().unwrap();
    assert!(draft.error.as_ref().unwrap().contains("another window"));
    assert_eq!(draft.url, "https://elsewhere.example");
    assert_eq!(prefs(&fixture), merged);
}

#[test]
fn connection_validation_and_failed_save_keep_drafts_and_previous_preferences() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    let original = prefs(&fixture);
    open_sync_settings(&mut h);
    h.get_by_label("Server address").type_text("not a URL");
    settle(&mut h);
    h.get_by_label("Save connection settings").click();
    settle(&mut h);
    assert!(h.state().settings_dialog.as_ref().unwrap().error.is_some());
    assert_eq!(h.state().settings_dialog.as_ref().unwrap().url, "not a URL");
    assert_eq!(prefs(&fixture), original);
    h.state_mut().settings_dialog.as_mut().unwrap().url = "https://nas.example".into();
    let settings_path = PathBuf::from(format!("{}.sync.toml", fixture.path().display()));
    std::fs::create_dir(&settings_path).unwrap();
    h.get_by_label("Save connection settings").click();
    settle(&mut h);
    assert!(h.state().settings_dialog.as_ref().unwrap().error.is_some());
    assert_eq!(h.state().sync_preferences, original);
    std::fs::remove_dir(settings_path).unwrap();
    h.get_by_label("Save connection settings").click();
    settle(&mut h);
    assert!(h.state().settings_dialog.as_ref().unwrap().saved);
    assert_eq!(prefs(&fixture).url, "https://nas.example");
}

#[test]
fn session_security_paths_are_not_persisted_without_opt_in() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    open_sync_settings(&mut h);
    {
        let draft = h.state_mut().settings_dialog.as_mut().unwrap();
        draft.url = "https://nas.example".into();
        draft.token_file = Some(fixture.dir.path().join("secret.token"));
        draft.check_on_open = true;
    }
    // The selected security file can change the dialog's size and position.
    settle(&mut h);
    h.get_by_label("Save connection settings").click();
    settle(&mut h);
    assert!(h.state().settings_dialog.as_ref().unwrap().error.is_some());
    h.get_by_label("Check for updates when opening").click();
    settle(&mut h);
    h.get_by_label("Save connection settings").click();
    settle(&mut h);
    assert!(h.state().sync_preferences.token_file.is_some());
    assert!(prefs(&fixture).token_file.is_none());
    h.get_by_label("Close").click();
    settle(&mut h);
    h.state_mut().open_sync_dialog(false);
    assert!(h.state().sync_dialog.as_ref().unwrap().token_file.is_some());
}

#[test]
fn settings_fit_small_windows_in_both_themes_and_native_scales() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scale in [1.0, 1.5, 2.0] {
            let fixture = Fixture::new();
            let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
            open_sync_settings(&mut h);
            for label in [
                "Settings",
                "Server address",
                "Check for updates when opening",
                "Choose client folder…",
                "Save connection settings",
                "Close",
            ] {
                let rect = h.get_by_label(label).rect();
                assert!(
                    rect.min.x >= 0.0
                        && rect.min.y >= 0.0
                        && rect.max.x <= 800.0
                        && rect.max.y <= 600.0,
                    "{label}: {rect:?}"
                );
            }
        }
    }
}

#[test]
fn applications_table_fits_long_entries_at_supported_scales() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scale in [1.0, 1.5, 2.0] {
            let fixture = Fixture::new();
            let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
            let name = "Long application name with unicode 写真 and many more characters";
            let path = fixture
                .dir
                .path()
                .join("long directory with spaces")
                .join("some application executable");
            h.state_mut()
                .applications
                .add(name.into(), path.clone())
                .unwrap();
            h.state_mut().open_settings();
            settle(&mut h);
            h.get_by_label("Applications").click();
            settle(&mut h);
            for label in [
                "Name",
                "Application path",
                "Actions",
                "Edit Long application name with unicode 写真 and many more characters",
                "Remove Long application name with unicode 写真 and many more characters",
                "Close",
            ] {
                let rect = h.get_by_label(label).rect();
                assert!(
                    rect.min.x >= 0.0
                        && rect.max.x <= 800.0
                        && rect.min.y >= 0.0
                        && rect.max.y <= 600.0,
                    "{label}: {rect:?}"
                );
            }
            assert!(h.query_by_label(&path.display().to_string()).is_some());
        }
    }
}

#[test]
fn selecting_system_repairs_invalid_appearance_preferences() {
    let fixture = Fixture::new();
    let path = fixture.dir.path().join("settings.json");
    std::fs::write(&path, b"bad settings").unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().appearance = appearance::Controller::load(path.clone());
    h.state_mut().open_settings();
    settle(&mut h);
    assert!(h.state().appearance.warning().is_some());
    h.get_by_label("System").click();
    settle(&mut h);
    assert!(h.state().appearance.warning().is_none());
    assert!(appearance::Controller::load(path).warning().is_none());
}

#[cfg(target_os = "macos")]
#[test]
fn finder_preserves_settings_draft_and_global_appearance_across_catalogues() {
    let first = Fixture::new();
    let second = Fixture::new();
    let mut h = first.harness([800.0, 600.0]);
    let appearance_path = first.dir.path().join("settings.json");
    h.state_mut().appearance = appearance::Controller::load(appearance_path);
    h.state_mut()
        .appearance
        .set(appearance::Preference::Light)
        .unwrap();
    open_sync_settings(&mut h);
    h.state_mut().settings_dialog.as_mut().unwrap().url = "https://draft.example".into();
    h.state_mut().open_finder_catalogue(second.path());
    assert_eq!(h.state().path, first.path());
    assert_eq!(
        h.state().settings_dialog.as_ref().unwrap().url,
        "https://draft.example"
    );
    h.get_by_label("Close").click();
    settle(&mut h);
    h.state_mut().open_finder_catalogue(second.path());
    assert_eq!(h.state().path, second.path());
    assert_eq!(
        h.state().appearance.preference(),
        appearance::Preference::Light
    );
    assert!(h.state().sync_preferences.url.is_empty());
}
