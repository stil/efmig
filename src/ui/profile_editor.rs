//! The form for creating and editing profiles.

use std::{path::Path, thread::JoinHandle};

use eframe::egui::{
    self, Button, CentralPanel, Color32, ComboBox, Frame, Id, Key, Panel, Popup, Pos2, Rect,
    RichText, ScrollArea, TextBuffer, TextEdit, Ui, Vec2, ViewportBuilder, ViewportId, pos2,
};

use super::{
    connection_test::ConnectionTest, context_picker::ContextPicker, highlight,
    version_picker::VersionPicker,
};
use crate::{
    codegen::{Connection, Provider},
    profile::Profile,
};

const DOTNET_EF: &str = "dotnet-ef";
const EF_DESIGN: &str = "Microsoft.EntityFrameworkCore.Design";

/// Fits the whole form.
const SIZE: Vec2 = Vec2::new(660.0, 746.0);
const LABEL_WIDTH: f32 = 230.0;
const DANGER: Color32 = Color32::from_rgb(0xBD, 0x27, 0x1E);

pub enum Outcome {
    Save(Box<Profile>),
    Delete,
    Cancel,
}

pub struct ProfileEditor {
    /// Position of the profile being edited, or `None` for a new one.
    pub index: Option<usize>,
    /// Where the window opens. The system decides when this is not known.
    position: Option<Pos2>,
    other_names: Vec<String>,
    original: Profile,

    name: String,
    dotnet_ef_version: String,
    dotnet_ef_picker: VersionPicker,
    ef_core_design_version: String,
    ef_core_design_picker: VersionPicker,
    runtime_version: String,
    migrations_dir: String,
    csproj_path: String,
    context_name: String,
    context_picker: ContextPicker,
    connection_test: ConnectionTest,
    config_code: String,

    use_visual_builder: bool,
    provider: Provider,
    use_connection_string: bool,
    connection_string: String,
    server: String,
    port: String,
    database: String,
    username: String,
    password: String,

    error: Option<String>,
    confirm_delete: bool,
}

