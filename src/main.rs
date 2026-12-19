// Hide the console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use efmig::{profile::ProfileStore, ui::EfmigApp};
use eframe::egui;

fn main() {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("the bundled icon is a valid PNG");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("efmig")
            .with_app_id("efmig")
            .with_icon(Arc::new(icon))
            .with_inner_size([1100.0, 800.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };
    let store = ProfileStore::load(ProfileStore::default_path());
    let result = eframe::run_native(
        "efmig",
        options,
        Box::new(|cc| Ok(Box::new(EfmigApp::new(&cc.egui_ctx, store)))),
    );
    if let Err(err) = result {
        // There may be no console to print to.
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("efmig could not start")
            .set_description(err.to_string())
            .show();
        std::process::exit(1);
    }
}
