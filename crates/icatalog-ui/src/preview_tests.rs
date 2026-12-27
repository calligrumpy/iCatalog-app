use super::*;

fn seed(fixture: &Fixture, external: bool) -> String {
    seed_preview(fixture, 1, 1280, external)
}

fn seed_preview(fixture: &Fixture, asset_id: i64, width: u32, external: bool) -> String {
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let jpeg =
        icatalog_media::thumbnail_jpeg(&support::bmp_with_size([80, 150, 220], width, 720), 1920)
            .unwrap();
    let hash = icatalog_engine::previews::hash(&jpeg.bytes);
    ctx.catalog()
        .store_preview_blob(&hash, Some(&jpeg.bytes))
        .unwrap();
    ctx.catalog()
        .store_preview(&icatalog_catalog::Preview {
            asset_id,
            hash: hash.clone(),
            width: jpeg.width,
            height: jpeg.height,
            source_hash: "synthetic".into(),
        })
        .unwrap();
    if external {
        ctx.catalog().set_preview_mode("external").unwrap();
    }
    icatalog_engine::previews::cache(ctx.catalog(), &fixture.path(), &hash, &jpeg.bytes).unwrap();
    hash
}

fn open_from_menu(h: &mut Harness<'_, App>) {
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click_secondary();
    settle(h);
    h.get_by_label("View preview").click();
    settle(h);
    assert!(h.state().preview.is_open());
}

fn fixture_with_originals() -> Fixture {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    for (id, color) in [(1, [40, 50, 220]), (2, [220, 70, 40]), (3, [40, 170, 50])] {
        let mut asset = ctx.catalog().asset(id).unwrap().unwrap();
        let original = fixture.dir.path().join(&asset.name);
        let bytes = bmp(color);
        std::fs::write(&original, &bytes).unwrap();
        asset.path = original.to_str().unwrap().to_owned();
        asset.content_hash = Some(icatalog_media::content_hash(&bytes));
        ctx.catalog().update_asset(&asset).unwrap();
    }
    fixture
}

#[test]
fn catalogue_menu_generates_all_previews_while_filtered_with_protected_originals() {
    let fixture = fixture_with_originals();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().protect_launch = true;
    h.state_mut().apply_media_protection();
    h.get_by_label(search_control::SEARCH_HELP).click();
    h.get_by_label(search_control::SEARCH_HELP)
        .type_text("Blue.bmp");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().assets.len(), 1);
    h.get(By::new().label("Blue.bmp").role(egui::Role::Button))
        .click();
    settle(&mut h);
    h.get_by_label("Catalogue").click();
    settle(&mut h);
    assert!(h
        .get_by_label("Last scan result")
        .accesskit_node()
        .is_disabled());
    h.get_by_label(preview_generation::ALL).click();
    settle(&mut h);
    h.get_by_label("Close").click();
    settle(&mut h);
    assert!(!h.state().scan_result_visible);
    h.get_by_label("Catalogue").click();
    settle(&mut h);
    h.get_by_label("Last scan result").click();
    settle(&mut h);
    assert!(h
        .query_by_label("Generated 3 · Cached 0 · Unavailable 0")
        .is_some());
    assert_eq!(h.state().search, "Blue.bmp");
    assert_eq!(h.state().assets.len(), 1);
    assert_eq!(h.state().selection.primary, Some(2));
    let ctx = open_catalogue(&fixture.path()).unwrap();
    for id in 1..=3 {
        let asset = ctx.catalog().asset(id).unwrap().unwrap();
        let reference = ctx.catalog().preview(id).unwrap().unwrap();
        assert_eq!(asset.content_hash.as_ref(), Some(&reference.source_hash));
        assert_eq!(
            icatalog_media::content_hash(&std::fs::read(asset.path).unwrap()),
            reference.source_hash
        );
    }
}

#[test]
fn grid_and_list_generate_only_the_keyboard_or_pointer_selection() {
    use egui::{Key, Role};
    for mode in [ViewMode::Grid, ViewMode::List] {
        let fixture = fixture_with_originals();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.state_mut().view_mode = mode;
        settle(&mut h);
        navigate_to(&mut h, Key::Tab, "Blue.bmp", Role::Button);
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::F10);
        h.run_steps(4);
        navigate_to(&mut h, Key::ArrowDown, "Generate preview", Role::Button);
        h.key_press(Key::Enter);
        settle(&mut h);
        let ctx = open_catalogue(&fixture.path()).unwrap();
        let catalogue = ctx.catalog();
        assert!(catalogue.preview(1).unwrap().is_none());
        let blue = catalogue.preview(2).unwrap().unwrap();
        assert!(catalogue.preview(3).unwrap().is_none());

        h.get(By::new().label("Red.bmp").role(Role::Button)).click();
        settle(&mut h);
        h.get(By::new().label("Blue.bmp").role(Role::Button))
            .click_modifiers(egui::Modifiers::CTRL);
        settle(&mut h);
        open_asset_menu(&mut h, "Red.bmp");
        h.get_by_label("Generate previews").click();
        settle(&mut h);
        assert!(h
            .query_by_label("Generated 1 · Cached 1 · Unavailable 0")
            .is_some());
        assert_eq!(h.state().selection.ordered(&h.state().assets), vec![1, 2]);
        assert!(catalogue.preview(1).unwrap().is_some());
        assert_eq!(catalogue.preview(2).unwrap(), Some(blue));
        assert!(catalogue.preview(3).unwrap().is_none());
    }
}

#[cfg(unix)]
#[test]
fn queued_native_generation_rejects_a_replacement_catalogue_at_the_same_path() {
    let fixture = fixture_with_originals();
    let replacement = fixture_with_originals();
    let mut h = fixture.harness([800.0, 600.0]);
    let (sender, receiver) = std::sync::mpsc::channel();
    h.state_mut().menu_events = receiver;
    sender.send(preview_generation::MENU_ID.into()).unwrap();
    std::fs::rename(replacement.path(), fixture.path()).unwrap();
    settle(&mut h);
    assert!(h
        .get_all_by_label_contains("catalogue changed")
        .next()
        .is_some());
    let reopened = open_catalogue(&fixture.path()).unwrap();
    assert!(reopened.catalog().preview_hashes().unwrap().is_empty());
}

