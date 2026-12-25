//! The text of a PDF page and where each character is, for selecting, copying and searching.
//!
//! A PDF holds glyphs with positions, not lines or words: both are worked out here from the gaps.
//! The glyphs keep the order of the file, which for documents from TeX is the order of reading.

use std::ops::Range;

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache,
    InterpreterSettings, Path, TransformExt, TransparencyGroup, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, Point, Rect, Shape, Vec2};
use rune_kit::search::Fold;

/// The reach of a line above and below its base line, in parts of the size of the font.
const ASCENT: f64 = 0.8;
const DESCENT: f64 = 0.25;
/// A gap wider than this part of the size of the font is a space. In two papers from TeX, gaps of 0.12
/// to 0.14 were the rarest: kerning makes smaller ones, and spaces in tight lines larger ones.
const SPACE: f64 = 0.13;
/// A glyph this far off the base line starts a new line. Exponents and indices are closer.
const LEAVES_LINE: f64 = 0.7;
/// The step to the next line ends a paragraph when it is more than this many times the step beside it.
/// In two papers from TeX, few steps were 1.1 to 1.2 times as large: a formula in a line makes smaller
/// differences, and headings, lists and references larger ones.
const APART: f32 = 1.2;
/// A line that starts this far beside the one above, in parts of the size of the font, is indented.
const INDENT: f32 = 0.5;
/// Lines that end within this of the right edge, in parts of the size of the font, are set flush.
const FLUSH: f32 = 0.3;
/// The height of the middle of large operators and brackets above the base line.
const AXIS: f64 = 0.25;
/// The size of a glyph's own coordinates, as `hayro` gives them.
const EM: f64 = 1000.0;

/// A box in parts of the page: left, top, right, bottom, each from 0 to 1.
pub type Area = [f32; 4];

/// A position between two characters of the document: a page, and a byte of its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub page: usize,
    pub at: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Letter {
    /// Where its characters start in the text.
    start: u32,
    /// Its left and right edge, or upper and lower one in a line that runs down.
    area: Area,
}

