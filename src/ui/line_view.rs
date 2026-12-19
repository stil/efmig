//! A read-only text view for any number of lines.
//!
//! Only the lines on screen are laid out, so cost does not depend on the length of the text.
//! egui's own label selection only knows about widgets that are on screen, so selection is
//! handled here, in terms of line and column.

use std::{collections::HashMap, ops::Range};

use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, EventFilter, FontId, Key, Modifiers, Pos2, Rect,
    ScrollArea, Sense, Ui, Vec2,
    epaint::text::LayoutJob,
    pos2,
    scroll_area::ScrollSource,
    style::{ScrollAnimation, ScrollStyle},
    vec2,
};

use super::line_layout::LineLayout;

const PADDING: f32 = 12.0;
/// macOS takes clicks on the outer few pixels for resizing the window, so this has to be wider.
const BAR_WIDTH: f32 = 15.0;

pub trait Lines {
    fn len(&self) -> usize;
    fn text(&self, line: usize) -> &str;
    /// The length of the longest line, in characters.
    fn max_columns(&self) -> usize;
    /// A single-row layout of the line. Must contain exactly `text(line)`.
    fn layout(&self, line: usize, font: &FontId) -> LayoutJob;
}

/// A place between two characters. The column counts characters, not bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    line: usize,
    column: usize,
}

#[derive(Clone, Copy, Debug)]
struct Selection {
    anchor: Position,
    head: Position,
}

impl Selection {
    fn ordered(self) -> (Position, Position) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }
}

pub struct Options {
    /// Read by screen readers.
    pub name: &'static str,
    pub background: Color32,
    pub selection: Color32,
    /// Keep the end in view as lines are added, until the user scrolls away from it.
    pub follow_end: bool,
}

#[derive(Default)]
pub struct LineView {
    selection: Option<Selection>,
    /// Widest line laid out so far. Covers glyphs wider than the monospace cell.
    widest: f32,
    /// The lines that were on screen in the last frame.
    layouts: HashMap<usize, LineLayout>,
    /// What `layouts` depend on besides the text: font, scale, and whether the theme is dark.
    style: Option<(FontId, f32, bool)>,
}