#[test]
fn viewer_generates_only_on_request_and_reloads_after_retry() {
    let fixture = fixture_with_originals();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog().set_preview_mode("external").unwrap();
    let mut h = fixture.harness_with_display([800.0, 600.0], 1.5, egui::Theme::Light);
    open_from_menu(&mut h);
    assert!(ctx.catalog().preview(1).unwrap().is_none());
    let original = fixture.dir.path().join("Red.bmp");
    let bytes = std::fs::read(&original).unwrap();
    std::fs::remove_file(&original).unwrap();
    h.get_by_label("Generate preview").click();
    settle(&mut h);
    assert!(h.state().preview.is_open());
    assert!(h.query_by_label("Stored preview").is_none());
    assert!(ctx.catalog().preview(1).unwrap().is_none());
    assert!(h
        .get_all_by_label_contains("Check that the original is accessible")
        .next()
        .is_some());
    std::fs::write(original, bytes).unwrap();
    h.get_by_label("Generate preview").click();
    settle(&mut h);
    assert!(h.query_by_label("Stored preview").is_some());
    let reference = ctx.catalog().preview(1).unwrap().unwrap();
    assert!(fixture
        .dir
        .path()
        .join("previews")
        .join(format!("{}.jpg", reference.hash))
        .is_file());
    assert!(ctx.catalog().preview(2).unwrap().is_none());
    assert!(ctx.catalog().preview(3).unwrap().is_none());
}

#[test]
fn preview_generation_rejects_reused_asset_ids_in_the_menu_and_viewer() {
    for viewer in [false, true] {
        let fixture = fixture_with_originals();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        let catalogue = ctx.catalog();
        catalogue.set_preview_mode("external").unwrap();
        let mut h = fixture.harness([800.0, 600.0]);
        if viewer {
            open_from_menu(&mut h);
        } else {
            open_asset_menu(&mut h, "Red.bmp");
        }
        // Reuse the row number, original path and content, changing only identity.
        let asset = catalogue.asset(1).unwrap().unwrap();
        catalogue.delete_asset(1).unwrap();
        catalogue
            .connection()
            .execute(
                "INSERT INTO asset(id,uid,path,name,format,content_hash)
                 VALUES(1,'replacement',?1,'Red.bmp','BMP',?2)",
                (asset.path, asset.content_hash),
            )
            .unwrap();
        h.get_by_label("Generate preview").click();
        settle(&mut h);
        assert!(catalogue.preview_hashes().unwrap().is_empty());
        assert!(!fixture.dir.path().join("previews").exists());
        assert!(h
            .get_all_by_label_contains("selected asset changed")
            .next()
            .is_some());
        if viewer {
            assert!(h.query_by_label("Preview unavailable").is_some());
            assert!(h.query_by_label("Stored preview").is_none());
        }
    }
}

#[test]
fn preview_actions_respect_replicas_read_only_catalogues_and_keyword_drafts() {
    for state in ["replica", "read-only", "draft"] {
        let fixture = fixture_with_originals();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        if state == "replica" {
            ctx.catalog().set_replica_base(0, b"synthetic").unwrap();
        }
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get(By::new().label("Red.bmp").role(egui::Role::Button))
            .click();
        settle(&mut h);
        if state == "read-only" {
            h.state_mut().backup_return_path = Some(fixture.path());
        } else if state == "draft" {
            h.state_mut().keyword_input = "draft".into();
        }
        h.get_by_label("Catalogue").click();
        settle(&mut h);
        assert!(
            h.get_by_label(preview_generation::ALL)
                .accesskit_node()
                .is_disabled(),
            "{state}"
        );
        assert!(
            h.get_by_label(preview_removal::ALL)
                .accesskit_node()
                .is_disabled(),
            "{state}"
        );
        h.key_press(egui::Key::Escape);
        settle(&mut h);
        open_asset_menu(&mut h, "Red.bmp");
        assert!(
            h.get_by_label("Remove preview…")
                .accesskit_node()
                .is_disabled(),
            "{state}"
        );
        assert!(
            h.get_by_label("Generate preview")
                .accesskit_node()
                .is_disabled(),
            "{state}"
        );
        h.get_by_label("View preview").click();
        settle(&mut h);
        assert!(h.query_by_label("Preview unavailable").is_some());
        assert!(h.query_by_label("Generate preview").is_none(), "{state}");
        assert!(ctx.catalog().preview_hashes().unwrap().is_empty());
        if state == "draft" {
            assert_eq!(h.state().keyword_input, "draft");
        }
    }
}

#[test]
fn preview_refuses_a_reused_asset_id_on_open_navigation_and_after_fetch() {
    for action in ["menu", "space", "carousel", "fetch"] {
        let fixture = Fixture::new();
        if action == "fetch" {
            make_uncached_replica(&fixture);
        } else {
            seed(&fixture, false);
        }
        let mut h = fixture.harness([800.0, 600.0]);
        let release = if action == "fetch" {
            open_from_menu(&mut h);
            let (release, receiver) = std::sync::mpsc::channel();
            h.state_mut().preview.block_fetch_for_test(receiver);
            Some(release)
        } else {
            if action == "space" || action == "carousel" {
                select_asset(&mut h, "Red.bmp", egui::Modifiers::NONE);
            }
            if action == "carousel" {
                seed_preview(&fixture, 3, 480, false);
                select_asset(&mut h, "Green.bmp", egui::Modifiers::CTRL);
                h.key_press(egui::Key::Space);
                settle(&mut h);
                assert!(h.query_by_label("2 of 2").is_some());
                assert!(h.query_by_label("480 × 720 pixels").is_some());
            }
            None
        };
        let context = open_catalogue(&fixture.path()).unwrap();
        // Simulate the rows installed by a newer server snapshot.
        context
            .catalog()
            .connection()
            .execute("DELETE FROM replica_base", [])
            .unwrap();
        context.catalog().delete_asset(1).unwrap();
        context
            .catalog()
            .connection()
            .execute(
                "INSERT INTO asset(id,uid,path,name) VALUES(1,'replacement','Replacement.bmp','Replacement.bmp')",
                [],
            )
            .unwrap();
        seed(&fixture, false);
        if let Some(release) = release {
            release.send(()).unwrap();
            settle(&mut h);
        } else if action == "space" {
            h.key_press(egui::Key::Space);
            settle(&mut h);
        } else if action == "carousel" {
            h.key_press(egui::Key::ArrowRight);
            settle(&mut h);
            assert!(h.query_by_label("1 of 2").is_some());
        } else {
            open_from_menu(&mut h);
        }
        assert!(h.query_by_label("Preview unavailable").is_some());
        assert!(h.query_by_label("Stored preview").is_none());
        assert!(h.query_by_label("Replacement.bmp").is_none());
    }
}

fn caption_filename(h: &Harness<'_, App>, filename: &str) -> egui::Rect {
    // The browser behind the modal can also show this filename.
    let bottom = h.get_by_label("Stored preview").rect().bottom();
    h.query_all(By::new().label(filename).role(egui::Role::Label))
        .find(|node| !node.accesskit_node().is_disabled() && node.rect().top() > bottom)
        .expect("filename under the preview")
        .rect()
}

