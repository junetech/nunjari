//! Render only the Markdown blocks in or near the viewport. This keeps selection responsive and
//! limits the number of formulas rendered at once.

#[cfg(test)]
mod compat_tests;
mod details;
mod gfm;
mod html;

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::{Component, Path};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(test)]
use std::sync::{Mutex, mpsc};

use rune::{
    El, Image, ImageCache, ImageError, ImageId, ScrollAnchor, ScrollSpec, SelectedText,
    TextSelection, TextStyle, Tx, col,
};
use rune_kit::markdown::{
    Block, Dialect, FootnoteLink, Inline, MarkdownStyle, Rendered as Shown, TextStep,
    parse_cached_with,
};
use rune_kit::{Kit, Markdown};
use rune_unicode::{GeneralCategory, general_category};

use crate::app::{App, Wake, document_key};
use crate::document::Text;
use crate::look::scroll_bar;
use crate::reference;
use crate::session::Place;
use crate::source::{self, Loaded, Location};

/// Rune key for the block list. Short documents have no list.
const BLOCKS: &str = "vblocks";
/// Rune keys for the summary and body of a `<details>` section.
const SUMMARY: &str = "details-summary";
const DETAILS: &str = "details-body";
/// Above this block count, Rune uses a virtual list for the document.
const MOST_WITHOUT_LIST: usize = 32;
/// Above this row count, Rune uses a virtual list for the table body.
const MOST_ROWS_WITHOUT_LIST: usize = 32;
/// Maximum number of candidate matches to compare per text element.
const MOST_PLACES: usize = 100;
/// H1–H6 sizes relative to the body font, as in GitHub and VS Code.
const HEADING_SIZES: [f32; 6] = [2.0, 1.5, 1.25, 1.0, 0.875, 0.85];
/// Line height as a multiple of each heading's font size.
const HEADING_LINE: f32 = 1.25;

/// The image requests of a document wait until a test drops the sender.
#[cfg(test)]
type Gate = Option<Arc<Mutex<mpsc::Receiver<()>>>>;

pub struct Rendered {
    /// ID of the tab showing this document.
    id: u64,
    /// The key of the scrolled element.
    key: String,
    folder: Location,
    preview: html::Preview,
    images: Rc<ImageCache>,
    /// Keep references to the images so the cache retains them.
    held: Rc<RefCell<HashMap<ImageId, Held>>>,
    /// Most recent ID from [`crate::watch::Watch::connection`] for this document.
    connection: u64,
    /// An image has finished loading.
    image_ready: Arc<AtomicBool>,
    scroll: f32,
    /// Remember the top visible block. Use it to restore the scroll position before the heights of
    /// earlier blocks are known.
    top: Option<ScrollAnchor>,
    /// Set until the blocks exist again and the view scrolls to `top`.
    returning: bool,
    /// Open or closed state of sections that the user toggled or a link opened. The numbers are
    /// valid only for the current version of the file.
    folds: HashMap<usize, bool>,
    #[cfg(test)]
    gate: Gate,
}

struct Held {
    image: Image,
    /// A connection error prevented the image from loading.
    is_cut_off: Arc<AtomicBool>,
    /// ID of the watch connection when the image request started.
    connection: u64,
}

/// Destination of a Markdown link.
#[derive(Debug, PartialEq)]
pub enum Target {
    /// Address of a web page. Ask the user before the browser opens it.
    Web(String),
    /// One decoded recipient address to confirm before opening the mail app.
    Mail(String),
    /// A mail link with other recipients, other fields or an invalid address.
    UnsupportedMail,
    File(Location),
    /// A destination in the current document.
    Anchor(Anchor),
    /// Ignore other targets because opening them could launch another program.
    Refused,
}

