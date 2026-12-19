//! Drives the real window contents without opening a window.

use std::path::Path;

use efmig::{
    profile::{Profile, ProfileStore},
    ui::EfmigApp,
};
use eframe::egui::{Event, Key, Modifiers, vec2};
use egui_kittest::{Harness, kittest::Queryable as _};

fn harness(config: &Path) -> Harness<'static, EfmigApp> {
    let store = ProfileStore::load(config.to_owned());
    Harness::builder()
        .with_size(vec2(1100.0, 720.0))
        .build_eframe(move |cc| EfmigApp::new(&cc.egui_ctx, store))
}

fn store_with(config: &Path, names: &[&str]) {
    let mut store = ProfileStore::load(config.to_owned());
    for name in names {
        let profile = Profile {
            name: Some((*name).into()),
            ..Profile::template()
        };
        store.upsert(None, profile).unwrap();
    }
}

fn names(config: &Path) -> Vec<String> {
    ProfileStore::load(config.to_owned())
        .profiles()
        .iter()
        .map(|p| p.display_name().to_owned())
        .collect()
}

fn select_profile(app: &mut Harness<'_, EfmigApp>, name: &str) {
    app.get_by_label("Profile:").click();
    app.run();
    app.get_by_label(name).click();
    app.run();
}

/// Saves what the app looks like to `$EFMIG_SCREENSHOTS`, for looking at by eye.
fn screenshot(app: &mut Harness<'_, EfmigApp>, name: &str) {
    if let Some(dir) = std::env::var_os("EFMIG_SCREENSHOTS") {
        let image = app.render().expect("rendering needs a GPU");
        image
            .save(Path::new(&dir).join(format!("{name}.png")))
            .unwrap();
    }
}

#[test]
fn creates_edits_and_deletes_a_profile() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("efmig.json");
    let mut app = harness(&config);
    app.run();
    screenshot(&mut app, "start");
    app.get_by_label(concat!("v", env!("CARGO_PKG_VERSION")));

    app.get_by_label("New").click();
    app.run();
    app.get_by_label("Save").click();
    app.run();
    app.get_by_label("Enter a profile name.");
    app.get_by_label("Cancel").click();
    app.run();

    app.get_by_label("New").click();
    app.run();

    app.get_by_label("Profile name").focus();
    app.run();
    app.get_by_label("Profile name").type_text("GameDatabase");
    app.run();
    screenshot(&mut app, "editor");
    app.get_by_label("Save").click();
    app.run();
    assert_eq!(names(&config), ["GameDatabase"]);

    app.get_by_label("Edit").click();
    app.run();
    app.get_by_label("Delete profile").click();
    app.run();
    assert_eq!(names(&config), ["GameDatabase"], "deleting asks first");
    app.get_by_label("Really delete?").click();
    app.run();
    assert_eq!(names(&config), [""; 0]);
}

#[test]
fn escape_discards_edits() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("efmig.json");
    store_with(&config, &["One"]);
    let mut app = harness(&config);
    app.run();
    app.get_by_label("New").click();
    app.run();
    app.get_by_label("Create new profile");
    app.key_press(Key::Escape);
    app.run();
    assert!(app.query_by_label("Create new profile").is_none());
    assert_eq!(names(&config), ["One"]);
}

#[test]
fn actions_need_a_profile_and_a_name() {
    use egui_kittest::kittest::NodeT as _;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("efmig.json");
    store_with(&config, &["One"]);
    let mut app = harness(&config);
    app.run();
    let disabled = |app: &Harness<'_, EfmigApp>, label: &str| {
        app.get_by_label(label).accesskit_node().is_disabled()
    };
    assert!(disabled(&app, "List migrations"));

    select_profile(&mut app, "One");
    assert!(!disabled(&app, "List migrations"));
    assert!(disabled(&app, "Recreate and generate script"));

    app.get_by_label("Create migration").focus();
    app.run();
    app.get_by_label("Create migration").type_text("AddThings");
    app.run();
    assert!(!disabled(&app, "Recreate and generate script"));
}

#[test]
fn a_run_that_cannot_start_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("efmig.json");
    store_with(&config, &["One"]);
    let mut app = harness(&config);
    app.run();
    select_profile(&mut app, "One");
    app.get_by_label("List migrations").click();
    for _ in 0..200 {
        app.step();
        if !app.state().is_running() && app.state().log_text().contains("failed") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let log = app.state().log_text();
    assert!(log.contains("DbContext full name cannot be empty"), "{log}");
}

#[test]
fn the_log_can_be_selected_and_copied() {
    use eframe::egui::{OutputCommand, pos2};
    let dir = tempfile::tempdir().unwrap();
    let mut app = harness(&dir.path().join("efmig.json"));
    app.run();
    app.drag_at(pos2(700.0, 400.0));
    app.step();
    app.drop_at(pos2(700.0, 400.0));
    app.step();
    app.key_press_modifiers(Modifiers::COMMAND, Key::A);
    app.step();
    app.event(Event::Copy);
    app.step();
    let copied = app
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|c| match c {
            OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
    assert_eq!(copied.as_deref(), Some("Command result will appear here."));
}

#[test]
fn editing_a_profile_blocks_the_main_window() {
    use egui_kittest::kittest::NodeT as _;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("efmig.json");
    store_with(&config, &["One"]);
    let mut app = harness(&config);
    app.run();
    select_profile(&mut app, "One");
    let blocked = |app: &Harness<'_, EfmigApp>| {
        ["Edit", "New", "List migrations"]
            .map(|label| app.get_by_label(label).accesskit_node().is_disabled())
    };
    assert_eq!(blocked(&app), [false; 3]);
    app.get_by_label("Edit").click();
    app.run();
    assert_eq!(blocked(&app), [true; 3]);
    app.get_by_label("Cancel").click();
    app.run();
    assert_eq!(blocked(&app), [false; 3]);
}

/// Needs the .NET SDK and a profile; run by hand with EFMIG_SCREENSHOTS and EFMIG_DEMO_CONFIG set.
#[test]
#[ignore = "needs the .NET SDK and a demo profile"]
fn screenshots_of_a_real_run() {
    let config = std::env::var_os("EFMIG_DEMO_CONFIG").expect("EFMIG_DEMO_CONFIG is not set");
    let mut app = harness(Path::new(&config));
    app.set_pixels_per_point(1.5);
    app.run();
    let name = names(Path::new(&config)).remove(0);
    select_profile(&mut app, &name);
    app.get_by_label("Generate full migration script").click();
    app.step();
    while app.state().is_running() {
        std::thread::sleep(std::time::Duration::from_millis(16));
        app.step();
    }
    app.remove_cursor();
    app.run_steps(5);
    screenshot(&mut app, "run");
}
