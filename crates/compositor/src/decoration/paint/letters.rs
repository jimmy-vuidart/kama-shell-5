//! The letters of the splash screen, shaped one by one so that they can
//! be drawn and animated apart.

use super::*;

/// Source-over of a straight color onto a premultiplied pixel.
/// One letter as coverage, laid out from its pen position on the
/// baseline: its bitmap starts at `(left, top)` from there, in pixels.
#[derive(Debug, Clone, Default)]
pub struct Letter {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub coverage: Vec<u8>,
    /// How far the pen moves after it.
    pub advance: f32,
}

impl Letter {
    /// Gathers the pixels a buffer drew (relative to its top-left corner,
    /// the baseline `baseline` lower).
    fn from_ink(ink: &[(i32, i32, u8)], advance: f32, baseline: i32) -> Self {
        let Some(left) = ink.iter().map(|(x, ..)| *x).min() else {
            return Self {
                advance,
                ..Self::default()
            };
        };
        let top = ink.iter().map(|(_, y, _)| *y).min().unwrap_or(0);
        let right = ink.iter().map(|(x, ..)| *x).max().unwrap_or(left);
        let bottom = ink.iter().map(|(_, y, _)| *y).max().unwrap_or(top);
        let (width, height) = (right - left + 1, bottom - top + 1);
        let mut coverage = vec![0; (width * height) as usize];
        for (x, y, alpha) in ink {
            let index = ((y - top) * width + (x - left)) as usize;
            coverage[index] = coverage[index].max(*alpha);
        }
        Self {
            left,
            top: top - baseline,
            width,
            height,
            coverage,
            advance,
        }
    }
}

impl Painter {
    /// Each letter of `text`, `size` logical pixels high, as coverage `s`
    /// times larger than logical, to be laid out freely (the word of the
    /// startup splash, whose letters close up).
    pub fn letters(&mut self, text: &str, size: f32, s: f32) -> Vec<Letter> {
        let family = self.family.map_or(Family::SansSerif, Family::Name);
        let attrs = Attrs::new().family(family).weight(Weight::NORMAL);
        let metrics = TextMetrics::new(size * s, size * 1.3 * s);
        text.chars()
            .map(|letter| {
                let mut buffer = Buffer::new(&mut self.fonts, metrics);
                buffer.set_wrap(Wrap::None);
                buffer.set_text(&letter.to_string(), &attrs, Shaping::Advanced, None);
                buffer.shape_until_scroll(&mut self.fonts, false);
                let (advance, line_y) = buffer
                    .layout_runs()
                    .next()
                    .map_or((0.0, 0.0), |run| (run.line_w, run.line_y));
                let mut ink = Vec::new();
                buffer.draw(
                    &mut self.fonts,
                    &mut self.glyphs,
                    TextColor::rgba(255, 255, 255, 255),
                    |x, y, w, h, color| {
                        if color.a() == 0 {
                            return;
                        }
                        for dy in 0..h as i32 {
                            for dx in 0..w as i32 {
                                ink.push((x + dx, y + dy, color.a()));
                            }
                        }
                    },
                );
                Letter::from_ink(&ink, advance, line_y.round() as i32)
            })
            .collect()
    }
}
