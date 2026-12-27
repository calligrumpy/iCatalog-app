//! Shared star widgets, annotation commands and optional Smart rules.
use super::*;
use egui::{Key, Modifiers};

fn select_asset(h: &mut Harness<'_, App>, name: &str, modifiers: Modifiers) {
    h.get(By::new().label(name).role(egui::Role::Button))
        .click_modifiers(modifiers);
    settle(h);
}

#[test]
fn rating_shortcuts_set_the_grid_and_list_selection_without_details() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        h.state_mut().workspace_action("view.details");
        settle(&mut h);
        select_asset(&mut h, "Red.bmp", Modifiers::NONE);
        assert!(h.query_by_label("Rating 1").is_none());
        let ctx = open_catalogue(&fixture.path()).unwrap();
        let catalog = ctx.catalog();
        let cmd = Modifiers::MAC_CMD | Modifiers::COMMAND;
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        h.key_press_modifiers(ctrl, Key::Num1);
        settle(&mut h);
        assert_eq!(catalog.annotation(1).unwrap().unwrap().rating, 1);
        assert!(catalog.annotation(3).unwrap().is_none());

        select_asset(&mut h, "Green.bmp", cmd);
        for (modifiers, key, stars) in [
            (cmd, Key::Num2, 2),
            (Modifiers::CTRL, Key::Num3, 3),
            (ctrl, Key::Num4, 4),
            (cmd, Key::Num5, 5),
            (cmd, Key::Num5, 5),
        ] {
            h.key_press_modifiers(modifiers, key);
            settle(&mut h);
            assert_eq!(catalog.annotation(1).unwrap().unwrap().rating, stars);
            assert_eq!(catalog.annotation(3).unwrap().unwrap().rating, stars);
            assert!(catalog.annotation(2).unwrap().is_none());
        }
        h.state_mut().workspace_action("view.details");
        settle(&mut h);
        assert_eq!(
            h.get_by_label("Rating").value().as_deref(),
            Some("5 out of 5")
        );
    }
}

#[test]
fn rating_shortcuts_respect_focus_and_edit_guards() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    select_asset(&mut h, "Red.bmp", Modifiers::NONE);
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let unchanged = |h: &mut Harness<'_, App>, modifiers, key| {
        h.key_press_modifiers(modifiers, key);
        settle(h);
        assert!(ctx.catalog().annotation(1).unwrap().is_none());
    };
    unchanged(&mut h, Modifiers::NONE, Key::Num3);
    unchanged(&mut h, Modifiers::COMMAND, Key::Num0);
    unchanged(&mut h, Modifiers::COMMAND, Key::Num6);
    unchanged(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::Num3);
    unchanged(&mut h, Modifiers::COMMAND | Modifiers::ALT, Key::Num3);
    unchanged(&mut h, Modifiers::CTRL | Modifiers::MAC_CMD, Key::Num3);
    open_asset_menu(&mut h, "Red.bmp");
    unchanged(&mut h, Modifiers::COMMAND, Key::Num5);
    h.key_press(Key::Escape);
    settle(&mut h);
    h.state_mut().sync_read_only = true;
    unchanged(&mut h, Modifiers::CTRL, Key::Num4);
    h.state_mut().sync_read_only = false;
    h.get_by_label(search_control::SEARCH_HELP).click();
    settle(&mut h);
    unchanged(&mut h, Modifiers::COMMAND, Key::Num5);
    h.get_by_label("Add keyword").click();
    settle(&mut h);
    unchanged(&mut h, Modifiers::CTRL, Key::Num3);
    h.get_by_label("Add keyword").type_text("draft");
    settle(&mut h);
    h.get_by_label("Rating 2").focus();
    settle(&mut h);
    unchanged(&mut h, Modifiers::COMMAND, Key::Num4);
    assert_eq!(h.state().keyword_input, "draft");
    assert!(h.state().status.contains("unfinished keyword"));
    h.state_mut().keyword_input.clear();
    h.get_by_label("New Collection…").click();
    settle(&mut h);
    assert!(h.state().create_collection.is_some());
    unchanged(&mut h, Modifiers::COMMAND, Key::Num1);
}

#[test]
fn rating_shortcut_rejects_the_entire_selection_if_one_asset_was_replaced() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    select_asset(&mut h, "Red.bmp", Modifiers::NONE);
    select_asset(&mut h, "Green.bmp", Modifiers::CTRL);
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .connection()
        .execute("UPDATE asset SET uid='replacement' WHERE id=3", [])
        .unwrap();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num5);
    settle(&mut h);
    assert!(h.state().status.contains("selected asset changed"));
    assert!(ctx.catalog().annotation(1).unwrap().is_none());
    assert!(ctx.catalog().annotation(3).unwrap().is_none());
}

