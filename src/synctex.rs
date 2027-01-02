//! Map PDF coordinates to TeX source lines and back.
//!
//! TeX records positions and source lines for boxes, spaces, and kerns in a `.synctex.gz` file,
//! usually next to the PDF. A space after a word usually identifies the line where the word ends.
//! TeX can assign the last source line of the paragraph to line-end spaces and gaps between Korean
//! syllables. To estimate the source line of a word, use the smallest relevant line number to its
//! right.
//!
//! TeX does not know about rotation: packages such as graphics and rotating turn a box with commands
//! for the PDF, and SyncTeX records its contents as if they were level. [`turn`] recognizes these
//! boxes by their sizes.

pub mod discover;
mod outputs;
use outputs::Target;
pub(crate) use outputs::visibility;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use flate2::read::GzDecoder;
use hayro::hayro_interpret::TransformExt;
use hayro::hayro_syntax::page;
use hayro::kurbo::{Affine, Point, Rect};

use crate::app::Wake;
use crate::language;
use crate::source::{Loaded, Location, load};
use crate::ssh;

/// Files up to this size are read. Unpacked, one may be [`UNPACKED`] bytes large.
const PACKED: u64 = 64 << 20;
const UNPACKED: u64 = 512 << 20;
/// TeX units per PDF point.
const UNITS: f64 = 65_781.76;

/// A box in points of the page: left, top, right, bottom.
pub type Area = [f32; 4];

/// Limit the vertical extent of a line above and below its baseline. A container box can span the
/// full page height.
const ABOVE: f64 = 9.0;
const BELOW: f64 = 3.0;

/// A part of a printed line that comes from the same line of the source.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    /// The printed line it is in.
    line: usize,
    left: f32,
    right: f32,
    file: u32,
    /// The lines of the source it can come from. They differ only at the end of a printed line, where
    /// no space tells the line of the last word.
    from: u32,
    to: u32,
    /// In the header or the footer, or in a box around columns. They have the line that TeX read while
    /// it finished the page.
    frame: bool,
}

#[derive(Default)]
struct Page {
    lines: Vec<Placed>,
    pieces: Vec<Piece>,
}

/// A printed line. Its area is where TeX put it, and `turn` leads from there to the page.
struct Placed {
    area: Area,
    turn: Affine,
}

impl Placed {
    /// Where TeX put what is at a point of the page.
    fn before_turn(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let at = self.turn.inverse() * Point::new(x.into(), y.into());
        (at.x as f32, at.y as f32)
    }

    /// The area on the page of a part of the line, from its left to its right end.
    fn part(&self, [left, right]: [f32; 2]) -> Area {
        let [_, top, _, bottom] = self.area;
        let [x0, y0, x1, y1] = [left, top, right, bottom].map(f64::from);
        let area = self.turn.transform_rect_bbox(Rect { x0, y0, x1, y1 });
        [area.x0, area.y0, area.x1, area.y1].map(|v| v as f32)
    }
}

/// A horizontal box in a vertical one: a printed line, or a box around some.
struct Line {
    area: Area,
    turn: Affine,
    base: f64,
    /// The file and the line that TeX read when it made the box. For the lines of a paragraph, this is
    /// the last line of the paragraph.
    made: (u32, u32),
    /// The number of the first box after those inside this one.
    end: usize,
    marks: Vec<Mark>,
}

/// A space, a kern or the end of a box: where it is, its file and its line.
#[derive(Clone, Copy)]
struct Mark {
    x: f32,
    at: (u32, u32),
    /// Ends a letter or a word, and has the line of the one before.
    passed: bool,
}

/// A box that TeX has not closed yet, in points where TeX put it. A box that cannot be read is at the
/// origin and has no size.
#[derive(Clone, Copy, Default)]
struct Open {
    /// The left end of the baseline.
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    depth: f64,
    /// The printed line it is in, and whether the box is that line. A vertical box starts new ones.
    line: Option<(usize, bool)>,
    /// Leads to the page.
    turn: Affine,
    /// Whether this box is turned, and not only one around it.
    turned: bool,
}

impl Open {
    fn tall(&self) -> f64 {
        self.height + self.depth
    }
}

/// Recognize a box that a package has turned by 90 degrees. Return the rotation, and the width of the
/// box.
///
/// The packages set the width of such a box to 0 and put it into one of the size it has after the
/// rotation. `outer` is the boxes around `inner`, the closest one last.
fn turn(outer: &[Open], inner: &Open) -> Option<(Affine, f64)> {
    let same = |a: f64, b: f64| (a - b).abs() < 0.01;
    let parent = outer.last()?;
    // Text that runs up starts at the bottom of the box around it, and text that runs down at the top.
    let runs_up = |around: &Open| {
        let up = same(inner.y, around.y + around.depth);
        (up || same(inner.y, around.y - around.height)).then_some(up)
    };
    let sized = parent.tall() > 0.0 && inner.tall() > 0.0;
    let (up, width) = if inner.width == 0.0 && sized && same(parent.width, inner.tall()) {
        let up = runs_up(parent)?;
        let beside = if up { inner.height } else { inner.depth };
        (
            same(inner.x, parent.x + beside).then_some(up)?,
            parent.tall(),
        )
    } else if inner.width > 0.0
        && [parent.width, parent.height, parent.depth] == [0.0; 3]
        && [parent.x, parent.y] == [inner.x, inner.y]
    {
        // For sidewaystable and sidewaysfigure, rotating also sets the height to 0. These are as wide
        // as the text of a page is high.
        let around = outer.iter().rev().take_while(|o| !o.turned);
        let mut around = around.filter(|o| same(o.tall(), inner.width));
        (runs_up(around.next()?)?, inner.width)
    } else {
        return None;
    };
    let (x, y) = (inner.x, inner.y);
    let turn = match up {
        true => [0.0, -1.0, 1.0, 0.0, x - y, y + x],
        false => [0.0, 1.0, -1.0, 0.0, x + y, y - x],
    };
    Some((Affine::new(turn), width))
}

/// Lead from the points of TeX, which start at the top left corner of the paper, to the page as it is
/// shown. A PDF can show a page turned, as pdflscape does, and cut off its margins.
pub fn shown(page: &page::Page<'_>) -> Affine {
    let paper = page.media_box();
    let to_pdf = Affine::new([1.0, 0.0, 0.0, -1.0, paper.x0, paper.y1]);
    page.initial_transform(true).to_kurbo() * to_pdf
}