#[test]
fn stored_preview_opens_offline_in_both_views_and_themes_at_native_scales() {
    for external in [false, true] {
        let fixture = Fixture::new();
        seed(&fixture, external);
        let before = std::fs::read(fixture.path()).unwrap();
        for mode in ["Grid", "List"] {
            for theme in [egui::Theme::Dark, egui::Theme::Light] {
                for scale in [1.0, 1.5, 2.0] {
                    let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
                    h.get_by_label(mode).click();
                    settle(&mut h);
                    open_from_menu(&mut h);
                    assert!(h.query_by_label("Stored preview").is_some());
                    assert!(h.query_by_label("1280 × 720 pixels").is_some());
                    let close = h.get_by_label("Close").rect();
                    assert!(close.bottom() <= 600.0, "close: {close:?}");
                    let image = h.get_by_label("Stored preview").rect();
                    let caption = caption_filename(&h, "Red.bmp");
                    assert!(caption.top() > image.bottom() && caption.bottom() < close.top());
                    assert!((caption.center().x - image.center().x).abs() < 1.0);
                    assert!(image.width() <= 736.0);
                    assert!(image.height() <= 410.0);
                    let viewport = egui::Rect::from_min_size(
                        h.get_by_label("Fit").rect().left_bottom() + egui::vec2(0.0, 8.0),
                        egui::vec2(736.0, 410.0),
                    );
                    assert!(
                        image.center().distance(viewport.center()) < 1.0,
                        "{image:?}"
                    );
                    h.get_by_label("100%").click();
                    settle(&mut h);
                    let actual = h.get_by_label("Stored preview").rect();
                    assert!((actual.width() - 1280.0 / scale).abs() < 1.0);
                    let expected = viewport.center() - actual.size() * 0.5;
                    assert!(
                        actual.min.distance(expected.max(viewport.min)) < 1.0,
                        "{actual:?}"
                    );
                    if actual.height() > viewport.height() {
                        h.event(egui::Event::PointerMoved(viewport.center()));
                        h.event(egui::Event::MouseWheel {
                            source: egui::MouseWheelSource::Unknown,
                            unit: egui::MouseWheelUnit::Point,
                            phase: egui::TouchPhase::Move,
                            delta: egui::vec2(0.0, -1200.0),
                            modifiers: egui::Modifiers::NONE,
                        });
                        settle(&mut h);
                        let scrolled = h.get_by_label("Stored preview").rect();
                        assert!((scrolled.bottom() - viewport.bottom()).abs() < 1.0);
                    }
                    h.get_by_label("Fit").click();
                    settle(&mut h);
                    assert_eq!(h.get_by_label("Stored preview").rect(), image);
                    h.key_press(egui::Key::Escape);
                    settle(&mut h);
                    assert!(!h.state().preview.is_open());
                    assert!(h.query_by_label("Stored preview").is_none());
                }
            }
        }
        assert_eq!(std::fs::read(fixture.path()).unwrap(), before);
    }
}

#[test]
fn space_opens_the_selected_or_keyboard_focused_preview_in_grid_and_list() {
    use egui::{Key, Role};
    for mode in [ViewMode::Grid, ViewMode::List] {
        let fixture = Fixture::new();
        seed(&fixture, mode == ViewMode::List);
        let mut h = fixture.harness([1100.0, 720.0]);
        h.state_mut().view_mode = mode;
        h.state_mut().sync_read_only = true;
        settle(&mut h);
        h.get(By::new().label("Red.bmp").role(Role::Button)).click();
        settle(&mut h);
        h.key_press(Key::Space);
        settle(&mut h);
        assert!(h.query_by_label("1280 × 720 pixels").is_some());
        h.key_press(Key::Escape);
        settle(&mut h);
        assert!(!h.state().preview.is_open());
        assert_eq!(h.state().selection.primary, Some(1));

        h.get(By::new().label("Blue.bmp").role(Role::Button))
            .click();
        settle(&mut h);
        h.key_press(Key::Space);
        settle(&mut h);
        assert!(!h.state().preview.is_open());
        navigate_to(&mut h, Key::Tab, "Red.bmp", Role::Button);
        h.key_press(Key::Space);
        settle(&mut h);
        assert!(h.query_by_label("Stored preview").is_some());
        assert_eq!(h.state().selection.primary, Some(1));
    }
}

fn select_asset(h: &mut Harness<'_, App>, name: &str, modifiers: egui::Modifiers) {
    h.get(By::new().label(name).role(egui::Role::Button))
        .click_modifiers(modifiers);
    settle(h);
}

#[test]
fn space_carousel_wraps_in_browser_order_and_keeps_the_selection() {
    use egui::{Key, Modifiers};
    let fixture = Fixture::new();
    seed(&fixture, false);
    seed_preview(&fixture, 2, 960, false);
    seed_preview(&fixture, 3, 480, false);
    for (mode, toggle) in [
        (ViewMode::Grid, Modifiers::CTRL),
        (ViewMode::List, Modifiers::MAC_CMD | Modifiers::COMMAND),
    ] {
        let mut h = fixture.harness([1100.0, 720.0]);
        h.state_mut().view_mode = mode;
        settle(&mut h);
        select_asset(&mut h, "Red.bmp", Modifiers::NONE);
        select_asset(&mut h, "Green.bmp", toggle);
        select_asset(&mut h, "Blue.bmp", toggle);
        for (key, count, filename, pixels) in [
            (Key::Space, "2 of 3", "Blue.bmp", "960 × 720 pixels"),
            (Key::ArrowRight, "3 of 3", "Green.bmp", "480 × 720 pixels"),
            (Key::ArrowRight, "1 of 3", "Red.bmp", "1280 × 720 pixels"),
            (Key::ArrowLeft, "3 of 3", "Green.bmp", "480 × 720 pixels"),
        ] {
            h.key_press(key);
            settle(&mut h);
            let position = h.get_by_label(count).rect();
            let name = caption_filename(&h, filename);
            let image = h.get_by_label("Stored preview").rect();
            let close = h.get_by_label("Close").rect();
            assert!(image.bottom() < name.top() && name.bottom() < position.top());
            assert!((position.center().y - close.center().y).abs() < 1.0);
            for line in [position, name] {
                assert!((line.center().x - image.center().x).abs() < 1.0);
            }
            assert!(h.query_by_label(pixels).is_some(), "{pixels}");
        }
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
        settle(&mut h);
        assert!(h.query_by_label("3 of 3").is_some());
        h.key_press(Key::ArrowLeft);
        h.key_press(Key::ArrowLeft);
        settle(&mut h);
        assert!(h.query_by_label("1 of 3").is_some());
        h.key_press(Key::Escape);
        settle(&mut h);
        assert!(!h.state().preview.is_open());
        assert_eq!(h.state().selection.primary, Some(2));
        assert_eq!(
            h.state().selection.ordered(&h.state().assets),
            vec![1, 2, 3]
        );
    }
}