impl ProfileEditor {
    pub fn new(profiles: &[Profile], index: Option<usize>, parent: Option<Rect>) -> Self {
        let profile = index.map_or_else(Profile::template, |i| profiles[i].clone());
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        Self {
            index,
            position: parent
                .map(|parent| pos2(parent.center().x - SIZE.x / 2.0, parent.top() + 24.0)),
            other_names: profiles
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != index)
                .map(|(_, p)| p.display_name().to_owned())
                .collect(),
            name: text(&profile.name),
            dotnet_ef_version: text(&profile.dotnet_ef_version),
            dotnet_ef_picker: VersionPicker::new(DOTNET_EF),
            ef_core_design_version: text(&profile.ef_core_design_version),
            ef_core_design_picker: VersionPicker::new(EF_DESIGN),
            runtime_version: text(&profile.runtime_version),
            migrations_dir: text(&profile.migrations_dir),
            csproj_path: text(&profile.db_context_csproj_path),
            context_name: text(&profile.db_context_full_name),
            context_picker: ContextPicker::default(),
            connection_test: ConnectionTest::default(),
            config_code: text(&profile.db_context_config_code),
            use_visual_builder: profile.use_visual_builder,
            provider: profile
                .database_provider
                .as_deref()
                .and_then(Provider::from_id)
                .unwrap_or(Provider::PostgreSql),
            use_connection_string: profile.use_connection_string_directly,
            connection_string: text(&profile.connection_string),
            server: text(&profile.server),
            port: profile
                .port
                .map(|port| port.to_string())
                .unwrap_or_default(),
            database: text(&profile.database),
            username: text(&profile.username),
            password: text(&profile.password),
            error: None,
            confirm_delete: false,
            original: profile,
        }
    }

    pub fn set_error(&mut self, error: String) {
        self.error = Some(error);
    }

    /// The window the editor is shown in.
    pub fn viewport_id() -> ViewportId {
        ViewportId::from_hash_of("profile editor")
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        let title = match self.index {
            Some(_) => "Edit profile",
            None => "Create new profile",
        };
        let mut builder = ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(SIZE)
            .with_min_inner_size([520.0, 320.0])
            .with_minimize_button(false);
        if let Some(position) = self.position {
            builder = builder.with_position(position);
        }
        ctx.show_viewport_immediate(Self::viewport_id(), builder, |ui, _class| {
            // Checked first, because Escape also closes an open dropdown.
            let popup_open = Popup::is_any_open(ui.ctx());
            let mut outcome = None;
            Panel::bottom("editor buttons")
                .frame(Frame::side_top_panel(ui.style()).inner_margin(12.0))
                .show(ui, |ui| outcome = self.buttons(ui));
            CentralPanel::default()
                .frame(Frame::central_panel(ui.style()).inner_margin(12.0))
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .auto_shrink(false)
                        .show(ui, |ui| self.form(ui));
                });
            let closed = ui.input(|i| {
                i.viewport().close_requested() || (!popup_open && i.key_pressed(Key::Escape))
            });
            outcome.or(closed.then_some(Outcome::Cancel))
        })
    }

    fn form(&mut self, ui: &mut Ui) {
        text_row(ui, "Profile name", &mut self.name, "MyConnection1");
        version_row(
            ui,
            "dotnet-ef version",
            &mut self.dotnet_ef_picker,
            &mut self.dotnet_ef_version,
        );
        version_row(
            ui,
            "EntityFrameworkCore.Design version",
            &mut self.ef_core_design_picker,
            &mut self.ef_core_design_version,
        );
        if majors_differ(&self.dotnet_ef_version, &self.ef_core_design_version) {
            row(ui, "", |ui, _| {
                ui.weak("These two have different major versions.");
            });
        }
        text_row(
            ui,
            "Target framework version",
            &mut self.runtime_version,
            "net10.0",
        );
        text_row(
            ui,
            "Migrations directory",
            &mut self.migrations_dir,
            "Migrations",
        );

        row(ui, "DbContext .csproj path", |ui, label| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("…")
                    .on_hover_text("Browse for the .csproj file")
                    .clicked()
                    && let Some(path) = self.pick_csproj()
                {
                    self.csproj_path = path;
                }
                ui.add(
                    TextEdit::singleline(&mut self.csproj_path)
                        .desired_width(f32::INFINITY)
                        .hint_text("/path/to/MyApp.csproj"),
                )
                .labelled_by(label);
            });
        });
        row(ui, "DbContext fully qualified name", |ui, label| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let project = self.project();
                self.context_picker.show(
                    ui,
                    project,
                    self.connection_test.is_running(),
                    &mut self.context_name,
                );
                text_field(ui, label, &mut self.context_name, "MyApp.MyDbContext");
            });
        });

        row(ui, "Configuration mode", |ui, _| {
            ui.radio_value(&mut self.use_visual_builder, true, "Visual Builder");
            ui.radio_value(&mut self.use_visual_builder, false, "Custom Code");
        });
        if self.use_visual_builder {
            self.visual_builder(ui);
        } else {
            let label = ui.label("DbContext configuration code");
            let mut layouter = |ui: &Ui, code: &dyn TextBuffer, wrap_width: f32| {
                let job = highlight::csharp(ui, code.as_str(), wrap_width);
                ui.fonts_mut(|fonts| fonts.layout_job(job))
            };
            ui.add(
                TextEdit::multiline(&mut self.config_code)
                    .code_editor()
                    .layouter(&mut layouter)
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(label.id);
        }
        row(ui, "", |ui, _| {
            ui.vertical(|ui| {
                let connection = self.connection();
                let busy = self.context_picker.is_building();
                self.connection_test.show(ui, connection, busy);
            });
        });
        if self.use_visual_builder {
            self.code_preview(ui);
        }
    }

    fn visual_builder(&mut self, ui: &mut Ui) {
        row(ui, "Database provider", |ui, label| {
            ComboBox::from_id_salt("provider")
                .selected_text(self.provider.id())
                .show_ui(ui, |ui| {
                    for provider in Provider::ALL {
                        ui.selectable_value(&mut self.provider, provider, provider.id());
                    }
                })
                .response
                .labelled_by(label);
        });
        row(ui, "", |ui, _| {
            ui.checkbox(
                &mut self.use_connection_string,
                "Use connection string directly",
            );
        });
        if self.use_connection_string {
            text_row(
                ui,
                "Connection string",
                &mut self.connection_string,
                "Server=localhost;Database=mydb;...",
            );
        } else if self.provider == Provider::Sqlite {
            text_row(ui, "Database file", &mut self.database, "/path/to/app.db");
        } else {
            text_row(ui, "Server/Host", &mut self.server, "localhost");
            text_row(ui, "Port", &mut self.port, "Leave empty for default");
            text_row(ui, "Database", &mut self.database, "");
            text_row(ui, "Username", &mut self.username, "");
            text_row(ui, "Password", &mut self.password, "");
        }
    }

    fn code_preview(&self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.strong("Generated code preview");
        Frame::group(ui.style())
            .fill(ui.visuals().extreme_bg_color)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let code = self.generated_code();
                ui.label(highlight::csharp(ui, &code, ui.available_width()));
            });
    }

    fn buttons(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let mut outcome = None;
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.horizontal(|ui| {
            if self.index.is_some() {
                let text = if self.confirm_delete {
                    "Really delete?"
                } else {
                    "Delete profile"
                };
                let button = Button::new(RichText::new(text).color(Color32::WHITE)).fill(DANGER);
                if ui.add(button).clicked() {
                    if self.confirm_delete {
                        outcome = Some(Outcome::Delete);
                    }
                    self.confirm_delete = true;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(RichText::new("Save").strong()).clicked() {
                    match self.to_profile() {
                        Ok(profile) => outcome = Some(Outcome::Save(Box::new(profile))),
                        Err(error) => self.error = Some(error),
                    }
                }
                if ui.button("Cancel").clicked() {
                    outcome = Some(Outcome::Cancel);
                }
            });
        });
        outcome
    }

    /// Stops what runs in the background. The threads end soon after.
    pub fn stop(self) -> impl Iterator<Item = JoinHandle<()>> {
        let listing = self.context_picker.stop();
        listing.into_iter().chain(self.connection_test.stop())
    }

    /// What is needed to build the project, without any connection details.
    fn project(&self) -> Profile {
        let trimmed = |value: &str| Some(value.trim().to_owned());
        Profile {
            dotnet_ef_version: trimmed(&self.dotnet_ef_version),
            ef_core_design_version: trimmed(&self.ef_core_design_version),
            runtime_version: trimmed(&self.runtime_version),
            db_context_csproj_path: trimmed(&self.csproj_path),
            ..Profile::default()
        }
    }

    /// What is needed to connect to the database.
    fn connection(&self) -> Profile {
        Profile {
            db_context_full_name: Some(self.context_name.trim().to_owned()),
            db_context_config_code: Some(self.code()),
            ..self.project()
        }
    }

    /// The generated code or the custom one, whichever is chosen.
    fn code(&self) -> String {
        if self.use_visual_builder {
            self.generated_code()
        } else {
            self.config_code.clone()
        }
    }

    fn pick_csproj(&self) -> Option<String> {
        let mut dialog = rfd::FileDialog::new().add_filter("C# project", &["csproj"]);
        if let Some(dir) = Path::new(&self.csproj_path)
            .parent()
            .filter(|dir| dir.is_dir())
        {
            dialog = dialog.set_directory(dir);
        }
        Some(dialog.pick_file()?.to_string_lossy().into_owned())
    }

    fn generated_code(&self) -> String {
        Connection {
            provider: self.provider,
            connection_string: self
                .use_connection_string
                .then_some(self.connection_string.as_str()),
            server: &self.server,
            port: &self.port,
            database: &self.database,
            username: &self.username,
            password: &self.password,
        }
        .code()
    }

    fn to_profile(&self) -> Result<Profile, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Enter a profile name.".into());
        }
        if self.other_names.iter().any(|other| other == name) {
            return Err(format!("There already is a profile called '{name}'."));
        }
        let port = match self.port.trim() {
            "" => None,
            port => match port.parse::<u16>() {
                Ok(port) => Some(i32::from(port)),
                Err(_) => return Err("The port must be a number between 0 and 65535.".into()),
            },
        };
        let trimmed = |value: &str| Some(value.trim().to_owned());
        let verbatim = |value: &str| Some(value.to_owned());
        Ok(Profile {
            name: trimmed(name),
            dotnet_ef_version: trimmed(&self.dotnet_ef_version),
            ef_core_design_version: trimmed(&self.ef_core_design_version),
            runtime_version: trimmed(&self.runtime_version),
            db_context_csproj_path: trimmed(&self.csproj_path),
            db_context_full_name: trimmed(&self.context_name),
            db_context_config_code: Some(self.code()),
            migrations_dir: trimmed(&self.migrations_dir),
            use_visual_builder: self.use_visual_builder,
            database_provider: verbatim(self.provider.id()),
            use_connection_string_directly: self.use_connection_string,
            connection_string: verbatim(&self.connection_string),
            server: verbatim(&self.server),
            port,
            database: verbatim(&self.database),
            username: verbatim(&self.username),
            password: verbatim(&self.password),
            unknown: self.original.unknown.clone(),
        })
    }
}