/// Parsed SyncTeX data.
#[derive(Default)]
pub struct Sync {
    files: HashMap<u32, String>,
    /// The file that TeX was started with.
    main: String,
    pages: BTreeMap<usize, Page>,
    /// Source file locations by SyncTeX file ID.
    places: HashMap<u32, Location>,
}

/// A place in the source.
#[derive(Clone, Debug)]
pub struct Origin {
    pub file: Location,
    /// First and last candidate source lines, both zero-based.
    pub lines: (usize, usize),
    pub words: Around,
}

/// The word at a point of a page, and the words beside it.
#[derive(Clone, Debug, Default)]
pub struct Around {
    word: String,
    /// The closest ones first.
    before: Vec<String>,
    after: Vec<String>,
}

/// How many words on each side are compared.
const BESIDE: usize = 3;
/// Maximum search distance in lines on either side of the line reported by SyncTeX.
const REACH: usize = 100;

/// Return the byte ranges of consecutive alphanumeric characters.
fn words(text: &str) -> impl DoubleEndedIterator<Item = Range<usize>> + Clone {
    let pieces = text.split(|c: char| !c.is_alphanumeric());
    let pieces = pieces.filter(|w| !w.is_empty());
    pieces.map(move |w| {
        let start = w.as_ptr() as usize - text.as_ptr() as usize;
        start..start + w.len()
    })
}

impl Around {
    /// Collect the word at byte offset `at` and its neighbors. The offset can also point to the
    /// end of the word.
    pub fn new(text: &str, at: usize) -> Self {
        let is = |w: &Range<usize>| w.start <= at && at <= w.end;
        let Some(word) = words(text).find(is) else {
            return Self::default();
        };
        let take = |w: Range<usize>| text[w].to_owned();
        Self {
            before: words(&text[..word.start])
                .rev()
                .take(BESIDE)
                .map(take)
                .collect(),
            after: words(&text[word.end..])
                .take(BESIDE)
                .map(|w| text[word.end..][w].to_owned())
                .collect(),
            word: text[word].to_owned(),
        }
    }
}

impl Sync {
    pub fn parse(text: &str) -> Self {
        let mut sync = Sync::default();
        let (mut unit, mut magnification) = (1.0, 1000.0);
        let mut offset = (0.0, 0.0);
        let mut open: Vec<Open> = Vec::new();
        let mut lines: Vec<Line> = Vec::new();
        // The number of the page, and the line that TeX read when it finished the page.
        let mut page: Option<(usize, Option<(u32, u32)>)> = None;
        let mut last_y = 0.0;
        for record in text.lines() {
            if let Some(input) = record.strip_prefix("Input:") {
                if let Some((number, path)) = input.split_once(':')
                    && let Ok(number) = number.parse()
                {
                    if sync.files.is_empty() {
                        sync.main = path.to_owned();
                    }
                    sync.files.insert(number, path.to_owned());
                }
                continue;
            }
            let setting = |name: &str| record.strip_prefix(name)?.trim().parse::<f64>().ok();
            if page.is_none() {
                unit = setting("Unit:").unwrap_or(unit);
                magnification = setting("Magnification:").unwrap_or(magnification);
                offset.0 = setting("X Offset:").unwrap_or(offset.0);
                offset.1 = setting("Y Offset:").unwrap_or(offset.1);
            }
            let mut rest = record.chars();
            let Some(kind) = rest.next() else { continue };
            match kind {
                '{' => {
                    let number = rest.as_str().parse::<usize>().unwrap_or(0);
                    page = Some((number.saturating_sub(1), None));
                    open.clear();
                }
                '}' => {
                    if let Some((number, made)) = page.take() {
                        let lines = std::mem::take(&mut lines);
                        sync.pages.insert(number, Page::new(&lines, made));
                    }
                }
                ')' | ']' => {
                    if let Some((line, true)) = open.pop().and_then(|o| o.line) {
                        lines[line].end = lines.len();
                    }
                }
                '(' | '[' | 'h' | 'x' | 'k' | 'g' | '$' | 'r' => {
                    let Some((_, made)) = &mut page else { continue };
                    let Some(node) = Node::parse(rest.as_str(), &mut last_y) else {
                        if matches!(kind, '(' | '[') {
                            open.push(Open::default());
                        }
                        continue;
                    };
                    let scale = unit * magnification / 1000.0 / UNITS;
                    let x = (node.x + offset.0) * scale;
                    let around = open.last().copied().unwrap_or_default();
                    if !matches!(kind, '(' | '[') {
                        if let Some((line, _)) = around.line {
                            lines[line].marks.push(Mark {
                                x: x as f32,
                                at: node.at,
                                passed: kind == 'x',
                            });
                        }
                        continue;
                    }
                    let [width, height, depth] = node.size.map(|v| v * scale);
                    let mut inner = Open {
                        x,
                        y: (node.y + offset.1) * scale,
                        width,
                        height,
                        depth,
                        turn: around.turn,
                        ..Open::default()
                    };
                    if let Some((turn, width)) = turn(&open, &inner) {
                        inner.width = width;
                        inner.turn = around.turn * turn;
                        inner.turned = true;
                    }
                    if kind == '[' {
                        made.get_or_insert(node.at);
                    } else if let (Some((line, _)), false) = (around.line, inner.turned) {
                        inner.line = Some((line, false));
                    } else {
                        inner.line = Some((lines.len(), true));
                        let Open { y, width, .. } = inner;
                        let area = [x, y - height, x + width, y + depth];
                        lines.push(Line {
                            area: area.map(|v| v as f32),
                            turn: inner.turn,
                            base: y,
                            made: node.at,
                            end: usize::MAX,
                            marks: Vec::new(),
                        });
                    }
                    open.push(inner);
                }
                _ => {}
            }
        }
        sync
    }