#[test]
#[cfg(unix)]
fn queued_carousel_reads_stay_bound_to_the_read_only_or_recovering_copy() {
    for recovery in [false, true] {
        let fixture = Fixture::new();
        seed(&fixture, false);
        seed_preview(&fixture, 3, 480, false);
        let mut h = fixture.harness([1100.0, 720.0]);
        if recovery {
            h.state_mut().recovery_pending = true;
            h.state_mut().recovery_phase = Some("snapshot_ready".into());
        } else {
            h.state_mut().ctx = Context::open_read_only(fixture.path()).unwrap();
        }
        settle(&mut h);
        select_asset(&mut h, "Red.bmp", egui::Modifiers::NONE);
        select_asset(&mut h, "Green.bmp", egui::Modifiers::CTRL);
        h.key_press(egui::Key::Space);
        settle(&mut h);
        assert!(h.query_by_label("480 × 720 pixels").is_some());

        let (release, receiver) = std::sync::mpsc::channel();
        h.state_mut().preview.block_load_for_test(receiver);
        h.key_press(egui::Key::ArrowRight);
        h.run_steps(4);
        assert!(h.query_by_label("1 of 2").is_some());
        let copy = fixture.dir.path().join("copy.icatalog");
        std::fs::copy(fixture.path(), &copy).unwrap();
        std::fs::rename(copy, fixture.path()).unwrap();
        release.send(()).unwrap();
        settle(&mut h);
        assert!(h.query_by_label("Preview unavailable").is_some());
        assert!(h.query_by_label("Stored preview").is_none());
    }
}

#[test]
fn space_carousel_queues_only_the_last_slide_and_discards_it_on_close() {
    use egui::{Key, Modifiers};
    let fixture = Fixture::new();
    seed(&fixture, false);
    seed_preview(&fixture, 2, 960, false);
    let mut h = fixture.harness([800.0, 600.0]);
    select_asset(&mut h, "Red.bmp", Modifiers::NONE);
    select_asset(&mut h, "Green.bmp", Modifiers::SHIFT);
    h.key_press(Key::Space);
    settle(&mut h);
    assert!(h.query_by_label("Preview unavailable").is_some());
    let (release, receiver) = std::sync::mpsc::channel();
    h.state_mut().preview.block_load_for_test(receiver);
    for count in ["1 of 3", "2 of 3"] {
        h.key_press(Key::ArrowRight);
        h.run_steps(4);
        assert!(h.query_by_label(count).is_some());
        assert!(h.query_by_label("Stored preview").is_none());
        assert!(h.state().preview.is_loading());
    }
    release.send(()).unwrap();
    settle(&mut h);
    assert!(h.query_by_label("960 × 720 pixels").is_some());
    let (release, receiver) = std::sync::mpsc::channel();
    h.state_mut().preview.block_load_for_test(receiver);
    h.key_press(Key::ArrowLeft);
    h.run_steps(4);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(!h.state().preview.is_open());
    release.send(()).unwrap();
    settle(&mut h);
    assert!(!h.state().preview.is_open());
    assert!(h.query_by_label("Stored preview").is_none());
}

#[test]
fn space_carousel_buttons_navigate_past_a_missing_preview() {
    let fixture = fixture_with_originals();
    seed(&fixture, false);
    seed_preview(&fixture, 3, 480, false);
    let mut h = fixture.harness([800.0, 600.0]);
    select_asset(&mut h, "Red.bmp", egui::Modifiers::NONE);
    select_asset(&mut h, "Green.bmp", egui::Modifiers::SHIFT);
    h.key_press(egui::Key::Space);
    settle(&mut h);
    assert!(h.query_by_label("3 of 3").is_some());
    let image = h.get_by_label("Stored preview").rect();
    let previous = h.get_by_label("Previous").rect();
    let next = h.get_by_label("Next").rect();
    for button in [previous, next] {
        assert_eq!(button.width(), button.height());
        assert!((button.center().y - image.center().y).abs() < 1.0);
        assert!(!button.intersects(image));
    }
    assert_eq!(previous.left(), h.get_by_label("Fit").rect().left());
    assert_eq!(next.right(), h.get_by_label("Close dialog").rect().right());
    h.get_by_label("Next").focus();
    settle(&mut h);
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    let wide = h.get_by_label("Stored preview").rect();
    assert!(wide.width() > image.width());
    assert!(wide.left() > previous.right() && wide.right() < next.left());
    assert!((next.center().y - wide.center().y).abs() < 1.0);
    h.key_press(egui::Key::ArrowLeft);
    settle(&mut h);
    h.get(By::new().label("Previous").role(egui::Role::Button))
        .click();
    settle(&mut h);
    let count = h.get_by_label("2 of 3").rect();
    assert!((count.center().x - image.center().x).abs() < 1.0);
    assert!(count.left() > h.get_by_label("Close").rect().right());
    assert!(h.query_by_label("Preview unavailable").is_some());
    assert!(h.query_by_label("Stored preview").is_none());
    assert_eq!(h.get_by_label("Next").rect(), next);
    h.get(By::new().label("Next").role(egui::Role::Button))
        .click();
    settle(&mut h);
    assert!(h.query_by_label("480 × 720 pixels").is_some());
    assert!(h.get_by_label("Close").rect().bottom() <= 600.0);
    h.key_press(egui::Key::ArrowLeft);
    settle(&mut h);
    let ctx = open_catalogue(&fixture.path()).unwrap();
    assert!(ctx.catalog().preview(2).unwrap().is_none());
    h.get_by_label("Generate preview").click();
    settle(&mut h);
    assert!(ctx.catalog().preview(2).unwrap().is_some());
    assert!(h.query_by_label("Stored preview").is_some());
    assert!(h.query_by_label("2 of 3").is_some());
}

#[test]
fn space_leaves_other_controls_and_modified_keys_alone() {
    use egui::{Key, Modifiers, Role};
    let fixture = Fixture::new();
    seed(&fixture, false);
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get(By::new().label("Red.bmp").role(Role::Button)).click();
    settle(&mut h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::Space);
    settle(&mut h);
    assert!(!h.state().preview.is_open());
    open_asset_menu(&mut h, "Red.bmp");
    h.key_press(Key::Space);
    settle(&mut h);
    assert!(!h.state().preview.is_open());
    h.key_press(Key::Escape);
    settle(&mut h);
    for field in [search_control::SEARCH_HELP, "Add keyword"] {
        h.get_by_label(field).click();
        settle(&mut h);
        h.key_press(Key::Space);
        settle(&mut h);
        assert!(!h.state().preview.is_open());
        assert!(h.get_by_label(field).is_focused());
    }
    h.get_by_label("List").focus();
    settle(&mut h);
    h.key_press(Key::Space);
    settle(&mut h);
    assert_eq!(h.state().view_mode, ViewMode::List);
    assert!(!h.state().preview.is_open());
}