#[derive(Clone, Debug, PartialEq)]
struct Line {
    letters: Range<usize>,
    /// The bytes of the text, without the end of the line.
    text: Range<usize>,
    area: Area,
    /// Runs across the page, from the left to the right.
    level: bool,
    /// Where its base line is, in parts of the height of the page.
    base: f32,
    /// The size of its font, in parts of the width and of the height of the page.
    em: (f32, f32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words {
    pub text: String,
    letters: Vec<Letter>,
    lines: Vec<Line>,
}

impl Words {
    /// `cache` keeps what pages of `pdf` share, such as fonts.
    pub fn of<'a>(pdf: &'a Pdf, page: usize, cache: &InterpreterCache<'a>) -> Option<Self> {
        let page = pdf.pages().get(page)?;
        let (width, height) = page.render_dimensions();
        let (width, height) = (f64::from(width), f64::from(height));
        let bounds = Rect::new(0.0, 0.0, width, height);
        let start = page.initial_transform(true).to_kurbo();
        let settings = InterpreterSettings::default();
        let mut context = Context::new(start, bounds, cache, pdf.xref(), settings);
        let mut reader = Reader::new(width, height);
        interpret_page(page, &mut context, &mut reader);
        Some(reader.finish())
    }

    /// Adds the line whose text was read last.
    fn add(&mut self, line: Line) {
        let Some(last) = self.lines.last_mut().filter(|l| l.stacks_with(&line)) else {
            self.lines.push(line);
            return;
        };
        // The end of the line between the two goes.
        self.text.remove(last.text.end);
        for letter in &mut self.letters[line.letters.clone()] {
            letter.start -= 1;
        }
        last.letters.end = line.letters.end;
        last.text.end = line.text.end - 1;
        let (a, b) = (last.area, line.area);
        last.area = [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ];
        (last.base, last.em) = (line.base, line.em);
    }

    /// The position that `x`, `y` (parts of the page) is closest to, and whether it is on text.
    pub fn position(&self, x: f32, y: f32) -> Option<(usize, bool)> {
        let away = |from: f32, to: f32, at: f32| (from - at).max(at - to).max(0.0);
        // A line beside the point beats one above or below it.
        let distance = |l: &Line| {
            let (dx, dy) = (away(l.area[0], l.area[2], x), away(l.area[1], l.area[3], y));
            dx + 4.0 * dy
        };
        let line = self
            .lines
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        let (from, to, at) = if line.level { (0, 2, x) } else { (1, 3, y) };
        let letters = &self.letters[line.letters.clone()];
        // In a line that runs up the page, the coordinate falls from letter to letter.
        let falls = letters.first()?.area[from] > letters.last()?.area[from];
        let passed = |l: &&Letter| {
            let middle = (l.area[from] + l.area[to]) / 2.0;
            if falls { at <= middle } else { at >= middle }
        };
        let before = letters.iter().take_while(passed).count();
        let position = match letters.get(before) {
            Some(letter) => letter.start as usize,
            None => line.text.end,
        };
        Some((position, distance(line) == 0.0))
    }

    /// The word around `at`.
    pub fn word(&self, at: usize) -> Range<usize> {
        let Some(line) = self.lines.get(self.line_at(at)) else {
            return at..at;
        };
        let all = line.text.clone();
        let kind = |c: char| (c.is_alphanumeric() || c == '_', c.is_whitespace());
        let text = &self.text[all.clone()];
        let split = at.clamp(all.start, all.end) - all.start;
        let Some(first) = text[split..].chars().next().or(text.chars().next_back()) else {
            return all;
        };
        let same = |c: &char| kind(*c) == kind(first);
        let size = |c: char| c.len_utf8();
        let before: usize = text[..split].chars().rev().take_while(same).map(size).sum();
        let after: usize = text[split..].chars().take_while(same).map(size).sum();
        all.start + split - before..all.start + split + after
    }

    fn line_at(&self, at: usize) -> usize {
        let next = self.lines.partition_point(|l| l.text.end < at);
        next.min(self.lines.len().saturating_sub(1))
    }

    /// The paragraph around `at`. A PDF need not say where one ends, so it is worked out from the
    /// places of the lines, and ends with the page or the column.
    pub fn paragraph(&self, at: usize) -> Range<usize> {
        let this = self.line_at(at);
        if self.lines.is_empty() {
            return at..at;
        }
        let above = (1..=this).rev().take_while(|&i| self.close(i)).count();
        let below = (this + 1..self.lines.len()).take_while(|&i| self.close(i));
        let (first, last) = (this - above, this + below.count());
        let edge = |l: &Line| l.area[2];
        let right = self.lines[first..=last]
            .iter()
            .map(edge)
            .fold(0.0, f32::max);
        let mut start = first;
        let mut end = last;
        for next in first + 1..=last {
            if self.starts(start, next, right) {
                if next > this {
                    end = next - 1;
                    break;
                }
                start = next;
            }
        }
        self.lines[start].text.start..self.lines[end].text.end
    }

    /// The step from the line before line `i` to it, in parts of the size of the font. `None` when it
    /// is not the next line of the same column in the same size.
    fn step(&self, i: usize) -> Option<f32> {
        let (above, line) = (self.lines.get(i.checked_sub(1)?)?, self.lines.get(i)?);
        let em = above.em.1.max(line.em.1);
        let step = (line.base - above.base) / em;
        let alike = above.em.1.min(line.em.1) > 0.85 * em;
        let below = above.area[0] < line.area[2] && line.area[0] < above.area[2];
        let next = above.level && line.level && alike && below && (0.8..3.0).contains(&step);
        next.then_some(step)
    }

    /// Whether line `i` is as close to the one above as the lines around them are.
    fn close(&self, i: usize) -> bool {
        let beside = [i.checked_sub(1), Some(i + 1)];
        let beside = beside.into_iter().flatten().filter_map(|i| self.step(i));
        self.step(i)
            .is_some_and(|step| beside.fold(f32::MAX, f32::min) * APART >= step)
    }

    /// Whether line `next` starts a paragraph, after one from line `first` to the line before it.
    /// `right` is the right edge of the column.
    fn starts(&self, first: usize, next: usize, right: f32) -> bool {
        let (last, line) = (&self.lines[next - 1], &self.lines[next]);
        let em = line.em.0;
        // The second line is indented when the first one hangs out, and the other way round.
        let moved = (line.area[0] - last.area[0]).abs() > INDENT * em;
        if moved && next - first > 1 {
            return true;
        }
        // Among lines set flush, one that ends early is the last. Two of them tell flush lines from
        // ragged ones, of which only the longest reaches the edge.
        let short = |l: &Line| right - l.area[2];
        let before = &self.lines[first..next - 1];
        let flush = before.len() > 1 && before.iter().all(|l| short(l) < FLUSH * em);
        if flush && short(last) > INDENT * em {
            return true;
        }
        // The line above ends early: the first word of this one had room there.
        let text = &self.text[line.text.clone()];
        let word = line.text.start + text.find(' ').unwrap_or(text.len());
        let letters = &self.letters[line.letters.clone()];
        let word = letters.partition_point(|l| (l.start as usize) < word);
        let width = letters[..word].last().map_or(0.0, |l| l.area[2]) - line.area[0];
        self.divided(last).is_none() && SPACE as f32 * em + width < short(last)
    }

    /// A box for each line that `range` of the text covers.
    pub fn areas(&self, range: Range<usize>) -> Vec<Area> {
        let first = self.lines.partition_point(|l| l.text.end <= range.start);
        let covered = |l: &Line| {
            let letters = &self.letters[l.letters.clone()];
            // A letter counts when the range covers any of it: one glyph can be several characters.
            let from = letters.partition_point(|l| (l.start as usize) <= range.start);
            let to = letters.partition_point(|l| (l.start as usize) < range.end);
            let letters = letters.get(from.saturating_sub(1)..to)?;
            let (first, last) = (letters.first()?.area, letters.last()?.area);
            let mut area = l.area;
            let (low, high) = if l.level { (0, 2) } else { (1, 3) };
            area[low] = first[low].min(last[low]);
            area[high] = first[high].max(last[high]);
            Some(area)
        };
        self.lines[first..]
            .iter()
            .take_while(|l| l.text.start < range.end)
            .filter_map(covered)
            .collect()
    }

    /// Where `query` is. The end of a line matches a space, a word divided over two lines is found
    /// with and without its hyphen, and the letters of formulas match those of the keyboard. In Korean
    /// a line can end inside a word without a hyphen, so there its end matches nothing as well.
    pub fn find(&self, query: &str) -> Vec<Range<usize>> {
        let query: String = query.chars().map(typed).collect();
        let mut found = Vec::new();
        for join in [false, true] {
            let (text, map) = self.flowing(join);
            found.extend(Fold::default().find(&text, &query).into_iter().map(|m| {
                let place = |at: usize| {
                    let piece = map[map.partition_point(|p| p.0 <= at) - 1];
                    piece.1 + (at - piece.0)
                };
                // From the last byte, as the next piece may start at the end.
                let end = place(m.end - 1) + 1;
                place(m.start)..self.text.ceil_char_boundary(end)
            }));
            let divided = |i| self.divided(&self.lines[i]).is_some() || self.runs_on(i);
            if !(0..self.lines.len()).any(divided) {
                break;
            }
        }
        found.sort_by_key(|m| (m.start, m.end));
        found.dedup();
        found
    }

    /// The text of a line that ends with a hyphen, without it.
    fn divided(&self, line: &Line) -> Option<&str> {
        self.text[line.text.clone()].strip_suffix(['-', '\u{2010}', '\u{ad}'])
    }

    /// Whether line `i` may end inside a word that has no hyphen: it ends with a letter of a script
    /// that is broken at any syllable, and the next line starts with one.
    fn runs_on(&self, i: usize) -> bool {
        let text = |i: usize| self.lines.get(i).map(|l| &self.text[l.text.clone()]);
        let last = text(i).and_then(|t| t.chars().next_back());
        let next = text(i + 1).and_then(|t| t.chars().next());
        let breaks =
            |c| matches!(c, '가'..='힣' | '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}');
        last.is_some_and(breaks) && next.is_some_and(breaks)
    }

    /// The text with its lines joined, and its pieces: where each starts there, and in the text of
    /// the page. `join` joins the words that are divided between lines.
    fn flowing(&self, join: bool) -> (String, Vec<(usize, usize)>) {
        let mut text = String::with_capacity(self.text.len());
        let mut map = vec![(0, 0)];
        for (i, line) in self.lines.iter().enumerate() {
            let start = line.text.start;
            map.push((text.len(), start));
            let divided = self.divided(line);
            let body = divided.filter(|_| join);
            for (at, c) in body.unwrap_or(&self.text[line.text.clone()]).char_indices() {
                let typed = typed(c);
                if typed != c {
                    // The two differ in length, so the next character starts a piece as well.
                    map.push((text.len(), start + at));
                    map.push((text.len() + typed.len_utf8(), start + at + c.len_utf8()));
                }
                text.push(typed);
            }
            if divided.is_none() && !(join && self.runs_on(i)) {
                text.push(' ');
            }
        }
        (text, map)
    }
}

impl Line {
    /// Whether `self` is the upper or lower part of what `next` starts with, as in a fraction: it is
    /// smaller, and closer than lines of text are.
    fn stacks_with(&self, next: &Line) -> bool {
        let em = next.em.1;
        let starts = self.area[0] - next.em.0 < next.area[0] && next.area[0] < self.area[2];
        self.level
            && next.level
            && self.em.1 < 0.85 * em
            && (next.base - self.base).abs() < LEAVES_LINE as f32 * em
            && starts
            && self.area[2] < next.area[2]
    }
}

/// The letter or digit of the keyboard for one of a formula: `x` for the italic `𝑥`.
fn typed(c: char) -> char {
    let from = |first: char, i: u32| char::from_u32(first as u32 + i).unwrap_or(c);
    match c as u32 {
        0x210e => 'h',
        code @ 0x1d400..=0x1d6a3 => match (code - 0x1d400) % 52 {
            i @ 0..=25 => from('A', i),
            i => from('a', i - 26),
        },
        code @ 0x1d6a8..=0x1d7c9 => match (code - 0x1d6a8) % 58 {
            i @ (0..=16 | 18..=24) => from('Α', i),
            i @ 26..=50 => from('α', i - 26),
            _ => c,
        },
        code @ 0x1d7ce..=0x1d7ff => from('0', (code - 0x1d7ce) % 10),
        _ => c,
    }
}

/// The line that is being read.
struct Open {
    /// The index of its first letter.
    first: usize,
    start: usize,
    /// Where the last letter ended, on the base line.
    end: Point,
    /// The direction of the line, of length 1.
    along: Vec2,
    /// The size of its largest glyph, and where that glyph is on the base line.
    size: f64,
    on: Point,
    area: Rect,
}

struct Reader {
    width: f64,
    height: f64,
    words: Words,
    line: Option<Open>,
    /// The number of glyphs and the place of the first in the last run.
    last: Option<(usize, Point)>,
}

impl Reader {
    fn new(width: f64, height: f64) -> Self {
        Reader {
            width,
            height,
            words: Words::default(),
            line: None,
            last: None,
        }
    }

