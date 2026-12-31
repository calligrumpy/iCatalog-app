use super::*;
use craft_dialogs::Answer;

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).click();
    settle(h);
}

fn open(h: &mut Harness<'_, App>) {
    click(h, "File");
    click(h, contact_sheet::LABEL);
    assert!(!h.state().can_close_catalogue());
    assert!(!h.state().can_open_settings());
}

fn choose(h: &mut Harness<'_, App>, label: &str, value: &str) {
    h.get(By::new().label(label).role(egui::Role::ComboBox))
        .click();
    settle(h);
    click(h, value);
}

fn save(h: &mut Harness<'_, App>, answer: Answer) {
    let ctx = h.ctx.clone();
    h.state_mut().pickers.override_answer(&ctx, answer);
    click(h, "Save PDF…");
    assert!(!h.state().pickers.pending());
}

#[test]
fn contact_sheet_exports_applied_results_with_custom_layout_and_retries_without_overwrite() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let cat = ctx.catalog();
    let id = cat.insert_collection("Print").unwrap();
    cat.add_to_collection(id, 1).unwrap();
    cat.add_to_collection(id, 2).unwrap();
    cat.add_to_collection(id, 3).unwrap();
    cat.connection()
        .execute_batch(
            "INSERT INTO asset(id,uid,path,name,folder_id)
         VALUES(4,'white','/synthetic/Photos/White.bmp','White.bmp',1);",
        )
        .unwrap();
    let before = cat.generation().unwrap();
    let mut h = fixture.harness_with_display([800.0, 600.0], 1.5, egui::Theme::Light);
    click(&mut h, "Print");
    h.get_by_label("Search name or path").click();
    h.get_by_label("Search name or path").type_text("Photos");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    h.get(By::new().label("Red.bmp").role(egui::Role::Button))
        .click();
    settle(&mut h);
    h.state_mut().search = "unsubmitted".into();
    h.state_mut().keyword_input = "unfinished keyword".into();
    h.state_mut().sync_read_only = true;
    open(&mut h);
    assert!(h
        .query_by_label("2 results  ·  20 per page  ·  1 page")
        .is_some());
    choose(&mut h, "Paper size", "Letter");
    choose(&mut h, "Orientation", "Landscape");
    choose(&mut h, "Columns", "1");
    choose(&mut h, "Rows", "1");
    let summary = "2 results  ·  1 per page  ·  2 pages";
    assert!(h.query_by_label(summary).is_some());
    save(&mut h, Answer::Cancelled);
    assert!(h.query_by_label(summary).is_some());
    let occupied = fixture.dir.path().join("old.pdf");
    std::fs::write(&occupied, b"keep").unwrap();
    save(&mut h, Answer::Paths(vec![occupied.clone()]));
    assert_eq!(std::fs::read(&occupied).unwrap(), b"keep");
    assert!(h
        .get_all_by_label_contains("already exists")
        .next()
        .is_some());
    assert!(h.query_by_label(summary).is_some());

    let destination = fixture.dir.path().join("proof");
    save(&mut h, Answer::Paths(vec![destination.clone()]));
    assert!(h.state().contact_sheet.is_none(), "{}", h.state().status);
    assert!(
        h.state().status.contains("2 assets on 2 pages"),
        "{}",
        h.state().status
    );
    let pdf = std::fs::read(destination.with_extension("pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(String::from_utf8_lossy(&pdf).contains("792 612"));
    assert_eq!(h.state().selection.primary, Some(1));
    assert_eq!(h.state().keyword_input, "unfinished keyword");
    assert_eq!(h.state().search, "unsubmitted");
    assert_eq!(cat.generation().unwrap(), before);
}

#[test]
fn contact_sheet_includes_every_page_of_the_applied_search() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    ctx.catalog().connection().execute_batch(
        "WITH RECURSIVE n(x) AS (VALUES(4) UNION ALL SELECT x+1 FROM n WHERE x<516)
         INSERT INTO asset(id,uid,path,name,folder_id) SELECT x,'generated-'||x,'/synthetic/'||x,'Generated '||x,1 FROM n;"
    ).unwrap();
    let mut h = fixture.harness([900.0, 650.0]);
    h.get_by_label("Search name or path").click();
    h.get_by_label("Search name or path").type_text("Generated");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    click(&mut h, "Next page");
    assert_eq!(h.state().assets.len(), 1);
    open(&mut h);
    assert!(h
        .query_by_label("513 results  ·  20 per page  ·  26 pages")
        .is_some());
    let output = fixture.dir.path().join("all.pdf");
    save(&mut h, Answer::Paths(vec![output.clone()]));
    assert!(output.exists(), "{}", h.state().status);
    assert!(
        h.state().status.contains("513 assets on 26 pages"),
        "{}",
        h.state().status
    );
    assert_eq!(h.state().asset_page, 1);
}