#[test]
fn preview_double_click_read_only_and_modal_guards() {
    let fixture = Fixture::new();
    seed(&fixture, false);
    let mut h = double_click_harness(&fixture);
    h.state_mut().sync_read_only = true;
    h.run_steps(40);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    h.run_steps(2);
    h.get(
        By::new()
            .label("Red.bmp")
            .role(egui::accesskit::Role::Button),
    )
    .click();
    settle(&mut h);
    assert!(h.state().preview.is_open());
    assert!(h.query_by_label("Stored preview").is_some());
    h.state_mut().open_sync_dialog(false);
    assert!(h.state().sync_dialog.is_none());
    h.get_by_label("Close dialog").click();
    settle(&mut h);
    assert!(!h.state().preview.is_open());
    h.state_mut().sync_read_only = false;
    h.state_mut().create_collection = Some(CreateCollectionDialog::default());
    h.state_mut().open_preview(1);
    assert!(!h.state().preview.is_open());
    h.state_mut().create_collection = None;
    let (release, receiver) = std::sync::mpsc::channel();
    h.state_mut().worker = Some(worker::Worker::blocked_for_test(receiver));
    h.state_mut().open_preview(1);
    assert!(!h.state().preview.is_open());
    release.send(()).unwrap();
    settle(&mut h);
}

#[test]
fn dismissed_preview_load_blocks_sync_and_connect_until_its_reader_finishes() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    settle(&mut h);
    let (release, receiver) = std::sync::mpsc::channel();
    h.state_mut().preview = preview::Viewer::blocked_for_test(receiver);
    h.run_steps(3);
    h.get_by_label("Close").click();
    h.run_steps(3);
    assert!(!h.state().preview.is_open());
    assert!(h.state().preview.is_loading());
    for clone in [false, true] {
        h.state_mut().open_sync_dialog(clone);
        assert!(h.state().sync_dialog.is_none());
    }
    release.send(()).unwrap();
    settle(&mut h);
    for clone in [false, true] {
        h.state_mut().open_sync_dialog(clone);
        assert!(h.state().sync_dialog.is_some());
        h.state_mut().sync_dialog = None;
    }
}

#[test]
fn unavailable_and_corrupt_previews_show_errors_without_reading_originals() {
    for kind in ["absent", "uncached", "corrupt"] {
        let fixture = Fixture::new();
        if kind != "absent" {
            let hash = seed(&fixture, true);
            let path = fixture
                .dir
                .path()
                .join("previews")
                .join(format!("{hash}.jpg"));
            if kind == "corrupt" {
                std::fs::write(path, b"corrupt").unwrap();
            } else {
                std::fs::remove_file(path).unwrap();
            }
        }
        let before = std::fs::read(fixture.path()).unwrap();
        let mut h = fixture.harness([800.0, 600.0]);
        open_from_menu(&mut h);
        assert!(h.query_by_label("Preview unavailable").is_some());
        assert!(!h
            .get_by_label("Generate preview")
            .accesskit_node()
            .is_disabled());
        assert!(h.query_by_label("Stored preview").is_none());
        h.get_by_label("Close").click();
        settle(&mut h);
        assert!(!h.state().preview.is_open());
        assert_eq!(std::fs::read(fixture.path()).unwrap(), before);
    }
}

pub(super) fn visual_snapshots(results: &mut egui_kittest::SnapshotResults) {
    let snapshot = |h: &mut Harness<'_, App>, name: &str, linux_threshold| {
        let options = h
            .options()
            .clone()
            .threshold(egui_kittest::OsThreshold::new(0.6).linux(linux_threshold));
        h.snapshot_options(name, &options);
    };
    let fixture = Fixture::new();
    seed(&fixture, false);
    // Run 46077916213: one reviewed panel-edge pixel differs by 2/255
    // per channel in the light theme on Linux.
    for (theme, name, linux_threshold) in [
        (egui::Theme::Dark, "catalogue-preview", 0.6),
        (egui::Theme::Light, "catalogue-preview-light", 3.0),
    ] {
        let mut h = fixture.harness_with_display([800.0, 600.0], 1.0, theme);
        open_from_menu(&mut h);
        h.event(egui::Event::PointerGone);
        h.run();
        snapshot(&mut h, name, linux_threshold);
        results.extend(h.take_snapshot_results());
    }
    seed_preview(&fixture, 2, 960, false);
    let mut carousel = fixture.harness([800.0, 600.0]);
    select_asset(&mut carousel, "Red.bmp", egui::Modifiers::NONE);
    select_asset(&mut carousel, "Blue.bmp", egui::Modifiers::CTRL);
    carousel.key_press(egui::Key::Space);
    settle(&mut carousel);
    carousel.event(egui::Event::PointerGone);
    carousel.run();
    carousel.snapshot("catalogue-preview-carousel");
    results.extend(carousel.take_snapshot_results());

    // Run 51571037366: the reviewed Linux images differ by at most 2/255
    // per channel. Use the lowest reported thresholds with zero failures.
    let absent = Fixture::new();
    for (theme, name, linux_threshold) in [
        (egui::Theme::Dark, "catalogue-preview-unavailable", 3.0),
        (
            egui::Theme::Light,
            "catalogue-preview-unavailable-light",
            1.5,
        ),
    ] {
        let mut h = absent.harness_with_display([800.0, 600.0], 1.0, theme);
        open_from_menu(&mut h);
        h.event(egui::Event::PointerGone);
        h.run();
        snapshot(&mut h, name, linux_threshold);
        results.extend(h.take_snapshot_results());
    }

    for (theme, name, linux_threshold) in [
        (egui::Theme::Dark, "catalogue-remove-previews", 1.0),
        (egui::Theme::Light, "catalogue-remove-previews-light", 0.6),
    ] {
        let mut h = fixture.harness_with_display([800.0, 600.0], 1.0, theme);
        open_remove_all(&mut h);
        h.event(egui::Event::PointerGone);
        h.run();
        snapshot(&mut h, name, linux_threshold);
        results.extend(h.take_snapshot_results());
    }

    let remote = Fixture::new();
    make_uncached_replica(&remote);
    let mut h = remote.harness([800.0, 600.0]);
    h.state_mut().sync_url = "https://nas.example:8443".into();
    open_from_menu(&mut h);
    h.get_by_label("Security settings").click();
    settle(&mut h);
    h.event(egui::Event::PointerGone);
    h.run();
    snapshot(&mut h, "catalogue-preview-fetch", 1.0);
    results.extend(h.take_snapshot_results());
}

fn make_uncached_replica(fixture: &Fixture) -> (String, Vec<u8>) {
    let hash = seed(fixture, true);
    let cache = fixture
        .dir
        .path()
        .join("previews")
        .join(format!("{hash}.jpg"));
    let bytes = std::fs::read(&cache).unwrap();
    std::fs::remove_file(cache).unwrap();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .set_replica_base(0, b"synthetic baseline")
        .unwrap();
    (hash, bytes)
}