    fn part(&self, area: Rect) -> Area {
        let part = |v: f64, of: f64| (v / of).clamp(0.0, 1.0) as f32;
        [
            part(area.x0, self.width),
            part(area.y0, self.height),
            part(area.x1, self.width),
            part(area.y1, self.height),
        ]
    }

    fn end_line(&mut self) {
        let Some(line) = self.line.take() else { return };
        let end = self.words.text.trim_end_matches(' ').len().max(line.start);
        self.words.text.truncate(end);
        let area = self.part(line.area);
        let line = Line {
            letters: line.first..self.words.letters.len(),
            text: line.start..end,
            area,
            level: line.along.x.abs() >= line.along.y.abs(),
            base: (line.on.y / self.height) as f32,
            em: (
                (line.size / self.width) as f32,
                (line.size / self.height) as f32,
            ),
        };
        self.words.add(line);
        self.words.text.push('\n');
    }

    fn glyph(&mut self, glyph: &Glyph<'_>, place: Affine) {
        let advance = match glyph {
            Glyph::Outline(g) => g.advance_width().map_or(0.5 * EM, f64::from),
            Glyph::Type3(g) => f64::from(g.advance_width()),
        };
        let letters = characters(glyph.as_unicode());
        let base = base(glyph, &letters);
        let from = place * Point::new(0.0, base);
        let to = place * Point::new(advance, base);
        let up = place * Point::new(0.0, base + EM) - from;
        let size = up.hypot();
        let outside = from.x < -size
            || from.y < -size
            || from.x > self.width + size
            || from.y > self.height + size;
        if !size.is_finite() || size == 0.0 || !(to - from).hypot().is_finite() || outside {
            return;
        }
        let along = place * Point::new(1.0, base) - from;
        let along = along / along.hypot().max(f64::MIN_POSITIVE);
        let mut space = false;
        if let Some(line) = &self.line {
            let size = size.max(line.size);
            let ahead = (from - line.end).dot(line.along);
            // From the base line, as an index can follow an exponent.
            let aside = (from - line.on).cross(line.along).abs();
            let turned = line.along.dot(along) < 0.9;
            if turned || aside > LEAVES_LINE * size || ahead < -1.5 * size {
                self.end_line();
            } else {
                space = ahead > SPACE * size;
            }
        }
        if letters.trim().is_empty() {
            // A space of the file. A gap shows it as well, unless the next glyph overlaps it.
            if self.line.is_some() && !self.words.text.ends_with(' ') {
                self.words.text.push(' ');
            }
            if let Some(line) = &mut self.line {
                line.end = to;
            }
            return;
        }
        if space && !self.words.text.ends_with(' ') {
            self.words.text.push(' ');
        }
        let area = Rect::from_points(from + up * ASCENT, to - up * DESCENT);
        let line = self.line.get_or_insert(Open {
            first: self.words.letters.len(),
            start: self.words.text.len(),
            end: to,
            along,
            size,
            on: from,
            area,
        });
        line.end = to;
        if size > line.size {
            (line.size, line.on) = (size, from);
        }
        line.area = line.area.union(area);
        let area = self.part(area);
        self.words.letters.push(Letter {
            start: self.words.text.len() as u32,
            area,
        });
        self.words.text.push_str(&letters);
    }

