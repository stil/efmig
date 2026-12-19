//! The main window.

use std::{
    path::Path,
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Button, CentralPanel, ComboBox, Context, FontId, Frame, Label, Layout, OpenUrl, Panel,
    RichText, TextEdit, Ui, ViewportCommand, vec2,
};

use super::{
    drag_outside::DragOutside,
    fonts,
    log_view::LogView,
    profile_editor::{Outcome, ProfileEditor},
    script_window::ScriptWindow,
};
use crate::{
    actions::{self, Action, Event, Level, ScriptMode},
    process::CancelToken,
    profile::{Profile, ProfileStore},
};

const PROJECT_URL: &str = "https://github.com/stil/efmig";
const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
const SIDEBAR_WIDTH: f32 = 270.0;

pub struct EfmigApp {
    store: ProfileStore,
    selected: Option<usize>,
    migration_name: String,
    log: LogView,
    job: Option<Job>,
    editor: Option<ProfileEditor>,
    scripts: Vec<ScriptWindow>,
    scripts_opened: u64,
}

/// An action running on its own thread.
struct Job {
    title: String,
    started: Instant,
    events: Receiver<Event>,
    cancel: CancelToken,
    thread: JoinHandle<()>,
}

impl EfmigApp {
    pub fn new(ctx: &Context, store: ProfileStore) -> Self {
        fonts::install(ctx);
        ctx.add_plugin(DragOutside::default());
        ctx.all_styles_mut(|style| {
            style.spacing.item_spacing = vec2(8.0, 8.0);
            style.spacing.button_padding = vec2(10.0, 6.0);
            style.spacing.interact_size.y = 28.0;
            // Always visible, like the log's scroll bars in the .NET version.
            style.spacing.scroll = egui::style::ScrollStyle::solid();
        });

        let mut log = LogView::default();
        match store.load_error() {
            None => log.push(Level::Info, "Command result will appear here."),
            Some(err) => log.push(
                Level::Error,
                &format!(
                    "Could not read the profiles in {}:\n{err}\n\
                     If you save a profile now, the old file is kept with a .bak extension.",
                    store.path().display()
                ),
            ),
        }
        Self {
            store,
            selected: None,
            migration_name: String::new(),
            log,
            job: None,
            editor: None,
            scripts: Vec::new(),
            scripts_opened: 0,
        }
    }

    pub fn is_running(&self) -> bool {
        self.job.is_some()
    }

    pub fn log_text(&self) -> String {
        self.log.text()
    }

    fn start(&mut self, ctx: &Context, action: Action) {
        let Some(profile) = self.selected.map(|i| self.store.profiles()[i].clone()) else {
            return;
        };
        self.log.clear();
        let (tx, events) = mpsc::channel();
        let cancel = CancelToken::default();
        let title = action.title();
        let thread = thread::spawn({
            let (ctx, cancel) = (ctx.clone(), cancel.clone());
            move || {
                actions::execute(&action, &profile, &cancel, &|event| {
                    // Fails only if the window is already gone.
                    let _ = tx.send(event);
                    ctx.request_repaint();
                });
            }
        });
        self.job = Some(Job {
            title,
            started: Instant::now(),
            events,
            cancel,
            thread,
        });
    }