/// A bounded synthetic HTTP responder records every request, so an accidental
/// catalogue sync or upload fails the same tests as a malformed preview fetch.
fn preview_server(
    responses: Vec<(u16, Vec<u8>)>,
) -> (
    String,
    std::sync::mpsc::Receiver<String>,
    std::thread::JoinHandle<()>,
) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(15);
        for (status, body) in responses {
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "preview request timeout");
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) => panic!("preview accept: {error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                let len = stream.read(&mut buffer).unwrap();
                assert!(len > 0 && request.len() < 16 * 1024);
                request.extend_from_slice(&buffer[..len]);
            }
            tx.send(String::from_utf8(request).unwrap()).unwrap();
            write!(
                stream,
                "HTTP/1.1 {status} Synthetic\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    (url, rx, handle)
}

#[test]
fn explicit_preview_fetch_is_get_only_persists_cache_and_reopens_offline() {
    let fixture = Fixture::new();
    let (hash, bytes) = make_uncached_replica(&fixture);
    let before = std::fs::read(fixture.path()).unwrap();
    let (url, requests, server) = preview_server(vec![(200, bytes.clone())]);
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().sync_url = url;
    open_from_menu(&mut h);
    assert!(h.query_by_label("Generate preview").is_none());
    assert!(
        requests.try_recv().is_err(),
        "opening must never fetch automatically"
    );
    h.get_by_label("Fetch preview").click();
    settle(&mut h);
    assert!(h.query_by_label("Stored preview").is_some());
    let request = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(request.starts_with(&format!("GET /preview/{hash} HTTP/1.1\r\n")));
    server.join().unwrap();
    assert_eq!(
        std::fs::read(
            fixture
                .dir
                .path()
                .join("previews")
                .join(format!("{hash}.jpg"))
        )
        .unwrap(),
        bytes
    );
    assert_eq!(std::fs::read(fixture.path()).unwrap(), before);
    assert!(!fixture.dir.path().join("fixture.sqlite.sync.toml").exists());
    h.get_by_label("Close").click();
    settle(&mut h);
    open_from_menu(&mut h);
    assert!(h.query_by_label("Stored preview").is_some());
}

#[test]
fn preview_fetch_failure_retains_dialog_and_ephemeral_security_for_retry() {
    let fixture = Fixture::new();
    let (hash, bytes) = make_uncached_replica(&fixture);
    let before = std::fs::read(fixture.path()).unwrap();
    let (url, requests, server) = preview_server(vec![(401, b"denied".to_vec()), (200, bytes)]);
    let token_path = fixture.dir.path().join("synthetic-token.txt");
    let token = "synthetic-preview-token-0123456789abcdef0123456789";
    std::fs::write(&token_path, token).unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().sync_url = url;
    open_from_menu(&mut h);
    h.state_mut()
        .preview
        .set_fetch_files_for_test(Some(token_path), None);
    h.get_by_label("Fetch preview").click();
    settle(&mut h);
    assert!(h.query_by_label("Preview unavailable").is_some());
    assert!(!fixture
        .dir
        .path()
        .join("previews")
        .join(format!("{hash}.jpg"))
        .exists());
    assert_eq!(std::fs::read(fixture.path()).unwrap(), before);
    h.get_by_label("Fetch preview").click();
    settle(&mut h);
    assert!(h.query_by_label("Stored preview").is_some());
    for _ in 0..2 {
        let request = requests.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(request.starts_with(&format!("GET /preview/{hash} HTTP/1.1\r\n")));
        assert!(request
            .to_ascii_lowercase()
            .contains(&format!("authorization: bearer {token}")));
    }
    server.join().unwrap();
    assert!(!fixture.dir.path().join("fixture.sqlite.sync.toml").exists());
    assert!(h.state().sync_preferences.token_file.is_none());
}

#[test]
fn preview_fetch_is_disabled_in_read_only_and_recovery_states() {
    let fixture = Fixture::new();
    make_uncached_replica(&fixture);
    for state in ["required", "backup", "recovery", "check-error", "no-server"] {
        let mut h = fixture.harness([800.0, 600.0]);
        h.state_mut().sync_url = "http://127.0.0.1:1".into();
        match state {
            "required" => h.state_mut().sync_read_only = true,
            "backup" => h.state_mut().backup_return_path = Some(fixture.path()),
            "recovery" => {
                h.state_mut().recovery_pending = true;
                h.state_mut().recovery_phase = Some("snapshot_ready".into());
            }
            "check-error" => h.state_mut().sync_check_error = Some("synthetic".into()),
            _ => h.state_mut().sync_url.clear(),
        }
        open_from_menu(&mut h);
        assert!(
            h.get_by_label("Fetch preview")
                .accesskit_node()
                .is_disabled(),
            "{state}"
        );
        h.get_by_label("Fetch preview").click();
        h.run_steps(3);
        assert!(!h.state().preview.is_loading());
        assert!(h.query_by_label("Stored preview").is_none());
    }
}

#[test]
fn pending_preview_fetch_blocks_dismissal_quit_and_other_commands() {
    let fixture = Fixture::new();
    make_uncached_replica(&fixture);
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().sync_url = "http://127.0.0.1:1".into();
    select_asset(&mut h, "Red.bmp", egui::Modifiers::NONE);
    select_asset(&mut h, "Blue.bmp", egui::Modifiers::CTRL);
    h.key_press(egui::Key::Space);
    settle(&mut h);
    assert!(h.query_by_label("Fetch preview").is_none());
    h.key_press(egui::Key::ArrowLeft);
    settle(&mut h);
    assert!(h.query_by_label("Fetch preview").is_some());
    let (release, receiver) = std::sync::mpsc::channel();
    h.state_mut().preview.block_fetch_for_test(receiver);
    h.run_steps(3);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert!(h.query_by_label("1 of 2").is_some());
    assert!(h.get_by_label("Next").accesskit_node().is_disabled());
    assert!(h.get_by_label("Close").accesskit_node().is_disabled());
    assert!(h
        .get_by_label("Close dialog")
        .accesskit_node()
        .is_disabled());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().preview.is_open());
    assert!(!h.state_mut().close_allowed());
    h.state_mut()
        .run_command("edit", &edit_params(1, "rating", "5"));
    assert!(h.state().worker.is_none());
    h.state_mut().open_sync_dialog(false);
    assert!(h.state().sync_dialog.is_none());
    release.send(()).unwrap();
    settle(&mut h);
    assert!(!h.state().preview.is_fetching());
    h.get_by_label("Close").click();
    settle(&mut h);
    assert!(h.state_mut().close_allowed());
}

#[test]
fn preview_uses_session_only_security_for_the_matching_server() {
    let fixture = Fixture::new();
    make_uncached_replica(&fixture);
    let mut h = fixture.harness([800.0, 600.0]);
    let token = fixture.dir.path().join("token.txt");
    let ca = fixture.dir.path().join("ca.pem");
    h.state_mut().sync_url = "https://nas.example".into();
    h.state_mut().sync_preferences.url = "https://nas.example".into();
    h.state_mut().sync_preferences.token_file = Some(token.to_str().unwrap().into());
    h.state_mut().sync_preferences.ca_file = Some(ca.to_str().unwrap().into());
    assert!(!h.state().sync_preferences.remember_security_files);
    let source = h.state_mut().preview_fetch_source(1, "red").unwrap();
    assert_eq!(source.token_file, Some(token));
    assert_eq!(source.ca_file, Some(ca));
    h.state_mut().sync_url = "https://other.example".into();
    let source = h.state_mut().preview_fetch_source(1, "red").unwrap();
    assert!(source.token_file.is_none() && source.ca_file.is_none());
}