#[test]
fn five_star_editor_supports_pointer_keyboard_clear_and_disabled_state() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scale in [1.0, 1.5, 2.0] {
            let mut h = Harness::builder()
                .with_size([300.0, 100.0])
                .with_theme(theme)
                .with_pixels_per_point(scale)
                .build_ui_state(
                    |ui, state: &mut (Option<i64>, bool)| {
                        typography::configure(ui.ctx());
                        ui.add_enabled_ui(state.1, |ui| {
                            rating::editor(ui, &mut state.0, "Test Rating");
                        });
                    },
                    (None, true),
                );
            h.run();
            let group = h.get(
                By::new()
                    .label("Test Rating")
                    .role(egui::accesskit::Role::Group),
            );
            assert_eq!(
                group
                    .query_all(By::new().role(egui::accesskit::Role::Button))
                    .count(),
                5
            );
            let mut last = 0.0;
            for star in 1..=5 {
                let rect = h.get_by_label(&format!("Test Rating {star}")).rect();
                assert!(rect.width() >= 24.0 && rect.height() >= 24.0);
                assert!(rect.left() >= last && rect.right() < 300.0);
                last = rect.right();
            }
            h.get_by_label("Test Rating 4").click();
            h.run();
            assert_eq!(h.state().0, Some(4));
            assert_eq!(
                h.get_by_label("Test Rating").value().as_deref(),
                Some("4 out of 5")
            );
            h.get_by_label("Test Rating 4").click();
            h.run();
            assert_eq!(h.state().0, None);
            h.get_by_label("Test Rating 2").focus();
            h.run();
            for (key, expected) in [
                (egui::Key::Num3, Some(3)),
                (egui::Key::ArrowRight, Some(4)),
                (egui::Key::End, Some(5)),
                (egui::Key::ArrowUp, Some(5)),
                (egui::Key::Home, Some(0)),
                (egui::Key::ArrowLeft, Some(0)),
                (egui::Key::Num5, Some(5)),
                (egui::Key::Backspace, None),
                (egui::Key::Num0, Some(0)),
                (egui::Key::Delete, None),
            ] {
                h.key_press(key);
                h.run();
                assert_eq!(h.state().0, expected, "{theme:?} {scale}: {key:?}");
            }
            h.get_by_label("Test Rating 2").focus();
            h.run();
            h.key_press(egui::Key::Enter);
            h.run();
            assert_eq!(h.state().0, Some(2));
            h.key_press(egui::Key::Space);
            h.run();
            assert_eq!(h.state().0, None);
            h.state_mut().1 = false;
            h.run();
            assert!(h
                .get_by_label("Test Rating 5")
                .accesskit_node()
                .is_disabled());
            h.get_by_label("Test Rating 5").click();
            h.key_press(egui::Key::Num5);
            h.run();
            assert_eq!(h.state().0, None);
        }
    }
}

#[test]
fn read_only_ratings_always_have_five_stars_and_no_edit_buttons() {
    for (value, expected) in [
        (i64::MIN, "☆☆☆☆☆"),
        (0, "☆☆☆☆☆"),
        (3, "★★★☆☆"),
        (5, "★★★★★"),
        (i64::MAX, "★★★★★"),
    ] {
        let mut h = Harness::builder().build_ui(|ui| {
            rating::display(ui, value, 14.0, ui.visuals().text_color());
        });
        h.run();
        assert!(h.query_by_label(&format!("Rating: {expected}")).is_some());
        assert_eq!(
            h.query_all(By::new().role(egui::accesskit::Role::Button))
                .count(),
            0
        );
    }
}

#[test]
fn inspector_stars_save_every_rating_and_clear_to_unrated() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    let ctx = open_catalogue(&fixture.path()).unwrap();
    for value in 1..=5 {
        h.get_by_label(&format!("Rating {value}")).click();
        settle(&mut h);
        assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap().rating, value);
    }
    h.get_by_label("Rating 5").click();
    settle(&mut h);
    assert_eq!(ctx.catalog().annotation(1).unwrap().unwrap().rating, 0);
    h.get_by_label("List").click();
    settle(&mut h);
    assert_eq!(h.query_all(By::new().label("Rating: ☆☆☆☆☆")).count(), 3);
}

