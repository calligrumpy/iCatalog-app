use super::*;

#[cfg(feature = "descriptions")]
fn choose_model(h: &mut Harness<'_, App>, label: &str) {
    h.state_mut().open_settings();
    settle(h);
    h.get_by_label("Descriptions").click();
    settle(h);
    h.get_by_label(label).click();
    settle(h);
    h.get_by_label("Close").click();
    settle(h);
}

#[cfg(feature = "descriptions")]
#[test]
#[ignore = "requires task model:blip, task benchmark:descriptions and release-mode CPU inference"]
fn real_description_survives_desktop_reopen_and_search() {
    verify_desktop_generation(icatalog_media::caption_model::Model::Blip);
}

#[cfg(feature = "descriptions")]
#[test]
#[ignore = "requires task model:florence2, task benchmark:descriptions and release-mode CPU inference"]
fn real_florence_description_survives_desktop_reopen_and_search() {
    verify_desktop_generation(icatalog_media::caption_model::Model::Florence2);
}

#[cfg(feature = "descriptions")]
#[test]
#[ignore = "requires task model:smolvlm, task benchmark:descriptions and release-mode CPU inference"]
fn real_smolvlm_description_survives_desktop_reopen_and_search() {
    verify_desktop_generation(icatalog_media::caption_model::Model::SmolVlm);
}

#[cfg(feature = "descriptions")]
fn verify_desktop_generation(model: icatalog_media::caption_model::Model) {
    let fixture = Fixture {
        dir: tempfile::tempdir().unwrap(),
    };
    let originals = fixture.dir.path().join("images");
    std::fs::create_dir(&originals).unwrap();
    let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/description-images/chelsea.png");
    let bytes = std::fs::read(sample).unwrap();
    assert_eq!(
        icatalog_engine::previews::hash(&bytes),
        "596aa1e7cb875eb79f437e310381d26b338a81c2da23439704a73c4651e8c4bb"
    );
    std::fs::write(originals.join("01.png"), bytes).unwrap();
    let mut ctx = open_catalogue(&fixture.path()).unwrap();
    dispatch_guarded(
        &mut ctx,
        "import",
        Params::new().set("path", originals.to_str().unwrap()),
    )
    .unwrap();
    dispatch_guarded(
        &mut ctx,
        "previews",
        Params::new().set("action", "generate"),
    )
    .unwrap();
    std::fs::remove_dir_all(originals).unwrap();
    drop(ctx);

    let mut h = fixture.harness([1100.0, 720.0]);
    use icatalog_media::caption_model::Model;
    match model {
        Model::Blip => choose_model(&mut h, "BLIP Base"),
        Model::Florence2 => choose_model(&mut h, "Florence-2 Base FT"),
        Model::SmolVlm => {}
    }
    h.get_by_label("01.png").click();
    settle(&mut h);
    let run = |h: &mut Harness<'_, App>, label: &str| {
        h.get_by_label(label).click();
        h.run_steps(3);
        let deadline = Instant::now() + Duration::from_secs(120);
        while h.state().worker.is_some() {
            assert!(Instant::now() < deadline, "{}", h.state().status);
            std::thread::sleep(Duration::from_millis(25));
            h.step();
        }
        settle(h);
    };
    run(&mut h, "Generate description");
    let generated = h.state().description.as_ref().unwrap();
    assert_eq!(generated.model, model.id());
    let description = generated.text.clone();
    assert!(description.to_lowercase().contains("cat"), "{description}");
    assert!(h.query_by_label(&description).is_some());
    assert!(h.query_by_label("Generate description").is_none());
    let generation = h.state().ctx.catalog().generation().unwrap();
    run(&mut h, "Regenerate description");
    let result = &h.state().last_scan_result.as_ref().unwrap().details;
    assert!(result.contains("Identical results: 1"), "{result}");
    assert_eq!(h.state().ctx.catalog().generation().unwrap(), generation);
    assert!(h.query_by_label(&description).is_some());
    drop(h);

    let mut reopened = fixture.harness([1100.0, 720.0]);
    let field = reopened.get_by_label(search_control::SEARCH_HELP);
    field.click();
    field.type_text(&description);
    reopened.key_press(egui::Key::Enter);
    settle(&mut reopened);
    reopened.get_by_label("01.png").click();
    settle(&mut reopened);
    assert!(reopened.query_by_label(&description).is_some());
    assert_eq!(
        reopened.state().description.as_ref().unwrap().model,
        model.id()
    );
}