#[test]
fn cancelling_preview_generation_waits_for_rollback_in_browser_and_viewer() {
    for viewer in [false, true] {
        let fixture = fixture_with_originals();
        let mut h = fixture.harness([800.0, 600.0]);
        if viewer {
            open_from_menu(&mut h);
        }
        let (release, receiver) = std::sync::mpsc::channel();
        let app = h.state_mut();
        app.worker = Some(worker::Worker::blocked_for_test(receiver));
        app.scan_command = Some("previews");
        app.scan_progress = Some(icatalog_engine::ScanProgress {
            phase: icatalog_engine::ScanPhase::Processing,
            completed: 0,
            total: Some(1),
        });
        h.run_steps(3);
        assert!(h.query_by_label("Generating previews: 0 of 1").is_some());
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(h.state().scan_cancel_requested);
        assert!(h.get_by_label("Cancel").accesskit_node().is_disabled());
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!(h.state().preview.is_open(), viewer);
        assert!(!h.state_mut().close_allowed());
        assert!(!h.state().can_switch_catalogue());
        assert!(!h.state().can_manage_previews());
        release.send(()).unwrap();
        settle(&mut h);
        assert!(h
            .get_all_by_label_contains("Preview generation cancelled")
            .next()
            .is_some());
        assert!(h.state().ctx.catalog().preview_hashes().unwrap().is_empty());
        if viewer {
            assert!(h.query_by_label("Generate preview").is_some());
        } else {
            assert!(h.state().can_manage_previews());
        }
    }
}

#[test]
fn generation_never_overwrites_a_catalogued_original_in_the_preview_directory() {
    let fixture = fixture_with_originals();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog().set_preview_mode("external").unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().protect_launch = true;
    open_asset_menu(&mut h, "Red.bmp");
    h.get_by_label("Generate preview").click();
    settle(&mut h);
    let reference = ctx.catalog().preview(1).unwrap().unwrap();
    let destination = fixture
        .dir
        .path()
        .join("previews")
        .join(format!("{}.jpg", reference.hash));
    let mut other = ctx.catalog().asset(2).unwrap().unwrap();
    let original = std::fs::read(&other.path).unwrap();
    std::fs::write(&destination, &original).unwrap();
    other.path = destination.to_str().unwrap().to_owned();
    ctx.catalog().update_asset(&other).unwrap();
    open_asset_menu(&mut h, "Red.bmp");
    h.get_by_label("Generate preview").click();
    settle(&mut h);
    assert!(h
        .get_all_by_label_contains("catalogued original")
        .next()
        .is_some());
    assert_eq!(std::fs::read(destination).unwrap(), original);
    assert_eq!(ctx.catalog().preview(1).unwrap(), Some(reference));
}

#[test]
fn generation_does_not_submit_a_search_draft() {
    let fixture = fixture_with_originals();
    let mut h = fixture.harness([800.0, 600.0]);
    h.get(By::new().label("Red.bmp").role(egui::Role::Button))
        .click();
    settle(&mut h);
    h.get_by_label(search_control::SEARCH_HELP).click();
    h.get_by_label(search_control::SEARCH_HELP)
        .type_text("Blue.bmp");
    settle(&mut h);
    assert_eq!(h.state().assets.len(), 3);
    h.get_by_label("Catalogue").click();
    settle(&mut h);
    h.get_by_label(preview_generation::ALL).click();
    settle(&mut h);
    assert_eq!(h.state().search, "Blue.bmp");
    assert_eq!(h.state().assets.len(), 3);
    assert_eq!(h.state().selection.primary, Some(1));
}

#[cfg(unix)]
#[test]
fn queued_generation_does_not_migrate_a_replacement() {
    let fixture = fixture_with_originals();
    let replacement = fixture_with_originals();
    let mut h = fixture.harness([800.0, 600.0]);
    let ctx = open_catalogue(&replacement.path()).unwrap();
    ctx.catalog().connection().execute_batch(
        "DELETE FROM schema_migrations WHERE version=(SELECT max(version) FROM schema_migrations)"
    ).unwrap();
    drop(ctx);
    let before = std::fs::read(replacement.path()).unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    h.state_mut().menu_events = receiver;
    sender.send(preview_generation::MENU_ID.into()).unwrap();
    std::fs::rename(replacement.path(), fixture.path()).unwrap();
    settle(&mut h);
    assert!(h
        .get_all_by_label_contains("catalogue schema changed")
        .next()
        .is_some());
    assert_eq!(std::fs::read(fixture.path()).unwrap(), before);
}

#[test]
fn viewer_repairs_mismatched_preview_dimensions() {
    let fixture = fixture_with_originals();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    open_from_menu(&mut h);
    h.get_by_label("Generate preview").click();
    settle(&mut h);
    assert!(h.query_by_label("Stored preview").is_some());
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    let reference = ctx.catalog().preview(1).unwrap().unwrap();
    ctx.catalog()
        .connection()
        .execute("UPDATE preview SET width=width+1 WHERE asset_id=1", [])
        .unwrap();
    open_from_menu(&mut h);
    h.get_by_label("Generate preview").click();
    settle(&mut h);
    assert!(h.query_by_label("Stored preview").is_some());
    assert_eq!(ctx.catalog().preview(1).unwrap(), Some(reference));
}

fn open_remove_all(h: &mut Harness<'_, App>) {
    h.get_by_label("Catalogue").click();
    settle(h);
    h.get_by_label(preview_removal::ALL).click();
    settle(h);
    assert!(h.query_by_label("Remove Previews").is_some());
}

#[test]
fn remove_all_requires_confirmation_ignores_filters_and_allows_regeneration() {
    let fixture = fixture_with_originals();
    let mut h = fixture.harness([800.0, 600.0]);
    h.state_mut().protect_launch = true;
    h.state_mut().apply_media_protection();
    h.state_mut().generate_all_previews();
    settle(&mut h);
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let catalogue = ctx.catalog();
    assert_eq!(catalogue.preview_hashes().unwrap().len(), 3);
    let before = catalogue.stats().unwrap();
    h.get_by_label(search_control::SEARCH_HELP).click();
    h.get_by_label(search_control::SEARCH_HELP)
        .type_text("Red.bmp");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().assets.len(), 1);
    open_remove_all(&mut h);
    assert!(!h.state().can_close_catalogue());
    assert!(!h.state().can_manage_previews());
    assert!(!h.state().can_open_settings());
    assert!(!h.state().can_open_preview());
    h.state_mut().open_sync_dialog(false);
    assert!(h.state().sync_dialog.is_none());
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(h.state().preview_removal.is_none());
    assert_eq!(catalogue.generation().unwrap(), before.generation);

    open_remove_all(&mut h);
    h.get_by_label("Remove").click();
    settle(&mut h);
    assert_eq!(h.state().status, "Removed 3 previews.");
    assert_eq!(h.state().search, "Red.bmp");
    assert_eq!(h.state().assets.len(), 1);
    assert!(catalogue.preview_hashes().unwrap().is_empty());
    let after = catalogue.stats().unwrap();
    assert_eq!(before.assets, after.assets);
    assert_eq!(before.thumbnails, after.thumbnails);
    open_from_menu(&mut h);
    h.get_by_label("Generate preview").click();
    settle(&mut h);
    assert!(h.query_by_label("Stored preview").is_some());
    assert_eq!(catalogue.preview_hashes().unwrap().len(), 1);
}

