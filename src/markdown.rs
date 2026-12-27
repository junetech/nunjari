//! Render only the Markdown blocks in or near the viewport. This keeps selection responsive and
//! limits the number of formulas rendered at once.

mod html;

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::{Component, Path};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::{
    El, Image, ImageCache, ImageError, ImageId, ScrollAnchor, ScrollSpec, SelectedText,
    TextSelection, Tx, col,
};
use rune_kit::markdown::{Block, Dialect, MarkdownStyle, Rendered as Shown, parse_cached_with};
use rune_kit::{Kit, Markdown};

use crate::app::{App, Wake, document_key};
use crate::document::Text;
use crate::look::scroll_bar;
use crate::reference;
use crate::session::Place;
use crate::source::{self, Loaded, Location};

/// The name that Rune gives the list of blocks. A short document has none.
const BLOCKS: &str = "vblocks";
/// How many places with the selected characters are compared in one text.
const MOST_PLACES: usize = 100;

pub struct Rendered {
    /// The tab it is in.
    id: u64,
    /// The key of the scrolled element.
    key: String,
    folder: Location,
    preview: html::Preview,
    images: Rc<ImageCache>,
    /// Keep references to the images so the cache retains them.
    held: Rc<RefCell<HashMap<ImageId, Image>>>,
    /// An image has finished loading.
    image_ready: Arc<AtomicBool>,
    scroll: f32,
    /// Remember the top visible block. Use it to restore the scroll position before the heights of
    /// earlier blocks are known.
    top: Option<ScrollAnchor>,
    /// Set until the blocks exist again and the document has been scrolled to `top`.
    returning: bool,
}

/// What a link in a document leads to.
#[derive(Debug, PartialEq)]
pub enum Target {
    Web,
    File(Location),
    /// Anything else, which is not opened: it could start another program.
    Refused,
}

impl Rendered {
    pub fn new(at: &Location, id: u64, wake: Wake, place: &Place) -> Self {
        let image_ready = Arc::new(AtomicBool::new(false));
        let ready = image_ready.clone();
        let (scroll, top) = match place {
            Place::Rendered { scroll, top } => {
                let top = top.as_ref();
                (*scroll, top.map(|t| ScrollAnchor::new(t.0.as_str(), t.1)))
            }
            _ => (0.0, None),
        };
        Rendered {
            id,
            key: format!("{}-rendered", document_key(id)),
            folder: at.parent(),
            preview: html::Preview::default(),
            images: Rc::new(ImageCache::new(Arc::new(move || {
                ready.store(true, Ordering::Release);
                wake();
            }))),
            held: Rc::default(),
            image_ready,
            scroll,
            top,
            returning: false,
        }
    }

    pub fn set_source(&mut self, source: &str) {
        self.preview = html::Preview::new(source);
    }

    /// Whether an image has arrived since the last call.
    pub fn poll(&self) -> bool {
        self.image_ready.swap(false, Ordering::AcqRel)
    }

    pub fn place(&self) -> Place {
        let top = self.top.as_ref();
        Place::Rendered {
            scroll: self.scroll,
            top: top.map(|t| (t.key.clone(), t.local_offset)),
        }
    }

    /// Save the scroll position and release image references when the tab is hidden.
    pub fn hide(&self, tx: &mut Tx) {
        self.held.borrow_mut().clear();
        self.read_top(tx);
    }

    fn read_top(&self, tx: &mut Tx) {
        let id = self.id;
        tx.read_anchors(self.blocks(), 1, move |s: &mut App, anchors, tx| {
            if let Some(r) = s.text_in(id).and_then(|t| t.markdown()) {
                r.top = anchors.into_iter().next();
            }
            // Nothing drawn by the view changed.
            tx.live_only();
        });
    }

    /// Assign new keys to the Markdown elements in this tab.
    pub fn rename(&mut self, document: &str) {
        self.key = format!("{document}-rendered");
    }

    /// Names the list of blocks. Another document beside this one has one too.
    fn blocks(&self) -> String {
        format!("{}/{BLOCKS}", self.key)
    }

    /// Use the document key to distinguish blocks with identical keys in different panes.
    fn go_to(&self, block: &ScrollAnchor, tx: &mut Tx) {
        let key = format!("{}/{}", self.blocks(), block.key);
        tx.scroll_to_anchor(ScrollAnchor::new(key, block.local_offset));
    }