    fn receive_events(&mut self) {
        let Some(job) = &self.job else { return };
        let mut finished = false;
        loop {
            match job.events.try_recv() {
                Ok(Event::Log(level, text)) => self.log.push(level, &text),
                Ok(Event::Script(script)) => {
                    self.scripts_opened += 1;
                    self.scripts
                        .push(ScriptWindow::new(self.scripts_opened, script));
                }
                Ok(Event::Finished) | Err(mpsc::TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        if finished {
            self.job = None;
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let editing = self.editor.is_some();
        ui.horizontal(|ui| {
            let label = ui.label("Profile:");
            let profiles = self.store.profiles();
            let selected = match self.selected {
                Some(i) => profiles[i].display_name(),
                None if profiles.is_empty() => "No profiles yet",
                None => "Select a profile",
            };
            ui.add_enabled_ui(!profiles.is_empty() && !editing, |ui| {
                ComboBox::from_id_salt("profile")
                    .width(320.0)
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for (i, profile) in profiles.iter().enumerate() {
                            ui.selectable_value(
                                &mut self.selected,
                                Some(i),
                                profile.display_name(),
                            );
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
            if ui
                .add_enabled(self.selected.is_some() && !editing, Button::new("Edit"))
                .on_hover_text("Edit profile")
                .clicked()
            {
                self.editor = Some(ProfileEditor::new(
                    self.store.profiles(),
                    self.selected,
                    window_rect(ui),
                ));
            }
            if ui
                .add_enabled(!editing, Button::new("New"))
                .on_hover_text("Create new profile")
                .clicked()
            {
                self.editor = Some(ProfileEditor::new(
                    self.store.profiles(),
                    None,
                    window_rect(ui),
                ));
            }

            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(job) = &self.job {
                    let cancelling = job.cancel.is_cancelled();
                    if ui.add_enabled(!cancelling, Button::new("Cancel")).clicked() {
                        job.cancel.cancel();
                    }
                    let title = if cancelling { "Cancelling" } else { &job.title };
                    let seconds = job.started.elapsed().as_secs();
                    ui.add(Label::new(format!("{title}… {seconds}s")).truncate());
                    ui.spinner();
                }
                if let Some(i) = self.selected {
                    ui.with_layout(Layout::top_down(egui::Align::Min), |ui| {
                        summary(ui, &self.store.profiles()[i]);
                    });
                }
            });
        });
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let ready = self.selected.is_some() && self.job.is_none() && self.editor.is_none();
        let name = self.migration_name.trim().to_owned();
        let mut action = None;

        Panel::bottom("project link")
            .show_separator_line(false)
            .frame(Frame::NONE)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let icon = RichText::new(egui::special_emojis::GITHUB.to_string()).size(22.0);
                    if ui
                        .add(Button::new(icon).frame(false))
                        .on_hover_text(PROJECT_URL)
                        .clicked()
                    {
                        ui.open_url(OpenUrl::new_tab(PROJECT_URL));
                    }
                    ui.weak(VERSION);
                });
            });

        let mut button = |ui: &mut Ui, text: &str, enabled: bool, make: &dyn Fn() -> Action| {
            let size = vec2(ui.available_width(), 32.0);
            let clicked = ui
                .add_enabled_ui(enabled, |ui| {
                    ui.add_sized(size, Button::new(text)).clicked()
                })
                .inner;
            if clicked {
                action = Some(make());
            }
        };

        let label = ui.label("Create migration");
        ui.add(
            TextEdit::singleline(&mut self.migration_name)
                .hint_text("New migration name")
                .desired_width(f32::INFINITY),
        )
        .labelled_by(label.id);
        button(
            ui,
            "Create and generate script",
            ready && !name.is_empty(),
            &|| Action::Create { name: name.clone() },
        );

        ui.add_space(12.0);
        ui.label("General actions");
        button(ui, "List migrations", ready, &|| Action::List);
        button(ui, "Generate full migration script", ready, &|| {
            Action::Script(ScriptMode::Full)
        });
        button(ui, "Generate unapplied migration script", ready, &|| {
            Action::Script(ScriptMode::Unapplied)
        });
        button(ui, "Generate optimized model", ready, &|| Action::Optimize);

        ui.add_space(12.0);
        ui.label("Last migration actions");
        button(ui, "Remove from code", ready, &|| Action::RemoveLast);
        button(
            ui,
            "Recreate and generate script",
            ready && !name.is_empty(),
            &|| Action::RecreateLast { name: name.clone() },
        );
        button(ui, "Generate apply script", ready, &|| {
            Action::Script(ScriptMode::ApplyLast)
        });
        button(ui, "Generate rollback script", ready, &|| {
            Action::Script(ScriptMode::RollbackLast)
        });

        if let Some(action) = action {
            self.start(ui.ctx(), action);
        }
    }

    fn profile_editor(&mut self, ctx: &Context) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        // egui has no modal windows, so bring the editor back when the main window is clicked.
        if !ctx.embed_viewports() && ctx.input(|i| i.pointer.any_pressed()) {
            ctx.send_viewport_cmd_to(ProfileEditor::viewport_id(), ViewportCommand::Focus);
        }
        let index = editor.index;
        let saved = match editor.show(ctx) {
            None => return,
            Some(Outcome::Cancel) => Ok(self.selected),
            Some(Outcome::Save(profile)) => self.store.upsert(index, *profile).map(Some),
            Some(Outcome::Delete) => match index {
                Some(index) => self.store.remove(index).map(|()| None),
                None => Ok(self.selected),
            },
        };
        match saved {
            Ok(selected) => {
                self.selected = selected;
                self.editor = None;
            }
            Err(err) => editor.set_error(format!(
                "Could not write {}: {err}",
                self.store.path().display()
            )),
        }
    }
}