#[test]
fn contact_sheet_rejects_collection_reuse_after_setup() {
    let fixture = Fixture::new();
    let ctx = open_catalogue(&fixture.path()).unwrap();
    let cat = ctx.catalog();
    let id = cat.insert_collection("Print").unwrap();
    cat.add_to_collection(id, 1).unwrap();
    let mut h = fixture.harness([800.0, 600.0]);
    click(&mut h, "Print");
    open(&mut h);
    cat.delete_collection(id).unwrap();
    let new = cat.insert_collection("Replacement").unwrap();
    assert_eq!(new, id);
    cat.add_to_collection(new, 2).unwrap();
    let before = cat.generation().unwrap();
    let output = fixture.dir.path().join("changed.pdf");
    save(&mut h, Answer::Paths(vec![output.clone()]));
    assert!(!output.exists());
    assert!(h
        .get_all_by_label_contains("Catalogue changed")
        .next()
        .is_some());
    assert_eq!(cat.generation().unwrap(), before);
    click(&mut h, "Close dialog");
    assert!(h.state().contact_sheet.is_none());
}

#[cfg(unix)]
#[test]
fn native_contact_sheet_rejects_non_utf8_output_and_catalogue_copy_after_setup() {
    use std::os::unix::ffi::OsStrExt;
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    let (sender, receiver) = std::sync::mpsc::channel();
    h.state_mut().menu_events = receiver;
    sender.send(contact_sheet::MENU_ID.into()).unwrap();
    settle(&mut h);
    let invalid = fixture
        .dir
        .path()
        .join(std::ffi::OsStr::from_bytes(b"bad-\xff.pdf"));
    save(&mut h, Answer::Paths(vec![invalid.clone()]));
    assert!(h.get_all_by_label_contains("non-UTF-8").next().is_some());
    assert!(!invalid.exists());
    assert!(!fixture.dir.path().join("bad-�.pdf").exists());

    let copy = fixture.dir.path().join("copy.icatalog");
    std::fs::copy(fixture.path(), &copy).unwrap();
    std::fs::rename(&copy, fixture.path()).unwrap();
    let output = fixture.dir.path().join("replacement.pdf");
    save(&mut h, Answer::Paths(vec![output.clone()]));
    assert!(!output.exists());
    assert!(h
        .get_all_by_label_contains("catalogue changed at this path")
        .next()
        .is_some());
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(h.state().contact_sheet.is_none());
}

#[test]
fn contact_sheet_guard_and_layout_work_at_desktop_scales() {
    let fixture = Fixture::new();
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for scale in [1.0, 1.5, 2.0] {
            let mut h = fixture.harness_with_display([800.0, 600.0], scale, theme);
            open(&mut h);
            let save = h.get_by_label("Save PDF…").rect();
            assert!(h.ctx.content_rect().contains_rect(save));
            assert!(save.top() > h.get_by_label("Rows").rect().bottom());
            click(&mut h, "Cancel");
            h.get_by_label("Search name or path").click();
            h.get_by_label("Search name or path").type_text("absent");
            h.key_press(egui::Key::Enter);
            settle(&mut h);
            click(&mut h, "File");
            assert!(h
                .get_by_label(contact_sheet::LABEL)
                .accesskit_node()
                .is_disabled());
        }
    }
}

#[test]
fn contact_sheet_cancels_a_pending_export_before_releasing_the_browser() {
    let fixture = Fixture::new();
    let mut h = fixture.harness([800.0, 600.0]);
    open(&mut h);
    let (send, receive) = std::sync::mpsc::channel();
    let mut worker = worker::Worker::blocked_for_test(receive);
    worker.exporting_contact_sheet = true;
    h.state_mut().worker = Some(worker);
    h.state_mut().scan_progress = Some(icatalog_engine::ScanProgress {
        phase: icatalog_engine::ScanPhase::Processing,
        completed: 1,
        total: Some(3),
    });
    h.run_steps(5);
    assert!(h.query_by_label("Exporting 1 of 3").is_some());
    assert!(h
        .get_by_label("Close dialog")
        .accesskit_node()
        .is_disabled());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    h.get_by_label("Cancel export").click();
    h.run_steps(3);
    assert!(h
        .get_by_label("Cancel export")
        .accesskit_node()
        .is_disabled());
    assert!(!h.state().can_close_catalogue());
    send.send(()).unwrap();
    settle(&mut h);
    assert!(h.state().contact_sheet.is_none());
    assert!(h.state().can_close_catalogue());
    assert!(h.state().status.contains("cancelled"));
    assert!(h.state().last_scan_result.is_none());
}