    fn finish(mut self) -> Words {
        self.end_line();
        self.words.text.pop();
        self.words
    }
}

/// The height of the base line in a glyph's own coordinates. It is 0, except in the large operators
/// and brackets of TeX, which hang below their origin: their middle is on the axis of the formula.
fn base(glyph: &Glyph<'_>, letters: &str) -> f64 {
    let large = |c: char| {
        matches!(
            c,
            '(' | ')' | '[' | ']' | '{' | '}' | '|' | '/' | '\u{fffd}' | '‖' | '⟨' | '⟩'
        ) || matches!(c, '∏'..='∑' | '√' | '∫'..='∳' | '⋀'..='⋃' | '⌈'..='⌋' | '⨀'..='⨆')
    };
    match glyph {
        Glyph::Outline(g) if letters.starts_with(large) => {
            let shape = g.outline().bounding_box();
            let hangs = shape.y1 < 0.1 * EM && shape.y0 < -0.5 * EM;
            if hangs {
                shape.center().y - AXIS * EM
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

/// What a glyph stands for. One that the file gives no character for shows as `�`, so that a copy
/// does not hide that something is missing. Joined letters come apart, as they are typed.
fn characters(unicode: Option<BfString>) -> String {
    let text = match unicode {
        Some(BfString::Char(c)) => c.to_string(),
        Some(BfString::String(s)) => s,
        None => return '\u{fffd}'.to_string(),
    };
    let apart = |c: char| match c {
        '\u{fb00}' => "ff".to_owned(),
        '\u{fb01}' => "fi".to_owned(),
        '\u{fb02}' => "fl".to_owned(),
        '\u{fb03}' => "ffi".to_owned(),
        '\u{fb04}' => "ffl".to_owned(),
        // Marks a form of the character before it, and shows nothing itself.
        '\u{fe00}'..='\u{fe0f}' => String::new(),
        c if c.is_whitespace() || c.is_control() => " ".to_owned(),
        c => c.to_string(),
    };
    text.chars().map(apart).collect()
}

impl Device<'_> for Reader {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: DrawProps<'_>, mode: &DrawMode) {
        let glyphs = run.glyphs();
        let Some(first) = glyphs.first() else { return };
        // Letters that are filled and outlined come twice.
        let this = (
            glyphs.len(),
            props.transform * first.transform() * Point::ZERO,
        );
        if matches!(mode, DrawMode::Stroke(_)) && self.last == Some(this) {
            return;
        }
        self.last = Some(this);
        for glyph in glyphs {
            self.glyph(glyph, props.transform * glyph.transform());
        }
    }

    fn draw_path(&mut self, _: &Path, _: DrawProps<'_>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: TransparencyGroup<'_>) {}
    fn draw_image(&mut self, _: Image<'_, '_>, _: ImageDrawProps<'_>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::pdf_with;

    fn read(contents: &[&str]) -> Vec<Words> {
        let pdf = Pdf::new(pdf_with(contents)).ok().unwrap();
        let cache = InterpreterCache::new();
        (0..contents.len())
            .map(|i| Words::of(&pdf, i, &cache).unwrap())
            .collect()
    }

    /// Two lines, the first with a gap in place of a space, and a word divided between them.
    const LINES: &str = "BT /F 10 Tf 20 80 Td [(Flow) -300 (shop) 50 (s time-)] TJ \
                         0 -12 Td (indexed opti-) Tj 0 -12 Td (mal) Tj ET";

    #[test]
    fn lines_and_spaces_come_from_the_gaps() {
        let words = &read(&[LINES])[0];
        assert_eq!(words.text, "Flow shops time-\nindexed opti-\nmal");
        // 20 of 200 points from the left, and the base line 20 of 100 from the top.
        let area = words.areas(0..4)[0];
        assert!((area[0] - 0.1).abs() < 0.001, "{area:?}");
        assert!(area[1] < 0.2 && area[3] > 0.2, "{area:?}");
        assert_eq!(words.areas(0..words.text.len()).len(), 3);
        assert_eq!(words.areas(3..3).len(), 0);
    }

    #[test]
    fn finds_words_across_lines() {
        let words = &read(&[LINES])[0];
        let find = |query: &str| -> Vec<&str> {
            let found = words.find(query);
            found.into_iter().map(|m| &words.text[m]).collect()
        };
        assert_eq!(find("SHOPS"), ["shops"]);
        assert_eq!(find("time-indexed"), ["time-\nindexed"]);
        assert_eq!(find("optimal"), ["opti-\nmal"]);
        assert_eq!(find("indexed opti"), ["indexed opti"]);
        assert_eq!(find("e"), ["e", "e", "e"]);
        assert!(find("absent").is_empty() && find("").is_empty());
    }

    /// Lines in a font of size 0.01 with letters 0.005 wide: the left edge, the base line, the text.
    fn placed(lines: &[(f32, f32, &str)]) -> Words {
        let mut words = Words::default();
        for &(left, base, text) in lines {
            let (first, start) = (words.letters.len(), words.text.len());
            for (i, (at, _)) in text.char_indices().enumerate() {
                let x = left + 0.005 * i as f32;
                words.letters.push(Letter {
                    start: (start + at) as u32,
                    area: [x, base - 0.008, x + 0.005, base + 0.002],
                });
            }
            let right = left + 0.005 * text.chars().count() as f32;
            words.text.push_str(text);
            words.lines.push(Line {
                letters: first..words.letters.len(),
                text: start..words.text.len(),
                area: [left, base - 0.008, right, base + 0.002],
                level: true,
                base,
                em: (0.01, 0.01),
            });
            words.text.push('\n');
        }
        words.text.pop();
        words
    }

    #[test]
    fn finds_korean_words_across_lines() {
        let words = placed(&[
            (0.1, 0.10, "낡은 글자의 부"),
            (0.1, 0.12, "호의 새 문단"),
            (0.1, 0.14, "끝"),
        ]);
        for (query, found) in [("부호의", "부\n호의"), ("새 문단 끝", "새 문단\n끝")]
        {
            let at = words.find(query);
            assert_eq!(at.len(), 1, "{query}");
            assert_eq!(&words.text[at[0].clone()], found);
        }
        assert_eq!(words.find("문").len(), 1);
    }

    /// The line after it is one of its own.
    #[test]
    fn a_line_can_start_with_a_fraction() {
        let page = "BT /F 7 Tf 20 64 Td (1) Tj 0 -7.3 Td (2) Tj /F 10 Tf 5 3.4 Td (sint) Tj \
                    -5 -12 Td (labore) Tj ET";
        let words = &read(&[page])[0];
        assert_eq!(words.text, "12sint\nlabore");
        assert_eq!(words.find("labore")[0], 7..13);
        assert_eq!(words.areas(0..words.text.len()).len(), 2);
    }

    #[test]
    fn letters_of_formulas_match_the_keyboard() {
        let words = placed(&[(0.1, 0.1, "a 𝐶max ≥ 𝜏𝑖𝑗 + ℎ𝟎𝐀𝑧 b")]);
        for (query, found) in [
            ("cmax", "𝐶max"),
            ("τij", "𝜏𝑖𝑗"),
            ("h0Az b", "ℎ𝟎𝐀𝑧 b"),
            ("𝐶", "𝐶"),
        ] {
            let at = words.find(query);
            assert_eq!(at.len(), 1, "{query}");
            assert_eq!(&words.text[at[0].clone()], found);
        }
    }

    /// Each line is one paragraph or part of one: a number is that of its paragraph.
    #[test]
    fn paragraphs_come_from_the_places_of_the_lines() {
        let check = |what: &str, lines: &[(usize, f32, f32, &str)]| {
            let placed_lines: Vec<_> = lines.iter().map(|&(_, x, y, t)| (x, y, t)).collect();
            let words = placed(&placed_lines);
            for line in &words.lines {
                let found = words.paragraph(line.text.start);
                let mut numbers = Vec::new();
                for (l, given) in words.lines.iter().zip(lines) {
                    let inside = found.start <= l.text.start && l.text.end <= found.end;
                    numbers.push((inside, given.0));
                }
                let at = words.lines.iter().position(|l| l == line).unwrap();
                let all = numbers.iter().all(|n| n.0 == (n.1 == lines[at].0));
                assert!(all, "{what}, line {at}: {:?}", &words.text[found]);
            }
        };
        let full = "words up to the edge";
        let indented = [
            (1, 0.12, 0.10, "words to the edge"),
            (1, 0.10, 0.12, full),
            (1, 0.10, 0.14, full),
            (2, 0.12, 0.16, "words to the edge"),
            (2, 0.10, 0.18, full),
            (2, 0.10, 0.20, "end."),
            (3, 0.10, 0.22, full),
        ];
        check("an indented line after a full one", &indented);
        let headed = [
            (1, 0.10, 0.10, "1. a heading too long"),
            (2, 0.10, 0.13, full),
            (2, 0.10, 0.15, full),
            (2, 0.10, 0.17, "words up to edge."),
            (3, 0.10, 0.19, full),
            (4, 0.10, 0.22, full),
        ];
        check("a gap, and flush lines", &headed);
        let hanging = [
            (1, 0.10, 0.10, "Name (2020) a long title"),
            (1, 0.12, 0.12, "of a paper that fills"),
            (2, 0.10, 0.14, "Name (2021) a long title"),
            (2, 0.12, 0.16, "end."),
        ];
        check("hanging lines", &hanging);
        let columns = [
            (1, 0.10, 0.80, full),
            (1, 0.10, 0.82, full),
            (2, 0.50, 0.10, full),
            (2, 0.50, 0.12, "opti-"),
            (2, 0.50, 0.14, "mal"),
        ];
        check("columns, and a divided word", &columns);
        let ragged = [
            (1, 0.10, 0.10, "a title of three lines"),
            (1, 0.10, 0.12, "with ragged ends"),
            (1, 0.10, 0.14, "scheduling"),
        ];
        check("ragged lines", &ragged);
    }

    #[test]
    fn a_point_gives_the_closest_letter() {
        let words = &read(&[LINES])[0];
        let at = |x, y| words.position(x, y).unwrap();
        assert_eq!(at(0.0, 0.0), (0, false));
        assert_eq!(at(0.101, 0.19), (0, true));
        let end = words.text.find('\n').unwrap();
        assert_eq!(at(0.99, 0.19), (end, false));
        assert_eq!(at(0.99, 0.99), (words.text.len(), false));
        assert_eq!(&words.text[words.word(6)], "shops");
        assert_eq!(&words.text[words.word(words.text.len())], "mal");
        let empty = Words::default();
        assert_eq!(empty.position(0.5, 0.5), None);
        assert_eq!((empty.word(0), empty.paragraph(0)), (0..0, 0..0));
    }

    /// An index that is set back below an exponent is further from it than a line may reach.
    #[test]
    fn an_index_below_an_exponent_stays_in_the_line() {
        let page = "BT /F 10 Tf 20 60 Td (S) Tj /F 7 Tf 4.5 Ts (c) Tj \
                    -3 Ts [500 (i)] TJ /F 10 Tf 0 Ts ( p) Tj ET";
        assert_eq!(read(&[page])[0].text, "Sci p");
    }

    /// Text that runs up the page, and text that is drawn twice to look bold.
    #[test]
    fn turned_and_outlined_text_is_read_once() {
        let words = &read(&["BT /F 10 Tf 2 Tr 0 1 -1 0 50 20 Tm (Up here) Tj ET"])[0];
        assert_eq!(words.text, "Up here");
        let area = words.areas(0..2)[0];
        assert!(area[1] > 0.6 && area[3] > 0.79, "{area:?}");
        assert_eq!(words.position(0.24, 0.8), Some((0, true)));
        assert_eq!(words.position(0.24, 0.0), Some((words.text.len(), false)));
    }

    #[test]
    #[ignore = "prints the text of a file"]
    fn prints_the_text() {
        let path =
            std::env::var("NATJANG_PDF").expect("Set NATJANG_PDF to the path of a PDF file.");
        let pdf = Pdf::new(std::fs::read(path).unwrap()).ok().unwrap();
        let start = std::time::Instant::now();
        let cache = InterpreterCache::new();
        let pages: Vec<Words> = (0..pdf.pages().len())
            .filter_map(|i| Words::of(&pdf, i, &cache))
            .collect();
        let read = start.elapsed();
        let query = std::env::var("NATJANG_QUERY").unwrap_or("dolor".to_owned());
        let start = std::time::Instant::now();
        let found: usize = pages.iter().map(|p| p.find(&query).len()).sum();
        let searched = start.elapsed();
        for (i, page) in pages.iter().enumerate() {
            println!("=== {}", i + 1);
            let mut at = 0;
            while at < page.text.len() {
                let paragraph = page.paragraph(at);
                at = paragraph.end + 1;
                println!("{}\n", &page.text[paragraph]);
            }
        }
        let letters: usize = pages.iter().map(|p| p.letters.len()).sum();
        println!(
            "=== {} pages, {letters} letters read in {read:?}; {query}: {found} in {searched:?}",
            pages.len()
        );
    }
}