    /// The key of the scrolled element.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The lines of the file that show the selected text, as they follow its path. Empty if they
    /// are not known.
    pub fn lines(&self, text: &Text, selected: &TextSelection) -> String {
        // As in `view`, so that Rune parses the document once.
        let dialect = Dialect::new().html_as_text(true);
        let body = self.preview.body(&text.body);
        let blocks = parse_cached_with(body, dialect);
        let mut leaves = Vec::new();
        add_leaves(&blocks, "", &mut leaves);
        let shown = Shown::new_with(body, dialect);
        let map = Map {
            preview: &self.preview,
            text,
            leaves,
            shown,
        };
        let lines = map.lines(&self.key, selected.texts());
        let Some(lines) = lines.filter(|_| !text.has_lone_cr) else {
            return String::new();
        };
        let around = match lines.is_exact {
            true => "",
            false => " (containing block)",
        };
        format!(
            ":{}{around}",
            reference::span(lines.first + 1, lines.last + 1)
        )
    }

    pub fn show(&mut self, tx: &mut Tx) {
        tx.scroll_to_y(self.key.as_str(), self.scroll);
        self.returning = self.top.is_some();
    }

    /// Keep the top visible text in place when scaling the font size by `ratio`.
    pub fn resized(&mut self, ratio: f32, tx: &mut Tx) {
        if let Some(top) = &mut self.top {
            top.local_offset *= f64::from(ratio);
        }
        match &self.top {
            Some(top) => self.go_to(top, tx),
            None => tx.scroll_to_y(self.key.as_str(), self.scroll * ratio),
        }
    }

    fn scrolled(&mut self, y: f32, tx: &mut Tx) {
        self.scroll = y;
        if std::mem::take(&mut self.returning)
            && let Some(top) = &self.top
        {
            self.go_to(top, tx);
            return;
        }
        self.read_top(tx);
        // Nothing drawn by the view changed.
        tx.live_only();
    }

    pub fn target(&self, link: &str) -> Target {
        target(&self.folder, link)
    }

    pub fn view(&self, text: &Text, k: &Kit, word_break: rune::WordBreak) -> El {
        let id = self.id;
        let (images, held) = (self.images.clone(), self.held.clone());
        let folder = self.folder.clone();
        let pictures = self.preview.images.clone();
        let dark = k.dark;
        let document = Markdown::new(self.preview.body(&text.body))
            .windowed(true)
            .selectable(true)
            .html_as_text(true)
            // Long inline code in a table would be cut off otherwise.
            .wrap_anywhere(true)
            .word_break(word_break)
            .images(move |source| {
                match target(&folder, html::Picture::source(&pictures, source, dark)) {
                    Target::File(at) => Some(load(&images, &mut held.borrow_mut(), at)),
                    // Images from the web are not fetched.
                    _ => None,
                }
            })
            .on_link_tx(move |s: &mut App, link, tx| s.follow(id, link, tx))
            .render(&MarkdownStyle::from_kit(k));
        let viewport = col()
            .key(self.key.as_str())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset_state(move |s: &mut App, at, tx: &mut Tx| {
                if let Some(r) = s.text_in(id).and_then(|t| t.rendered()) {
                    r.scrolled(at.offset[1], tx);
                }
            })
            .child(col().w_full().padding(24.0).child(document));
        scroll_bar(reference::with_menu(viewport), k)
    }
}

/// How the screen shows a text of the document.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// One element has all of it.
    Whole,
    /// Each line has its own element.
    Lines,
    /// The text describes an image and is not on screen.
    Image,
}

/// A text of the document: a paragraph, a heading, a code block or a cell of a table.
struct Leaf<'a> {
    /// The keys that Rune gives to its block and to the blocks around it, such as `b2/i1/b0`.
    at: String,
    text: &'a str,
    shape: Shape,
}

/// The first and the last line, counted from 0.
#[derive(Clone, Copy)]
struct Lines {
    first: usize,
    last: usize,
    /// Otherwise the lines are those of the whole text, because the place in it is not known.
    is_exact: bool,
}

impl Lines {
    fn around(self) -> Self {
        Lines {
            is_exact: false,
            ..self
        }
    }
}

/// Leads from the texts on screen to the lines of the Markdown file.
struct Map<'a> {
    preview: &'a html::Preview,
    text: &'a Text,
    leaves: Vec<Leaf<'a>>,
    /// The same texts in the same order, without those that are not drawn as text.
    shown: Shown,
}

