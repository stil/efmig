//! A button that lists the published versions of a NuGet package.

use std::{sync::Arc, thread};

use eframe::egui::{Context, Id, Popup, PopupCloseBehavior, RectAlign, ScrollArea, TextEdit, Ui};

use crate::nuget;

/// How many major versions get a button. More would not fit on one line.
const MAJORS: usize = 4;
const LIST_HEIGHT: f32 = 260.0;

/// Kept in egui's memory, so that every editor opened until the app quits can use it.
#[derive(Clone)]
enum Versions {
    Loading,
    Loaded(Arc<[String]>),
    Failed(String),
}

pub struct VersionPicker {
    package: &'static str,
    filter: String,
    prerelease: bool,
}

impl VersionPicker {
    pub fn new(package: &'static str) -> Self {
        Self {
            package,
            filter: String::new(),
            prerelease: false,
        }
    }

    pub fn package(&self) -> &'static str {
        self.package
    }

    pub fn show(&mut self, ui: &mut Ui, value: &mut String) {
        let button = ui.button("…").on_hover_text("Choose a published version");
        if button.clicked() && !matches!(self.load(ui), Some(Versions::Loaded(_))) {
            self.fetch(ui);
        }
        Popup::from_toggle_button_response(&button)
            .align(RectAlign::BOTTOM_END)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(240.0);
                match self.load(ui) {
                    Some(Versions::Loaded(versions)) => self.list(ui, &versions, value),
                    Some(Versions::Failed(error)) => {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                        if ui.button("Retry").clicked() {
                            self.fetch(ui);
                        }
                    }
                    Some(Versions::Loading) | None => {
                        ui.weak("Loading…");
                    }
                }
            });
    }

    fn list(&mut self, ui: &mut Ui, versions: &[String], value: &mut String) {
        ui.horizontal(|ui| {
            for (major, latest) in nuget::latest_per_major(versions).into_iter().take(MAJORS) {
                let button = ui.button(format!("{major}.x"));
                if button.on_hover_text(format!("Use {latest}")).clicked() {
                    latest.clone_into(value);
                    ui.close();
                }
            }
        });
        ui.add(
            TextEdit::singleline(&mut self.filter)
                .desired_width(f32::INFINITY)
                .hint_text("Filter, for example 8."),
        );
        ui.checkbox(&mut self.prerelease, "Include prerelease");
        ui.separator();
        ScrollArea::vertical()
            .max_height(LIST_HEIGHT)
            // Otherwise the popup stays as small as it was while loading.
            .min_scrolled_height(LIST_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let mut shown = versions
                    .iter()
                    .filter(|v| self.prerelease || !nuget::is_prerelease(v))
                    .filter(|v| v.starts_with(self.filter.trim()))
                    .peekable();
                if shown.peek().is_none() {
                    ui.weak("No matching versions");
                }
                for version in shown {
                    if ui
                        .selectable_label(value.trim() == version, version)
                        .clicked()
                    {
                        value.clone_from(version);
                        ui.close();
                    }
                }
            });
    }

    fn id(&self) -> Id {
        Id::unique(("versions", self.package))
    }

    fn load(&self, ctx: &Context) -> Option<Versions> {
        ctx.data(|data| data.get_temp(self.id()))
    }

    fn fetch(&self, ctx: &Context) {
        if matches!(self.load(ctx), Some(Versions::Loading)) {
            return;
        }
        let (id, package, ctx) = (self.id(), self.package, ctx.clone());
        ctx.data_mut(|data| data.insert_temp(id, Versions::Loading));
        thread::spawn(move || {
            let versions = match nuget::versions(package) {
                Ok(versions) => Versions::Loaded(versions.into()),
                Err(error) => Versions::Failed(error),
            };
            ctx.data_mut(|data| data.insert_temp(id, versions));
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable as _};

    #[test]
    fn filters_and_picks_a_version() {
        let mut picker = VersionPicker::new("test");
        let id = picker.id();
        let mut harness = Harness::new_ui_state(
            move |ui, value: &mut String| picker.show(ui, value),
            "9.0.1".to_owned(),
        );
        let versions = ["10.0.1", "10.0.0-rc.1", "9.0.1"].map(str::to_owned);
        harness
            .ctx
            .data_mut(|data| data.insert_temp(id, Versions::Loaded(versions.into())));

        harness.get_by_label("…").click();
        harness.run();
        harness.get_by_label("9.0.1");
        assert!(harness.query_by_label("10.0.0-rc.1").is_none());
        harness.get_by_label("Include prerelease").click();
        harness.run();
        harness
            .get_by_role(eframe::egui::accesskit::Role::TextInput)
            .focus();
        harness.run();
        harness
            .get_by_role(eframe::egui::accesskit::Role::TextInput)
            .type_text("10.");
        harness.run();
        assert!(harness.query_by_label("9.0.1").is_none());
        harness.get_by_label("10.0.0-rc.1").click();
        harness.run();
        assert_eq!(harness.state(), "10.0.0-rc.1");
        assert!(harness.query_by_label("10.0.1").is_none(), "closes");
    }

    #[test]
    fn a_major_version_button_picks_its_latest() {
        let mut picker = VersionPicker::new("majors");
        let id = picker.id();
        let mut harness = Harness::new_ui_state(
            move |ui, value: &mut String| picker.show(ui, value),
            "9.0.1".to_owned(),
        );
        let versions = ["11.0.0-rc.1", "10.0.2", "10.0.1", "9.0.1"].map(str::to_owned);
        harness
            .ctx
            .data_mut(|data| data.insert_temp(id, Versions::Loaded(versions.into())));
        harness.get_by_label("…").click();
        harness.run();
        assert!(
            harness.query_by_label("11.x").is_none(),
            "no stable version"
        );
        harness.get_by_label("10.x").click();
        harness.run();
        assert_eq!(harness.state(), "10.0.2");
        assert!(harness.query_by_label("10.x").is_none(), "closes");
    }
}
