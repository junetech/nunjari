//! The text viewer supports line numbers, syntax highlighting, search, and navigation by line
//! number.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::sync::Arc;

use rune::text::{font_epoch, measure};
use rune::{
    El, Key, KeyEvent, Mods, ScrollSpec, SelectedText, TextEdit, TextHighlight, TextSelection,
    TextStyle, Tx, col, row, text,
};
use rune_kit::search::Fold;
use rune_kit::syntax::{Highlight, SyntaxTheme};
use rune_kit::{CodeView, Kit};

use crate::app::{App, BAR, Wake, bar, button, document_key, field, note, sizes};
use crate::document::{Event, Loader, Text, without_tabs};
use crate::image::ImageView;
use crate::language;
use crate::look::{scroll_bar, scroll_bars, sized};
use crate::markdown::{Anchor, Rendered};
use crate::reference;
use crate::search::{SearchBar, search_button};
use crate::session::{Place, View};
use crate::settings::Settings;
use crate::source::Location;
use crate::synctex::{Origin, find_word};
use crate::watch::Watch;

/// The key of the list of lines.
const LINES: &str = "lines";
/// Keys for the current search result and the SyncTeX target.
const FOUND: &str = "found";
const MARKED: &str = "marked";
/// Horizontal margins and the gap between each line number and its text, in points.
const SIDE: f32 = 12.0;
const GAP: f32 = 16.0;
/// How many of the longest lines are measured to find the widest one.
const MEASURED: usize = 8;
/// Vertical offset in points for the target line after a jump.
const CONTEXT: f32 = 160.0;

/// Recompute search matches only when the query or text changes.
#[derive(Default)]
struct Search {
    revision: u64,
    query: String,
    /// Byte ranges in the whole text.
    matches: Vec<Range<usize>>,
    /// The most recently selected search result.
    current: Option<usize>,
}

/// Layout measurements in points for text without line wrapping.
struct Wide {
    /// Cache key for the text revision, font size, and font epoch.
    of: (u64, u32, u64),
    style: TextStyle,
    /// Start of the text on a line.
    start: f32,
    /// Width of the widest measured line, including its line number and margins.
    width: f32,
}

pub struct TextView {
    /// ID of the tab showing this document.
    id: u64,
    /// The key of the scrolled element.
    key: String,
    loader: Option<Loader>,
    watch: Option<Watch>,
    text: Option<Arc<Text>>,
    /// Stable line IDs keep visible lines in place when other lines change.
    ids: Vec<u32>,
    next_id: u32,
    colours: Vec<Vec<Highlight>>,
    /// Number of text versions loaded.
    revision: u64,
    /// Visible version that owns the selection.
    drawn: Cell<u64>,
    /// Why there is no text, or why it may be out of date.
    message: Option<String>,
    /// Size of the file awaiting confirmation.
    large: Option<u64>,
    /// The first line on screen.
    top: usize,
    /// Vertical scroll offset in points.
    scroll: f32,
    /// Text viewport width. Zero until the first frame.
    room: f32,
    /// Pending horizontal scroll target specified by line number and byte range.
    aside: Option<(usize, Range<usize>)>,
    /// `None` while the lines wrap.
    wide: RefCell<Option<Wide>>,
    search_bar: SearchBar,
    search: RefCell<Search>,
    line: TextEdit,
    /// Pending SyncTeX target from the PDF. Wait for the source text to load before scrolling.
    origin: Option<Origin>,
    /// Target line and optional word range.
    marked: Option<(u32, Option<Range<usize>>)>,
    /// Exists for a Markdown file.
    markdown: Option<Rendered>,
    /// Preview for SVG files only.
    picture: Option<Box<ImageView>>,
    /// Whether the tab shows Markdown or SVG source.
    source: bool,
}

fn line_key(line: u32) -> String {
    format!("line{line}")
}

/// Key of the line number field.
fn go_to_key(id: u64) -> String {
    format!("goto{id}")
}

