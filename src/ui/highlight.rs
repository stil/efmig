//! Colours for syntax highlighting, shared by the SQL viewer and the C# editor.

use eframe::{
    egui::{Color32, FontId, TextFormat, TextStyle, Ui},
    epaint::text::LayoutJob,
};

use crate::syntax::{Token, csharp};

pub fn color(token: Token, dark: bool) -> Color32 {
    let (on_dark, on_light) = match token {
        Token::Plain => (0xD4D4D4, 0x24292F),
        Token::Keyword => (0x6CB6FF, 0x0550AE),
        Token::String => (0xE0A67C, 0x953800),
        Token::Identifier | Token::Type => (0x9CDCB0, 0x116329),
        Token::Method => (0xE6DB92, 0x6F4E00),
        Token::Number => (0xD2A8FF, 0x8250DF),
        Token::Comment => (0x8B949E, 0x6E7781),
    };
    let [_, r, g, b] = u32::to_be_bytes(if dark { on_dark } else { on_light });
    Color32::from_rgb(r, g, b)
}

/// Lays out C# for a text editor or label of the given width.
pub fn csharp(ui: &Ui, code: &str, wrap_width: f32) -> LayoutJob {
    let font = TextStyle::Monospace.resolve(ui.style());
    let mut job = csharp_job(code, &font, ui.visuals().dark_mode);
    job.wrap.max_width = wrap_width;
    job
}

fn csharp_job(code: &str, font: &FontId, dark: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut append = |token, run: &str| {
        job.append(
            run,
            0.0,
            TextFormat::simple(font.clone(), color(token, dark)),
        );
    };
    if code.is_empty() {
        // Gives an empty editor the height of a line in the right font.
        append(Token::Plain, "");
    }
    csharp::tokenize(code, append);
    job
}