    /// Return the source file ID and candidate line numbers for the selected PDF position. Line
    /// numbers start at 1.
    fn at(&self, page: usize, x: f32, y: f32) -> Option<(u32, u32, u32)> {
        let page = self.pages.get(&page)?;
        let away = |from: f32, to: f32, at: f32| (from - at).max(at - to).max(0.0);
        // Weight vertical distance four times as heavily as horizontal distance. Break ties by
        // choosing the smaller box.
        let rank = |line: usize| {
            let (a, (x, y)) = (page.lines[line].area, page.lines[line].before_turn((x, y)));
            let distance = away(a[0], a[2], x) + 4.0 * away(a[1], a[3], y);
            (distance, (a[2] - a[0]) * (a[3] - a[1]))
        };
        let line = page.pieces.iter().map(|p| p.line).min_by(|&a, &b| {
            let (a, b) = (rank(a), rank(b));
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
        })?;
        let mut pieces = page.pieces.iter().filter(|p| p.line == line);
        let last = pieces.clone().next_back();
        let x = page.lines[line].before_turn((x, y)).0;
        let piece = pieces.find(|p| x < p.right).or(last)?;
        Some((piece.file, piece.from, piece.to))
    }

    /// The files that text on the pages comes from.
    fn used(&self) -> BTreeSet<u32> {
        let pieces = self.pages.values().flat_map(|p| &p.pieces);
        pieces.map(|p| p.file).collect()
    }

    /// Prefer the path recorded by TeX. If it no longer exists, resolve the relative path
    /// from the build directory or, for a PDF opened directly, from its parent directory.
    fn locate(
        &mut self,
        base: &Location,
        exist: impl FnOnce(&[Location]) -> Result<Vec<bool>, String>,
    ) -> Result<(), String> {
        let folder = |p: &str| p.rfind(['/', '\\']).map_or(0, |i| i + 1);
        let root = &self.main[..folder(&self.main)];
        let mut places = Vec::new();
        for file in self.used() {
            let Some(path) = self.files.get(&file) else {
                continue;
            };
            let (given, below) = if is_absolute(path) {
                (path.clone(), relative(root, path))
            } else {
                (format!("{root}{path}"), path.clone())
            };
            let given = match base {
                Location::Local(_) => {
                    let path = Path::new(&given);
                    // A path of a server is not absolute on Windows.
                    path.is_absolute().then(|| Location::Local(path.into()))
                }
                Location::Remote { host, .. } => Location::remote(host, &given),
            };
            let fallback = base.join(&below).normal();
            places.push((
                file,
                given.map_or(fallback.clone(), Location::normal),
                fallback,
            ));
        }
        let given: Vec<_> = places.iter().map(|p| p.1.clone()).collect();
        // Avoid an SSH request when every fallback resolves to the recorded path.
        let there = if places.iter().all(|p| p.1 == p.2) {
            vec![true; places.len()]
        } else {
            exist(&given)?
        };
        let places = places.into_iter().zip(there);
        self.places = places
            .map(|((file, given, fallback), there)| (file, if there { given } else { fallback }))
            .collect();
        Ok(())
    }

    /// Find the source location for a PDF point. Measure coordinates in points from the top
    /// left of the page.
    pub fn origin(&self, page: usize, at: (f32, f32), words: Around) -> Option<Origin> {
        let (file, from, to) = self.at(page, at.0, at.1)?;
        let line = |n: u32| (n as usize).saturating_sub(1);
        Some(Origin {
            file: self.places.get(&file)?.clone(),
            lines: (line(from), line(to)),
            words,
        })
    }

    /// Whether text on the pages comes from this file.
    pub fn has(&self, file: &Location) -> bool {
        self.places.values().any(|p| p.same(file))
    }

    /// Find PDF regions for a zero-based source line. For an unmapped line within the mapped
    /// range, use the next mapped line. Return no regions outside that range.
    pub fn areas(&self, file: &Location, line: usize) -> Vec<(usize, Area)> {
        let line = line as u32 + 1;
        // A file that is read twice has two numbers.
        let places = self.places.iter().filter(|p| p.1.same(file));
        let numbers: Vec<u32> = places.map(|p| *p.0).collect();
        let ours = |p: &&Piece| !p.frame && numbers.contains(&p.file);
        let all = || self.pages.values().flat_map(|p| &p.pieces).filter(ours);
        // The next line, when nothing comes from this one: the lines of an argument have the number of
        // the last of them.
        let next = all().flat_map(|p| [p.from, p.to]);
        let Some(next) = next.filter(|&n| n >= line).min() else {
            return Vec::new();
        };
        if all().all(|p| p.from > line) {
            return Vec::new();
        }
        let mut areas = Vec::new();
        for (&number, page) in &self.pages {
            let mut last: Option<(usize, [f32; 2])> = None;
            let pieces = page.pieces.iter().filter(ours);
            for piece in pieces.filter(|p| [p.from, p.to].contains(&next)) {
                match &mut last {
                    Some((l, [_, right])) if *l == piece.line && *right >= piece.left => {
                        *right = piece.right;
                    }
                    _ => {
                        areas.extend(last.map(|(l, part)| (number, page.lines[l].part(part))));
                        last = Some((piece.line, [piece.left, piece.right]));
                    }
                }
            }
            areas.extend(last.map(|(l, part)| (number, page.lines[l].part(part))));
        }
        areas
    }
}

fn is_absolute(path: &str) -> bool {
    path.starts_with(['/', '\\']) || path.get(1..2) == Some(":")
}

/// Compute a relative path from an absolute directory path to an absolute file path.
fn relative(folder: &str, file: &str) -> String {
    let parts = |path: &'_ str| {
        let mut parts: Vec<String> = Vec::new();
        for part in path.split(['/', '\\']) {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                _ => parts.push(part.to_owned()),
            }
        }
        parts
    };
    let (folder, file) = (parts(folder), parts(file));
    let common = folder.iter().zip(&file).take_while(|(a, b)| a == b).count();
    let mut way = vec!["..".to_owned(); folder.len() - common];
    way.extend_from_slice(&file[common..]);
    way.join("/")
}

/// What follows the letter of a record: `file,line:x,y:width,height,depth`.
struct Node {
    /// The file and the line.
    at: (u32, u32),
    x: f64,
    y: f64,
    size: [f64; 3],
}

