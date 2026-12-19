//! A window of its own for a generated SQL script.

use std::{fs, io, path::PathBuf, process::Command};

use eframe::egui::{
    self, CentralPanel, Color32, FontId, Frame, Panel, TextFormat, Ui, ViewportBuilder, ViewportId,
    epaint::text::LayoutJob,
};

use super::line_view::{LineView, Lines, Options};
use crate::{
    actions::Script,
    sql::{self, State, Token},
};

pub struct ScriptWindow {
    id: u64,
    script: Script,
    lines: SqlLines,
    view: LineView,
    status: Option<String>,
}

impl ScriptWindow {
    pub fn new(id: u64, script: Script) -> Self {
        let lines = SqlLines::new(&script.sql);
        Self {
            id,
            script,
            lines,
            view: LineView::default(),
            status: None,
        }
    }

    /// Returns `false` once the window has been closed.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let viewport = ViewportId::from_hash_of(("script", self.id));
        let builder = ViewportBuilder::default()
            .with_title(&self.script.title)
            .with_inner_size([900.0, 640.0])
            .with_min_inner_size([420.0, 240.0]);
        ctx.show_viewport_immediate(viewport, builder, |ui, _class| {
            Panel::top("script toolbar")
                .frame(Frame::side_top_panel(ui.style()).inner_margin(10.0))
                .show(ui, |ui| self.toolbar(ui));
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |ui| self.sql(ui));
            !ui.input(|i| i.viewport().close_requested())
        })
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button("Copy all").clicked() {
                ui.copy_text(self.script.sql.clone());
                self.status = Some("Copied.".into());
            }
            if ui.button("Save as…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{}.sql", file_stem(&self.script.title)))
                    .add_filter("SQL", &["sql"])
                    .save_file()
            {
                self.status = Some(match fs::write(&path, &self.script.sql) {
                    Ok(()) => format!("Saved to {}", path.display()),
                    Err(err) => format!("Could not save: {err}"),
                });
            }
            if ui
                .button("Open in editor")
                .on_hover_text("Opens a copy in the system's text editor")
                .clicked()
            {
                self.status = open_in_editor(&self.script)
                    .err()
                    .map(|err| format!("Could not open an editor: {err}"));
            }
            if let Some(status) = &self.status {
                ui.add(egui::Label::new(status).truncate());
            }
        });
    }

    fn sql(&mut self, ui: &mut Ui) {
        self.lines.dark = ui.visuals().dark_mode;
        let options = Options {
            name: "SQL script",
            background: ui.visuals().extreme_bg_color,
            selection: ui.visuals().selection.bg_fill,
            follow_end: false,
        };
        self.view.show(ui, &self.lines, &options);
    }
}

struct SqlLines {
    /// Each line with the tokenizer state it starts in.
    lines: Vec<(State, String)>,
    max_columns: usize,
    dark: bool,
}

impl SqlLines {
    fn new(script: &str) -> Self {
        let mut state = State::default();
        let lines: Vec<_> = script
            .lines()
            .map(|line| {
                let start = state;
                state = sql::tokenize(line, start, |_, _| {});
                (start, line.to_owned())
            })
            .collect();
        let max_columns = lines
            .iter()
            .map(|(_, line)| line.chars().count())
            .max()
            .unwrap_or(0);
        Self {
            lines,
            max_columns,
            dark: true,
        }
    }
}

impl Lines for SqlLines {
    fn len(&self) -> usize {
        self.lines.len()
    }

    fn text(&self, line: usize) -> &str {
        &self.lines[line].1
    }

    fn max_columns(&self) -> usize {
        self.max_columns
    }

    fn layout(&self, line: usize, font: &FontId) -> LayoutJob {
        let (state, text) = &self.lines[line];
        let mut job = LayoutJob {
            break_on_newline: false,
            ..LayoutJob::default()
        };
        job.wrap.max_width = f32::INFINITY;
        sql::tokenize(text, *state, |token, run| {
            let format = TextFormat::simple(font.clone(), token_color(token, self.dark));
            job.append(run, 0.0, format);
        });
        if text.is_empty() {
            job.append("", 0.0, TextFormat::simple(font.clone(), Color32::WHITE));
        }
        job
    }
}

fn token_color(token: Token, dark: bool) -> Color32 {
    let (on_dark, on_light) = match token {
        Token::Plain => (0xD4D4D4, 0x24292F),
        Token::Keyword => (0x6CB6FF, 0x0550AE),
        Token::String => (0xE0A67C, 0x953800),
        Token::Identifier => (0x9CDCB0, 0x116329),
        Token::Number => (0xD2A8FF, 0x8250DF),
        Token::Comment => (0x8B949E, 0x6E7781),
    };
    let [_, r, g, b] = u32::to_be_bytes(if dark { on_dark } else { on_light });
    Color32::from_rgb(r, g, b)
}

fn file_stem(title: &str) -> String {
    let stem: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    stem.split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn open_in_editor(script: &Script) -> io::Result<()> {
    // Left in the temp folder for the system to clean up: the editor may read it at any time.
    let mut file = tempfile::Builder::new()
        .prefix(&format!("{}-", file_stem(&script.title)))
        .suffix(".txt")
        .tempfile()?;
    io::Write::write_all(&mut file, script.sql.as_bytes())?;
    let (_, path): (_, PathBuf) = file.keep().map_err(|err| err.error)?;

    let mut command;
    if cfg!(windows) {
        command = Command::new("notepad");
    } else if cfg!(target_os = "macos") {
        command = Command::new("open");
        command.arg("-t");
    } else {
        command = Command::new("xdg-open");
    }
    command.arg(path).spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_stem("Apply script: Add_DLCs"), "Apply-script-Add_DLCs");
        assert_eq!(file_stem("a/b\\c"), "a-b-c");
    }

    #[test]
    fn highlighting_keeps_the_text_intact() {
        let script = "/* a\n\nb */ SELECT 'x\ny';\n";
        let lines = SqlLines::new(script);
        for (line, expected) in script.lines().enumerate() {
            let job = lines.layout(line, &FontId::monospace(12.0));
            assert_eq!(job.text, expected);
        }
    }
}
