//! The log of the running or last action.

use eframe::egui::{Color32, FontId, TextFormat, Ui, epaint::text::LayoutJob};

use super::line_view::{LineView, Lines, Options, all_text};
use crate::actions::Level;

/// The blue of the classic PowerShell console.
const BACKGROUND: Color32 = Color32::from_rgb(0x01, 0x24, 0x56);
const SELECTION: Color32 = Color32::from_rgb(0x2F, 0x62, 0xA8);

#[derive(Default)]
pub struct LogView {
    lines: LogLines,
    view: LineView,
}

#[derive(Default)]
struct LogLines {
    lines: Vec<(Level, String)>,
    max_columns: usize,
}

impl LogView {
    pub fn push(&mut self, level: Level, text: &str) {
        for line in text.split('\n') {
            let line = line.trim_end_matches('\r');
            self.lines.max_columns = self.lines.max_columns.max(line.chars().count());
            self.lines.lines.push((level, line.to_owned()));
        }
    }

    pub fn clear(&mut self) {
        self.lines = LogLines::default();
        self.view.reset();
    }

    pub fn text(&self) -> String {
        all_text(&self.lines)
    }

    pub fn show(&mut self, ui: &mut Ui) {
        self.view.show(
            ui,
            &self.lines,
            &Options {
                name: "Log",
                background: BACKGROUND,
                selection: SELECTION,
                follow_end: true,
            },
        );
    }
}

impl Lines for LogLines {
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
        let (level, text) = &self.lines[line];
        let color = match level {
            Level::Info => Color32::WHITE,
            Level::Important => Color32::from_rgb(0xFF, 0xE0, 0x66),
            Level::Verbose => Color32::from_rgb(0x8C, 0x9B, 0xB5),
            Level::Data => Color32::from_rgb(0x8C, 0xE9, 0x9A),
            Level::Error => Color32::from_rgb(0xFF, 0x7B, 0x72),
        };
        let mut job =
            LayoutJob::single_section(text.clone(), TextFormat::simple(font.clone(), color));
        job.break_on_newline = false;
        job.wrap.max_width = f32::INFINITY;
        job
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use eframe::egui::{Event, Key, epaint::Primitive, pos2, vec2};
    use egui_kittest::Harness;

    use super::*;
    use crate::ui::drag_outside::DragOutside;

    fn long_log(count: usize) -> LogView {
        let mut log = LogView::default();
        for i in 0..count {
            let level = [Level::Info, Level::Verbose, Level::Data, Level::Error][i % 4];
            log.push(
                level,
                &format!("line {i}: Using project '/some/long/path/App.csproj'."),
            );
        }
        log
    }