/// The destination of a link within the document.
#[derive(Debug, PartialEq)]
pub enum Anchor {
    /// ID of a heading.
    Heading(String),
    /// A footnote or one of its references.
    Footnote(FootnoteLink),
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
            connection: 0,
            image_ready,
            scroll,
            top,
            returning: false,
            folds: HashMap::new(),
            #[cfg(test)]
            gate: None,
        }
    }

    pub fn set_source(&mut self, source: &str) {
        let old = std::mem::replace(&mut self.preview, html::Preview::new(source));
        // New or ambiguous sections keep the open or closed state specified in the file.
        self.folds = self.preview.details.keep(&old.details, &self.folds);
    }

    /// Return `true` if an image finished loading since the last poll or needs a retry.
    pub fn poll(&mut self, connection: u64) -> bool {
        self.connection = connection;
        self.image_ready.swap(false, Ordering::AcqRel) | self.drop_cut_off()
    }

    /// Evict only images that failed to load because of an earlier connection error.
    /// The next frame requests them again.
    fn drop_cut_off(&self) -> bool {
        let mut held = self.held.borrow_mut();
        let before = held.len();
        held.retain(|&id, image| {
            let again =
                image.connection < self.connection && image.is_cut_off.load(Ordering::Acquire);
            if again {
                self.images.evict(id);
            }
            !again
        });
        held.len() < before
    }

    /// Return the watch connection ID and the result for each image. `None` means still loading.
    #[cfg(test)]
    pub fn loaded(&self) -> (u64, Vec<Option<bool>>) {
        let held = self.held.borrow();
        let state = |h: &Held| match h.image.error() {
            Some(_) => Some(false),
            None => h.image.is_ready().then_some(true),
        };
        (self.connection, held.values().map(state).collect())
    }

    /// Hold back the images that this document requests from now on until the sender is dropped.
    /// A test that panics drops it too.
    #[cfg(test)]
    #[must_use]
    pub fn hold_images(&mut self) -> mpsc::Sender<()> {
        let (sender, receiver) = mpsc::channel();
        self.gate = Some(Arc::new(Mutex::new(receiver)));
        sender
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

    /// Identify the block list separately for each pane.
    fn blocks(&self) -> String {
        format!("{}/{BLOCKS}", self.key)
    }

    /// Use the document key to distinguish blocks with identical keys in different panes.
    fn go_to(&self, block: &ScrollAnchor, tx: &mut Tx) {
        let key = format!("{}/{}", self.blocks(), block.key);
        tx.scroll_to_anchor(ScrollAnchor::new(key, block.local_offset));
    }

    /// Scroll the target as close to the top as possible. For a footnote reference, target
    /// the enclosing block or table row. Ignore unknown IDs.
    pub fn go_to_anchor(&mut self, text: &Text, anchor: &Anchor, tx: &mut Tx) {
        let blocks = parse_cached_with(self.preview.body(&text.body), dialect());
        let found = match anchor {
            Anchor::Heading(id) => find_heading(&blocks, id),
            Anchor::Footnote(link) => find_note(&blocks, *link),
        };
        let Some(Found { place, row }) = found else {
            return;
        };
        let (at, folds) = self.preview.details.path(&place, &row);
        self.folds.extend(folds.into_iter().map(|n| (n, true)));
        // Do not go back to the restored position on the next scroll.
        self.returning = false;
        let blocks = match blocks.len() > MOST_WITHOUT_LIST {
            true => self.blocks(),
            false => self.key.clone(),
        };
        tx.scroll_key_to(format!("{blocks}/{at}"), 0.0);
    }

    /// The key of the scrolled element.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Format the source line numbers that follow the path. Return an empty string if unknown.
    pub fn lines(&self, text: &Text, selected: &TextSelection) -> String {
        let body = self.preview.body(&text.body);
        let blocks = parse_cached_with(body, dialect());
        let mut leaves = Vec::new();
        add_leaves(&blocks, "", &mut leaves);
        let shown = Shown::new_with(body, dialect());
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
        let connection = self.connection;
        let folder = self.folder.clone();
        let dark = k.dark;
        #[cfg(test)]
        let gate = self.gate.clone();
        let body = self.preview.body(&text.body);
        let mut document = Markdown::new(body)
            .windowed(true)
            .selectable(true)
            .dialect(dialect())
            // Long inline code in a table would be cut off otherwise.
            .wrap_anywhere(true)
            .word_break(word_break)
            .images(move |source| {
                match target(&folder, &html::image_source(source, dark)) {
                    Target::File(at) => Some(load(
                        &images,
                        &mut held.borrow_mut(),
                        at,
                        connection,
                        #[cfg(test)]
                        gate.clone(),
                    )),
                    // Images from the web are not fetched.
                    _ => None,
                }
            })
            .on_link_tx(move |s: &mut App, link, tx| s.follow(id, link, tx));
        if !self.preview.details.is_empty() {
            let folds = self.folds.clone();
            document = document.details(
                move |n, is_open| folds.get(&n).copied().unwrap_or(is_open),
                move |s: &mut App, n, is_open, _: &mut Tx| {
                    if let Some(r) = s.text_in(id).and_then(|t| t.rendered()) {
                        r.folds.insert(n, is_open);
                    }
                },
            );
        }
        let document = document.render(&style(k));
        let viewport = col()
            .key(self.key.as_str())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            // Short documents have no list that keeps the text in place while images above load.
            .scroll_anchor()
            .on_scroll_offset_state(move |s: &mut App, at, tx: &mut Tx| {
                if let Some(r) = s.text_in(id).and_then(|t| t.rendered()) {
                    r.scrolled(at.offset[1], tx);
                }
            })
            .child(col().w_full().padding(24.0).child(document));
        scroll_bar(reference::with_menu(viewport), k)
    }
}

/// The body font already reflects the user's zoom level.
fn heading_fonts(body: TextStyle) -> [TextStyle; 6] {
    HEADING_SIZES.map(|ratio| {
        let size = body.size * ratio;
        TextStyle {
            size,
            weight: 600.0,
            line_height: size * HEADING_LINE,
            ..body
        }
    })
}

fn style(k: &Kit) -> MarkdownStyle {
    // Set H1 through H6 in order. Rune applies H3 and H4 to lower levels too.
    let fonts = (1..).zip(heading_fonts(k.ty.body));
    fonts.fold(MarkdownStyle::from_kit(k), |style, (level, font)| {
        style.heading_font(level, font)
    })
}

/// How the view renders a block of text.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// One element contains all the text.
    Whole,
    /// Each line has its own element.
    Lines,
    /// The text describes an image and is not on screen.
    Image,
}

/// Text from a paragraph, heading, code block, or table cell.
struct Leaf<'a> {
    /// The keys that Rune gives to its block and to the blocks around it, such as `b2/i1/b0`.
    at: String,
    /// Rendered text without the return links that Rune adds.
    text: &'a str,
    /// Byte length of the generated suffix, including the spaces between links.
    added: usize,
    shape: Shape,
}

impl Leaf<'_> {
    /// Exclude return links from the selected text, its byte range and the element's byte length.
    fn part<'s>(&self, selected: &'s SelectedText) -> (&'s str, Range<usize>, usize) {
        let len = selected.len().saturating_sub(self.added);
        let Range { start, end } = selected.range();
        let end = end.min(len);
        let start = start.min(end);
        let text = selected.text();
        let part = &text[..text.floor_char_boundary(end - start)];
        (part, start..end, len)
    }
}