/// A label on the left, and whatever `field` adds on the right.
fn row(ui: &mut Ui, label: &str, field: impl FnOnce(&mut Ui, Id)) {
    link_label_row(ui, label, None, field);
}

fn link_label_row(ui: &mut Ui, label: &str, url: Option<&str>, field: impl FnOnce(&mut Ui, Id)) {
    ui.horizontal(|ui| {
        let size = egui::vec2(LABEL_WIDTH, ui.spacing().interact_size.y);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let label = ui
            .allocate_ui_with_layout(size, layout, |ui| {
                ui.set_min_width(LABEL_WIDTH);
                let label = match url {
                    Some(url) => ui.hyperlink_to(label, url).on_hover_text("Open on NuGet"),
                    None => ui.label(label),
                };
                label.id
            })
            .inner;
        field(ui, label);
    });
}

fn text_row(ui: &mut Ui, label: &str, value: &mut String, hint: &str) {
    row(ui, label, |ui, label| text_field(ui, label, value, hint));
}

fn version_row(ui: &mut Ui, label: &str, picker: &mut VersionPicker, value: &mut String) {
    let url = format!("https://www.nuget.org/packages/{}/", picker.package());
    link_label_row(ui, label, Some(&url), |ui, label| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            picker.show(ui, value);
            text_field(ui, label, value, "10.0.1");
        });
    });
}