fn add_description(catalog: &icatalog_catalog::Catalog, text: &str, model: &str) {
    let mut asset = catalog.asset(1).unwrap().unwrap();
    let source = icatalog_media::content_hash(b"synthetic image");
    asset.content_hash = Some(source.clone());
    catalog.update_asset(&asset).unwrap();
    let hash = "a".repeat(64);
    catalog.store_preview_blob(&hash, None).unwrap();
    catalog
        .store_preview(&icatalog_catalog::Preview {
            asset_id: asset.id,
            hash: hash.clone(),
            width: 1,
            height: 1,
            source_hash: source.clone(),
        })
        .unwrap();
    catalog
        .store_description(
            asset.id,
            &icatalog_catalog::Description {
                text: text.into(),
                model: model.into(),
                asset_uid: asset.uid,
                source_hash: source,
                preview_hash: hash,
            },
        )
        .unwrap();
}

#[test]
fn search_and_inspect_generated_text_without_originals_or_model() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let text = "A bicycle next to a tree";
    add_description(ctx.catalog(), text, "fixture");
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for scale in [1.0, 1.5, 2.0] {
            let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
            let field = h.get_by_label("Search names, paths and generated descriptions");
            field.click();
            field.type_text("BICYCLE");
            h.key_press(egui::Key::Enter);
            settle(&mut h);
            assert_eq!(h.state().assets.len(), 1);
            h.get_by_label("Red.bmp").click();
            settle(&mut h);
            assert!(h.query_by_label("Generated description").is_some());
            assert!(h
                .ctx
                .viewport_rect()
                .contains_rect(h.get_by_label(text).rect()));
        }
    }
}

#[test]
fn details_show_the_selected_images_description_before_file_information() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let text = "A bicycle next to a tree with a red kite caught in the upper branches.";
    add_description(ctx.catalog(), text, "fixture");
    for mode in ["Grid", "List"] {
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        h.get(By::new().label("Red.bmp").role(egui::Role::Button))
            .click();
        settle(&mut h);
        let caption = h.get_by_label(text).rect();
        assert!(caption.bottom() < h.get_by_label("Format: BMP  64x32").rect().top());
        assert!(h.query_by_label("Generate description").is_none());
        assert_eq!(
            h.query_by_label("Regenerate description").is_some(),
            cfg!(feature = "descriptions")
        );
        h.get(By::new().label("Blue.bmp").role(egui::Role::Button))
            .click();
        settle(&mut h);
        assert!(h.query_by_label(text).is_none());
        assert!(h.query_by_label("Regenerate description").is_none());
        assert_eq!(
            h.query_by_label("Generate description").is_some(),
            cfg!(feature = "descriptions")
        );
    }
}

#[cfg(feature = "descriptions")]
#[test]
fn details_generation_protects_drafts_and_rejects_a_replaced_asset() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get_by_label("Red.bmp").click();
    settle(&mut h);
    h.state_mut().keyword_input = "draft".into();
    h.run_steps(2);
    assert!(h
        .get_by_label("Generate description")
        .accesskit_node()
        .is_disabled());
    h.state_mut().keyword_input.clear();
    h.run_steps(2);
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog()
        .connection()
        .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
        .unwrap();
    h.get_by_label("Generate description").click();
    settle(&mut h);
    let result = h.state().last_scan_result.as_ref().unwrap();
    assert_eq!(result.title, "Description generation failed");
    assert!(result.details.contains("asset"), "{}", result.details);
    assert!(ctx.catalog().description(1).unwrap().is_none());
}

#[test]
#[cfg(feature = "descriptions")]
fn regenerate_only_replaces_the_description_shown_in_details() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    add_description(ctx.catalog(), "Saved text", icatalog_media::blip::MODEL_ID);
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get_by_label("Red.bmp").click();
    settle(&mut h);
    h.state_mut().keyword_input = "draft".into();
    h.run_steps(2);
    assert!(h
        .get_by_label("Regenerate description")
        .accesskit_node()
        .is_disabled());
    h.state_mut().keyword_input.clear();
    h.run_steps(2);
    h.get_by_label("Regenerate description").click();
    settle(&mut h);
    let result = &h.state().last_scan_result.as_ref().unwrap().details;
    assert!(result.contains("unavailable previews 1"), "{result}");
    assert!(h.query_by_label("Saved text").is_some());

    add_description(
        ctx.catalog(),
        "Other worker",
        icatalog_media::blip::MODEL_ID,
    );
    h.get_by_label("Regenerate description").click();
    settle(&mut h);
    let result = &h.state().last_scan_result.as_ref().unwrap().details;
    assert!(result.contains("description changed"), "{result}");
    assert!(h.query_by_label("Other worker").is_some());
    assert_eq!(
        ctx.catalog().description(1).unwrap().unwrap().text,
        "Other worker"
    );
}