#[test]
fn removal_targets_only_the_grid_or_list_selection_and_retains_external_files() {
    for (mode, multiple) in [(ViewMode::Grid, false), (ViewMode::List, true)] {
        let fixture = fixture_with_originals();
        let ctx = open_catalogue(&fixture.path()).unwrap();
        let catalogue = ctx.catalog();
        catalogue.set_preview_mode("external").unwrap();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.state_mut().view_mode = mode;
        h.state_mut().generate_all_previews();
        settle(&mut h);
        let reference = catalogue.preview(1).unwrap().unwrap();
        let path = fixture
            .dir
            .path()
            .join("previews")
            .join(format!("{}.jpg", reference.hash));
        let bytes = std::fs::read(&path).unwrap();
        h.get(By::new().label("Red.bmp").role(egui::Role::Button))
            .click();
        settle(&mut h);
        if multiple {
            h.get(By::new().label("Blue.bmp").role(egui::Role::Button))
                .click_modifiers(egui::Modifiers::CTRL);
            settle(&mut h);
        }
        open_asset_menu(&mut h, "Red.bmp");
        h.get_by_label(if multiple {
            "Remove previews…"
        } else {
            "Remove preview…"
        })
        .click();
        settle(&mut h);
        assert!(catalogue.preview(1).unwrap().is_some());
        h.get_by_label("Remove").click();
        settle(&mut h);
        assert!(catalogue.preview(1).unwrap().is_none());
        assert_eq!(catalogue.preview(2).unwrap().is_none(), multiple);
        assert!(catalogue.preview(3).unwrap().is_some());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(h.state().selection.ids.len(), if multiple { 2 } else { 1 });
    }
}

#[test]
fn removal_refuses_replaced_assets_and_previews_after_confirmation_opens() {
    for whole in [false, true] {
        let fixture = fixture_with_originals();
        seed(&fixture, false);
        let mut h = fixture.harness([800.0, 600.0]);
        let ctx = open_catalogue(&fixture.path()).unwrap();
        let catalogue = ctx.catalog();
        if whole {
            open_remove_all(&mut h);
            // Another client removes and re-creates the same preview.
            catalogue
                .connection()
                .execute("DELETE FROM preview WHERE asset_id=1", [])
                .unwrap();
        } else {
            open_asset_menu(&mut h, "Red.bmp");
            h.get_by_label("Remove preview…").click();
            settle(&mut h);
            let asset = catalogue.asset(1).unwrap().unwrap();
            catalogue.delete_asset(1).unwrap();
            catalogue
                .connection()
                .execute(
                    "INSERT INTO asset(id,uid,path,name) VALUES(1,'replacement',?1,?2)",
                    (&asset.path, &asset.name),
                )
                .unwrap();
        }
        seed(&fixture, false);
        let replacement = catalogue.preview(1).unwrap().unwrap();
        let generation = catalogue.generation().unwrap();
        h.get_by_label("Remove").click();
        settle(&mut h);
        assert!(
            h.state().status.contains(if whole {
                "catalogue changed"
            } else {
                "selected asset changed"
            }),
            "{}",
            h.state().status
        );
        assert_eq!(catalogue.generation().unwrap(), generation);
        assert_eq!(catalogue.preview(1).unwrap(), Some(replacement.clone()));
        assert!(catalogue
            .preview_bytes(&replacement.hash)
            .unwrap()
            .is_some());
    }
}

#[cfg(unix)]
#[test]
fn removal_rejects_a_copy_with_the_same_identity_and_generation_at_the_reviewed_path() {
    for whole in [false, true] {
        let fixture = fixture_with_originals();
        let copy = fixture.dir.path().join("copy.icatalog");
        std::fs::copy(fixture.path(), &copy).unwrap();
        seed(&fixture, false);
        let mut h = fixture.harness([800.0, 600.0]);
        if whole {
            open_remove_all(&mut h);
        } else {
            open_asset_menu(&mut h, "Red.bmp");
            h.get_by_label("Remove preview…").click();
            settle(&mut h);
        }
        let mut other = open_catalogue(&copy).unwrap();
        let mut params = Params::new();
        params
            .set("action", "generate")
            .set("assets", if whole { "2" } else { "1" });
        dispatch_guarded(&mut other, "previews", &params).unwrap();
        let expected = other.catalog().preview_hashes().unwrap();
        assert_ne!(expected, h.state().ctx.catalog().preview_hashes().unwrap());
        let original_row = h.state().ctx.catalog().catalogue().unwrap().unwrap();
        let mut other_row = other.catalog().catalogue().unwrap().unwrap();
        // Match the original generation even though the producer also wrote a marker.
        assert_eq!(original_row.id, other_row.id);
        if other_row.generation != original_row.generation {
            other
                .catalog()
                .connection()
                .execute(
                    "UPDATE catalogue SET generation=?1",
                    [original_row.generation],
                )
                .unwrap();
            other_row = other.catalog().catalogue().unwrap().unwrap();
        }
        assert_eq!(original_row.generation, other_row.generation);
        drop(other);
        std::fs::rename(&copy, fixture.path()).unwrap();
        h.get_by_label("Remove").click();
        settle(&mut h);
        assert!(
            h.state().status.contains("catalogue changed"),
            "{}",
            h.state().status
        );
        let after = open_catalogue(&fixture.path()).unwrap();
        assert_eq!(after.catalog().preview_hashes().unwrap(), expected);
        assert_eq!(
            after.catalog().generation().unwrap(),
            Some(original_row.generation)
        );
    }
}

#[cfg(unix)]
#[test]
fn preview_rechecks_copy() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    let copy = fixture.dir.path().join("copy.icatalog");
    std::fs::copy(fixture.path(), &copy).unwrap();
    std::fs::rename(&copy, fixture.path()).unwrap();
    seed(&fixture, false);
    assert!(h.state().ctx.catalog().preview(1).unwrap().is_none());
    open_from_menu(&mut h);
    assert!(
        h.query_by_label("Stored preview").is_none(),
        "Displayed the replacement copy's preview"
    );
}