impl TextView {
    pub fn open(at: Location, id: u64, wake: Wake, place: &Place) -> Self {
        // Watch first, so that no change after the first read is missed.
        let watch = Watch::start(&at, {
            let wake = wake.clone();
            move || wake()
        });
        let markdown = at
            .has_extension(&["md", "markdown"])
            .then(|| Rendered::new(&at, id, wake.clone(), place));
        let (line, view, source) = match *place {
            // A line belongs to the source.
            Place::Line(line) => (line, View::default(), true),
            Place::Drawing { view, line, source } => (line, view, source),
            Place::Picture(view) => (0, view, false),
            _ => (0, View::default(), false),
        };
        let mut picture = at
            .has_extension(&["svg"])
            .then(|| Box::new(ImageView::preview(&at, id, wake.clone(), view)));
        let source = source && (markdown.is_some() || picture.is_some());
        if let Some(picture) = picture.as_mut().filter(|_| source) {
            picture.hide();
        }
        let colours = picture.is_none() || source;
        let (loader, message) = match Loader::start(at, colours, move || wake()) {
            Ok(l) => (Some(l), language::opening().to_owned()),
            Err(e) => (None, language::text_not_loaded(&e.to_string())),
        };
        TextView {
            id,
            key: document_key(id),
            loader,
            watch: watch.ok(),
            text: None,
            ids: Vec::new(),
            next_id: 0,
            colours: Vec::new(),
            revision: 0,
            drawn: Cell::new(0),
            message: Some(message),
            large: None,
            top: line,
            scroll: 0.0,
            room: 0.0,
            aside: None,
            wide: RefCell::default(),
            search_bar: SearchBar::default(),
            search: RefCell::default(),
            line: TextEdit::default(),
            origin: None,
            marked: None,
            source,
            markdown,
            picture,
        }
    }

