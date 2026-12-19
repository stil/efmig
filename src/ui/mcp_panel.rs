//! Turns the MCP server on and off, and helps to set up agents for it.

use std::{path::Path, sync::mpsc};

use eframe::egui::{self, Align2, Context, RichText, Ui};

use crate::{
    mcp::{Command, Server, Settings, SettingsFile, Window},
    run::Runs,
};

const WIDTH: f32 = 400.0;

pub struct McpPanel {
    file: SettingsFile,
    settings: Settings,
    server: Option<Server>,
    window: Window,
    commands: mpsc::Receiver<Command>,
    open: bool,
    error: Option<String>,
    copied: Option<&'static str>,
}

impl McpPanel {
    /// Starts the server if the user turned it on before.
    pub fn new(ctx: &Context, profiles: &Path, runs: Runs) -> Self {
        let (sender, commands) = mpsc::channel();
        let file = SettingsFile::next_to(profiles);
        let (settings, error) = match file.load() {
            Ok(settings) => (settings, None),
            Err(err) => (
                Settings::default(),
                Some(format!("Could not read {}: {err}", file.path().display())),
            ),
        };
        let mut panel = Self {
            file,
            settings,
            server: None,
            window: Window {
                ctx: ctx.clone(),
                commands: sender,
                runs,
            },
            commands,
            open: false,
            error,
            copied: None,
        };
        if panel.settings.enabled {
            panel.start();
        }
        panel
    }

    pub fn next_command(&self) -> Option<Command> {
        self.commands.try_recv().ok()
    }

    pub fn stop(&mut self) {
        self.server = None;
    }

    fn start(&mut self) {
        self.error = self.try_start().err();
    }

    fn try_start(&mut self) -> Result<(), String> {
        // The old one may hold the port.
        self.server = None;
        if self.settings.token.is_empty() {
            self.settings
                .renew_token()
                .map_err(|err| format!("Could not create a token: {err}"))?;
        }
        let port = self.settings.port;
        let server = Server::start(port, &self.settings.token, self.window.clone()).map_err(
            |err| match port {
                Some(port) => format!(
                    "Could not listen on port {port}: {err}. Another efmig window may be using it."
                ),
                None => format!("Could not start the server: {err}"),
            },
        )?;
        self.settings.port = Some(server.port());
        self.server = Some(server);
        Ok(())
    }

    fn save(&mut self) {
        if let Err(err) = self.file.save(&self.settings) {
            self.error = Some(format!(
                "Could not write {}: {err}",
                self.file.path().display()
            ));
        }
    }

    /// The button that opens the settings.
    pub fn button(&mut self, ui: &mut Ui) {
        let text = match (&self.server, &self.error) {
            (_, Some(_)) => RichText::new("MCP: error").color(ui.visuals().error_fg_color),
            (Some(_), None) => RichText::new("MCP: on"),
            (None, None) => RichText::new("MCP: off").weak(),
        };
        let button = ui
            .add(egui::Button::new(text).small())
            .on_hover_text("Let AI agents use efmig");
        if button.clicked() {
            self.open = !self.open;
            self.copied = None;
        }
    }

    pub fn show(&mut self, ctx: &Context) {
        let mut open = self.open;
        egui::Window::new("MCP server")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(WIDTH)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| self.contents(ui));
        self.open = open;
    }

    fn contents(&mut self, ui: &mut Ui) {
        ui.set_width(WIDTH);
        ui.label(
            "Lets AI agents on this computer run the actions of efmig with your profiles. You see \
             what they run and can cancel it. They cannot edit profiles, and are not given the \
             connection settings.",
        );
        let mut enabled = self.settings.enabled;
        if ui.checkbox(&mut enabled, "Let agents use efmig").changed() {
            self.settings.enabled = enabled;
            self.copied = None;
            if enabled {
                self.start();
            } else {
                self.server = None;
                self.error = None;
            }
            self.save();
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
            if self.settings.enabled && self.server.is_none() && ui.button("Try again").clicked() {
                self.start();
                self.save();
            }
        }
        let Some(server) = &self.server else { return };
        let url = server.url();

        ui.label(format!("Listening on {url}"));
        ui.horizontal(|ui| {
            let token = &self.settings.token;
            let mut copy = |ui: &mut Ui, text: &str, what: String, done: &'static str| {
                if ui.button(text).clicked() {
                    ui.copy_text(what);
                    self.copied = Some(done);
                }
            };
            copy(
                ui,
                "Copy Claude Code command",
                claude_command(&url, token),
                "Copied. Run it in a terminal.",
            );
            copy(
                ui,
                "Copy JSON",
                json_config(&url, token),
                "Copied. Add it to the configuration of the agent.",
            );
        });
        ui.label(
            RichText::new(
                "Both contain a secret token. Anyone who has it can use efmig from this computer.",
            )
            .size(11.0),
        );
        let renew = ui
            .button("Replace token")
            .on_hover_text("Agents that use the old token have to be set up again");
        if renew.clicked() {
            match self.settings.renew_token() {
                Ok(()) => {
                    self.start();
                    self.save();
                    self.copied = Some("Replaced. Set up your agents again.");
                }
                Err(err) => self.error = Some(format!("Could not create a token: {err}")),
            }
        }
        if let Some(copied) = self.copied {
            ui.label(copied);
        }
    }
}

/// For all projects of the user. Otherwise it would only apply to the folder it is run in.
fn claude_command(url: &str, token: &str) -> String {
    format!(
        "claude mcp add --scope user --transport http efmig {url} --header \"Authorization: Bearer {token}\""
    )
}

fn json_config(url: &str, token: &str) -> String {
    let config = serde_json::json!({
        "mcpServers": {
            "efmig": {
                "type": "http",
                "url": url,
                "headers": { "Authorization": format!("Bearer {token}") },
            }
        }
    });
    format!("{config:#}")
}
