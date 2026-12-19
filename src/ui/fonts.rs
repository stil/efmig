//! Uses the system's own interface and monospace fonts.
//!
//! The fonts bundled with egui stay installed after them, for icons and for systems where the
//! expected files are missing.

use std::{fs, path::PathBuf};

use eframe::{
    egui::{Context, FontData, FontFamily},
    epaint::text::{FontInsert, FontPriority, InsertFontFamily},
};

pub fn install(ctx: &Context) {
    for (name, family) in [
        ("system-ui", FontFamily::Proportional),
        ("system-monospace", FontFamily::Monospace),
    ] {
        let Some((bytes, index)) = find(&family)
            .into_iter()
            .find_map(|(path, index)| Some((fs::read(path).ok()?, index)))
        else {
            continue;
        };
        let mut data = FontData::from_owned(bytes);
        data.index = index;
        let families = vec![InsertFontFamily {
            family,
            priority: FontPriority::Highest,
        }];
        ctx.add_font(FontInsert::new(name, data, families));
    }
}

/// Candidate files, best first, with the index of the font within the file.
#[cfg(target_os = "macos")]
fn find(family: &FontFamily) -> Vec<(PathBuf, u32)> {
    let file = match family {
        FontFamily::Monospace => "Menlo.ttc",
        _ => "SFNS.ttf",
    };
    vec![(PathBuf::from("/System/Library/Fonts").join(file), 0)]
}

#[cfg(windows)]
fn find(family: &FontFamily) -> Vec<(PathBuf, u32)> {
    let file = match family {
        FontFamily::Monospace => "consola.ttf",
        _ => "segoeui.ttf",
    };
    let windows =
        std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from);
    vec![(windows.join("Fonts").join(file), 0)]
}

/// Asks fontconfig, which knows the fonts chosen in the desktop's settings.
#[cfg(all(unix, not(target_os = "macos")))]
fn find(family: &FontFamily) -> Vec<(PathBuf, u32)> {
    let pattern = match family {
        FontFamily::Monospace => "monospace:style=Regular",
        _ => "system-ui:style=Regular",
    };
    let output = std::process::Command::new("fc-match")
        .args(["--format", "%{index}|%{file}", pattern])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    let output = String::from_utf8_lossy(&output.stdout);
    output
        .split_once('|')
        // The upper bits select a named instance of a variable font.
        .and_then(|(index, file)| Some((PathBuf::from(file), index.parse::<u32>().ok()? & 0xFFFF)))
        // Old bitmap formats are not supported.
        .filter(|(file, _)| {
            file.extension().is_some_and(|ext| {
                ["ttf", "otf", "ttc"]
                    .iter()
                    .any(|e| ext.eq_ignore_ascii_case(e))
            })
        })
        .into_iter()
        .collect()
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn the_system_fonts_exist() {
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            let (path, _) = find(&family).remove(0);
            assert!(path.is_file(), "{}", path.display());
        }
    }
}