impl Node {
    /// Reuse the previous record's y-coordinate when the field contains `=`.
    fn parse(text: &str, last_y: &mut f64) -> Option<Self> {
        let mut parts = text.split(':');
        let mut from = parts.next()?.split(',');
        let (x, y) = parts.next()?.split_once(',')?;
        if y != "=" {
            *last_y = y.parse().ok()?;
        }
        let mut size = parts.next().unwrap_or_default().split(',');
        let mut next = || size.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        Some(Node {
            at: (from.next()?.parse().ok()?, from.next()?.parse().ok()?),
            x: x.parse().ok()?,
            y: *last_y,
            size: [next(), next(), next()],
        })
    }
}

impl Page {
    fn new(lines: &[Line], made: Option<(u32, u32)>) -> Self {
        let mut page = Page::default();
        let marks: Vec<_> = lines.iter().map(Line::useful).collect();
        // The line that the last word of a paragraph so far comes from.
        let mut last_words = HashMap::new();
        for (n, line) in lines.iter().enumerate() {
            let end = line.end.min(lines.len());
            let [left, mut top, right, mut bottom] = line.area;
            if end > n + 1 {
                top = top.max((line.base - ABOVE) as f32);
                bottom = bottom.min((line.base + BELOW) as f32);
            }
            page.lines.push(Placed {
                area: [left, top, right, bottom],
                turn: line.turn,
            });
            // The next line of the same paragraph.
            let next = (end..lines.len()).find(|&n| !marks[n].is_empty());
            let next = next.filter(|&n| lines[n].made == line.made);
            if right > left {
                let next = next.map_or(&[][..], |n| &marks[n]);
                let before = last_words.get(&line.made).copied();
                // The text ends before its box in the last line of a paragraph.
                let ends = line.marks.iter().filter(|m| m.passed).map(|m| m.x);
                let end = ends.max_by(f32::total_cmp).unwrap_or(right);
                let last_word = page.divide(n, &marks[n], next, line.made, before, end);
                last_words.extend(last_word.map(|from| (line.made, from)));
                if let Some(piece) = page.pieces.last_mut()
                    && piece.line == n
                    && end > piece.left
                {
                    piece.right = piece.right.min(end);
                }
            }
        }
        if let Some(made) = made {
            page.find_frame(lines, made);
        }
        page
    }

    /// Split a printed line at its marks. The parameters describe the next line's marks (`next`),
    /// the paragraph's last source line (`made`), the previous result (`before`), and the end of
    /// the text (`end`).
    fn divide(
        &mut self,
        line: usize,
        marks: &[Mark],
        next: &[Mark],
        made: (u32, u32),
        before: Option<u32>,
        end: f32,
    ) -> Option<u32> {
        let last = marks.last()?;
        let [left, _, right, _] = self.lines[line].area;
        // TeX can assign the last source line of a paragraph to spaces at line ends or between
        // Korean syllables. Those marks do not identify the preceding word.
        let telling = marks.iter().rfind(|m| m.at != made);
        // After a mark of another file, words between here and the edge are from the last line itself.
        let telling = telling.filter(|t| {
            let edge = |m: &Mark| m.x <= t.x || m.x > right - 0.1;
            t.at.0 == made.0 || marks.iter().all(edge)
        });
        let file = telling.unwrap_or(last).at.0;
        let least = next.iter().filter(|m| m.at.0 == file).map(|m| m.at.1);
        let bound = least.min();
        let start = self.pieces.len();
        let mut piece = Piece {
            line,
            left: last.x,
            right,
            file,
            from: bound.unwrap_or(u32::MAX),
            to: 0,
            frame: false,
        };
        for (i, mark) in marks.iter().enumerate().rev() {
            piece.right = mark.x;
            piece.left = if i == 0 { left } else { marks[i - 1].x };
            if mark.at.0 != piece.file {
                (piece.file, piece.from) = mark.at;
            }
            piece.from = piece.from.min(mark.at.1);
            piece.to = piece.from;
            if piece.right > piece.left {
                self.pieces.push(piece.clone());
            }
        }
        self.pieces[start..].reverse();
        if right > last.x {
            piece.left = last.x;
            piece.right = right;
            self.pieces.push(piece);
        }
        // Unless a later mark identifies the last word's source line, use the neighboring words to
        // bound the range of possible lines.
        let most = if made.0 == file { made.1 } else { u32::MAX };
        let most = bound.unwrap_or(most).min(most);
        let said = marks.iter().filter(|m| m.at != made && m.at.0 == file);
        let (from, to) = match said.map(|m| m.at.1).filter(|&l| l <= most).max() {
            Some(_) if telling.is_some_and(|m| m.x > end - 0.1) => {
                let line = telling.map_or(most, |m| m.at.1);
                (line, line)
            }
            // The next words are on another page, or there are none.
            Some(from) if bound.is_none() => (from, most.min(from + 1)),
            Some(from) => (from, most),
            // It is the only word of its printed line.
            None => (before.unwrap_or(most).min(most), most),
        };
        let other = || marks.iter().rfind(|m| m.at.0 != file);
        let start_of_last = telling.or_else(other).map_or(left, |m| m.x);
        for piece in &mut self.pieces[start..] {
            if piece.left >= start_of_last {
                (piece.file, piece.from, piece.to) = (file, from, to);
            }
        }
        Some(from)
    }

    /// Identify headers, footers, and column boxes. TeX creates them after reading line `made`,
    /// even when their contents come from unrelated lines.
    fn find_frame(&mut self, lines: &[Line], made: (u32, u32)) {
        let plain = |l: &Line| l.made == made && l.marks.iter().all(|m| m.at == made);
        // The first and last outermost boxes can be a header and footer.
        let mut outer = Vec::new();
        let mut n = 0;
        while n < lines.len() {
            let end = lines[n].end.min(lines.len());
            outer.push(n..end);
            n = end;
        }
        let height = |l: &Line| f64::from(l.area[3] - l.area[1]);
        let mut frame: Vec<bool> = lines.iter().map(|l| height(l) <= 0.0 && plain(l)).collect();
        outer.retain(|range| !frame[range.clone()].iter().all(|f| *f));
        for range in outer.first().into_iter().chain(outer.last()) {
            if lines[range.clone()].iter().all(plain) {
                frame[range.clone()].fill(true);
            }
        }
        for (n, line) in lines.iter().enumerate() {
            let tall = height(line) > 3.0 * (ABOVE + BELOW);
            frame[n] |= line.end > n + 1 && tall && plain(line);
        }
        for piece in &mut self.pieces {
            piece.frame = frame[piece.line];
        }
    }
}