/// Zero-based first and last line numbers.
#[derive(Clone, Copy)]
struct Lines {
    first: usize,
    last: usize,
    /// If the exact position is unknown, use the lines for the entire text.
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
    /// Text elements in document order, excluding content rendered as images.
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
        // A selection can start just after one text element and end just before another. Rune does
        // not always report the intervening elements.
        let is_blank = |i: usize, t| from < to && self.leaves[i].part(t).0.trim().is_empty();
        let start = match is_blank(from, first) {
            true => (from + 1..=to).find_map(|i| self.whole(i)),
            false => self.find(from, first),
        }?;
        let end = match is_blank(to, last) {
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
        let (part, range, len) = self.leaves[leaf].part(selected);
        let around = self.lines_of(n, shown, 0..shown.len())?.around();
        if part.is_empty() {
            return Some(around);
        }
        let exact = |range| self.lines_of(n, shown, range).or(Some(around));
        // Only the endpoints reliably match because the rendered text includes extra characters.
        if self.leaves[leaf].shape == Shape::Whole {
            if range.start == 0 && shown.starts_with(part) {
                return exact(0..part.len());
            }
            if range.end == len && shown.ends_with(part) {
                return exact(shown.len() - part.len()..shown.len());
            }
        }
        // The same characters can be at several places. That does not matter on the same lines.
        let mut found: Option<Lines> = None;
        let mut from = 0;
        for _ in 0..MOST_PLACES {
            let Some(at) = shown[from..].find(part) else {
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

/// Strip whitespace and the characters Rune adds around inline code.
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
    // Rune wraps the blocks and rows of virtual lists, as in `vblocks/b2` and `vrows/vr1/r1`.
    let is_other = |part: &str| {
        part.starts_with('#')
            || [BLOCKS, "vrows", SUMMARY, DETAILS].contains(&part)
            || part
                .strip_prefix("vr")
                .is_some_and(|n| n.parse::<usize>().is_ok())
    };
    let named = inside.filter(|part| !is_other(part));
    named.take_while(is_block).collect::<Vec<_>>().join("/")
}

/// Lists the texts of `blocks`. Their order is that of `Shown`.
fn add_leaves<'a>(blocks: &'a [Block], above: &str, leaves: &mut Vec<Leaf<'a>>) {
    for (n, block) in blocks.iter().enumerate() {
        let at = match above {
            "" => format!("b{n}"),
            above => format!("{above}/b{n}"),
        };
        let mut add = |at, text, shape| {
            leaves.push(Leaf {
                at,
                text,
                added: 0,
                shape,
            });
        };
        match block {
            Block::Para(t) => {
                let text = without_return_links(t);
                add(at, text, Shape::Whole);
                if let Some(leaf) = leaves.last_mut() {
                    leaf.added = t.text.len() - text.len();
                }
            }
            Block::Heading(_, t) => add(at, &t.text, Shape::Whole),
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

/// Keep literal arrows and remove only the return links that Rune appends.
fn without_return_links(t: &Inline) -> &str {
    let is_added = |address: &str| {
        let link = FootnoteLink::parse(address);
        matches!(link, Some(FootnoteLink::Reference { .. }))
    };
    let first = t.links.iter().find(|l| is_added(&l.2));
    let text = first.map_or(&*t.text, |l| &t.text[..l.0]);
    // A space separates the text from the first link.
    match first {
        Some(_) => text.strip_suffix(' ').unwrap_or(text),
        None => text,
    }
}

/// The dialect used in `view`, so that Rune parses the document once.
fn dialect() -> Dialect {
    Dialect::new()
        .html_as_text(true)
        .html_breaks(true)
        .alerts(true)
        .footnotes(true)
        .footnote_links(true)
        .details(true)
        .hide_html_comments(true)
        .html_images(true)
        .single_tilde(true)
        .commonmark_list_interrupts(true)
}

/// The target of a link within the document.
#[derive(Debug, PartialEq)]
struct Found {
    /// Steps from the document to the target.
    place: Vec<TextStep>,
    /// The key of a table body row in the target, such as `/r1`. Empty for the block itself.
    row: String,
}

/// Visit blocks in document order. Stop when `find` returns the key of a row or an empty string
/// for the block itself.
fn find_block(blocks: &[Block], find: &mut impl FnMut(&Block) -> Option<String>) -> Option<Found> {
    let mut place = Vec::new();
    let row = find_inside(blocks, &mut place, find)?;
    Some(Found { place, row })
}

/// Leave the steps to the block in `place` if `find` accepts it.
fn find_inside(
    blocks: &[Block],
    place: &mut Vec<TextStep>,
    find: &mut impl FnMut(&Block) -> Option<String>,
) -> Option<String> {
    for (n, block) in blocks.iter().enumerate() {
        place.push(TextStep::Block(n));
        let found = find(block).or_else(|| match block {
            Block::List { items, .. } => items.iter().enumerate().find_map(|(i, item)| {
                place.push(TextStep::Item(i));
                let found = find_inside(item, place, find);
                if found.is_none() {
                    place.pop();
                }
                found
            }),
            Block::Quote(inner) => find_inside(inner, place, find),
            // These blocks contain no other blocks.
            Block::Para(_)
            | Block::Heading(..)
            | Block::Code(_)
            | Block::Mermaid(_)
            | Block::Diff(_)
            | Block::Image { .. }
            | Block::Table(_)
            | Block::Rule => None,
        });
        if found.is_some() {
            return found;
        }
        place.pop();
    }
    None
}

/// Find a heading by its GitHub ID.
fn find_heading(blocks: &[Block], id: &str) -> Option<Found> {
    // GitHub accepts uppercase letters in heading links.
    let id = id.to_lowercase();
    // Last numeric suffix used for each ID.
    let mut used: HashMap<String, usize> = HashMap::new();
    find_block(blocks, &mut |block| {
        let Block::Heading(_, t) = block else {
            return None;
        };
        let first = heading_id(&t.text);
        let mut own = first.clone();
        while used.contains_key(&own) {
            let number = used.entry(first.clone()).or_default();
            *number += 1;
            own = format!("{first}-{number}");
        }
        let is_found = own == id;
        used.insert(own, 0);
        is_found.then(String::new)
    })
}

/// Find a footnote or the block or table row that contains its reference.
fn find_note(blocks: &[Block], link: FootnoteLink) -> Option<Found> {
    match link {
        // Rune groups all footnotes in a single list at the end of the document.
        FootnoteLink::Note { note, .. } => {
            let last = blocks.len().checked_sub(1)?;
            let Block::List { items, .. } = &blocks[last] else {
                return None;
            };
            let item = note.checked_sub(1).filter(|&n| n < items.len())?;
            Some(Found {
                place: vec![TextStep::Block(last), TextStep::Item(item)],
                row: String::new(),
            })
        }
        FootnoteLink::Reference { note, reference } => {
            let link = FootnoteLink::Note { note, reference };
            find_block(blocks, &mut |block| find_link(block, link))
        }
    }
}

/// Return the key of the row with this link in a table body, or an empty string for the block.
fn find_link(block: &Block, link: FootnoteLink) -> Option<String> {
    let has_link = |t: &Inline| {
        let mut links = t.links.iter();
        links.any(|l| FootnoteLink::parse(&l.2) == Some(link))
    };
    match block {
        Block::Para(t) | Block::Heading(_, t) => has_link(t).then(String::new),
        // A link in the header targets the table itself.
        Block::Table(table) if table.head.iter().any(has_link) => Some(String::new()),
        Block::Table(table) => {
            let n = table.rows.iter().position(|row| row.iter().any(has_link))?;
            Some(match table.rows.len() > MOST_ROWS_WITHOUT_LIST {
                true => format!("/vrows/vr{n}"),
                false => format!("/r{n}"),
            })
        }
        _ => None,
    }
}

/// Create the ID of a heading by GitHub's rules, without the number for a repeated heading.
fn heading_id(text: &str) -> String {
    // Joiners are neither letters nor marks, but GitHub keeps them.
    let is_joiner = |c| matches!(c, '\u{200c}' | '\u{200d}');
    let is_word = |c: char| {
        let category = general_category(c);
        let is_other = matches!(
            category,
            GeneralCategory::DecimalNumber | GeneralCategory::ConnectorPunctuation
        );
        c.is_alphabetic() || category.is_mark() || is_other || is_joiner(c)
    };
    let kept = |c: &char| matches!(c, ' ' | '-') || is_word(*c);
    let id = text.to_lowercase();
    id.chars()
        .filter(kept)
        .collect::<String>()
        .replace(' ', "-")
}

/// Decode images on the cache worker thread. Local cache keys include the file stamp. Remote cache
/// keys use the location alone.
fn load(
    images: &ImageCache,
    held: &mut HashMap<ImageId, Held>,
    at: Location,
    connection: u64,
    #[cfg(test)] gate: Gate,
) -> Image {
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
    let held = held.entry(key).or_insert_with(|| {
        let is_cut_off = Arc::new(AtomicBool::new(false));
        let cut_off = is_cut_off.clone();
        let image = images.fetch_keyed(key, move |most| {
            #[cfg(test)]
            wait_at(&gate)?;
            let loaded = source::load(&at, None, Some(most as u64)).map_err(|failure| {
                cut_off.store(failure.is_connection, Ordering::Release);
                ImageError(failure.message)
            })?;
            match loaded {
                Loaded::Data(_, data) => Ok(data.into()),
                Loaded::Large(_) => Err(ImageError("Image exceeds the size limit.".to_owned())),
                Loaded::Same => Err(ImageError("No new image data.".to_owned())),
            }
        });
        Held {
            image,
            is_cut_off,
            connection,
        }
    });
    held.image.clone()
}

/// Wait on the image worker until the test drops the sender. If the test hangs, the image fails
/// after a time limit, and the worker is free again.
#[cfg(test)]
fn wait_at(gate: &Gate) -> Result<(), ImageError> {
    let Some(gate) = gate else {
        return Ok(());
    };
    let limit = std::time::Duration::from_secs(60);
    match gate.lock().unwrap().recv_timeout(limit) {
        Err(mpsc::RecvTimeoutError::Timeout) => {
            Err(ImageError("The test held the image too long.".to_owned()))
        }
        _ => Ok(()),
    }
}

fn target(folder: &Location, link: &str) -> Target {
    if let Some(link) = FootnoteLink::parse(link) {
        return Target::Anchor(Anchor::Footnote(link));
    }
    if let Some(id) = link.strip_prefix('#') {
        return match id {
            "" => Target::Refused,
            _ => Target::Anchor(Anchor::Heading(decode(id))),
        };
    }
    let lower = link.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Target::Web(web_address(link));
    }
    if lower.starts_with("mailto:") {
        let recipient = recipient(&link["mailto:".len()..]);
        return recipient.map_or(Target::UnsupportedMail, Target::Mail);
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

/// Match Rune's lowercase scheme and make whitespace and formatting controls visible.
fn web_address(link: &str) -> String {
    use GeneralCategory as Category;
    let is_visible = |c| {
        !matches!(
            general_category(c),
            Category::Control
                | Category::Format
                | Category::SpaceSeparator
                | Category::LineSeparator
                | Category::ParagraphSeparator
        )
    };
    let (scheme, rest) = link.split_once(':').unwrap_or_default();
    scheme.to_ascii_lowercase() + ":" + &percent_encode(rest, is_visible)
}

/// Return the address of a mail link if it has one recipient and no other fields.
fn recipient(link: &str) -> Option<String> {
    let is_escape = |after: &str| {
        let digits = after.as_bytes().get(..2);
        digits.is_some_and(|d| d.iter().all(u8::is_ascii_hexdigit))
    };
    // Check for extra fields before decoding. An escaped `?` can be part of the address.
    if link.starts_with('/') || link.contains(['?', '#']) || !link.split('%').skip(1).all(is_escape)
    {
        return None;
    }
    let address = decoded(link)?;
    let (name, domain) = address.split_once('@')?;
    let in_name = |c: char| c.is_alphanumeric() || "!#$%&'*+/=?^_`{|}~-.".contains(c);
    let is_label = |label: &str| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_alphanumeric() || c == '-')
    };
    let is_one = !name.is_empty() && name.chars().all(in_name) && domain.split('.').all(is_label);
    is_one.then_some(address)
}

/// Write each character as percent escapes of its UTF-8 bytes unless `keep` returns `true`.
pub fn percent_encode(text: &str, keep: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if keep(c) {
            out.push(c);
            continue;
        }
        for byte in c.encode_utf8(&mut [0; 4]).bytes() {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

/// Decode percent escapes such as %20. Keep the original string if the decoded bytes are not valid
/// UTF-8.
fn decode(text: &str) -> String {
    decoded(text).unwrap_or_else(|| text.to_owned())
}

/// Decode percent escapes once, or return `None` if the decoded bytes are not valid UTF-8.
fn decoded(text: &str) -> Option<String> {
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
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use rune_kit::markdown::{details_sections, parse_with};
    use rune_markdown::{Event, Parser, Tag, TagEnd, normalize_label};

    use super::*;
    use crate::look::sized;

    /// The window test `headings_follow_the_size_of_the_text` checks the rendered sizes.
    #[test]
    fn heading_fonts_keep_their_ratio_to_the_text() {
        let kit = Kit::neutral(false);
        // Body size in points and expected heading sizes in logical pixels.
        for (points, expected) in [
            (8.0, [21.333, 16.0, 13.333, 10.667, 9.333, 9.067]),
            (10.5, [28.0, 21.0, 17.5, 14.0, 12.25, 11.9]),
            (12.0, [32.0, 24.0, 20.0, 16.0, 14.0, 13.6]),
            (26.0, [69.333, 52.0, 43.333, 34.667, 30.333, 29.467]),
        ] {
            let body = sized(&kit, kit.ty.body.size, points).ty.body;
            for (font, size) in heading_fonts(body).into_iter().zip(expected) {
                assert!((font.size - size).abs() < 0.01, "{points}: {}", font.size);
                let line = font.line_height - size * 1.25;
                assert!(line.abs() < 0.01, "{points}: {}", font.line_height);
                let rest = TextStyle {
                    size: body.size,
                    line_height: body.line_height,
                    weight: body.weight,
                    ..font
                };
                assert_eq!((font.weight, rest), (600.0, body), "{points}");
            }
        }
    }

    #[test]
    fn distinguishes_relative_files_and_web_pages_from_unsupported_targets() {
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
        let page = Target::Web("https://example.com".to_owned());
        assert_eq!(target(folder, "HTTPS://example.com"), page);
        assert_eq!(target(&server, "HTTPS://example.com"), page);
        for link in [
            "",
            "#",
            "?a#절",
            "file:///C:/a.exe",
            "tel:123",
            "javascript:alert(1)",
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
    fn a_web_address_stays_as_written_except_for_hidden_characters() {
        let folder = &Location::parse(r"C:\논문".as_ref(), None);
        for (link, address) in [
            (
                "https://Example.org:8080/A%2fb/?q=%EA%B0%80&r=+#절-%231",
                "https://Example.org:8080/A%2fb/?q=%EA%B0%80&r=+#절-%231",
            ),
            ("HtTp://사용자@예.한국/가?나", "http://사용자@예.한국/가?나"),
            // Rune opens none of these, but the user can copy them.
            ("https://", "https://"),
            (
                "https://example.org/%zz/{a}|b",
                "https://example.org/%zz/{a}|b",
            ),
            // Space, line feed, zero width space, right-to-left override and no-break space.
            (
                "https://example.org/a b\nc\u{200b}d\u{202e}e\u{a0}",
                "https://example.org/a%20b%0Ac%E2%80%8Bd%E2%80%AEe%C2%A0",
            ),
        ] {
            let page = Target::Web(address.to_owned());
            assert_eq!(target(folder, link), page, "{link}");
        }
    }

    #[test]
    fn a_mail_link_has_one_recipient_and_no_other_field() {
        for folder in [r"C:\논문", "server:/논문"] {
            let folder = &Location::parse(folder.as_ref(), None);
            for (link, address) in [
                ("mailto:a@b.c", "a@b.c"),
                ("MailTo:A.b+c@Example.org", "A.b+c@Example.org"),
                // Decode once, after the check for other fields.
                ("mailto:a%3Fb@example.org", "a?b@example.org"),
                ("mailto:a%253Fb@example.org", "a%3Fb@example.org"),
                ("mailto:a%23%2F%26b%40example.org", "a#/&b@example.org"),
                ("mailto:%EA%B0%80@%EC%98%88.kr", "가@예.kr"),
                ("mailto:user@localhost", "user@localhost"),
            ] {
                let mail = Target::Mail(address.to_owned());
                assert_eq!(target(folder, link), mail, "{link}");
            }
            for link in [
                "mailto:",
                "mailto:a",
                "mailto:@b.c",
                "mailto:a@",
                "mailto:a@b..c",
                "mailto:a@-b.c",
                "mailto:a@b.c,d@e.f",
                "mailto:a@b.c%2Cd@e.f",
                "mailto:a@b.c;d@e.f",
                "mailto:a@b.c?",
                "mailto:a@b.c?to=d@e.f",
                "mailto:a@b.c?subject=x",
                "mailto:?to=a@b.c",
                "mailto:a@b.c#d",
                "mailto://a@b.c",
                "mailto:a@b.c%0D%0ABcc:d@e.f",
                "mailto:a%00@b.c",
                "mailto:a @b.c",
                "mailto:a%20@b.c",
                "mailto:a\u{202e}@b.c",
                "mailto:Name <a@b.c>",
                "mailto:%22a%22@b.c",
                // Escapes with bad digits, and bytes that are not UTF-8.
                "mailto:a%@b.c",
                "mailto:a%4@b.c",
                "mailto:a%zz@b.c",
                "mailto:a%FF@b.c",
            ] {
                assert_eq!(target(folder, link), Target::UnsupportedMail, "{link}");
            }
        }
    }

    #[test]
    fn a_link_that_starts_with_a_number_sign_names_a_heading() {
        for folder in [r"C:\논문", "server:/논문"] {
            let folder = &Location::parse(folder.as_ref(), None);
            for (link, id) in [
                ("#절", "절"),
                ("#%EC%A0%88", "절"),
                // Decode once.
                ("#%2541", "%41"),
                ("#a#b?c", "a#b?c"),
                // Nothing after the sign is a file or a web page.
                ("#a.md", "a.md"),
                ("#https://example.com", "https://example.com"),
                ("#file:///C:/a.exe", "file:///C:/a.exe"),
            ] {
                let anchor = Target::Anchor(Anchor::Heading(id.to_owned()));
                assert_eq!(target(folder, link), anchor);
            }
        }
    }

    /// The key of the heading that a link leads to.
    fn key_of(body: &str, id: &str) -> Option<String> {
        let blocks = parse_cached_with(body, dialect());
        let Found { place, row } = find_heading(&blocks, id)?;
        let (at, _) = details::Details::default().path(&place, &row);
        // Copied references use the same keys.
        let mut leaves = Vec::new();
        add_leaves(&blocks, "", &mut leaves);
        let heading = leaves.iter().find(|l| l.at == at).unwrap();
        assert!(id.to_lowercase().starts_with(&heading_id(heading.text)));
        Some(at)
    }

    #[test]
    fn headings_have_the_same_ids_as_on_github() {
        for (heading, id) in [
            (
                "예제 1. API를 *어떻게* `쓰는가`?",
                "예제-1-api를-어떻게-쓰는가",
            ),
            (
                "예제 4. 한 번에 할까, 나눠서 할까?",
                "예제-4-한-번에-할까-나눠서-할까",
            ),
            ("`a b`와 **_c_** ~~d~~ [e](f.md)", "a-b와-c-d-e"),
            ("snake_case - `--long-option`", "snake_case-----long-option"),
            (r"\*별\* &amp; 가·나 ① 2²", "별--가나--2"),
            // GitHub gave these IDs to headings in public files on 2026-12-29.
            ("구직 & 취업하기", "구직--취업하기"),
            ("트리 - 배경 지식", "트리---배경-지식"),
            ("Для кого это?", "для-кого-это"),
            ("यह क्या है?", "यह-क्या-है"),
            ("🧑🏼\u{200d}🏭 Static", "\u{200d}-static"),
        ] {
            let found = key_of(&format!("# {heading}\n"), id);
            assert_eq!(found.as_deref(), Some("b0"), "{heading}");
        }
        assert_eq!(key_of("# API\n", "API").as_deref(), Some("b0"));
        assert_eq!(key_of("# 가\n", "나"), None);
    }

    #[test]
    fn repeated_headings_have_numbers_in_document_order() {
        let body =
            "# 가\n\n가-1\n===\n\n## 가\n\n```\n# 코드\n```\n\n- 글\n\n  ## 가\n\n> # 가-1\n";
        for (id, key) in [
            ("가", Some("b0")),
            ("가-1", Some("b1")),
            // The second heading already has the first number.
            ("가-2", Some("b2")),
            ("가-3", Some("b4/i0/b1")),
            ("가-1-1", Some("b5/b0")),
            ("가-4", None),
            ("코드", None),
        ] {
            assert_eq!(key_of(body, id).as_deref(), key, "{id}");
        }
    }

    #[test]
    fn finds_headings_between_tables() {
        let row = "| # 가 | [절](#절) |\n";
        let table = format!("| 절 1 | 나 |\n| --- | --- |\n{}", row.repeat(20));
        let quoted = table.replace("| 절 1", "> | 절 1").replace("\n|", "\n> |");
        let mut body = String::new();
        for i in 0..40 {
            // Each round has five blocks.
            body += &format!("# 절\n\n{table}\n## 앞 {i}\n\n{table}\n");
            body += &format!("{quoted}>\n> - 글\n>\n>   ## 안 {i}\n\n");
        }
        for (id, key) in [
            ("절", Some("b0")),
            ("앞-0", Some("b2")),
            ("안-0", Some("b4/b1/i0/b1")),
            ("절-20", Some("b100")),
            ("앞-20", Some("b102")),
            ("안-20", Some("b104/b1/i0/b1")),
            ("절-39", Some("b195")),
            ("안-39", Some("b199/b1/i0/b1")),
            ("절-40", None),
            ("가", None),
        ] {
            assert_eq!(key_of(&body, id).as_deref(), key, "{id}");
        }
    }

    /// Fragments of unfinished Markdown. Use `¦` for a literal `|` within a fragment.
    const PIECES: &str = "<details>|<details>|<details open>|</details>|</details>|<summary>|\
        </summary>|<details\n>|<details/>|<!--|-->|<img src=a alt=\"b\">|<img src='|\
        <img src=a alt='\n|'>|<p>|</p>|<picture>|</picture>|<source srcset=b>|<pre>|</pre>|<br>|\
        <b>|</b>|[^a]|[^a]|[^b]|![^a]|[^a-2]|\\[^a]|[^a]: |\n[^a]: |\n[^a]:|\n[^b]: |\n[^a-2]: |\
        \n    |\n    |\n\n    |\n\n    |\n|\n\n|> |\n> |- |\n- |\n  |1. |\n14. |\n   14. |\
        ```|\n```\n|\n    ```\n|~~~|~|~~|$|$$|$`|`$|`|``|\
        \n\n¦ a ¦ b[^a] ¦\n¦ --- ¦ --- ¦\n|# |\n\n## |\n---\n|가|나 다|é|\t|\r\n|*|**|[|]|\
        (|)|](#a)|\\|\\[|\\]|!|&amp;|<|>|\"|'|https://a.example|\u{feff}|\0";

    /// Test each pair in short documents so unrelated syntax cannot hide a missed edit.
    #[test]
    fn all_pairs_of_pieces_have_a_view_that_shows_all_their_text() {
        let mut pieces: Vec<_> = PIECES.split('|').map(|p| p.replace('¦', "|")).collect();
        pieces.sort_unstable();
        pieces.dedup();
        for (a, b) in pieces
            .iter()
            .flat_map(|a| pieces.iter().map(move |b| (a, b)))
        {
            for doc in [
                format!("가{a}나{b}다\n라"),
                format!("| é |\n| --- |\n| 가 {a} 나 {b} 다 |\n\n라"),
                format!("> - {a}가{b}\n나\n> 다"),
                format!("> 1. 가{a}나{b}다"),
                format!("é[^a]\n\n[^a]: 가\n\n[^a]: {a}나{b}\n다"),
                format!("é[^a]\n\n> [^a]: {a}{b}\n> "),
                format!("é[^a]\n\n[^a]:\n        가{a}\n        {b}\n\n다"),
                format!("é[^a]\n\n[^a]: ```\n    가{a}\n    {b}"),
            ] {
                let preview = html::Preview::new(&doc);
                let body = preview.body(&doc);
                check_edits(&doc, body);
                assert!(keeps_containers(&doc, body), "{doc:?}: {body:?}");
            }
        }
    }

    /// Skipping preprocessing must give the same result as running it.
    fn check_edits(doc: &str, body: &str) {
        assert_eq!(body, html::Preview::changed(doc).body(doc), "{doc:?}");
    }

    /// Editors can save incomplete Markdown at any point. The preview must still render it.
    #[test]
    fn unfinished_documents_have_a_view_that_shows_all_their_text() {
        let pieces: Vec<_> = PIECES.split('|').map(|p| p.replace('¦', "|")).collect();
        // A fixed seed makes failures reproducible.
        let mut state = 1_u64;
        let mut random = |most: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % most as u64) as usize
        };
        let mut old = html::Preview::default();
        for _ in 0..5000 {
            let count = 1 + random(24);
            let doc = (0..count).map(|_| pieces[random(pieces.len())].as_str());
            let doc: String = doc.collect();
            // Print the input before parsing so a panic identifies the failing document.
            println!("{doc:?}");
            let preview = html::Preview::new(&doc);
            let body = preview.body(&doc);
            let places = (0..=body.len()).filter(|&at| body.is_char_boundary(at));
            let places: Vec<_> = places.map(|at| preview.original(at)).collect();
            assert!(places.is_sorted() && places.iter().all(|&at| doc.is_char_boundary(at)));

            check_edits(&doc, body);

            let before = preview.details.before(&old.details);
            let mut olds: Vec<_> = before.iter().flatten().collect();
            olds.sort_unstable();
            assert!(olds.windows(2).all(|pair| pair[0] < pair[1]));

            let blocks = parse_cached_with(body, dialect());
            check_sections(&preview, &doc, &blocks);
            // Rune and the parser can disagree on where a formula starts or ends.
            if !["$", "\\[", "\\("].iter().any(|mark| doc.contains(mark)) {
                check_view(&doc, body, &blocks);
            }
            old = preview;
        }
    }

    /// Record each test letter and code block with its enclosing quotes, lists, and footnotes.
    /// Number lists and items so the test can detect a move between them.
    fn letters(text: &str) -> Vec<(String, String)> {
        let mut around = Vec::new();
        let mut letters = Vec::new();
        let mut code: Option<String> = None;
        let (mut lists, mut items) = (0, 0);
        for (event, _) in Parser::new_ext(text, gfm::options()).into_offset_iter() {
            match event {
                Event::Start(Tag::BlockQuote(_)) => around.push(">".to_owned()),
                Event::Start(Tag::FootnoteDefinition(_)) => around.push("^".to_owned()),
                Event::Start(Tag::List(first)) => {
                    lists += 1;
                    around.push(format!("list {lists} from {first:?}"));
                }
                Event::Start(Tag::Item) => {
                    items += 1;
                    around.push(format!("item {items}"));
                }
                Event::End(
                    TagEnd::BlockQuote(_)
                    | TagEnd::FootnoteDefinition
                    | TagEnd::List(_)
                    | TagEnd::Item,
                ) => {
                    around.pop();
                }
                Event::Start(Tag::CodeBlock(_)) => code = Some(String::new()),
                Event::End(TagEnd::CodeBlock) => {
                    let code = code.take().unwrap_or_default();
                    letters.push((format!("code {}", code.trim_end()), around.join(" ")));
                }
                Event::Text(t) if let Some(code) = &mut code => code.push_str(&t),
                Event::Text(t) | Event::Code(t) => {
                    let found = t.chars().filter(|c| "가나다라é".contains(*c));
                    letters.extend(found.map(|c| (c.to_string(), around.join(" "))));
                }
                _ => {}
            }
        }
        letters
    }

    /// Test letters and code blocks must keep their order and nesting. HTML can add literal text.
    fn keeps_containers(doc: &str, body: &str) -> bool {
        let mut shown = letters(body).into_iter();
        letters(doc)
            .into_iter()
            .all(|letter| shown.any(|s| s == letter))
    }

    /// Vary the nesting around an image or comment and the markup on the next line.
    #[test]
    fn the_line_behind_an_image_stays_where_it_is() {
        let marks = ["> ", "- ", "1. ", "[^a]: "];
        let mut around = vec![String::new()];
        let mut from = 0;
        for _ in 0..3 {
            let last = from..around.len();
            from = last.end;
            for n in last {
                around.extend(marks.map(|mark| format!("{}{mark}", around[n])));
            }
        }
        let next = [
            "",
            "> ",
            "> > ",
            "- ",
            "* ",
            "1. ",
            "2. ",
            "2) ",
            "  ",
            "   ",
            "    ",
            "  - ",
            "   2. ",
            "> - ",
            "> 2. ",
            ">   - ",
            ">    2. ",
            "    > ",
            "     > 2. ",
            "[^b]: ",
            "# ",
        ];
        let images = [
            "<img src=a>",
            "<p>가<img src=a></p>",
            "<!-- c --> 가",
            "<!-- c -->",
        ];
        for front in [
            "",
            "나\n",
            "> 나\n",
            "é[^a]\n\n[^a]: 나\n",
            "é[^a]\n\n[^a]: 나\n\n",
        ] {
            for (around, next) in around.iter().flat_map(|a| next.map(|n| (a, n))) {
                for image in images {
                    let doc = format!("{front}{around}{image}\n{next}다\n\n라");
                    let preview = html::Preview::new(&doc);
                    let body = preview.body(&doc);
                    check_edits(&doc, body);
                    assert!(keeps_containers(&doc, body), "{doc:?}: {body:?}");
                    let blocks = parse_with(body, dialect());
                    let mut shown = shown_letters(&blocks, doc.contains("[^")).into_iter();
                    let mut written = written_letters(&doc).into_iter();
                    let is_kept = written.all(|letter| shown.any(|s| s == letter));
                    assert!(is_kept, "{doc:?}: {blocks:?}");
                }
            }
        }
    }

    /// Yield the body first, then footnotes in order of first reference, as Rune displays them.
    /// Read the parser's events so that the tests do not depend on Rune's result.
    /// Unreferenced footnotes follow in source order. Keep only the first definition of each label.
    fn parts_in_shown_order<'a>(
        events: impl Iterator<Item = (Event<'a>, Range<usize>)>,
    ) -> impl Iterator<Item = Vec<(Event<'a>, Range<usize>)>> {
        let mut parts = vec![Vec::new()];
        let mut notes: HashMap<String, usize> = HashMap::new();
        let mut open = vec![0];
        for (event, span) in events {
            match event {
                Event::Start(Tag::FootnoteDefinition(label)) => {
                    let label = normalize_label(&label).unwrap_or_default();
                    notes.entry(label).or_insert(parts.len());
                    open.push(parts.len());
                    parts.push(Vec::new());
                }
                Event::End(TagEnd::FootnoteDefinition) => {
                    open.pop();
                }
                event => parts[open[open.len() - 1]].push((event, span)),
            }
        }
        let mut order = vec![0];
        let mut at = 0;
        while at < order.len() {
            for (event, _) in &parts[order[at]] {
                if let Event::FootnoteReference(label) = event
                    && let Some(label) = normalize_label(label)
                    && let Some(note) = notes.remove(&label)
                {
                    order.push(note);
                }
            }
            at += 1;
        }
        let mut others: Vec<usize> = notes.into_values().collect();
        others.sort_unstable();
        order.append(&mut others);
        let shown = order.into_iter();
        shown.map(move |part| std::mem::take(&mut parts[part]))
    }

    /// Track the source characters in display order. Rune lists footnotes at the end.
    fn written_letters(doc: &str) -> Vec<(String, String)> {
        let events = Parser::new_ext(doc, gfm::options()).into_offset_iter();
        let mut places = Places::default();
        for (n, part) in parts_in_shown_order(events).enumerate() {
            places.around = if n == 0 { vec![] } else { vec!["^".to_owned()] };
            let mut code: Option<String> = None;
            for (event, _) in part {
                match event {
                    Event::Start(Tag::BlockQuote(_)) => places.around.push(">".to_owned()),
                    Event::Start(Tag::List(first)) => places.open_list(first),
                    Event::Start(Tag::Item) => places.open_item(),
                    Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item) => {
                        places.around.pop();
                    }
                    Event::Start(Tag::CodeBlock(_)) => code = Some(String::new()),
                    Event::End(TagEnd::CodeBlock) => {
                        places.add_code(&code.take().unwrap_or_default());
                    }
                    Event::Text(t) if let Some(code) = &mut code => code.push_str(&t),
                    Event::Text(t) | Event::Code(t) => places.add(&t),
                    _ => {}
                }
            }
        }
        places.found
    }

    /// Track the same characters and their enclosing blocks in the rendered document.
    fn shown_letters(blocks: &[Block], can_have_notes: bool) -> Vec<(String, String)> {
        let mut places = Places::default();
        match blocks {
            [body @ .., Block::Rule, Block::List { items, .. }] if can_have_notes => {
                places.read(body);
                for note in items {
                    places.around = vec!["^".to_owned()];
                    places.read(note);
                }
            }
            _ => places.read(blocks),
        }
        places.found
    }

    #[derive(Default)]
    struct Places {
        around: Vec<String>,
        lists: usize,
        items: usize,
        found: Vec<(String, String)>,
    }

    impl Places {
        fn open_list(&mut self, first: Option<u64>) {
            self.lists += 1;
            self.around
                .push(format!("list {} from {first:?}", self.lists));
        }

        fn open_item(&mut self) {
            self.items += 1;
            self.around.push(format!("item {}", self.items));
        }

        fn add(&mut self, text: &str) {
            let found = text.chars().filter(|c| "가나다라é".contains(*c));
            let around = self.around.join(" ");
            self.found
                .extend(found.map(|c| (c.to_string(), around.clone())));
        }

        fn add_code(&mut self, code: &str) {
            let code = format!("code {}", code.trim_end());
            self.found.push((code, self.around.join(" ")));
        }

        fn read(&mut self, blocks: &[Block]) {
            for block in blocks {
                match block {
                    Block::Para(t) | Block::Heading(_, t) => self.add(&t.text),
                    Block::Code(t) => self.add_code(t),
                    Block::Quote(inner) => {
                        self.around.push(">".to_owned());
                        self.read(inner);
                        self.around.pop();
                    }
                    Block::List { start, items } => {
                        self.open_list(*start);
                        for item in items {
                            self.open_item();
                            self.read(item);
                            self.around.pop();
                        }
                        self.around.pop();
                    }
                    _ => {}
                }
            }
        }
    }

    /// The source of each section must start with its tag and contain the test letters that Rune
    /// shows in it.
    fn check_sections(preview: &html::Preview, doc: &str, blocks: &[Block]) {
        let body = preview.body(doc);
        let sections = details_sections(body, dialect());
        assert_eq!(preview.details.is_empty(), sections.is_empty());
        for section in sections {
            let Range { start, end } = section.source;
            let tag = body.get(start..start + "<details".len());
            // Rune replaces a null character and then reports the range of the whole line.
            assert!(
                tag.is_some_and(|tag| tag.eq_ignore_ascii_case("<details")) || body.contains('\0'),
                "{body:?}"
            );
            let source = &doc[preview.original(start)..preview.original(end)];
            let mut inside = blocks;
            for step in &section.place {
                inside = match (step, inside) {
                    (&TextStep::Block(n), blocks) => match &blocks[n] {
                        Block::Quote(inner) => inner,
                        list @ Block::List { .. } => std::slice::from_ref(list),
                        _ => panic!("{section:?}"),
                    },
                    (&TextStep::Item(n), [Block::List { items, .. }]) => &items[n],
                    _ => panic!("{section:?}"),
                };
            }
            let mut leaves = Vec::new();
            add_leaves(inside, "", &mut leaves);
            // Rune shows the summary before any text that precedes it.
            for letter in "가나다라é".chars() {
                let count = |text: &str| text.matches(letter).count();
                let shown: usize = leaves.iter().map(|leaf| count(leaf.text)).sum();
                assert!(shown <= count(source), "{letter}: {source:?}");
            }
        }
    }

    fn check_view(doc: &str, body: &str, blocks: &[Block]) {
        let mut count = 0;
        let mut links = Vec::new();
        find_block(blocks, &mut |block| {
            count += usize::from(matches!(block, Block::Quote(_)));
            let texts: Vec<&Inline> = match block {
                Block::Para(t) | Block::Heading(_, t) => vec![t],
                Block::Table(t) => t.head.iter().chain(t.rows.iter().flatten()).collect(),
                _ => Vec::new(),
            };
            links.extend(
                texts
                    .into_iter()
                    .flat_map(|t| &t.links)
                    .map(|l| l.2.clone()),
            );
            None
        });
        // Rune also shows each section as a block quote.
        let events = Parser::new_ext(body, gfm::options()).into_offset_iter();
        let events = parts_in_shown_order(events).flatten();
        let quotes = events.filter(|(e, _)| matches!(e, Event::Start(Tag::BlockQuote(_))));
        let sections = details_sections(body, dialect());
        assert_eq!(count, quotes.count() + sections.len(), "{doc:?}");
        // Each linked reference needs exactly one return link.
        let mut there = Vec::new();
        let mut back = Vec::new();
        for link in links {
            if let Some(link) = FootnoteLink::parse(&link) {
                assert!(find_note(blocks, link).is_some(), "{link}");
                match link {
                    FootnoteLink::Note { note, reference } => there.push((note, reference)),
                    FootnoteLink::Reference { note, reference } => back.push((note, reference)),
                }
            }
        }
        there.sort_unstable();
        back.sort_unstable();
        assert_eq!(there, back, "{doc:?}");

        let letters = |t: &str| t.chars().filter(|c| "가나다라é".contains(*c)).count();
        let mut leaves = Vec::new();
        add_leaves(blocks, "", &mut leaves);
        let shown: usize = leaves.iter().map(|leaf| letters(leaf.text)).sum();
        for text in [doc, body] {
            let events = Parser::new_ext(text, gfm::options()).into_offset_iter();
            let events = parts_in_shown_order(events).flatten();
            let written = events.map(|(event, _)| match event {
                Event::Text(t) | Event::Code(t) => letters(&t),
                _ => 0,
            });
            assert!(shown >= written.sum(), "Preview omitted text from {text:?}");
        }
    }

    #[test]
    fn a_new_connection_loads_only_the_images_that_were_cut_off() {
        let at = Location::parse("server:/a.md".as_ref(), None);
        let mut note = Rendered::new(&at, 1, Arc::new(|| {}), &Place::Line(0));
        // Each pair gives the error flag and the watch connection ID when the request began.
        for (i, (cut_off, connection)) in [(true, 1), (true, 2), (false, 1)].into_iter().enumerate()
        {
            let image = note.images.rgba(1, 1, vec![i as u8; 4]);
            let held = Held {
                image: image.clone(),
                is_cut_off: Arc::new(AtomicBool::new(cut_off)),
                connection,
            };
            note.held.borrow_mut().insert(image.id(), held);
        }
        let mut poll = |connection| {
            note.image_ready.store(false, Ordering::Release);
            (note.poll(connection), note.held.borrow().len())
        };
        assert_eq!(poll(1), (false, 3));
        assert_eq!(poll(2), (true, 2));
        assert_eq!(poll(2), (false, 2), "once for each connection");
        assert_eq!(poll(5), (true, 1), "the image that loaded stays");
    }

    #[test]
    fn decodes_percent_signs() {
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz%2"), "%zz%2");
        assert_eq!(decode("%FF"), "%FF");
        assert_eq!(decode("%가나"), "%가나");
    }
}