#[test]
fn external_regeneration_refreshes_details_and_keeps_the_keyword_draft() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    add_description(ctx.catalog(), "Old description", "fixture");
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get_by_label("Red.bmp").click();
    settle(&mut h);
    assert!(h.query_by_label("Old description").is_some());
    h.state_mut().keyword_input = "draft".into();
    add_description(ctx.catalog(), "New description", "fixture");
    h.state_mut().dirty = true;
    settle(&mut h);
    assert!(h.query_by_label("Old description").is_none());
    assert!(h.query_by_label("New description").is_some());
    assert_eq!(h.state().keyword_input, "draft");
}

#[test]
fn description_model_settings_are_available_only_with_generation() {
    let fixture = Fixture::new();
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for scale in [1.0, 1.5, 2.0] {
            let mut h = fixture.harness_with_display([640.0, 480.0], scale, theme);
            h.state_mut().keyword_input = "draft".into();
            h.state_mut().open_settings();
            settle(&mut h);
            if !cfg!(feature = "descriptions") {
                assert!(h.query_by_label("Descriptions").is_none());
                return;
            }
            h.get_by_label("Descriptions").click();
            settle(&mut h);
            for label in [
                "BLIP Base",
                "Florence-2 Base FT",
                "SmolVLM-500M-Instruct",
                "Close",
            ] {
                let rect = h.get_by_label(label).rect();
                assert!(
                    h.ctx.viewport_rect().contains_rect(rect),
                    "{label}: {rect:?}"
                );
            }
            assert_eq!(h.state().description_model.id(), "smolvlm");
            h.get_by_label("Florence-2 Base FT").focus();
            h.run_steps(2);
            h.key_press(egui::Key::Space);
            settle(&mut h);
            assert_eq!(h.state().description_model.id(), "florence2");
            h.get_by_label("BLIP Base").focus();
            h.run_steps(2);
            h.key_press(egui::Key::Space);
            settle(&mut h);
            h.get_by_label("Close").click();
            settle(&mut h);
            assert_eq!(h.state().description_model.id(), "blip");
            assert_eq!(h.state().keyword_input, "draft");
            assert!(!h.state().can_describe());
            assert!(h.state().last_scan_result.is_none());
            h.state_mut().keyword_input.clear();
            h.state_mut()
                .open_selected_catalogue(fixture.path(), false, false);
            assert_eq!(h.state().description_model.id(), "blip");
        }
    }
}

#[cfg(feature = "descriptions")]
#[test]
fn generation_menu_protects_drafts_and_rejects_a_replaced_asset() {
    for mode in ["Grid", "List"] {
        let fixture = Fixture::new();
        let mut h = fixture.harness([1100.0, 720.0]);
        h.get_by_label(mode).click();
        settle(&mut h);
        open_asset_menu(&mut h, "Red.bmp");
        h.state_mut().keyword_input = "draft".into();
        h.run_steps(2);
        assert!(h
            .get_by_label(descriptions::GENERATE)
            .accesskit_node()
            .is_disabled());
        h.state_mut().keyword_input.clear();
        h.run_steps(2);
        let ctx = open_catalogue(&fixture.path()).unwrap();
        ctx.catalog()
            .connection()
            .execute("UPDATE asset SET uid='replacement' WHERE id=1", [])
            .unwrap();
        h.get_by_label(descriptions::GENERATE).click();
        settle(&mut h);
        let result = h.state().last_scan_result.as_ref().unwrap();
        assert_eq!(result.title, "Description generation failed");
        assert!(result.details.contains("asset"), "{}", result.details);
        assert!(ctx.catalog().description(1).unwrap().is_none());
    }
}