impl Line {
    /// The marks that tell the line of the text before them, from left to right.
    fn useful(&self) -> Vec<Mark> {
        let all = self.marks.iter().all(|m| m.passed);
        let useful = self.marks.iter().filter(|m| all || !m.passed);
        let mut useful: Vec<Mark> = useful.copied().collect();
        useful.sort_by(|a, b| a.x.total_cmp(&b.x));
        useful
    }
}

/// Find the source line and optional byte range of the word that matches the PDF selection.
///
/// SyncTeX line numbers alone can be ambiguous. TeX reads an entire macro argument before
/// typesetting it, so words on different lines can share the last line number.
pub fn find_word<'a>(
    origin: &Origin,
    count: usize,
    text: impl Fn(usize) -> &'a str,
) -> (usize, Option<Range<usize>>) {
    let last = count.saturating_sub(1);
    let (from, to) = (origin.lines.0.min(last), origin.lines.1.min(last));
    let Around {
        word,
        before,
        after,
    } = &origin.words;
    if word.is_empty() {
        return (from, None);
    }
    // The line before and after as well, as a word can be read a little earlier than its space.
    let near = from.saturating_sub(1)..=(to + 1).min(last);
    let far = |line: usize| from.saturating_sub(line).max(line.saturating_sub(to));
    let lines = from.saturating_sub(REACH)..=(to + REACH).min(last);
    let all: Vec<(usize, Range<usize>)> = lines
        .flat_map(|l| words(text(l)).map(move |w| (l, w)))
        .collect();
    let same = |at: Option<usize>, word: &String| {
        let found = at.and_then(|i| all.get(i));
        found.is_some_and(|(l, w)| text(*l)[w.clone()] == **word)
    };
    let mut best = None;
    for (i, (line, range)) in all.iter().enumerate() {
        if text(*line)[range.clone()] != **word {
            continue;
        }
        let before = before.iter().enumerate();
        let before = before.filter(|(n, w)| same(i.checked_sub(n + 1), w));
        let after = after.iter().enumerate();
        let after = after.filter(|(n, w)| same(Some(i + n + 1), w));
        // Outside the nearby lines, require at least two matching context words.
        let score = before.count() + after.count() + if near.contains(line) { 2 } else { 0 };
        let rank = (score, std::cmp::Reverse((far(*line), line.abs_diff(from))));
        if score >= 2 && best.as_ref().is_none_or(|(b, _)| rank > *b) {
            best = Some((rank, (*line, Some(range.clone()))));
        }
    }
    // Part of a word, when a hyphen divides it, or a Korean word at the end of a printed line.
    let part = |line: usize| text(line).find(word).map(|at| at..at + word.len());
    let part = || near.clone().find_map(|l| part(l).map(|r| (l, Some(r))));
    best.map(|b| b.1).or_else(part).unwrap_or((from, None))
}

type Answer = Result<Sync, String>;

enum State {
    Stale,
    Reading(Receiver<Answer>),
    Read(Answer),
}

/// SyncTeX data for each PDF, loaded on the first jump.
#[derive(Default)]
pub struct Links {
    cache: Vec<(Target, State)>,
    // Keep only paths until the user selects a PDF.
    choices: Vec<Target>,
}

impl Links {
    pub fn choose(&mut self, pdf: &Location) {
        if let Some(target) = self.choices.drain(..).find(|t| t.pdf.same(pdf)) {
            self.cache.retain(|(t, _)| !t.pdf.same(pdf));
            self.cache.push((target, State::Stale));
        }
    }

    /// Load on the first jump or after a rebuild. Return None while loading and call
    /// `wake` when the worker finishes.
    pub fn get(&mut self, pdf: &Location, wake: &Wake) -> Option<&Answer> {
        let at = self.cache.iter().position(|(t, _)| t.pdf.same(pdf));
        let at = at.unwrap_or_else(|| {
            self.cache.push((Target::beside(pdf), State::Stale));
            self.cache.len() - 1
        });
        let (target, state) = &mut self.cache[at];
        if matches!(state, State::Stale) {
            *state = State::Reading(start(target.clone(), wake.clone()));
        }
        if let State::Reading(answer) = state {
            match answer.try_recv() {
                Ok(answer) => *state = State::Read(answer),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    let message = language::synctex_not_read();
                    *state = State::Read(Err(message.to_owned()));
                }
            }
        }
        match state {
            State::Stale | State::Reading(_) => None,
            State::Read(answer) => Some(answer),
        }
    }

    /// Keep the build paths but discard positions from the previous PDF.
    pub fn invalidate(&mut self, pdf: &Location) {
        if let Some((_, state)) = self.cache.iter_mut().find(|(t, _)| t.pdf.same(pdf)) {
            *state = State::Stale;
        }
    }

    pub fn forget(&mut self, pdf: &Location) {
        self.cache.retain(|(t, _)| !t.pdf.same(pdf));
    }

    /// Clear the previous choices and retry failed reads on the next jump.
    pub fn forget_errors(&mut self) {
        self.choices.clear();
        for (_, state) in &mut self.cache {
            if matches!(state, State::Read(Err(_))) {
                *state = State::Stale;
            }
        }
    }
}

/// Read the selected SyncTeX file on a worker thread.
fn start(target: Target, wake: Wake) -> Receiver<Answer> {
    let (tx, rx) = channel();
    // If the thread fails to start, the closed channel signals failure.
    let _ = std::thread::Builder::new()
        .name("synctex".into())
        .spawn(move || {
            if tx.send(read_for(&target, None)).is_ok() {
                wake();
            }
        });
    rx
}

impl Target {
    fn beside(pdf: &Location) -> Self {
        let base = pdf.parent();
        let name = pdf.name();
        let stem = name.rsplit_once('.').map_or(name.as_str(), |n| n.0);
        Self {
            pdf: pdf.clone(),
            data: base.join(&format!("{stem}.synctex.gz")),
            base,
        }
    }
}

#[cfg(test)]
fn read(pdf: &Location) -> Answer {
    read_for(&Target::beside(pdf), None)
}

