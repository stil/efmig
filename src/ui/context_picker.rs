//! A button that builds the project and lists the DbContexts in it.

use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread::{self, JoinHandle},
};

use eframe::egui::{Button, Context, Popup, PopupCloseBehavior, RectAlign, ScrollArea, Ui};

use crate::{actions, process::CancelToken, profile::Profile};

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
    Building(Build),
    Built(Result<Vec<String>, String>),
}

/// Cancelled when dropped.
struct Build {
    result: Receiver<Result<Vec<String>, String>>,
    cancel: CancelToken,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Build {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl ContextPicker {
    pub fn show(&mut self, ui: &mut Ui, project: Profile, value: &mut String) {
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
            .add_enabled(has_project, Button::new("…"))
            .on_hover_text("Build the project and list its DbContexts")
            .on_disabled_hover_text("Choose the .csproj file first");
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

    /// Cancels the build. The thread ends soon after.
    pub fn stop(self) -> Option<JoinHandle<()>> {
        match self.state {
            State::Building(mut build) => build.thread.take(),
            _ => None,
        }
    }

    fn build(&mut self, ctx: &Context) {
        let (tx, result) = mpsc::channel();
        let cancel = CancelToken::default();
        let thread = thread::spawn({
            let (ctx, cancel, project) = (ctx.clone(), cancel.clone(), self.project.clone());
            move || {
                // Fails only if the editor is already closed.
                let _ = tx.send(actions::list_contexts(&project, &cancel));
                ctx.request_repaint();
            }
        });
        self.state = State::Building(Build {
            result,
            cancel,
            thread: Some(thread),
        });
    }

    fn receive(&mut self) {
        let State::Building(build) = &self.state else {
            return;
        };
        match build.result.try_recv() {
            Ok(result) => self.state = State::Built(result),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.state = State::Built(Err("Listing the DbContexts failed.".into()));
            }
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
            move |ui, value: &mut String| picker.show(ui, project("a.csproj"), value),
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
        let harness = Harness::new_ui(move |ui| picker.show(ui, project(""), &mut String::new()));
        assert!(harness.get_by_label("…").accesskit_node().is_disabled());
    }

    #[test]
    fn another_project_cancels_the_build_and_forgets_the_result() {
        let (_tx, result) = mpsc::channel();
        let cancel = CancelToken::default();
        let build = Build {
            result,
            cancel: cancel.clone(),
            thread: None,
        };
        let mut picker = ContextPicker {
            project: project("a.csproj"),
            state: State::Building(build),
        };
        let mut path = "a.csproj";
        let mut show = |path: &str| {
            let picker = &mut picker;
            let _ = Harness::new_ui(|ui| picker.show(ui, project(path), &mut String::new()));
            matches!(picker.state, State::Unknown)
        };
        assert!(!show(path));
        assert!(!cancel.is_cancelled());
        path = "b.csproj";
        assert!(show(path));
        assert!(cancel.is_cancelled());
    }
}
