use super::*;

pub(super) fn assert_search_footer(h: &Harness<'_, App>, label: &str) {
    let message = h.query_by_label_contains(label).unwrap().rect();
    let file = h.get_by_label("fixture.sqlite").rect();
    assert!(
        (message.center().y - file.center().y).abs() <= 2.0,
        "{message:?} {file:?}"
    );
    assert!(message.right() <= file.left());
    assert!(h.ctx.viewport_rect().contains_rect(message.union(file)));
}

#[test]
fn search_status_shares_the_footer_without_shifting_grid_or_list() {
    let fixture = Fixture::new();
    for mode in [ViewMode::Grid, ViewMode::List] {
        for (size, scale, theme) in [
            ([800., 600.], 1., egui::Theme::Dark),
            ([800., 600.], 1.5, egui::Theme::Light),
            ([1100., 720.], 2., egui::Theme::Dark),
        ] {
            let mut h = fixture.harness_with_display(size, scale, theme);
            let app = h.state_mut();
            app.view_mode = mode;
            app.protect_launch = true;
            app.semantic_enabled = true;
            app.search = "Red".into();
            app.submit_search();
            settle(&mut h);
            let before = asset_rect(&h, "Red.bmp");
            let file = h.get_by_label("fixture.sqlite").rect();
            h.state_mut().semantic.running = true;
            h.run_steps(4);
            assert_search_footer(&h, "Searching with SigLIP 2");
            assert_eq!(asset_rect(&h, "Red.bmp"), before);
            assert!(h.query_by_label("Ready").is_none());

            h.state_mut().status = "Opened catalogue.".into();
            h.state_mut()
                .finish_semantic_search(Err(icatalog_engine::EngineError::Unsupported(
                    "Unavailable model ".repeat(50),
                )));
            settle(&mut h);
            assert_search_footer(&h, "Text matches only");
            let error = h
                .query_by_label_contains("Text matches only")
                .unwrap()
                .rect();
            let protected = h.get_by_label("Originals protected").rect();
            assert!(h.get_by_label("Opened catalogue.").rect().right() <= error.left());
            assert!(error.right() <= protected.left());
            assert!(file.left() - protected.right() < 20.);
            assert_eq!(asset_rect(&h, "Red.bmp"), before);
            assert_eq!(h.get_by_label("fixture.sqlite").rect(), file);

            h.get_by_label("Clear search").click();
            settle(&mut h);
            assert!(h.query_by_label_contains("Text matches only").is_none());
            assert!(h.query_by_label("Opened catalogue.").is_some());
        }
    }
}

#[test]
fn indexing_progress_takes_priority_over_search_status() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().semantic_enabled = true;
    h.state_mut().search = "Red".into();
    h.state_mut().submit_search();
    settle(&mut h);
    let app = h.state_mut();
    app.finish_semantic_search(Err(icatalog_engine::EngineError::Unsupported(
        "Model offline".into(),
    )));
    let (release, receiver) = std::sync::mpsc::channel();
    app.worker = Some(worker::Worker::blocked_for_test(receiver));
    app.scan_command = Some("semantic");
    h.run_steps(3);
    assert!(h.query_by_label_contains("Text matches only").is_none());
    assert!(h.query_by_label("Cancel indexing").is_some());
    release.send(()).unwrap();
    settle(&mut h);
}

#[test]
fn rating_refresh_keeps_the_submitted_query_and_the_search_draft() {
    for (prefix, count) in [("", 3), ("Photos/", 2)] {
        let fixture = Fixture::new();
        let mut h = fixture.harness([1100.0, 720.0]);
        if !prefix.is_empty() {
            h.get_by_label(search_control::SEARCH_HELP).click();
            h.get_by_label(search_control::SEARCH_HELP)
                .type_text(prefix);
            h.key_press(egui::Key::Enter);
            settle(&mut h);
        }
        h.get(By::new().label("Red.bmp").role(egui::Role::Button))
            .click();
        settle(&mut h);
        h.get_by_label(search_control::SEARCH_HELP).click();
        h.get_by_label(search_control::SEARCH_HELP)
            .type_text("Blue");
        settle(&mut h);
        assert_eq!(h.state().assets.len(), count);
        h.get_by_label("Rating 2").click();
        settle(&mut h);
        assert_eq!(h.state().selection.primary, Some(1));
        assert_eq!(h.state().assets.len(), count);
        assert_eq!(h.state().search, format!("{prefix}Blue"));
        assert_eq!(
            h.state()
                .ctx
                .catalog()
                .annotation(1)
                .unwrap()
                .unwrap()
                .rating,
            2
        );
        h.get(By::new().label("Search").role(egui::Role::Button))
            .click();
        settle(&mut h);
        assert_eq!(h.state().assets.len(), 1);
        assert_eq!(h.state().assets[0].name, "Blue.bmp");
        h.get_by_label("Clear search").click();
        settle(&mut h);
        assert_eq!(h.state().assets.len(), 3);
    }
}