    fn harness(log: LogView) -> Harness<'static, LogView> {
        Harness::builder()
            .with_size(vec2(900.0, 600.0))
            .build_ui_state(|ui, log: &mut LogView| log.show(ui), log)
    }

    /// The log must stay fluid at any length: a frame with 200 000 lines may not cost much more
    /// than one with 200.
    #[test]
    fn frame_time_does_not_depend_on_length() {
        let frame_time = |count| {
            let mut app = harness(long_log(count));
            app.run();
            let mut times: Vec<Duration> = (0..60)
                .map(|i| {
                    // Scroll, so that every frame shows different lines.
                    app.state_mut().push(Level::Info, &format!("new line {i}"));
                    let start = Instant::now();
                    app.step();
                    start.elapsed()
                })
                .collect();
            times.sort();
            times[times.len() / 2]
        };
        let (short, long) = (frame_time(200), frame_time(200_000));
        println!("median frame: {short:?} with 200 lines, {long:?} with 200 000");
        assert!(
            long < short * 3 + Duration::from_millis(5),
            "{short:?} vs {long:?}"
        );
    }

    fn rendered(app: &mut Harness<'_, LogView>) -> image::RgbaImage {
        app.run();
        app.render().expect("rendering needs a GPU")
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn follows_the_end_until_scrolled_away() {
        let mut app = harness(long_log(1000));
        let before = rendered(&mut app);
        app.state_mut().push(Level::Error, "a new line at the end");
        let after = rendered(&mut app);
        assert!(before != after, "the new line scrolls into view");

        app.hover_at(eframe::egui::pos2(400.0, 300.0));
        app.event(Event::PointerButton {
            pos: eframe::egui::pos2(400.0, 300.0),
            button: eframe::egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        });
        app.drop_at(eframe::egui::pos2(400.0, 300.0));
        app.run();
        app.key_press(Key::Home);
        let top = rendered(&mut app);
        assert!(top != after, "Home scrolls to the start");
        let scrollbar = 32;
        app.state_mut().push(Level::Error, "another line");
        let still_top = rendered(&mut app);
        let text = |image: &image::RgbaImage| {
            image::imageops::crop_imm(
                image,
                0,
                0,
                image.width() - scrollbar,
                image.height() - scrollbar,
            )
            .to_image()
        };
        assert!(
            text(&top) == text(&still_top),
            "stays where the user scrolled to"
        );
    }

    #[test]
    fn the_scroll_bar_reaches_past_the_window_edge() {
        use egui_kittest::kittest::Queryable as _;
        let moved = |from_right: f32| {
            let mut harness = harness(long_log(1000));
            harness.run();
            let top = |harness: &Harness<'_, LogView>| harness.get_by_label("Log").rect().top();
            let before = top(&harness);
            // The harness puts a margin of its own around the log.
            let x = harness.ctx.content_rect().right() - 8.0 - from_right;
            // At the end of the log, so the handle is at the bottom.
            harness.drag_at(pos2(x, 560.0));
            harness.step();
            harness.hover_at(pos2(x, 300.0));
            harness.step();
            harness.drop_at(pos2(x, 300.0));
            harness.run();
            top(&harness) != before
        };
        // Clicks closer to the edge go to macOS, which resizes the window.
        assert!([7.0, 10.0, 14.0].into_iter().all(moved));
    }

    /// Text to the left and right of the window must not be drawn.
    #[test]
    fn drawing_does_not_depend_on_line_length() {
        let vertices = |columns| {
            let mut log = LogView::default();
            for _ in 0..50 {
                log.push(Level::Info, &"x".repeat(columns));
            }
            let mut app = harness(log);
            app.run();
            let shapes = app.output().shapes.clone();
            let meshes = app.ctx.tessellate(shapes, 1.0);
            meshes
                .iter()
                .map(|clipped| match &clipped.primitive {
                    Primitive::Mesh(mesh) => mesh.vertices.len(),
                    _ => 0,
                })
                .sum::<usize>()
        };
        let (short, long) = (vertices(500), vertices(20_000));
        assert!(long < short * 2, "{short} vs {long}");
    }

    #[test]
    fn the_scroll_bar_follows_the_pointer_out_of_the_window() {
        use egui_kittest::kittest::Queryable as _;
        let scrolled = |leave: bool| {
            let mut log = long_log(60);
            log.push(Level::Info, &"x".repeat(600));
            let mut harness = harness(log);
            harness.ctx.add_plugin(DragOutside::default());
            harness.run();
            let inside = 587.0;
            harness.drag_at(pos2(14.0, inside));
            harness.step();
            for i in 0..20 {
                if leave && i == 5 {
                    harness.event(Event::PointerGone);
                    harness.step();
                }
                let y = if leave && i >= 5 { 620.0 } else { inside };
                harness.hover_at(pos2(14.0 + 5.0 * i as f32, y));
                harness.step();
            }
            -harness.get_by_label("Log").rect().left()
        };
        let expected = scrolled(false);
        assert!(expected > 100.0, "{expected}");
        assert_eq!(scrolled(true), expected);
    }
}