/// Skip the SSH existence check for unrelated documents during discovery.
fn read_for(target: &Target, source: Option<&Location>) -> Answer {
    let name = target.data.name();
    let packed = match load(&target.data, None, Some(PACKED)) {
        Ok(Loaded::Data(_, packed)) => packed,
        Ok(_) => return Err(language::synctex_too_large(&name)),
        Err(e) if e.message == language::no_file() => {
            return Err(language::no_synctex(&name));
        }
        Err(e) => return Err(format!("{name}: {}", e.message)),
    };
    let mut text = Vec::new();
    let mut unpacked = GzDecoder::new(packed.as_slice()).take(UNPACKED);
    let done = unpacked.read_to_end(&mut text);
    done.map_err(|_| language::synctex_not_unpacked(&name))?;
    // Paths may be in another encoding.
    let mut sync = Sync::parse(&String::from_utf8_lossy(&text));
    drop(text);
    if let Some(source) = source {
        let name = source.name();
        if !sync.files.values().any(|input| {
            let leaf = input.rsplit(['/', '\\']).next().unwrap_or_default();
            leaf.eq_ignore_ascii_case(&name)
        }) {
            return Ok(sync);
        }
    }
    sync.locate(&target.base, exist)?;
    Ok(sync)
}

/// Check which source files exist. All paths are local or belong to the same server.
fn exist(files: &[Location]) -> Result<Vec<bool>, String> {
    let mut paths = Vec::new();
    let mut server = None;
    for file in files {
        if let Location::Remote { host, path } = file {
            server = Some(host);
            paths.push(path.as_str());
        }
    }
    let Some(host) = server else {
        let is_file = |f: &Location| matches!(f, Location::Local(p) if p.is_file());
        return Ok(files.iter().map(is_file).collect());
    };
    let script = "for f; do if [ -f \"$f\" ]; then echo 1; else echo 0; fi; done";
    let done = ssh::run(host, script, &paths)?;
    let there: Vec<bool> = done
        .output
        .split(|&b| b == b'\n')
        .map(|l| l == b"1")
        .collect();
    Ok((0..files.len())
        .map(|i| there.get(i) == Some(&true))
        .collect())
}

#[cfg(test)]
pub mod tests {
    use std::collections::HashMap;

    use hayro::hayro_interpret::InterpreterCache;
    use hayro::hayro_syntax::Pdf;

    use super::*;
    use crate::words::Words;

    /// A document of the samples, with its source and the file that TeX wrote beside it.
    pub fn sample(name: &str) -> std::path::PathBuf {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        folder.join(name)
    }

    /// A word of the PDF whose place in the source is known.
    struct Known {
        around: Around,
        page: usize,
        /// The middle of the word, in points.
        at: (f32, f32),
        /// File number and zero-based line number.
        from: (usize, usize),
    }

    /// For each unique sequence of three consecutive words, keep the value associated with the
    /// middle word.
    fn once<T: Clone>(words: &[(String, T)]) -> HashMap<[&str; 3], T> {
        let mut found: HashMap<_, Option<T>> = HashMap::new();
        for three in words.windows(3) {
            let key = [0, 1, 2].map(|i| three[i].0.as_str());
            let new = !found.contains_key(&key);
            found.insert(key, new.then(|| three[1].1.clone()));
        }
        let found = found.into_iter();
        found.filter_map(|(w, at)| Some((w, at?))).collect()
    }

    /// Select the middle word of each three-word sequence that occurs exactly once in both the
    /// PDF and the source.
    fn known(pdf: &Path, sources: &[Vec<String>]) -> Vec<Known> {
        let mut in_source = Vec::new();
        for (file, lines) in sources.iter().enumerate() {
            for (n, line) in lines.iter().enumerate() {
                in_source.extend(words(line).map(|w| (line[w].to_owned(), (file, n))));
            }
        }
        let pdf = Pdf::new(std::fs::read(pdf).unwrap()).unwrap();
        let cache = InterpreterCache::new();
        let mut in_pdf = Vec::new();
        for (page, p) in pdf.pages().iter().enumerate() {
            let (w, h) = p.render_dimensions();
            let to_tex = shown(p).inverse();
            let on_page = Words::of(&pdf, page, &cache).unwrap();
            let text = on_page.text.as_str();
            in_pdf.extend(words(text).map(|range| {
                let a = on_page.areas(range.clone())[0];
                let at = ((a[0] + a[2]) / 2.0 * w, (a[1] + a[3]) / 2.0 * h);
                let at = to_tex * Point::new(at.0.into(), at.1.into());
                let at = (at.x as f32, at.y as f32);
                let around = Around::new(text, range.start);
                (text[range].to_owned(), (page, at, around))
            }));
        }
        let places = once(&in_source);
        let in_pdf = once(&in_pdf).into_iter();
        let both = in_pdf.filter_map(|(three, (page, at, around))| {
            Some(Known {
                around,
                page,
                at,
                from: *places.get(&three)?,
            })
        });
        both.collect()
    }