#[test]
fn joined_search_controls_fit_and_submit_clear_with_pointer_and_keyboard() {
    let fixture = Fixture::new();
    for size in [[800.0, 600.0], [1100.0, 720.0]] {
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            for scale in [1.0, 1.5, 2.0] {
                let mut h = fixture.harness_with_display(size, scale, theme);
                assert!(h.query_by_label("Clear search").is_none());
                let field = h.get_by_label(search_control::SEARCH_HELP).rect();
                let search_button = By::new().label("Search").role(egui::Role::Button);
                let button = h.get(search_button.clone()).rect();
                assert!((field.right() - button.left()).abs() < 1.0);
                assert!((field.top() - button.top()).abs() < 1.0);
                assert!((field.bottom() - button.bottom()).abs() < 1.0);
                assert!(h.ctx.viewport_rect().contains_rect(field.union(button)));
                h.get_by_label(search_control::SEARCH_HELP).click();
                h.get_by_label(search_control::SEARCH_HELP)
                    .type_text("Blue");
                settle(&mut h);
                let clear = h.get_by_label("Clear search").rect();
                assert!(field.contains_rect(clear));
                assert!(clear.left() > field.left());
                h.hover_at(clear.center());
                h.run_steps(2);
                assert_eq!(
                    h.output().platform_output.cursor_icon,
                    egui::CursorIcon::PointingHand
                );
                h.hover_at(egui::pos2(field.left() + 8.0, field.center().y));
                h.run_steps(2);
                assert_eq!(
                    h.output().platform_output.cursor_icon,
                    egui::CursorIcon::Text
                );
                h.get(search_button.clone()).click();
                settle(&mut h);
                assert_eq!(h.state().assets.len(), 1);
                assert_eq!(h.state().assets[0].name, "Blue.bmp");
                h.get_by_label("Clear search").click();
                settle(&mut h);
                assert!(h.state().search.is_empty());
                assert_eq!(h.state().assets.len(), 3);
                assert!(h.query_by_label("Clear search").is_none());
                // Clear returns focus to the field: typing needs no extra click.
                h.event(egui::Event::Text("Red".into()));
                h.key_press(egui::Key::Enter);
                settle(&mut h);
                assert_eq!(h.state().assets.len(), 1);
                assert_eq!(h.state().assets[0].name, "Red.bmp");
                h.get_by_label("Clear search").focus();
                h.run_steps(2);
                h.key_press(egui::Key::Space);
                settle(&mut h);
                assert!(h.state().search.is_empty());
                assert_eq!(h.state().assets.len(), 3);
                h.event(egui::Event::Text("Green".into()));
                h.run();
                h.get(search_button.clone()).focus();
                h.run_steps(2);
                h.key_press(egui::Key::Space);
                settle(&mut h);
                assert_eq!(h.state().assets.len(), 1);
                assert_eq!(h.state().assets[0].name, "Green.bmp");
                h.get_by_label("Clear search").click();
                settle(&mut h);
                h.event(egui::Event::Text(
                    "a long folder/path with enough text to scroll horizontally".into(),
                ));
                settle(&mut h);
                assert_eq!(h.get_by_label(search_control::SEARCH_HELP).rect(), field);
                assert_eq!(h.get(search_button).rect(), button);
                assert!(field.contains_rect(h.get_by_label("Clear search").rect()));
                h.get_by_label("Clear search").click();
                settle(&mut h);
                assert!(h.state().search.is_empty());
            }
        }
    }
}