/// Two small lines, centred on the buttons next to them.
fn summary(ui: &mut Ui, profile: &Profile) {
    const MIN_WIDTH: f32 = 120.0;
    const FONT_SIZE: f32 = 11.0;
    if ui.available_width() < MIN_WIDTH {
        return;
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let line = ui.fonts_mut(|fonts| fonts.row_height(&FontId::proportional(FONT_SIZE)));
    ui.add_space((ui.spacing().interact_size.y / 2.0 - line).max(0.0));
    let home = std::env::home_dir();
    let [context, project] = summary_lines(profile, home.as_deref());
    ui.add(Label::new(RichText::new(context).size(FONT_SIZE).strong()).truncate());
    ui.add(Label::new(RichText::new(project).size(FONT_SIZE)).truncate());
}

/// The DbContext with the .NET version, and the project. The name of the project file comes before
/// its folder, because the end is cut off when there is no room.
fn summary_lines(profile: &Profile, home: Option<&Path>) -> [String; 2] {
    fn text<'a>(value: &'a Option<String>, missing: &'a str) -> &'a str {
        let value = value.as_deref().unwrap_or_default().trim();
        if value.is_empty() { missing } else { value }
    }
    let context = text(&profile.db_context_full_name, "No DbContext");
    let framework = text(&profile.runtime_version, "no .NET version");
    let path = text(&profile.db_context_csproj_path, "No .csproj file");
    let project = match (Path::new(path).file_name(), Path::new(path).parent()) {
        (Some(file), Some(dir)) if dir != Path::new("") => {
            let dir = match home.and_then(|home| dir.strip_prefix(home).ok()) {
                Some(rest) => Path::new("~").join(rest),
                None => dir.to_owned(),
            };
            format!("{} in {}", file.display(), dir.display())
        }
        _ => path.to_owned(),
    };
    [format!("{context} · {framework}"), project]
}

fn window_rect(ui: &Ui) -> Option<egui::Rect> {
    ui.input(|i| i.viewport().outer_rect)
}

impl eframe::App for EfmigApp {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.receive_events();
        if self.job.is_some() {
            // For the elapsed time.
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        Panel::top("top bar")
            .frame(Frame::side_top_panel(ui.style()).inner_margin(10.0))
            .show(ui, |ui| self.top_bar(ui));
        Panel::left("sidebar")
            .resizable(false)
            .exact_size(SIDEBAR_WIDTH)
            .frame(Frame::side_top_panel(ui.style()).inner_margin(12.0))
            .show(ui, |ui| self.sidebar(ui));
        CentralPanel::default()
            .frame(Frame::NONE)
            .show(ui, |ui| self.log.show(ui));

        let ctx = ui.ctx().clone();
        self.profile_editor(&ctx);
        self.scripts.retain_mut(|script| script.show(&ctx));
    }

    fn on_exit(&mut self) {
        // Wait for what is running to stop, so that it can delete its helper project.
        let job = self.job.take().map(|job| {
            job.cancel.cancel();
            job.thread
        });
        let editor = self.editor.take().map(ProfileEditor::stop);
        let deadline = Instant::now() + Duration::from_secs(6);
        for thread in job.into_iter().chain(editor.into_iter().flatten()) {
            while !thread.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarises_a_profile() {
        let lines = |path: &str| {
            let profile = Profile {
                db_context_full_name: Some("App.Db".into()),
                runtime_version: Some("net10.0".into()),
                db_context_csproj_path: Some(path.into()),
                ..Profile::default()
            };
            summary_lines(&profile, Some(Path::new("/home/me")))
        };
        assert_eq!(lines("/src/App/App.csproj")[0], "App.Db · net10.0");
        assert_eq!(lines("/src/App/App.csproj")[1], "App.csproj in /src/App");
        let in_home = Path::new("~").join("App");
        assert_eq!(
            lines("/home/me/App/App.csproj")[1],
            format!("App.csproj in {}", in_home.display())
        );
        assert_eq!(lines("App.csproj")[1], "App.csproj");
        assert_eq!(
            summary_lines(&Profile::default(), None),
            ["No DbContext · no .NET version", "No .csproj file"]
        );
    }
}