impl Map<'_> {
    /// The lines from the first to the last selected text.
    fn lines(&self, key: &str, selected: &[SelectedText]) -> Option<Lines> {
        let (first, last) = (selected.first()?, selected.last()?);
        let leaf = |t: &SelectedText| {
            let at = address(t.path(), key);
            self.leaves.iter().position(|l| l.at == at)
        };
        let (from, to) = (leaf(first)?, leaf(last)?);
        // The selection can start behind the last character of a text, or end before the first one
        // of another. Rune does not always give the texts between them.
        let is_blank = |t: &SelectedText| from < to && t.text().trim().is_empty();
        let start = match is_blank(first) {
            true => (from + 1..=to).find_map(|i| self.whole(i)),
            false => self.find(from, first),
        }?;
        let end = match is_blank(last) {
            true => (from..to).rev().find_map(|i| self.whole(i)),
            false => self.find(to, last),
        }?;
        (start.first <= end.last).then_some(Lines {
            first: start.first,
            last: end.last,
            is_exact: start.is_exact && end.is_exact,
        })
    }

    fn whole(&self, leaf: usize) -> Option<Lines> {
        let (n, shown) = self.shown(leaf)?;
        self.lines_of(n, shown, 0..shown.len())
            .filter(|_| self.leaves[leaf].shape != Shape::Image)
    }

    /// The lines of the selected part of a text.
    fn find(&self, leaf: usize, selected: &SelectedText) -> Option<Lines> {
        let (n, shown) = self.shown(leaf)?;
        let (part, range) = (selected.text(), selected.range());
        let around = self.lines_of(n, shown, 0..shown.len())?.around();
        let exact = |range| self.lines_of(n, shown, range).or(Some(around));
        // Offsets on screen count characters that are not in the file, so only the two ends are
        // the same.
        if self.leaves[leaf].shape == Shape::Whole {
            if range.start == 0 && shown.starts_with(part) {
                return exact(0..part.len());
            }
            if range.end == selected.len() && shown.ends_with(part) {
                return exact(shown.len() - part.len()..shown.len());
            }
        }
        // The same characters can be at several places. That does not matter on the same lines.
        let mut found: Option<Lines> = None;
        let mut from = 0;
        for _ in 0..MOST_PLACES {
            let Some(at) = shown[from..].find(part).filter(|_| !part.is_empty()) else {
                return found.or(Some(around));
            };
            let start = from + at;
            let lines = exact(start..start + part.len())?;
            if found.is_some_and(|f| (f.first, f.last) != (lines.first, lines.last)) {
                break;
            }
            found = Some(lines);
            // Two places can overlap.
            from = shown.ceil_char_boundary(start + 1);
        }
        Some(around)
    }

    /// The number of a text among those on screen, and its characters there.
    fn shown(&self, leaf: usize) -> Option<(usize, &str)> {
        let text = self.leaves[leaf].text;
        visible(text).next()?;
        let same = |other: &str| visible(other).eq(visible(text));
        let count = |leaves: &[Leaf]| leaves.iter().filter(|l| same(l.text)).count();
        let shown: Vec<_> = (self.shown.texts().enumerate())
            .filter(|(_, other)| same(other))
            .collect();
        // A formula drawn as an image is not among them. Then equal texts cannot be told apart.
        (shown.len() == count(&self.leaves)).then(|| shown[count(&self.leaves[..leaf])])
    }

    /// The lines that show `range` of the `n`th text on screen.
    fn lines_of(&self, n: usize, shown: &str, range: Range<usize>) -> Option<Lines> {
        let part = reference::trimmed(&shown[range.clone()]);
        let range = match part.is_empty() {
            true => range,
            false => range.start + part.start..range.start + part.end,
        };
        let bytes = self
            .shown
            .source_ranges(self.preview.body(&self.text.body), n, range);
        Some(Lines {
            first: self
                .text
                .line_at(self.preview.original(bytes.first()?.start)),
            last: self
                .text
                .line_at(self.preview.original(bytes.last()?.end - 1)),
            is_exact: true,
        })
    }
}

/// The characters of a text without white space and without those that Rune puts around inline code.
fn visible(text: &str) -> impl Iterator<Item = char> {
    let added = |c: char| matches!(c, '\u{200b}' | '\u{2066}' | '\u{2069}');
    text.chars()
        .filter(move |&c| !c.is_whitespace() && !added(c))
}

/// Finds the keys of the blocks in the path of an element in the document with this `key`.
fn address(path: &str, key: &str) -> String {
    let is_block = |part: &&str| {
        let number = part.strip_prefix(['b', 'i', 'r', 'c']);
        *part == "th" || number.is_some_and(|n| n.parse::<usize>().is_ok())
    };
    let inside = path.split('/').skip_while(|part| *part != key).skip(1);
    let named = inside.filter(|part| !part.starts_with('#') && *part != BLOCKS);
    named.take_while(is_block).collect::<Vec<_>>().join("/")
}