fn majors_differ(a: &str, b: &str) -> bool {
    let major = |version: &str| version.trim().split('.').next()?.parse::<u32>().ok();
    matches!((major(a), major(b)), (Some(a), Some(b)) if a != b)
}

fn text_field(ui: &mut Ui, label: Id, value: &mut String, hint: &str) {
    ui.add(
        TextEdit::singleline(value)
            .desired_width(f32::INFINITY)
            .hint_text(hint),
    )
    .labelled_by(label);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn existing() -> Vec<Profile> {
        ["One", "Two"]
            .map(|name| Profile {
                name: Some(name.into()),
                ..Profile::template()
            })
            .to_vec()
    }

    #[test]
    fn saving_unchanged_custom_code_keeps_it() {
        let profiles = [Profile {
            name: Some("Old".into()),
            db_context_config_code: Some("// mine".into()),
            port: Some(99),
            ..Profile::default()
        }];
        let saved = ProfileEditor::new(&profiles, Some(0), None)
            .to_profile()
            .unwrap();
        assert!(!saved.use_visual_builder);
        assert_eq!(saved.db_context_config_code.as_deref(), Some("// mine"));
        assert_eq!(saved.port, Some(99));
    }

    #[test]
    fn the_visual_builder_writes_the_code() {
        let mut editor = ProfileEditor::new(&[], None, None);
        editor.name = "New".into();
        editor.server = "localhost".into();
        editor.database = "db".into();
        let saved = editor.to_profile().unwrap();
        let code = saved.db_context_config_code.unwrap();
        assert!(
            code.starts_with("optionsBuilder.UseNpgsql(\"Host=localhost;"),
            "{code}"
        );
    }

    #[test]
    fn compares_major_versions() {
        assert!(majors_differ("9.0.1", "10.0.1"));
        assert!(!majors_differ("10.0.0-rc.1", " 10.0.1"));
        assert!(!majors_differ("", "10.0.1"));
    }

    #[test]
    fn rejects_bad_input() {
        let mut editor = ProfileEditor::new(&existing(), None, None);
        assert!(editor.to_profile().is_err(), "empty name");
        editor.name = "Two ".into();
        assert!(editor.to_profile().is_err(), "duplicate name");
        editor.name = "Three".into();
        editor.port = "abc".into();
        assert!(editor.to_profile().is_err(), "bad port");
        editor.port = " 5433 ".into();
        assert_eq!(editor.to_profile().unwrap().port, Some(5433));

        assert!(
            ProfileEditor::new(&existing(), Some(1), None)
                .to_profile()
                .is_ok()
        );
    }
}
