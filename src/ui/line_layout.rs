//! A line of text in pieces, so that only the ones on screen need to be drawn.
//!
//! A generated script can have lines of many thousands of characters. egui draws a piece of text
//! either completely or not at all, so a long line would cost as much as a whole document.

use std::sync::Arc;

use eframe::egui::{
    Context, Vec2,
    epaint::{
        Galley,
        text::{CharIndex, LayoutJob, cursor::CCursor},
    },
};

/// In characters. A bit more than fits on most screens.
const PIECE: usize = 256;

pub struct LineLayout {
    /// At least one, even if the line is empty.
    pieces: Vec<Piece>,
    width: f32,
}

struct Piece {
    /// Where it starts in the line.
    column: usize,
    x: f32,
    width: f32,
    job: LayoutJob,
}

impl Piece {
    /// Cheap when the piece was also on screen in the last frame, as egui keeps it that long.
    fn galley(&self, ctx: &Context) -> Arc<Galley> {
        ctx.fonts_mut(|fonts| fonts.layout_job(self.job.clone()))
    }
}

impl LineLayout {
    pub fn new(ctx: &Context, job: LayoutJob) -> Self {
        let mut pieces = Vec::new();
        let (mut column, mut x) = (0, 0.0);
        for job in split(job) {
            let mut piece = Piece {
                column,
                x,
                width: 0.0,
                job,
            };
            piece.width = piece.galley(ctx).size().x;
            column += PIECE;
            x += piece.width;
            pieces.push(piece);
        }
        Self { pieces, width: x }
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    /// The pieces between `left` and `right`, and where they go.
    pub fn visible(
        &self,
        ctx: &Context,
        left: f32,
        right: f32,
    ) -> impl Iterator<Item = (f32, Arc<Galley>)> {
        self.pieces
            .iter()
            .skip_while(move |piece| piece.x + piece.width < left)
            .take_while(move |piece| piece.x <= right)
            .map(|piece| (piece.x, piece.galley(ctx)))
    }

    pub fn x_at(&self, ctx: &Context, column: usize) -> f32 {
        let piece = self.last_piece(|piece| piece.column <= column);
        let cursor = CCursor::new(CharIndex(column - piece.column));
        piece.x + piece.galley(ctx).pos_from_cursor(cursor).min.x
    }

    pub fn column_at(&self, ctx: &Context, x: f32) -> usize {
        let piece = self.last_piece(|piece| piece.x <= x);
        let galley = piece.galley(ctx);
        let pos = Vec2::new(x - piece.x, galley.size().y / 2.0);
        piece.column + galley.cursor_from_pos(pos).index.0
    }

    fn last_piece(&self, starts_before: impl Fn(&Piece) -> bool) -> &Piece {
        let after = self.pieces.partition_point(starts_before);
        &self.pieces[after.saturating_sub(1)]
    }
}

fn split(job: LayoutJob) -> Vec<LayoutJob> {
    let mut starts = job.text.char_indices().map(|(byte, _)| byte).step_by(PIECE);
    let mut start = starts.next().unwrap_or(0);
    let mut ends: Vec<usize> = starts.collect();
    if ends.is_empty() {
        return vec![job];
    }
    ends.push(job.text.len());

    let empty = LayoutJob {
        text: String::new(),
        sections: Vec::new(),
        ..job.clone()
    };
    let mut first = 0;
    ends.into_iter()
        .map(|end| {
            let mut piece = empty.clone();
            while job.sections[first].byte_range.end.0 <= start {
                first += 1;
            }
            for section in &job.sections[first..] {
                let from = section.byte_range.start.0.max(start);
                let to = section.byte_range.end.0.min(end);
                if from >= end {
                    break;
                }
                piece.append(&job.text[from..to], 0.0, section.format.clone());
            }
            start = end;
            piece
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Color32, FontId, TextFormat};

    use super::*;

    /// Words in changing colours, with letters of one and two bytes.
    fn line(chars: usize) -> LayoutJob {
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        let text: String = "INSERT 'zażółć', ".chars().cycle().take(chars).collect();
        for (i, word) in text.split_inclusive(' ').enumerate() {
            let color = [Color32::RED, Color32::GREEN, Color32::BLUE][i % 3];
            job.append(
                word,
                0.0,
                TextFormat::simple(FontId::monospace(12.0), color),
            );
        }
        job
    }

    #[test]
    fn splitting_keeps_text_and_colours() {
        let colours = |job: &LayoutJob| -> Vec<(char, Color32)> {
            let sections = job.sections.iter();
            sections
                .flat_map(|section| {
                    let range = section.byte_range.start.0..section.byte_range.end.0;
                    job.text[range].chars().map(|c| (c, section.format.color))
                })
                .collect()
        };
        for chars in [1, PIECE - 1, PIECE, PIECE + 1, 3 * PIECE, 1000] {
            let job = line(chars);
            let pieces = split(job.clone());
            assert_eq!(pieces.len(), chars.div_ceil(PIECE));
            let joined: Vec<_> = pieces.iter().flat_map(colours).collect();
            assert_eq!(joined, colours(&job));
        }
        assert_eq!(split(LayoutJob::default()).len(), 1);
    }

    #[test]
    fn positions_match_the_whole_line() {
        egui_kittest::Harness::new_ui(|ui| {
            let job = line(1000);
            let whole = ui.fonts_mut(|fonts| fonts.layout_job(job.clone()));
            let pieces = LineLayout::new(ui, job);
            assert!((pieces.width() - whole.size().x).abs() < 1.0);
            for column in [0, 1, PIECE - 1, PIECE, PIECE + 1, 700, 1000] {
                let x = whole.pos_from_cursor(CCursor::new(CharIndex(column))).min.x;
                assert!((pieces.x_at(ui, column) - x).abs() < 1.0, "{column}");
                assert_eq!(pieces.column_at(ui, x + 1.0), column);
            }
            assert_eq!(pieces.column_at(ui, -5.0), 0);
            assert_eq!(pieces.column_at(ui, 1e6), 1000);
            let x = pieces.x_at(ui, 2 * PIECE + 10);
            assert_eq!(pieces.visible(ui, x, x + 10.0).count(), 1);
        });
    }
}
