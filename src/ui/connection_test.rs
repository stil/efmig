//! Tries the connection that is being edited.

use std::thread::JoinHandle;

use eframe::egui::{Button, Color32, Ui};

use super::background::Background;
use crate::{actions, profile::Profile};

#[derive(Default)]
pub struct ConnectionTest {
    /// What `state` belongs to.
    profile: Profile,
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Untested,
    Running(Background<()>),
    Done(Result<(), String>),
}

impl ConnectionTest {
    /// The button, and below it how the last test went, until `profile` changes. `busy` when
    /// something else is building the project.
    pub fn show(&mut self, ui: &mut Ui, profile: Profile, busy: bool) {
        if self.profile != profile {
            self.profile = profile;
            self.state = State::Untested;
        }
        let mut finished = false;
        if let State::Running(test) = &self.state
            && let Some(result) = test.poll()
        {
            self.state = State::Done(result);
            finished = true;
        }
        self.button(ui, busy);
        match &self.state {
            State::Untested => {}
            State::Running(_) => {
                ui.weak("Building the project and connecting…");
            }
            State::Done(Ok(())) => {
                let green = if ui.visuals().dark_mode {
                    Color32::from_rgb(0x7E, 0xC6, 0x8F)
                } else {
                    Color32::from_rgb(0x11, 0x63, 0x29)
                };
                ui.colored_label(green, "Connected successfully.");
            }
            State::Done(Err(error)) => {
                let label = ui.colored_label(ui.visuals().error_fg_color, error);
                if finished {
                    label.scroll_to_me(None);
                }
            }
        }
    }

    fn button(&mut self, ui: &mut Ui, busy: bool) {
        if self.is_running() {
            if ui.button("Stop test").clicked() {
                self.state = State::Untested;
            }
            return;
        }
        let filled = |value: &Option<String>| value.as_ref().is_some_and(|v| !v.is_empty());
        let ready = filled(&self.profile.db_context_csproj_path)
            && filled(&self.profile.db_context_full_name);
        let button = ui
            .add_enabled(ready && !busy, Button::new("Test connection"))
            .on_hover_text("Build the project and connect to the database")
            .on_disabled_hover_text(if busy {
                "Wait for the list of DbContexts"
            } else {
                "Fill in the .csproj path and the DbContext name first"
            });
        if button.clicked() {
            let profile = self.profile.clone();
            self.state = State::Running(Background::start(ui, move |cancel| {
                actions::test_connection(&profile, cancel)
            }));
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, State::Running(_))
    }

    /// Cancels the test. The thread ends soon after.
    pub fn stop(self) -> Option<JoinHandle<()>> {
        match self.state {
            State::Running(test) => test.stop(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{NodeT as _, Queryable as _},
    };

    fn profile(context: &str) -> Profile {
        Profile {
            db_context_csproj_path: Some("a.csproj".into()),
            db_context_full_name: Some(context.into()),
            ..Profile::default()
        }
    }

    #[test]
    fn the_result_is_for_one_profile_only() {
        let test = ConnectionTest {
            profile: profile("App.Db"),
            state: State::Done(Err("No route to host".into())),
        };
        let mut harness = Harness::new_ui_state(
            |ui, (test, context): &mut (ConnectionTest, &str)| {
                test.show(ui, profile(context), false);
            },
            (test, "App.Db"),
        );
        harness.get_by_label("No route to host");
        harness.state_mut().1 = "";
        harness.run();
        assert!(harness.query_by_label("No route to host").is_none());
        let button = harness.get_by_label("Test connection");
        assert!(button.accesskit_node().is_disabled(), "no DbContext");
    }
}