#[test]
fn description_progress_can_be_cancelled_in_a_narrow_window() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    let (release, receiver) = std::sync::mpsc::channel();
    h.state_mut().worker = Some(worker::Worker::blocked_for_test(receiver));
    h.state_mut().scan_command = Some("describe");
    h.state_mut().scan_progress = Some(icatalog_engine::ScanProgress {
        phase: icatalog_engine::ScanPhase::Processing,
        completed: 4,
        total: Some(9),
    });
    h.run_steps(3);
    assert!(h
        .query_by_label("Generating descriptions: 4 of 9")
        .is_some());
    let button = h.get_by_label("Cancel generation");
    assert!(h.ctx.viewport_rect().contains_rect(button.rect()));
    button.click();
    h.run_steps(3);
    assert!(h.state().scan_cancel_requested);
    assert!(h
        .get_by_label("Cancel generation")
        .accesskit_node()
        .is_disabled());
    release.send(()).unwrap();
    settle(&mut h);
    assert!(h.query_by_label("Cancel generation").is_none());
}

#[cfg(feature = "descriptions")]
#[test]
fn collection_menu_requires_the_collection_that_was_shown() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let catalog = ctx.catalog();
    let album = catalog.insert_collection("Album").unwrap();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get_by_label("Album").click_secondary();
    h.run_steps(3);
    catalog.delete_collection(album).unwrap();
    let replacement = catalog.insert_collection("Album").unwrap();
    assert_eq!(replacement, album);
    catalog.add_to_collection(replacement, 2).unwrap();
    h.get_by_label(descriptions::GENERATE).click();
    settle(&mut h);
    let result = h.state().last_scan_result.as_ref().unwrap();
    assert!(
        result.details.contains("Collection changed"),
        "{}",
        result.details
    );
    assert!(catalog.description(2).unwrap().is_none());
}

#[cfg(all(feature = "descriptions", unix))]
#[test]
fn whole_catalogue_generation_rejects_a_replaced_file() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([1100.0, 720.0]);
    h.get_by_label("Catalogue").click();
    h.run_steps(3);
    // A copy retains the catalogue ID, asset UIDs and generation.
    let replacement = fixture.dir.path().join("copy.icatalog");
    std::fs::copy(fixture.path(), &replacement).unwrap();
    std::fs::rename(replacement, fixture.path()).unwrap();
    h.get_by_label(descriptions::ALL).click();
    settle(&mut h);
    let result = h.state().last_scan_result.as_ref().unwrap();
    assert!(
        result.details.contains("catalogue changed"),
        "{}",
        result.details
    );
    let ctx = open_catalogue(&fixture.path()).unwrap();
    assert!(ctx.catalog().description(1).unwrap().is_none());
}

#[cfg(feature = "descriptions")]
#[test]
fn generation_actions_use_the_session_model_for_the_requested_scope() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let album = ctx.catalog().insert_collection("Album").unwrap();
    ctx.catalog().add_to_collection(album, 1).unwrap();
    add_description(
        ctx.catalog(),
        "Saved description",
        icatalog_media::smolvlm::MODEL_ID,
    );
    let mut h = fixture.harness([1100.0, 720.0]);
    choose_model(&mut h, "Florence-2 Base FT");
    h.get_by_label("Red.bmp").click();
    settle(&mut h);
    h.get_by_label("Blue.bmp").click_modifiers(egui::Modifiers {
        ctrl: true,
        ..Default::default()
    });
    settle(&mut h);
    open_asset_menu(&mut h, "Blue.bmp");
    let generate = |h: &mut Harness<'_, App>, label: &str, count: u32| {
        h.get_by_label(label).click();
        settle(h);
        let result = h.state().last_scan_result.as_ref().unwrap();
        assert!(
            result
                .details
                .contains(&format!("unavailable previews {count}")),
            "{}",
            result.details
        );
    };
    generate(&mut h, descriptions::GENERATE, 2);
    h.get_by_label("Album").click_secondary();
    h.run_steps(3);
    generate(&mut h, descriptions::GENERATE, 1);
    h.get_by_label("Catalogue").click();
    h.run_steps(3);
    generate(&mut h, descriptions::ALL, 3);
    assert_eq!(
        ctx.catalog().description(1).unwrap().unwrap().text,
        "Saved description"
    );

    // A fresh launch returns to SmolVLM and skips its current description.
    let mut fresh = fixture.harness([1100.0, 720.0]);
    fresh.get_by_label("Catalogue").click();
    fresh.run_steps(3);
    generate(&mut fresh, descriptions::ALL, 2);
}