    /// Result of a PDF-to-source lookup.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    enum Outcome {
        Right,
        /// SyncTeX has no source location for the point.
        NoPlace,
        /// The file that SyncTeX names cannot be opened.
        Unread,
        WrongFile,
        /// The file is right, but the line is not.
        WrongLine,
    }

    /// Source files by location. Treat unreadable files as empty.
    #[derive(Default)]
    struct Texts(HashMap<Location, Option<Vec<String>>>);

    impl Texts {
        fn lines(&mut self, file: &Location) -> Option<&Vec<String>> {
            let read = || {
                let Location::Local(path) = file else {
                    return None;
                };
                let text = std::fs::read(path).ok()?;
                let text = String::from_utf8_lossy(&text);
                Some(text.lines().map(str::to_owned).collect())
            };
            let lines = self.0.entry(file.clone()).or_insert_with(read);
            lines.as_ref()
        }
    }

    /// Look up a word as the app does: in the file that SyncTeX names. `answer` is used only to
    /// judge the result. The file and the zero-based line must both be right.
    fn look_up(
        sync: &Sync,
        texts: &mut Texts,
        (page, at): (usize, (f32, f32)),
        around: Around,
        answer: (&Location, usize),
    ) -> Outcome {
        let word = around.word.clone();
        let Some(origin) = sync.origin(page, at, around) else {
            return Outcome::NoPlace;
        };
        let Some(lines) = texts.lines(&origin.file) else {
            return Outcome::Unread;
        };
        let (line, found) = find_word(&origin, lines.len(), |l| &lines[l]);
        if !origin.file.same(answer.0) {
            Outcome::WrongFile
        } else if line != answer.1 {
            Outcome::WrongLine
        } else {
            assert_eq!(lines[line][found.unwrap()], word);
            Outcome::Right
        }
    }

    /// The results of both directions for one word.
    #[derive(Debug)]
    struct Checked {
        /// The number of the source file and the zero-based line.
        from: (usize, usize),
        page: usize,
        /// From the PDF to the source, with and without a comparison of the neighboring words.
        beside: Outcome,
        alone: Outcome,
        /// Whether a PDF region of the source line contains the center of the word.
        shown: bool,
        /// Whether a PDF region of the next source line contains it as well.
        shown_by_next: bool,
    }

    fn check(pdf: &Path, sources: &[std::path::PathBuf]) -> Vec<Checked> {
        let sync = read(&Location::Local(pdf.to_owned())).unwrap();
        let mut texts = Texts::default();
        let sources = sources.iter().cloned();
        let sources: Vec<_> = sources.map(|s| Location::Local(s).normal()).collect();
        let lines = sources.iter().map(|s| texts.lines(s).unwrap().clone());
        let lines: Vec<_> = lines.collect();
        let mut checked = Vec::new();
        for k in known(pdf, &lines) {
            let answer = (&sources[k.from.0], k.from.1);
            let mut look = |around| look_up(&sync, &mut texts, (k.page, k.at), around, answer);
            let alone = Around {
                word: k.around.word.clone(),
                ..Around::default()
            };
            let shows = |line| {
                let mut areas = sync.areas(answer.0, line).into_iter();
                areas.any(|(page, [left, top, right, bottom])| {
                    let (x, y) = k.at;
                    page == k.page && (left..right).contains(&x) && (top..bottom).contains(&y)
                })
            };
            checked.push(Checked {
                from: k.from,
                page: k.page,
                alone: look(alone),
                beside: look(k.around),
                shown: shows(k.from.1),
                shown_by_next: shows(k.from.1 + 1),
            });
        }
        checked.sort_by_key(|c| c.from);
        checked
    }

    #[test]
    fn words_of_the_samples_lead_to_their_lines_and_back() {
        // TeX makes the title when it reads \maketitle, so its words lead there. The last word of a
        // table cell can lead to the next cell.
        for (name, title, known, most) in [
            ("paper", 5..7_usize, 3000, 1),
            ("korean", 6..8, 700, 1),
            ("turned", 5..7, 500, 4),
        ] {
            let file = |extension| sample(&format!("{name}.{extension}"));
            let checked = check(&file("pdf"), &[file("tex")]);
            assert!(checked.len() > known);
            let others = checked.iter().filter(|c| !title.contains(&c.from.1));
            let astray = others.clone().filter(|c| c.beside != Outcome::Right);
            let left_out = others.filter(|c| !c.shown);
            for wrong in [astray.collect::<Vec<_>>(), left_out.collect()] {
                assert!(wrong.len() <= most, "{name}: {wrong:?}");
            }
        }
    }

    #[test]
    fn a_lookup_is_right_only_in_the_right_file_and_line() {
        let dir = crate::render::tests::TempDir::new("synctex-outcome");
        let file = |name: &str| Location::Local(dir.0.join(name)).normal();
        // SyncTeX leads to line 3 of b.tex. The same line of a.tex has the same words.
        for name in ["a.tex", "b.tex"] {
            std::fs::write(dir.0.join(name), "\n\nthe first job\nthe last job\n").unwrap();
        }
        let mut sync = made_of(&["b.tex", "gone.tex"]);
        let pdf = file("b.pdf");
        sync.locate(&pdf.parent(), |given| Ok(vec![false; given.len()]))
            .unwrap();
        let look = |page, x, name, line| {
            let around = Around::new("the first job", 4);
            let answer = file(name);
            look_up(
                &sync,
                &mut Texts::default(),
                (page, (x, 10.0)),
                around,
                (&answer, line),
            )
        };
        assert_eq!(look(0, 5.0, "b.tex", 2), Outcome::Right);
        assert_eq!(look(0, 5.0, "b.tex", 3), Outcome::WrongLine);
        assert_eq!(look(0, 5.0, "a.tex", 2), Outcome::WrongFile);
        assert_eq!(look(0, 15.0, "gone.tex", 2), Outcome::Unread);
        assert_eq!(look(1, 5.0, "b.tex", 2), Outcome::NoPlace);
    }

    /// A page of one line of text, with a word from line 3 of each file.
    fn made_of(files: &[&str]) -> Sync {
        let mut text = String::from("SyncTeX Version:1\n");
        for (n, file) in files.iter().enumerate() {
            text += &format!("Input:{}:{file}\n", n + 1);
        }
        text += "Magnification:1000\nUnit:1\nContent:\n{1\n[1,9:0,0:9999999,9999999,0\n";
        text += "(1,4:0,655360:6553600,655360,0\n";
        for n in 1..=files.len() {
            text += &format!("g{n},3:{},655360\n", 655_360 * n);
        }
        text += ")\n]\n}1\n";
        Sync::parse(&text)
    }

    #[test]
    fn the_source_is_where_tex_read_it_or_beside_the_pdf() {
        let remote = |path: &str| Location::remote("server", path).unwrap();
        let places = |files: &[&str], pdf: &Location, there: bool| {
            let mut sync = made_of(files);
            let mut asked = 0;
            sync.locate(&pdf.parent(), |given| {
                asked = given.len();
                Ok(vec![there; given.len()])
            })
            .unwrap();
            let mut places: Vec<_> = sync.places.into_iter().collect();
            places.sort_by_key(|p| p.0);
            (places.into_iter().map(|p| p.1).collect::<Vec<_>>(), asked)
        };
        // Both paths resolve to the same location for each file, so no existence check is
        // necessary.
        let files = ["/a/논문/./main.tex", "/a/논문/./절/1.tex", "/a/공통/b.tex"];
        let expected = ["/a/논문/main.tex", "/a/논문/절/1.tex", "/a/공통/b.tex"].map(remote);
        let pdf = remote("/a/논문/main.pdf");
        assert_eq!(places(&files, &pdf, false), (expected.to_vec(), 0));
        // The PDF is in a folder of its own.
        let pdf = remote("/a/논문/build/main.pdf");
        assert_eq!(places(&files, &pdf, true), (expected.to_vec(), 3));
        // All of it was copied to this computer, or to another folder.
        let pdf = Location::Local(r"C:\사본\글\main.pdf".into());
        let local = [
            r"C:\사본\글\main.tex",
            r"C:\사본\글\절\1.tex",
            r"C:\사본\공통\b.tex",
        ];
        let local = local.map(|p| Location::Local(p.into()));
        assert_eq!(places(&files, &pdf, true).0, local);
        let pdf = remote("/b/c/main.pdf");
        let copied = ["/b/c/main.tex", "/b/c/절/1.tex", "/b/공통/b.tex"].map(remote);
        assert_eq!(places(&files, &pdf, false).0, copied);
        // Paths of Windows, and paths from the folder of the first file.
        let files = [r"C:/글/main.tex", r"절\1.tex"];
        let pdf = Location::Local(r"C:\글\main.pdf".into());
        let local = [r"C:\글\main.tex", r"C:\글\절\1.tex"].map(|p| Location::Local(p.into()));
        assert_eq!(places(&files, &pdf, true).0, local);
    }

    #[test]
    fn the_words_beside_a_word_tell_its_line() {
        let source = [
            "the first job is late",
            r"\note{the second job starts",
            "after the first job and",
            "the third job ends.}",
            "",
        ];
        // TeX reads the entire argument first, so SyncTeX assigns line 4 to all of it.
        let find = |page: &str, word: &str| {
            let origin = Origin {
                file: Location::Local("a.tex".into()),
                lines: (3, 3),
                words: Around::new(page, page.find(word).unwrap()),
            };
            find_word(&origin, source.len(), |l| source[l])
        };
        let page = "the second job starts af-\nter the first job and the third job ends.";
        assert_eq!(find(page, "second"), (1, Some(10..16)));
        assert_eq!(find(page, "job and"), (2, Some(16..19)));
        assert_eq!(find(page, "third"), (3, Some(4..9)));
        // Not in the source at all, and part of a word in a line nearby.
        assert_eq!(find("Figure 1", "Figure"), (3, None));
        assert_eq!(find("fir-", "fir"), (2, Some(10..13)));
        assert_eq!(find(", ,", " "), (3, None));
    }

    #[test]
    fn a_broken_file_is_not_read() {
        let dir = crate::render::tests::TempDir::new("synctex");
        let pdf = Location::Local(dir.0.join("a.pdf"));
        let error = |pdf| read(pdf).err().unwrap();
        assert!(error(&pdf).contains("-synctex=1"), "{}", error(&pdf));
        std::fs::write(dir.0.join("a.synctex.gz"), "SyncTeX").unwrap();
        assert!(error(&pdf).contains("압축"), "{}", error(&pdf));
        for text in [
            "",
            "{",
            "}1\n)\n]\n",
            "{1\n(1,2:x\n)\n}1",
            "{1\n(1,2:0,=:0\ng1,2:0,0\n}1",
        ] {
            assert!(Sync::parse(text).at(0, 1.0, 1.0).is_none(), "{text}");
        }
    }

    #[test]
    #[ignore = "reads the PDF that NUNJARI_PDF names, and the .tex files in its folder and below"]
    fn words_of_another_document_lead_to_their_lines_and_back() {
        let pdf = std::path::PathBuf::from(std::env::var("NUNJARI_PDF").unwrap());
        let mut folders = vec![pdf.parent().unwrap().to_owned()];
        let mut sources = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "tex") {
                    sources.push(path);
                }
            }
        }
        let start = std::time::Instant::now();
        let sync = read(&Location::Local(pdf.clone())).unwrap();
        println!("read {} pages in {:?}", sync.pages.len(), start.elapsed());
        // Exclude files that TeX never read, even if they contain the word.
        let folder = pdf.parent().unwrap();
        sources.retain(|s| {
            let below = s.strip_prefix(folder).unwrap().to_string_lossy();
            let below = format!("/{}", below.replace('\\', "/"));
            let mut read = sync.files.values().map(|f| f.replace("/./", "/"));
            read.any(|f| format!("/{f}").ends_with(&below))
        });
        let checked = check(&pdf, &sources);
        let all = checked.len();
        let part = |n: usize| format!("{n} ({:.2}%)", 100.0 * n as f64 / all as f64);
        println!("{all} words from {} files", sources.len());
        for (name, of) in [
            ("beside", (|c| c.beside) as fn(&Checked) -> Outcome),
            ("alone", |c| c.alone),
        ] {
            let mut counts = BTreeMap::new();
            for c in &checked {
                *counts.entry(of(c)).or_insert(0) += 1;
            }
            let right = counts.remove(&Outcome::Right).unwrap_or(0);
            println!("{name}: {} right, {counts:?}", part(right));
        }
        let right = |o| o == Outcome::Right;
        let count = |is: &dyn Fn(&Checked) -> bool| checked.iter().filter(|c| is(c)).count();
        println!(
            "right only beside {}, only alone {}",
            count(&|c| right(c.beside) && !right(c.alone)),
            count(&|c| !right(c.beside) && right(c.alone))
        );
        println!(
            "shown {}, also by the next line {}",
            part(count(&|c| c.shown)),
            count(&|c| c.shown_by_next)
        );
        let list = |name, is: &dyn Fn(&Checked) -> bool| {
            let mut counts = BTreeMap::new();
            for c in checked.iter().filter(|c| is(c)) {
                let file = sources[c.from.0].file_name().unwrap().to_string_lossy();
                let place = format!("p{} {file}:{}", c.page + 1, c.from.1 + 1);
                *counts.entry(place).or_insert(0) += 1;
            }
            println!("{name}: {counts:?}");
        };
        list("astray", &|c| !right(c.beside));
        list("left out", &|c| !c.shown);
    }
}