/// Lists the texts of `blocks`. Their order is that of `Shown`.
fn add_leaves<'a>(blocks: &'a [Block], above: &str, leaves: &mut Vec<Leaf<'a>>) {
    for (n, block) in blocks.iter().enumerate() {
        let at = match above {
            "" => format!("b{n}"),
            above => format!("{above}/b{n}"),
        };
        let mut add = |at, text, shape| leaves.push(Leaf { at, text, shape });
        match block {
            Block::Para(t) | Block::Heading(_, t) => add(at, &t.text, Shape::Whole),
            Block::Code(t) | Block::Mermaid(t) => add(at, t, Shape::Whole),
            Block::Diff(t) => add(at, t, Shape::Lines),
            Block::Image { alt, .. } => add(at, alt, Shape::Image),
            Block::Table(table) => {
                for (c, cell) in table.head.iter().enumerate() {
                    add(format!("{at}/th/c{c}"), &cell.text, Shape::Whole);
                }
                for (r, row) in table.rows.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        add(format!("{at}/r{r}/c{c}"), &cell.text, Shape::Whole);
                    }
                }
            }
            Block::List { items, .. } => {
                for (i, item) in items.iter().enumerate() {
                    add_leaves(item, &format!("{at}/i{i}"), leaves);
                }
            }
            Block::Quote(inner) => add_leaves(inner, &at, leaves),
            Block::Rule => {}
        }
    }
}

/// Decode images on the cache worker thread. Local cache keys include the file stamp. Remote cache
/// keys use the location alone.
fn load(images: &ImageCache, held: &mut HashMap<ImageId, Image>, at: Location) -> Image {
    let stamp = match &at {
        Location::Local(path) => source::stamp(path).ok(),
        Location::Remote { .. } => None,
    };
    let mut key = ImageId::default();
    for (i, part) in key.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let mut hasher = DefaultHasher::new();
        (i, &at, stamp).hash(&mut hasher);
        *part = hasher.finish().to_le_bytes();
    }
    let image = || {
        images.fetch_keyed(key, move |most| {
            match source::load(&at, None, Some(most as u64)).map_err(ImageError)? {
                Loaded::Data(_, data) => Ok(data.into()),
                Loaded::Large(_) => Err(ImageError("Image exceeds the size limit.".to_owned())),
                Loaded::Same => Err(ImageError("No new image data.".to_owned())),
            }
        })
    };
    held.entry(key).or_insert_with(image).clone()
}

fn target(folder: &Location, link: &str) -> Target {
    let lower = link.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Target::Web;
    }
    let path = decode(link.split(['#', '?']).next().unwrap_or_default());
    // Only paths relative to the document: `\\server\share` would contact another computer, and
    // a colon marks a drive or another scheme.
    let relative = Path::new(&path).components().all(|c| {
        matches!(
            c,
            Component::Normal(_) | Component::CurDir | Component::ParentDir
        )
    });
    if path.is_empty() || path.contains(':') || !relative {
        return Target::Refused;
    }
    Target::File(folder.join(&path).normal())
}

/// Decode percent escapes such as %20. Keep the original string if the decoded bytes are not valid
/// UTF-8.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_relative_files_and_web_pages_only() {
        let folder = &Location::parse(r"C:\논문\절".as_ref(), None);
        let file = |p: &str| Target::File(Location::parse(p.as_ref(), None));
        assert_eq!(target(folder, "a%20b.md#절"), file(r"C:\논문\절\a b.md"));
        assert_eq!(target(folder, "../그림/a.png"), file(r"C:\논문\그림\a.png"));
        assert_eq!(target(folder, "%EA%B0%80.md"), file(r"C:\논문\절\가.md"));
        let server = Location::parse("server:/논문/절".as_ref(), None);
        assert_eq!(
            target(&server, "../그림/a.png"),
            file("server:/논문/그림/a.png")
        );
        assert_eq!(target(folder, "HTTPS://example.com"), Target::Web);
        for link in [
            "",
            "#절",
            "file:///C:/a.exe",
            "mailto:a@b.c",
            r"\\server\share\a.md",
            "//server/share/a.md",
            "%5C%5Cserver/share/a.md",
            "/a.md",
            r"C:\a.md",
            "a.md:stream",
        ] {
            assert_eq!(target(folder, link), Target::Refused, "{link}");
        }
    }

    #[test]
    fn decodes_percent_signs() {
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz%2"), "%zz%2");
        assert_eq!(decode("%FF"), "%FF");
        assert_eq!(decode("%가나"), "%가나");
    }
}