impl LineView {
    /// Call when the text is replaced rather than appended to.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn show(&mut self, ui: &mut Ui, lines: &dyn Lines, options: &Options) {
        ui.painter()
            .rect_filled(ui.available_rect_before_wrap(), 0.0, options.background);
        ui.scope(|ui| {
            style_scroll_bars(ui, options.background);
            ScrollArea::both()
                .id_salt(options.name)
                .auto_shrink(false)
                .stick_to_bottom(options.follow_end)
                // Dragging selects text instead.
                .scroll_source(ScrollSource::SCROLL_BAR | ScrollSource::MOUSE_WHEEL)
                .show_viewport(ui, |ui, viewport| {
                    self.contents(ui, viewport, lines, options)
                });
        });
    }

    fn contents(&mut self, ui: &mut Ui, viewport: Rect, lines: &dyn Lines, options: &Options) {
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let (row_height, char_width) = ui.fonts_mut(|fonts| {
            (
                fonts.row_height(&font).ceil(),
                fonts.glyph_width(&font, 'm'),
            )
        });

        let text_width = self.widest.max(lines.max_columns() as f32 * char_width);
        let size = vec2(text_width, lines.len() as f32 * row_height) + Vec2::splat(2.0 * PADDING);
        let (rect, response) =
            ui.allocate_exact_size(size.max(viewport.size()), Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Document, ui.is_enabled(), options.name)
        });
        let origin = rect.min + Vec2::splat(PADDING);

        let visible = visible_lines(viewport, row_height, lines.len());
        let style = Some((font.clone(), ui.pixels_per_point(), ui.visuals().dark_mode));
        if self.style != style {
            self.style = style;
            self.layouts.clear();
        }
        self.layouts.retain(|line, _| visible.contains(line));
        for line in visible.clone() {
            self.layouts
                .entry(line)
                .or_insert_with(|| LineLayout::new(ui, lines.layout(line, &font)));
        }
        // Not borrowed from `self`, which the input below changes.
        let layouts = std::mem::take(&mut self.layouts);

        let position_at = |pos: Pos2| -> Position {
            let Some(last) = lines.len().checked_sub(1) else {
                return Position::default();
            };
            let row = ((pos.y - origin.y) / row_height).floor();
            if row < 0.0 {
                return Position::default();
            }
            let line = (row as usize).min(last);
            let x = if row as usize > last {
                f32::INFINITY
            } else {
                pos.x - origin.x
            };
            let column = match layouts.get(&line) {
                Some(layout) if x.is_finite() => layout.column_at(ui, x),
                _ if x <= 0.0 => 0,
                _ => lines.text(line).chars().count(),
            };
            Position { line, column }
        };
        self.handle_input(ui, &response, lines, row_height, position_at);

        let selection = self.selection.map(Selection::ordered);
        let clip = ui.clip_rect();
        for line in visible {
            let layout = &layouts[&line];
            self.widest = self.widest.max(layout.width());
            let top_left = origin + vec2(0.0, line as f32 * row_height);
            if let Some((start, end)) = selection
                && (start.line..=end.line).contains(&line)
            {
                let x_at = |column| layout.x_at(ui, column);
                let left = if line == start.line {
                    x_at(start.column)
                } else {
                    0.0
                };
                // Selected line breaks are shown as a sliver, so that empty lines are visible.
                let right = if line == end.line {
                    x_at(end.column)
                } else {
                    layout.width() + char_width / 2.0
                };
                let highlight = Rect::from_min_max(
                    top_left + vec2(left, 0.0),
                    top_left + vec2(right, row_height),
                );
                ui.painter().rect_filled(highlight, 0.0, options.selection);
            }
            let (left, right) = (clip.left() - top_left.x, clip.right() - top_left.x);
            for (x, galley) in layout.visible(ui, left, right) {
                ui.painter()
                    .galley(top_left + vec2(x, 0.0), galley, Color32::WHITE);
            }
        }
        self.layouts = layouts;
    }

    fn handle_input(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        lines: &dyn Lines,
        row_height: f32,
        position_at: impl Fn(Pos2) -> Position,
    ) {
        let response = response.clone().on_hover_cursor(CursorIcon::Text);
        let (pressed, shift) = ui.input(|i| (i.pointer.primary_pressed(), i.modifiers.shift));

        if let Some(pos) = response.interact_pointer_pos() {
            let position = position_at(pos);
            if response.triple_clicked() {
                self.selection = Some(Selection {
                    anchor: Position {
                        column: 0,
                        ..position
                    },
                    head: Position {
                        column: lines.text(position.line).chars().count(),
                        ..position
                    },
                });
            } else if response.double_clicked() {
                let word = word_at(lines.text(position.line), position.column);
                self.selection = Some(Selection {
                    anchor: Position {
                        column: word.start,
                        ..position
                    },
                    head: Position {
                        column: word.end,
                        ..position
                    },
                });
            } else if pressed && response.is_pointer_button_down_on() {
                response.request_focus();
                let anchor = match self.selection {
                    Some(selection) if shift => selection.anchor,
                    _ => position,
                };
                self.selection = Some(Selection {
                    anchor,
                    head: position,
                });
            } else if response.dragged_by(egui::PointerButton::Primary) {
                if let Some(selection) = &mut self.selection {
                    selection.head = position;
                }
                scroll_towards(ui, pos);
            }
        }

        response.context_menu(|ui| {
            let selected = self.selected_text(lines);
            if ui
                .add_enabled(selected.is_some(), egui::Button::new("Copy"))
                .clicked()
            {
                ui.copy_text(selected.unwrap_or_default());
                ui.close();
            }
            if ui.button("Copy all").clicked() {
                ui.copy_text(all_text(lines));
                ui.close();
            }
            if ui.button("Select all").clicked() {
                self.select_all(lines);
                ui.close();
            }
        });

        if response.has_focus() {
            // Use the arrow keys for scrolling rather than for moving focus.
            let filter = EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..EventFilter::default()
            };
            ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, filter));
            self.handle_keys(ui, lines, row_height);
        }
    }

    fn handle_keys(&mut self, ui: &Ui, lines: &dyn Lines, row_height: f32) {
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
            self.select_all(lines);
        }
        if ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)))
            && let Some(text) = self.selected_text(lines)
        {
            ui.copy_text(text);
        }

        let page = ui.clip_rect().height() - row_height;
        let everything = (lines.len() as f32 + 2.0) * row_height;
        let delta = ui.input(|i| {
            let presses = |key| i.num_presses(key) as f32;
            vec2(
                (presses(Key::ArrowLeft) - presses(Key::ArrowRight)) * 4.0 * row_height,
                (presses(Key::ArrowUp) - presses(Key::ArrowDown)) * row_height
                    + (presses(Key::PageUp) - presses(Key::PageDown)) * page
                    + (presses(Key::Home) - presses(Key::End)) * everything,
            )
        });
        if delta != Vec2::ZERO {
            ui.scroll_with_delta_animation(delta, ScrollAnimation::none());
        }
    }

    fn select_all(&mut self, lines: &dyn Lines) {
        let Some(last) = lines.len().checked_sub(1) else {
            return;
        };
        self.selection = Some(Selection {
            anchor: Position::default(),
            head: Position {
                line: last,
                column: lines.text(last).chars().count(),
            },
        });
    }

    fn selected_text(&self, lines: &dyn Lines) -> Option<String> {
        let (start, end) = self.selection?.ordered();
        if start == end || end.line >= lines.len() {
            return None;
        }
        let mut selected = String::new();
        for line in start.line..=end.line {
            let text = lines.text(line);
            let from = if line == start.line {
                byte_at(text, start.column)
            } else {
                0
            };
            let to = if line == end.line {
                byte_at(text, end.column)
            } else {
                text.len()
            };
            selected.push_str(&text[from..to]);
            if line != end.line {
                selected.push('\n');
            }
        }
        Some(selected)
    }
}