    /// Runs only while the viewer is on screen, as [`crate::pdf::Pdf::poll`] does.
    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let Some(loader) = &self.loader else {
            return false;
        };
        if self.watch.as_ref().is_some_and(Watch::take) {
            loader.reload();
        }
        let events: Vec<Event> = std::iter::from_fn(|| loader.next_event()).collect();
        let mut changed = !events.is_empty();
        for event in events {
            match event {
                Event::Loaded(text) => {
                    let first = self.text.is_none();
                    self.set_text(text);
                    if first {
                        // The place may come from the last session.
                        self.show(tx);
                    }
                    self.reach(tx);
                }
                Event::Colours(colours) => self.colours = colours,
                Event::Notice(message) => self.set_message(message.to_owned(), None),
                Event::Large(bytes) => {
                    self.set_message(language::large_file(bytes as f64 / 1e6), Some(bytes));
                }
                Event::Failed(message) => self.message = Some(message),
            }
        }
        let connection = self.watch.as_ref().map_or(0, Watch::connection);
        if let Some(r) = self.rendered() {
            changed |= r.poll(connection);
        }
        if let Some(picture) = self.picture() {
            changed |= picture.poll(tx);
        }
        changed
    }

    fn set_message(&mut self, message: String, large: Option<u64>) {
        self.text = None;
        self.ids.clear();
        self.colours.clear();
        self.message = Some(message);
        self.large = large;
        self.revision += 1;
    }

    fn set_text(&mut self, new: Arc<Text>) {
        let old = self.text.take();
        let (start, end) = old.as_ref().map_or((0, 0), |old| old.common(&new));
        let middle = new.count() - start - end;
        // Keep the IDs of unchanged lines and reuse their highlighting until the new highlighting
        // is ready.
        let tail = self.ids.split_off(self.ids.len() - end);
        self.ids.truncate(start);
        self.ids
            .extend((0..middle as u32).map(|i| self.next_id.wrapping_add(i)));
        self.ids.extend(tail);
        self.next_id = self.next_id.wrapping_add(middle as u32);
        if self.colours.len() == old.map_or(0, |o| o.count()) {
            let tail = self.colours.split_off(self.colours.len() - end);
            self.colours.truncate(start);
            self.colours.resize(start + middle, Vec::new());
            self.colours.extend(tail);
        } else {
            self.colours.clear();
        }
        if let Some(r) = &mut self.markdown {
            r.set_source(&new.body);
        }
        if let Some(picture) = &mut self.picture {
            picture.set_text(new.clone());
        }
        self.text = Some(new);
        self.message = None;
        self.large = None;
        self.revision += 1;
    }

    /// Assign new keys to the text view elements.
    pub fn rename(&mut self, key: String) {
        if let Some(r) = &mut self.markdown {
            r.rename(&key);
        }
        if let Some(picture) = &mut self.picture {
            picture.rename(&key);
        }
        self.key = key;
    }

    /// Restore the first visible line.
    pub fn show(&mut self, tx: &mut Tx) {
        if let Some(picture) = self.picture() {
            return picture.show(tx);
        }
        match self.rendered() {
            Some(r) => r.show(tx),
            None => self.scroll_to(self.top, tx),
        }
    }

    pub fn hide(&mut self, tx: &mut Tx) {
        if self.text.is_some()
            && let Some(r) = self.rendered()
        {
            r.hide(tx);
        }
        if let Some(picture) = self.picture() {
            picture.hide();
        }
    }

    pub fn place(&self) -> Place {
        if let Some(picture) = &self.picture {
            return Place::Drawing {
                view: picture.view_place(),
                line: self.top,
                source: self.source,
            };
        }
        match self.markdown.as_ref().filter(|_| !self.source) {
            Some(r) => r.place(),
            None => Place::Line(self.top),
        }
    }

    /// The Markdown document, also while its source is on screen.
    pub fn markdown(&mut self) -> Option<&mut Rendered> {
        self.markdown.as_mut()
    }

    /// The Markdown document, unless its source is on screen.
    pub fn rendered(&mut self) -> Option<&mut Rendered> {
        self.markdown.as_mut().filter(|_| !self.source)
    }

    /// Scroll to a heading, footnote, or footnote reference in the rendered document.
    pub fn go_to_anchor(&mut self, anchor: &Anchor, tx: &mut Tx) {
        if let Some(text) = self.text.clone()
            && let Some(r) = self.rendered()
        {
            r.go_to_anchor(&text, anchor, tx);
        }
    }

    pub fn is_rendered(&self) -> bool {
        self.markdown.is_some() && !self.source
    }

    /// Return the SVG preview only when visible.
    pub fn picture(&mut self) -> Option<&mut ImageView> {
        self.picture.as_deref_mut().filter(|_| !self.source)
    }

    pub fn is_picture(&self) -> bool {
        self.picture.is_some() && !self.source
    }

    /// Whether the tab shows rendered Markdown or an SVG preview.
    fn is_preview(&self) -> bool {
        self.is_rendered() || self.is_picture()
    }

    /// Keep the first visible line in place when scaling the font size by `ratio`.
    pub fn resized(&mut self, ratio: f32, tx: &mut Tx) {
        match self.rendered() {
            Some(r) => r.resized(ratio, tx),
            None => self.scroll_to(self.top, tx),
        }
    }

    fn show_source(&mut self, source: bool, tx: &mut Tx) {
        self.hide(tx);
        self.source = source;
        if let Some(loader) = self.loader.as_ref().filter(|_| source) {
            loader.colour();
        }
        self.show(tx);
    }

    pub fn query(&mut self) -> &mut TextEdit {
        self.search_bar.field()
    }

    pub fn open_search(&mut self, tx: &mut Tx) {
        // Ignore text selected in the other pane.
        let selected = tx.text_selection();
        let selected = selected.filter(|s| !self.is_preview() && self.has(s));
        let selected = selected.map(|s| s.text().to_owned());
        self.search_bar.focus(self.id, selected.as_deref(), tx);
        self.show_search(tx);
    }

    /// Whether the selected text is in this document.
    pub fn has(&self, selected: &TextSelection) -> bool {
        let rendered = self.markdown.as_ref().filter(|_| !self.source);
        let key = rendered.map_or(self.key.as_str(), Rendered::key);
        let mut texts = selected.texts().iter();
        let is_here = |t: &SelectedText| t.path().split('/').any(|part| part == key);
        texts.next().is_some_and(is_here) && texts.all(is_here)
    }

    /// The place of the selected text in the file and an excerpt, or why there is none.
    pub fn reference(&self, selected: &TextSelection, tx: &Tx) -> Result<String, String> {
        if let Some(message) = &self.message {
            return Err(message.clone());
        }
        let changed = || language::selection_changed().to_owned();
        let shown = self
            .text
            .as_ref()
            .filter(|_| self.drawn.get() == self.revision);
        let text = shown.ok_or_else(changed)?;
        if let Some(r) = self.markdown.as_ref().filter(|_| !self.source) {
            let place = r.lines(text, selected);
            return Ok(reference::with_excerpt(
                place,
                "Rendered text",
                selected.text(),
            ));
        }
        let range = tx.virtual_document_selection().ok_or_else(changed)?;
        let at = |e: &rune::VirtualDocumentEndpoint| (e.row_index(), e.byte_offset());
        let part = text.part(at(range.start()), at(range.end()));
        let is_same = |p: &Range<usize>| text.body.get(p.clone()) == Some(selected.text());
        let part = part.filter(is_same).ok_or_else(changed)?;
        Ok(reference::with_excerpt(
            reference::lines(text, part),
            "Text",
            selected.text(),
        ))
    }

    /// Open the search bar and keep the text in place. For rendered Markdown and SVG previews,
    /// switch to the source view before searching.
    fn show_search(&mut self, tx: &mut Tx) {
        let down = self.search_bar.open();
        if self.is_preview() {
            self.show_source(true, tx);
        } else {
            self.make_room(down, tx);
        }
        tx.instant();
    }

    /// Clear the highlights and keep the current match so F3 can resume the search.
    pub fn close_search(&mut self, tx: &mut Tx) {
        let up = self.search_bar.close();
        self.make_room(-up, tx);
        tx.blur();
        tx.instant();
    }

    fn make_room(&self, height: f32, tx: &mut Tx) {
        if height != 0.0 {
            tx.scroll_to_y(self.key.as_str(), (self.scroll + height).max(0.0));
        }
    }

    /// Resume the search. If there is no previous query, focus the search field.
    fn search_on(&mut self, forward: bool, tx: &mut Tx) {
        if self.search_bar.query().is_empty() {
            self.open_search(tx);
        } else {
            self.show_search(tx);
            self.find(forward, tx);
        }
    }

    fn matches(&self) -> std::cell::RefMut<'_, Search> {
        let mut search = self.search.borrow_mut();
        let query = self.search_bar.query();
        if search.revision != self.revision || search.query != query {
            let matches = self
                .text
                .as_ref()
                .map_or(Vec::new(), |t| Fold::default().find(&t.body, query));
            *search = Search {
                revision: self.revision,
                query: query.to_owned(),
                matches,
                current: None,
            };
        }
        search
    }

    /// Shows the next or the previous match, starting at the first line on screen.
    pub fn find(&mut self, forward: bool, tx: &mut Tx) {
        let Some(text) = &self.text else { return };
        let mut search = self.matches();
        let count = search.matches.len();
        if count == 0 {
            return;
        }
        let next = match search.current.filter(|&c| c < count) {
            Some(c) if forward => (c + 1) % count,
            Some(c) => (c + count - 1) % count,
            None => {
                let top = text.range(self.top.min(text.count() - 1)).start;
                let next = search.matches.partition_point(|m| m.start < top);
                if forward {
                    next % count
                } else {
                    (next + count - 1) % count
                }
            }
        };
        let found = search.matches[next].clone();
        search.current = Some(next);
        drop(search);
        let line = text.line_at(found.start);
        // A single line can be taller than the viewport.
        let path = self.path_of(self.ids[line]);
        tx.scroll_center_highlight_in_instant(self.key.as_str(), path, FOUND);
        let start = text.range(line).start;
        self.show_part(line, found.start - start..found.end - start, tx);
    }

    /// Scroll horizontally to show the target range on an unwrapped line.
    fn show_part(&mut self, line: usize, part: Range<usize>, tx: &mut Tx) {
        if self.room == 0.0 {
            self.aside = Some((line, part));
            return;
        }
        let wide = self.wide.borrow();
        let (Some(wide), Some(text)) = (wide.as_ref(), &self.text) else {
            return;
        };
        let line = text.line(line);
        let x = |end: usize| {
            let before = without_tabs(&line[..end.min(line.len())]).into_owned();
            wide.start + measure(&before, &[], wide.style, None).0
        };
        let (left, right) = (x(part.start), x(part.end));
        let to = match right + SIDE <= self.room {
            true => 0.0,
            false => ((left + right - self.room) / 2.0).min(left - wide.start),
        };
        tx.scroll_to_x(self.key.as_str(), to);
    }

    /// Build a scroll target that identifies the line within this document. Other documents can
    /// reuse the same line key.
    fn path_of(&self, line: u32) -> String {
        format!("{}/{LINES}/{}", self.key, line_key(line))
    }

    /// Jump to the source location that corresponds to a PDF position and highlight it.
    pub fn go_to(&mut self, origin: Origin, tx: &mut Tx) {
        self.origin = Some(origin);
        self.reach(tx);
    }

    fn reach(&mut self, tx: &mut Tx) {
        let Some(text) = self.text.clone() else {
            return;
        };
        let Some(origin) = self.origin.take() else {
            return;
        };
        if self.is_preview() {
            self.show_source(true, tx);
        }
        let (line, word) = find_word(&origin, text.count(), |l| text.line(l));
        if let Some(&id) = self.ids.get(line) {
            self.marked = Some((id, word.clone()));
            // Rune cannot center the line before the first frame.
            let mut path = self.path_of(id);
            if let Some(word) = word {
                path = format!("{path}/{MARKED}");
                self.show_part(line, word, tx);
            }
            tx.scroll_key_to(path, CONTEXT);
        }
    }

    fn go_to_line(&mut self, tx: &mut Tx) {
        if let Ok(line) = self.line.text.trim().parse::<usize>() {
            self.scroll_to(line.saturating_sub(1), tx);
        }
    }

    /// Scroll the zero-based line to the top of the viewport.
    pub fn scroll_to(&mut self, line: usize, tx: &mut Tx) {
        if let Some(&id) = self.ids.get(line).or(self.ids.last()) {
            // Offset the target by one point to hide the previous line even when line heights are
            // fractional.
            tx.scroll_key_to(self.path_of(id), -1.0);
        }
    }

    /// Zero-based index of the target line and the matching word, if any.
    #[cfg(test)]
    pub fn marked(&self) -> Option<(usize, &str)> {
        let (id, word) = self.marked.as_ref()?;
        let line = self.ids.iter().position(|i| i == id)?;
        let text = self.text.as_ref()?.line(line);
        Some((line, word.clone().map_or("", |w| &text[w])))
    }

    #[cfg(test)]
    pub fn is_searching(&self) -> bool {
        self.search_bar.is_open()
    }

    #[cfg(test)]
    pub fn lines(&self) -> usize {
        self.ids.len()
    }

    #[cfg(test)]
    pub fn top(&self) -> usize {
        self.top
    }

    #[cfg(test)]
    pub fn line_text(&self, line: usize) -> Option<&str> {
        let text = self.text.as_ref()?;
        (line < text.count()).then(|| text.line(line))
    }

    /// Simulate loading a new version of the text.
    #[cfg(test)]
    pub fn replace(&mut self, body: &str) {
        self.set_text(Arc::new(Text::new(body.to_owned())));
    }

    #[cfg(test)]
    pub fn top_line(&self) -> &str {
        self.text.as_ref().map_or("", |t| t.line(self.top))
    }

    pub fn on_key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        // Switch to the source before handling these keys in a Markdown or SVG preview.
        let rendered = self.is_preview();
        match key.key {
            Key::Command('f') => self.open_search(tx),
            Key::Function(3) => self.search_on(!key.mods.shift, tx),
            Key::Command('g') => {
                if rendered {
                    self.show_source(true, tx);
                }
                tx.focus(go_to_key(self.id), true);
            }
            _ if rendered => return false,
            Key::Escape if self.marked.is_some() => self.marked = None,
            Key::Escape if self.search_bar.is_open() => self.close_search(tx),
            _ => return false,
        }
        true
    }

    pub fn view(&self, k: &Kit, dark: bool, settings: &Settings) -> El {
        let id = self.id;
        let root = col().w_full().h_full().fill(k.c.bg_base);
        let Some(document) = &self.text else {
            let message = self.message.clone().unwrap_or_default();
            let mut center = root.center().gap(12.0).child(note(k, message));
            if self.large.is_some() {
                center = center.child(button(k, language::open(), language::open()).on_press(
                    move |s: &mut App| {
                        if let Some(loader) = s.text_in(id).and_then(|t| t.loader.as_ref()) {
                            loader.allow_large();
                        }
                    },
                ));
            }
            return center;
        };
        self.drawn.set(self.revision);
        if let Some(picture) = self.picture.as_ref().filter(|_| !self.source) {
            return picture.view(k, Some(self.source_button(k)));
        }
        if let Some(r) = self.markdown.as_ref().filter(|_| !self.source) {
            let size = settings.document.now;
            let print = sized(k, k.ty.body.size, size);
            return root.child(self.rendered_bar(k, size)).child(r.view(
                document,
                &print,
                settings.word_break(),
            ));
        }
        let size = settings.code.now;
        let print = sized(k, k.ty.mono.size, size);
        let digits = document.count().to_string().len();
        let wrap = settings.word_wrap;
        let word_break = settings.word_break();
        let wide = (!wrap).then(|| self.measured(document, digits, size, &print));
        let width = wide.as_ref().map(|w| w.width);
        self.wide.replace(wide);
        let copy = document.clone();
        let mut lines = col()
            .key(LINES)
            .w_full()
            .selection_group(true)
            .virtual_rows(
                document.count(),
                print.ty.mono.line_px(),
                move |s: &App, i| {
                    let line = s.shown_text(id).and_then(|t| t.ids.get(i));
                    Cow::Owned(line.map_or_else(|| format!("none{i}"), |&l| line_key(l)))
                },
                move |s: &App, i| match s.shown_text(id) {
                    Some(t) => t.line_view(i, digits, wrap, word_break, &print),
                    None => row(),
                },
            )
            .virtual_rows_version((
                &self.key,
                self.revision,
                dark,
                size.to_bits(),
                wrap,
                word_break,
            ))
            .on_visible_rows(move |s: &mut App, rows| {
                if let Some(t) = s.text_in(id) {
                    t.top = rows.start;
                }
                false
            })
            .virtual_document_copy(self.revision, move |range| {
                let at = |e: &rune::VirtualDocumentEndpoint| (e.row_index(), e.byte_offset());
                copy.slice(at(range.start()), at(range.end()))
                    .map(str::to_owned)
            });
        let mut viewport = col()
            .key(self.key.as_str())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset_state(move |s: &mut App, at, tx: &mut Tx| {
                if let Some(t) = s.text_in(id) {
                    t.scroll = at.offset[1];
                }
                tx.live_only();
            })
            .on_layout_tx(move |s: &mut App, [_, _, width, _], tx: &mut Tx| {
                if let Some(t) = s.text_in(id) {
                    t.room = width;
                    if let Some((line, part)) = t.aside.take() {
                        t.show_part(line, part, tx);
                    }
                }
            });
        if let Some(width) = width {
            lines = lines.min_w(width);
            viewport = viewport.scroll_xy();
        }
        let viewport = reference::with_menu(viewport.child(lines));
        let viewport = match wrap {
            true => scroll_bar(viewport, k),
            false => scroll_bars(viewport, k),
        };
        root.child(self.bar(k, size))
            .children(self.search_bar.view(k, id, self.count()))
            .child(viewport)
    }

    /// Reuse the measurements until the text, font size, or font families change.
    fn measured(&self, document: &Text, digits: usize, size: f32, k: &Kit) -> Wide {
        let of = (self.revision, size.to_bits(), font_epoch());
        if let Some(wide) = self.wide.take().filter(|w| w.of == of) {
            return wide;
        }
        let style = k.ty.mono;
        let width = |text: &str| measure(text, &[], style, None).0;
        let start = SIDE + width(&"0".repeat(digits)) + GAP;
        let widest = (document.longest(MEASURED).into_iter())
            .map(|i| width(&without_tabs(document.line(i))))
            .fold(0.0, f32::max);
        Wide {
            of,
            style,
            start,
            width: start + widest + SIDE,
        }
    }

    fn line_view(
        &self,
        i: usize,
        digits: usize,
        wrap: bool,
        word_break: rune::WordBreak,
        k: &Kit,
    ) -> El {
        let Some(document) = self.text.as_ref().filter(|t| i < t.count()) else {
            return row();
        };
        let mono = k.ty.mono;
        let range = document.range(i);
        let mut code = CodeView::new(document.line(i))
            .line_numbers(false)
            .plain()
            .padding(0.0, 0.0)
            .internal_scroll(false)
            .word_break(word_break)
            .wrap_anywhere(wrap);
        if let Some(colours) = self.colours.get(i).filter(|c| !c.is_empty()) {
            code = code.spans(SyntaxTheme::from_kit(k).spans(colours, 0));
        }
        let colours = k.find_highlight_colors();
        if self.search_bar.is_open() {
            let search = self.matches();
            let first = search.matches.partition_point(|m| m.end <= range.start);
            for (n, m) in search.matches.iter().enumerate().skip(first) {
                if m.start >= range.end {
                    break;
                }
                let at = m.start.max(range.start) - range.start..m.end.min(range.end) - range.start;
                code = code.text_highlight(if search.current == Some(n) {
                    TextHighlight::new(at, colours.current_bg).key(FOUND)
                } else {
                    TextHighlight::new(at, colours.bg)
                });
            }
        }
        let id = self.id;
        let marked = self.marked.as_ref().filter(|m| self.ids[i] == m.0);
        if let Some((_, word)) = marked {
            let at = word.clone().unwrap_or(0..range.len());
            let mark = TextHighlight::new(at, colours.current_bg).key(MARKED);
            code = code.text_highlight(mark);
        }
        // Padded with spaces: every line number is as wide as the largest one.
        let number = text(format!("{:>digits$}", i + 1))
            .font(mono)
            .color(k.c.text_muted)
            .nowrap();
        let row = row().w_full();
        let (row, text) = match wrap {
            true => {
                let text = col().grow(1.0).min_w(0.0);
                (row.px(SIDE).gap(GAP).child(number), text)
            }
            // Pin the line numbers as soon as wrapping is turned off.
            false => {
                let gutter = col()
                    .pl(SIDE)
                    .pr(GAP)
                    .fill(k.c.bg_base)
                    .child(number)
                    .sticky_left(0.0)
                    .instant_changes();
                (row.pr(SIDE).child(gutter), col().grow(1.0))
            }
        };
        row.child(text.child(code.build(k))).on_press_with(
            Mods::CTRL,
            move |s: &mut App, tx: &mut Tx| {
                s.go_to_page(id, i, tx);
            },
        )
    }

    fn source_button(&self, k: &Kit) -> El {
        let (label, help) = match self.source {
            true if self.picture.is_some() => (language::preview(), language::show_preview()),
            true => (language::document(), language::show_document()),
            false => (language::source(), language::show_source()),
        };
        let (id, source) = (self.id, !self.source);
        button(k, help, label).on_press(move |s: &mut App, tx: &mut Tx| {
            if let Some(t) = s.text_in(id) {
                t.show_source(source, tx);
            }
        })
    }

    fn rendered_bar(&self, k: &Kit, size: f32) -> El {
        let mut bar = row()
            .w_full()
            .h(BAR)
            .px(12.0)
            .gap(12.0)
            .items_center()
            .fill(k.c.page)
            .child(self.source_button(k))
            .child(sizes(
                k,
                self.id,
                language::font_size(),
                format!("{size} pt"),
            ));
        if let Some(message) = &self.message {
            let message = language::old_contents(message);
            bar = bar.child(text(message).color(k.c.text_muted));
        }
        bar
    }

    /// Format the match count and the current match number, if any.
    fn count(&self) -> String {
        if !self.search_bar.is_open() || self.search_bar.query().is_empty() {
            return String::new();
        }
        let found = self.matches();
        let count = found.matches.len();
        match found.current {
            Some(c) if c < count => format!("{} / {count}", c + 1),
            _ => language::matches(count),
        }
    }

    fn bar(&self, k: &Kit, size: f32) -> El {
        let id = self.id;
        let status = |t: String| text(t).color(k.c.text_muted);
        let line = field(
            k,
            go_to_key(id),
            language::line_number(),
            k.c.bg_base,
            &self.line,
            move |s| s.text_in(id).map(|t| &mut t.line),
            move |s, tx| {
                if let Some(t) = s.text_in(id) {
                    t.go_to_line(tx);
                }
            },
        );
        let has_two = self.markdown.is_some() || self.picture.is_some();
        let source = has_two.then(|| self.source_button(k));
        let first = source.into_iter().chain([search_button(k, id)]);
        let mut items = row()
            .child(line.w(90.0))
            .child(status(language::lines(self.ids.len())));
        if let Some(message) = &self.message {
            items = items.child(status(language::old_contents(message)));
        }
        let sizes = sizes(k, self.id, language::font_size(), format!("{size} pt"));
        bar(k, first.collect(), items, sizes)
    }
}