#[test]
fn smart_rating_stars_preserve_zero_and_clear_a_rule_without_writes_on_cancel() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let id = ctx.catalog().insert_collection("All bitmaps").unwrap();
    ctx.catalog()
        .set_smart_rules(
            id,
            &icatalog_catalog::SmartRules {
                format: Some("BMP".into()),
                min_rating: Some(0),
                ..Default::default()
            },
        )
        .unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    let open_rules = |h: &mut Harness<'_, App>| {
        h.get_by_label("All bitmaps (Smart)").click_secondary();
        settle(h);
        h.get_by_label("Edit Rules…").click();
        settle(h);
    };
    open_rules(&mut h);
    assert_eq!(
        h.get_by_label("Minimum Rating").value().as_deref(),
        Some("0 out of 5")
    );
    h.get_by_label("Save").click();
    settle(&mut h);
    assert_eq!(
        ctx.catalog().smart_rules(id).unwrap().unwrap().min_rating,
        Some(0)
    );
    open_rules(&mut h);
    h.get_by_label("Minimum Rating 3").click();
    settle(&mut h);
    h.get_by_label("Cancel").click();
    settle(&mut h);
    assert_eq!(
        ctx.catalog().smart_rules(id).unwrap().unwrap().min_rating,
        Some(0)
    );
    open_rules(&mut h);
    h.get_by_label("Minimum Rating 3").click();
    settle(&mut h);
    h.get_by_label("Minimum Rating 3").click();
    settle(&mut h);
    assert_eq!(
        h.get_by_label("Minimum Rating").value().as_deref(),
        Some("Not set")
    );
    assert!(h.query_by_label("Preview unavailable").is_some());
    remove_smart_rule(&mut h, "Minimum Rating");
    settle(&mut h);
    assert!(h.query_by_label("3 matching items").is_some());
    h.get_by_label("Save").click();
    settle(&mut h);
    assert_eq!(
        ctx.catalog().smart_rules(id).unwrap().unwrap().min_rating,
        None
    );
    assert_eq!(ctx.catalog().collection_assets(id).unwrap(), vec![1, 2, 3]);
    // Zero is a real minimum rule, distinct from the cleared optional value.
    open_rules(&mut h);
    ensure_smart_rule(&mut h, "Minimum Rating");
    h.get_by_label("Minimum Rating 1").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Num0);
    settle(&mut h);
    h.get_by_label("Save").click();
    settle(&mut h);
    assert_eq!(
        ctx.catalog().smart_rules(id).unwrap().unwrap().min_rating,
        Some(0)
    );
}

#[test]
fn details_edits_keep_a_keyword_draft_only_for_its_original_selection() {
    for multiple in [false, true] {
        let fixture = Fixture::new();
        let mut h = fixture.harness([1100.0, 720.0]);
        select_asset(&mut h, "Red.bmp", Modifiers::NONE);
        if multiple {
            select_asset(&mut h, "Green.bmp", Modifiers::CTRL);
        }
        h.get_by_label("Add keyword").click();
        h.get_by_label("Add keyword").type_text("draft");
        settle(&mut h);
        for action in ["Rating 2", "Category Red"] {
            h.get_by_label(action).click();
            settle(&mut h);
            assert_eq!(h.state().keyword_input, "draft", "{action}");
        }
        let ctx = open_catalogue(&fixture.path()).unwrap();
        for id in h.state().selection.ids.iter().copied() {
            let annotation = ctx.catalog().annotation(id).unwrap().unwrap();
            assert_eq!(annotation.rating, 2);
            assert_ne!(annotation.label, 0);
            assert!(ctx.catalog().asset_keywords(id).unwrap().is_empty());
        }
        // A stale edit must never carry the draft to a replacement or subset.
        ctx.catalog()
            .connection()
            .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
            .unwrap();
        h.get_by_label("Rating 4").click();
        settle(&mut h);
        assert!(h.state().status.contains("selected asset changed"));
        assert_eq!(h.state().keyword_input, "draft");
        assert!(h.query_by_label("Add").is_none());
        select_asset(&mut h, "Red.bmp", Modifiers::NONE);
        assert!(h.query_by_label("Add").is_none());
        assert_eq!(h.state().keyword_input, "draft");
        h.get_by_label("Discard draft").click();
        settle(&mut h);
        assert!(h.state().keyword_input.is_empty());
        assert!(h.query_by_label("Add").is_some());
        assert!(ctx.catalog().asset_keywords(1).unwrap().is_empty());
    }
}
