//! Text measurement behind a trait, so fitting and paging logic is testable with a deterministic
//! fake while the real compositor measures with Rune's own text system (OUT-05: identical
//! measurement and drawing code).

use std::ops::Range;

use rune::tok::{Family, TextStyle};

use crate::theme::TextSpec;

/// A text style resolved to concrete pixels for one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub family: Option<String>,
    pub size: f32,
    pub weight: f32,
    pub italic: bool,
    /// Line-height multiplier (`0` = font default).
    pub line_height: f32,
    pub tracking: f32,
    /// Verse-number size relative to `size`.
    pub mark_scale: f32,
}

impl Resolved {
    /// `spec` at `scale` (frame height / 1080), size overridden by `size_px` when given.
    pub fn from_spec(spec: &TextSpec, scale: f32, mark_scale: f32) -> Resolved {
        Resolved {
            family: spec.family.clone(),
            size: spec.size * scale,
            weight: spec.weight,
            italic: spec.italic,
            line_height: spec.line_height,
            tracking: spec.tracking * scale,
            mark_scale,
        }
    }

    pub fn at(&self, size: f32) -> Resolved {
        Resolved { size, ..self.clone() }
    }

    /// The Rune style this resolves to; used by both measurement and drawing.
    pub fn text_style(&self) -> TextStyle {
        let mut s = TextStyle::new(self.size, self.weight).tracking(self.tracking);
        if self.line_height > 0.0 {
            s = s.lh(self.size * self.line_height);
        }
        s = s.family(match &self.family {
            Some(f) => Family::intern(f),
            None => Family::Named(crate::fonts::DEFAULT),
        });
        if self.italic {
            s = s.italic();
        }
        s
    }

    /// Rune spans for inline verse numbers.
    pub fn spans(&self, marks: &[Range<usize>]) -> Vec<rune::Span> {
        marks.iter().map(|m| rune::Span::new(m.start, m.end).size(self.size * self.mark_scale).weight(self.weight.max(600.0))).collect()
    }
}

/// Measures wrapped text: returns `(width, height)` in px when wrapped at `max_width`.
pub trait Measurer {
    fn measure(&self, text: &str, marks: &[Range<usize>], style: &Resolved, max_width: f32) -> (f32, f32);

    /// Number of visual lines (used for the reference's two-line rule).
    fn lines(&self, text: &str, style: &Resolved, max_width: f32) -> usize;
}

/// Rune's text system on the calling thread. Inside a view it uses that window's text system,
/// so a view that fits with it measures exactly as it draws.
#[derive(Clone, Copy, Debug, Default)]
pub struct RuneMeasurer;

impl Measurer for RuneMeasurer {
    fn measure(&self, text: &str, marks: &[Range<usize>], style: &Resolved, max_width: f32) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, 0.0);
        }
        rune::text::measure(text, &style.spans(marks), style.text_style(), Some(max_width.max(1.0)))
    }

    fn lines(&self, text: &str, style: &Resolved, max_width: f32) -> usize {
        if text.is_empty() {
            return 0;
        }
        rune::text::measure_lines(text, style.text_style(), Some(max_width.max(1.0))).len()
    }
}

/// A deterministic monospace measurer for logic tests: every char is `0.5 × size` wide, lines
/// are `line_height × size` tall (1.25 when unset), greedy word wrap.
#[derive(Clone, Copy, Debug, Default)]
pub struct MonoMeasurer;

impl MonoMeasurer {
    fn wrap(text: &str, style: &Resolved, max_width: f32) -> (usize, f32) {
        let cw = style.size * 0.5;
        let per_line = ((max_width / cw).floor() as usize).max(1);
        let (lines, widest) = text.lines().map(|l| Self::wrap_line(l, per_line)).fold((0, 0), |(n, w), (ln, lw)| (n + ln, w.max(lw)));
        (lines, widest as f32 * cw)
    }

    fn wrap_line(text: &str, per_line: usize) -> (usize, usize) {
        let mut lines = 1usize;
        let mut cur = 0usize;
        let mut widest = 0usize;
        for w in text.split_ascii_whitespace() {
            let n = w.chars().count();
            let need = if cur == 0 { n } else { cur + 1 + n };
            if need <= per_line || cur == 0 {
                cur = need;
            } else {
                widest = widest.max(cur);
                lines += 1;
                cur = n;
            }
        }
        (lines, widest.max(cur))
    }
}

impl Measurer for MonoMeasurer {
    fn measure(&self, text: &str, _marks: &[Range<usize>], style: &Resolved, max_width: f32) -> (f32, f32) {
        if text.trim().is_empty() {
            return (0.0, 0.0);
        }
        let (lines, w) = Self::wrap(text, style, max_width);
        let lh = if style.line_height > 0.0 { style.line_height } else { 1.25 };
        (w, lines as f32 * style.size * lh)
    }

    fn lines(&self, text: &str, style: &Resolved, max_width: f32) -> usize {
        if text.trim().is_empty() { 0 } else { Self::wrap(text, style, max_width).0 }
    }
}
