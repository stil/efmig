//! A button that builds the project and lists the DbContexts in it.

use std::thread::JoinHandle;

use eframe::egui::{Button, Context, Popup, PopupCloseBehavior, RectAlign, ScrollArea, Ui};

use super::background::Background;
use crate::{actions, profile::Profile};

const WIDTH: f32 = 380.0;
const LIST_HEIGHT: f32 = 260.0;

#[derive(Default)]
pub struct ContextPicker {
    /// What `state` belongs to.
    project: Profile,
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Unknown,
    Building(Background<Vec<String>>),
    Built(Result<Vec<String>, String>),
}

impl ContextPicker {
    /// `busy` when something else is building the project.
    pub fn show(&mut self, ui: &mut Ui, project: Profile, busy: bool, value: &mut String) {
        if self.project != project {
            self.project = project;
            self.state = State::Unknown;
        }
        self.receive();

        let has_project = self
            .project
            .db_context_csproj_path
            .as_ref()
            .is_some_and(|path| !path.is_empty());
        let button = ui
            .add_enabled(has_project && !busy, Button::new("…"))
            .on_hover_text("Build the project and list its DbContexts")
            .on_disabled_hover_text(if busy {
                "Wait for the connection test"
            } else {
                "Choose the .csproj file first"
            });
        if button.clicked() && matches!(self.state, State::Unknown) {
            self.build(ui);
        }
        Popup::from_toggle_button_response(&button)
            .align(RectAlign::BOTTOM_END)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(WIDTH);
                let (again, hint) = match &self.state {
                    State::Unknown | State::Building(_) => {
                        ui.weak("Building the project…");
                        return;
                    }
                    State::Built(Ok(contexts)) => {
                        list(ui, contexts, value);
                        ("Refresh", "Build again after changing the code")
                    }
                    State::Built(Err(error)) => {
                        scroll(ui, |ui| {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        });
                        ("Retry", "Build again")
                    }
                };
                ui.separator();
                if ui.button(again).on_hover_text(hint).clicked() {
                    self.build(ui);
                }
            });
    }

    pub fn is_building(&self) -> bool {
        matches!(self.state, State::Building(_))
    }

    /// Cancels the build. The thread ends soon after.
    pub fn stop(self) -> Option<JoinHandle<()>> {
        match self.state {
            State::Building(build) => build.stop(),
            _ => None,
        }
    }

    fn build(&mut self, ctx: &Context) {
        let project = self.project.clone();
        self.state = State::Building(Background::start(ctx, move |cancel| {
            actions::list_contexts(&project, cancel)
        }));
    }

    fn receive(&mut self) {
        if let State::Building(build) = &self.state
            && let Some(result) = build.poll()
        {
            self.state = State::Built(result);
        }
    }
}

fn list(ui: &mut Ui, contexts: &[String], value: &mut String) {
    if contexts.is_empty() {
        ui.weak("There are no DbContexts in this project.");
    }
    scroll(ui, |ui| {
        for context in contexts {
            if ui
                .selectable_label(value.trim() == context, context)
                .clicked()
            {
                value.clone_from(context);
                ui.close();
            }
        }
    });
}

fn scroll(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical()
        .max_height(LIST_HEIGHT)
        // Otherwise the popup stays as small as it was while building.
        .min_scrolled_height(LIST_HEIGHT)
        .auto_shrink([false, true])
        .show(ui, content);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{NodeT as _, Queryable as _},
    };

    fn project(path: &str) -> Profile {
        Profile {
            db_context_csproj_path: Some(path.into()),
            ..Profile::default()
        }
    }

    #[test]
    fn picks_a_context() {
        let mut picker = ContextPicker {
            project: project("a.csproj"),
            state: State::Built(Ok(vec!["App.One".into(), "App.Two".into()])),
        };
        let mut harness = Harness::new_ui_state(
            move |ui, value: &mut String| picker.show(ui, project("a.csproj"), false, value),
            String::new(),
        );
        harness.get_by_label("…").click();
        harness.run();
        harness.get_by_label("App.Two").click();
        harness.run();
        assert_eq!(harness.state(), "App.Two");
        assert!(harness.query_by_label("App.One").is_none(), "closes");
    }

    #[test]
    fn needs_a_project() {
        let mut picker = ContextPicker::default();
        let harness =
            Harness::new_ui(move |ui| picker.show(ui, project(""), false, &mut String::new()));
        assert!(harness.get_by_label("…").accesskit_node().is_disabled());
    }

    #[test]
    fn another_project_cancels_the_build_and_forgets_the_result() {
        let (tx, cancelled) = std::sync::mpsc::channel();
        let build = Background::start(&Context::default(), move |cancel| {
            while !cancel.is_cancelled() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            tx.send(()).unwrap();
            Ok(Vec::new())
        });
        let mut picker = ContextPicker {
            project: project("a.csproj"),
            state: State::Building(build),
        };
        let mut path = "a.csproj";
        let mut show = |path: &str| {
            let picker = &mut picker;
            let _ = Harness::new_ui(|ui| picker.show(ui, project(path), false, &mut String::new()));
            matches!(picker.state, State::Unknown)
        };
        assert!(!show(path));
        assert!(cancelled.try_recv().is_err());
        path = "b.csproj";
        assert!(show(path));
        let wait = std::time::Duration::from_secs(5);
        assert!(cancelled.recv_timeout(wait).is_ok());
    }
}