/// Flat bars along the edges, in shades of the background.
fn style_scroll_bars(ui: &mut Ui, background: Color32) {
    ui.spacing_mut().scroll = ScrollStyle {
        bar_width: BAR_WIDTH,
        bar_inner_margin: 0.0,
        handle_min_length: 2.0 * BAR_WIDTH,
        ..ScrollStyle::solid()
    };
    // Darkens the edges, and the bars already show that there is more.
    ui.spacing_mut().scroll.fade.strength = 0.0;

    // Not the theme, because the log is dark in both.
    let towards = if background.intensity() < 0.5 {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    let visuals = ui.visuals_mut();
    let shade = |amount| background.lerp_to_gamma(towards, amount);
    visuals.extreme_bg_color = shade(0.06);
    let widgets = &mut visuals.widgets;
    for (widget, amount) in [
        (&mut widgets.inactive, 0.28),
        (&mut widgets.hovered, 0.4),
        (&mut widgets.active, 0.5),
    ] {
        widget.bg_fill = shade(amount);
        widget.corner_radius = CornerRadius::ZERO;
    }
}

pub fn all_text(lines: &dyn Lines) -> String {
    let mut all = String::new();
    for line in 0..lines.len() {
        all.push_str(lines.text(line));
        all.push('\n');
    }
    all
}

fn visible_lines(viewport: Rect, row_height: f32, count: usize) -> Range<usize> {
    let first = ((viewport.min.y - PADDING) / row_height).floor().max(0.0) as usize;
    let last = ((viewport.max.y - PADDING) / row_height).ceil().max(0.0) as usize;
    first.min(count)..last.min(count)
}

/// Scrolls while a selection is dragged past the edge, faster the further out the pointer is.
fn scroll_towards(ui: &Ui, pointer: Pos2) {
    let area = ui.clip_rect();
    let nearest = pos2(
        pointer.x.clamp(area.left(), area.right()),
        pointer.y.clamp(area.top(), area.bottom()),
    );
    let overshoot = nearest - pointer;
    if overshoot != Vec2::ZERO {
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        ui.scroll_with_delta_animation(overshoot * 12.0 * dt, ScrollAnimation::none());
        ui.ctx().request_repaint();
    }
}

fn byte_at(text: &str, column: usize) -> usize {
    text.char_indices()
        .nth(column)
        .map_or(text.len(), |(byte, _)| byte)
}

/// The run of word characters, or of anything else, around `column`.
fn word_at(text: &str, column: usize) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    let Some(&clicked) = chars.get(column).or(chars.last()) else {
        return 0..0;
    };
    let column = column.min(chars.len() - 1);
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let same = |c: &char| is_word(*c) == is_word(clicked);
    let start = column - chars[..column].iter().rev().take_while(|c| same(c)).count();
    let end = column + chars[column..].iter().take_while(|c| same(c)).count();
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Plain(Vec<&'static str>);

    impl Lines for Plain {
        fn len(&self) -> usize {
            self.0.len()
        }
        fn text(&self, line: usize) -> &str {
            self.0[line]
        }
        fn max_columns(&self) -> usize {
            0
        }
        fn layout(&self, line: usize, font: &FontId) -> LayoutJob {
            LayoutJob::simple_singleline(self.0[line].into(), font.clone(), Color32::WHITE)
        }
    }

    fn select(from: (usize, usize), to: (usize, usize)) -> LineView {
        let position = |(line, column)| Position { line, column };
        LineView {
            selection: Some(Selection {
                anchor: position(from),
                head: position(to),
            }),
            ..LineView::default()
        }
    }

    #[test]
    fn selected_text_spans_lines_in_either_direction() {
        let lines = Plain(vec!["zażółć", "", "gęślą"]);
        for view in [select((0, 2), (2, 3)), select((2, 3), (0, 2))] {
            assert_eq!(view.selected_text(&lines).as_deref(), Some("żółć\n\ngęś"));
        }
        assert_eq!(select((1, 0), (1, 0)).selected_text(&lines), None);

        let mut view = LineView::default();
        view.select_all(&lines);
        assert_eq!(
            view.selected_text(&lines).as_deref(),
            Some("zażółć\n\ngęślą")
        );
    }

    #[test]
    fn finds_words() {
        assert_eq!(word_at("drop my_table;", 7), 5..13);
        assert_eq!(word_at("drop my_table;", 14), 13..14);
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn only_visible_lines_are_laid_out() {
        let viewport = Rect::from_min_size(pos2(0.0, 1_000_012.0), vec2(800.0, 600.0));
        assert_eq!(visible_lines(viewport, 20.0, 1_000_000), 50_000..50_030);
        assert_eq!(visible_lines(viewport, 20.0, 10), 10..10);
    }
}
