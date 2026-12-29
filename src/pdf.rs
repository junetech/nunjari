//! PDF viewer state, input handling, and rendering.

use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

use hayro::kurbo::{Affine, Point, Rect};
use rune::{
    BlendMode, Cursor, Drag, El, Key, KeyEvent, Phase, Pixels, PopupItem, PopupMenu, ScrollPos,
    TextEdit, Tx, WakeKey, col, el, row, text,
};
use rune_kit::{Kit, ScrollBar};

use crate::app::{App, Wake, bar, button, document_key, note, sizes};
use crate::language;
use crate::layout::{Anchor, Layout, ZOOMS, Zoom, percent, step};
use crate::look::{Step, scroll_style};
use crate::reference::{self, COPY};
use crate::render::{Event, Job, Renderer};
use crate::search::{SearchBar, search_button};
use crate::session::Place;
use crate::source::Location;
use crate::synctex::{self, Around};
use crate::watch::Watch;
use crate::words::{Area, Position, Words};

/// Memory budget for cached page images. Visible pages can exceed this budget.
const CACHE_BYTES: u64 = 64 << 20;

/// Scroll interval while dragging a selection beyond the window.
const PULL: Duration = Duration::from_millis(16);
const PULL_KEY: WakeKey = WakeKey::new(1);

struct Image {
    job: Job,
    pixels: Pixels,
    bytes: u64,
}

/// Selection created by dragging.
struct Selection {
    /// A single click anchors a position, a double-click a word, and further clicks a paragraph.
    from: (Position, Position),
    clicks: u32,
    /// Full range of the current selection.
    range: (Position, Position),
}

impl Selection {
    /// The part on `page`, in bytes of its text.
    fn on(&self, page: usize) -> Option<Range<usize>> {
        let (from, to) = self.range;
        let start = if page == from.page { from.at } else { 0 };
        let end = if page == to.page { to.at } else { usize::MAX };
        ((from.page..=to.page).contains(&page) && start < end).then_some(start..end)
    }
}

/// Pending copy request while the selected text loads.
enum Wanted {
    Text,
    /// Copy a reference using this file path.
    Reference(String),
}

/// The selection or page to refer to.
#[derive(Clone, Copy, PartialEq)]
pub struct Part {
    document: u64,
    page: usize,
    selection: Option<(Position, Position)>,
}

/// A search result identified by page index and match index on that page.
type Match = (usize, usize);

pub struct Pdf {
    /// ID of the tab showing this PDF.
    id: u64,
    /// The key of the scrolled element.
    key: String,
    renderer: Option<Renderer>,
    watch: Option<Watch>,
    message: Option<String>,
    /// The file is being read, for the first time or because it may have changed.
    reading: bool,
    /// A newer version of the file is available.
    replaced: bool,
    document: u64,
    sizes: Vec<(f32, f32)>,
    /// Map TeX coordinates to the displayed pages.
    turns: Vec<Affine>,
    zoom: Zoom,
    layout: Layout,
    viewport: (f32, f32),
    scale: f32,
    /// How far the pages are scrolled to the left and up.
    across: f32,
    scroll: f32,
    page: usize,
    /// The pages on screen.
    shown: Range<usize>,
    images: HashMap<usize, Image>,
    /// Extract text from each page on demand.
    words: Vec<Option<Words>>,
    /// The pages asked for last.
    asked: Vec<usize>,
    /// The pointer has been over the pages, so their text may be selected next.
    pointed: bool,
    on_text: bool,
    selection: Option<Selection>,
    /// The user is selecting text with the mouse button held down.
    selecting: bool,
    /// The pages of the selection are being read.
    copying: Option<Wanted>,
    /// Why a reference was not copied.
    problem: Option<String>,
    /// Pointer coordinates relative to the viewport during a drag outside it.
    pull: Option<(f32, f32)>,
    search_bar: SearchBar,
    /// The query searched for last.
    searched: String,
    /// Byte ranges of search matches on each page.
    found: Vec<Vec<Range<usize>>>,
    /// The most recently selected search result.
    current: Option<Match>,
    /// PDF pages and regions that correspond to the selected source line.
    marked: Vec<(usize, Area)>,
    /// Jump to the first target once the viewport size is known.
    aiming: bool,
    /// The first draw established the viewport size.
    drawn: bool,
    /// Initial position to use after the first draw.
    start: Option<Anchor>,
}

impl Pdf {
    pub fn open(at: Location, id: u64, wake: Wake, place: &Place) -> Self {
        // Watch first, so that no change after the first read is missed.
        let watch = Watch::start(&at, {
            let wake = wake.clone();
            move || wake()
        });
        let (renderer, message) = match Renderer::start(at, move || wake()) {
            Ok(r) => (Some(r), language::opening().to_owned()),
            Err(e) => (None, language::pdf_not_loaded(&e.to_string())),
        };
        let (start, zoom) = match *place {
            Place::Page {
                page,
                fraction,
                zoom,
            } => (Some(Anchor { page, fraction }), zoom),
            _ => (None, None),
        };
        Pdf {
            id,
            key: document_key(id),
            watch: watch.ok(),
            reading: renderer.is_some(),
            renderer,
            message: Some(message),
            replaced: false,
            document: 0,
            sizes: Vec::new(),
            turns: Vec::new(),
            zoom: zoom.map_or(Zoom::FitWidth, Zoom::Factor),
            layout: Layout::default(),
            // The first drawing reports the real size.
            viewport: (900.0, 900.0),
            scale: 1.0,
            across: 0.0,
            scroll: 0.0,
            page: 0,
            shown: 0..0,
            images: HashMap::new(),
            words: Vec::new(),
            asked: Vec::new(),
            pointed: false,
            on_text: false,
            selection: None,
            selecting: false,
            copying: None,
            problem: None,
            pull: None,
            search_bar: SearchBar::default(),
            searched: String::new(),
            found: Vec::new(),
            current: None,
            marked: Vec::new(),
            aiming: false,
            drawn: false,
            start,
        }
    }

    /// File revision counter.
    #[cfg(test)]
    pub fn version(&self) -> u64 {
        self.document
    }

    #[cfg(test)]
    pub fn pages(&self) -> usize {
        self.layout.pages.len()
    }

    /// Number of pages with an image.
    #[cfg(test)]
    pub fn drawn_pages(&self) -> usize {
        self.images.len()
    }

    #[cfg(test)]
    pub fn renderer(&self) -> &Renderer {
        self.renderer.as_ref().unwrap()
    }

    #[cfg(test)]
    pub fn read_pages(&self) -> usize {
        self.words.iter().flatten().count()
    }

    /// Number of pages in the current request for text extraction.
    #[cfg(test)]
    pub fn waiting_pages(&self) -> usize {
        self.asked.len()
    }

    #[cfg(test)]
    pub fn matches(&self) -> usize {
        self.found.iter().map(Vec::len).sum()
    }

    #[cfg(test)]
    pub fn is_marked(&self, page: usize) -> bool {
        self.marked.iter().any(|m| m.0 == page)
    }

    /// Find the text on a page and return the normalized coordinates of its first word.
    #[cfg(test)]
    pub fn find_on(&self, page: usize, text: &str) -> Option<Area> {
        let words = self.words[page].as_ref()?;
        let start = words.find(text).first()?.start;
        let length = text.find(' ').unwrap_or(text.len());
        Some(words.areas(start..start + length)[0])
    }

    /// Whether a mark covers the middle of an area.
    #[cfg(test)]
    pub fn is_marked_at(&self, page: usize, area: Area) -> bool {
        let (x, y) = ((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0);
        let covers = |m: &Area| (m[0]..m[2]).contains(&x) && (m[1]..m[3]).contains(&y);
        self.marked.iter().any(|m| m.0 == page && covers(&m.1))
    }

    pub fn place(&self) -> Place {
        let Some(anchor) = self.start.or_else(|| self.layout.anchor(self.scroll)) else {
            return Place::Start;
        };
        Place::Page {
            page: anchor.page,
            fraction: anchor.fraction,
            zoom: match self.zoom {
                Zoom::FitWidth => None,
                Zoom::Factor(f) => Some(f),
            },
        }
    }

    /// Recalculate the layout while keeping the same content at the top of the viewport.
    fn relayout(&mut self, tx: &mut Tx) {
        self.relayout_around((self.viewport.0 / 2.0, 0.0), tx);
    }

    /// Recalculate the layout while keeping the content at `at` fixed in the viewport.
    fn relayout_around(&mut self, at: (f32, f32), tx: &mut Tx) {
        let new = Layout::new(&self.sizes, self.zoom, self.viewport.0, self.scale);
        if new == self.layout {
            return;
        }
        let anchor = self.layout.anchor(self.scroll + at.1);
        let across = self.layout.across(self.across + at.0);
        self.layout = new;
        if let Some(anchor) = anchor {
            let y = self.layout.offset(anchor) - at.1;
            self.go(self.layout.right_of_middle(across) - at.0, y, tx);
        }
        self.moved();
    }

    /// Update the set of visible pages.
    fn moved(&mut self) {
        self.page = self.layout.current(self.scroll, self.viewport.1);
        self.shown = self.layout.visible(self.scroll, self.viewport.1);
    }

    /// The closest position to `(x, y)` that the pages can scroll to.
    fn within(&self, x: f32, y: f32) -> (f32, f32) {
        let limit = |size: u32, viewport: f32| (size as f32 / self.scale - viewport).max(0.0);
        (
            x.clamp(0.0, limit(self.layout.width, self.viewport.0)),
            y.clamp(0.0, limit(self.layout.height, self.viewport.1)),
        )
    }

    fn go(&mut self, x: f32, y: f32, tx: &mut Tx) {
        (self.across, self.scroll) = self.within(x, y);
        tx.scroll_to_instant(self.key.as_str(), self.across, self.scroll);
        self.moved();
    }

    /// Request visible pages first. Add the next and previous pages if the cache budget permits.
    fn request(&mut self) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        let shown = self.layout.visible(self.scroll, self.viewport.1);
        let wanted = self.layout.wanted(shown, CACHE_BYTES);
        let jobs = wanted
            .iter()
            .map(|&page| Job {
                document: self.document,
                page,
                width: self.layout.pages[page].w,
            })
            .filter(|job| self.images.get(&job.page).is_none_or(|i| i.job != *job))
            .collect();
        renderer.set_jobs(jobs);
        // Drop the pages farthest from the screen first.
        let mut total: u64 = self.images.values().map(|i| i.bytes).sum();
        while total > CACHE_BYTES {
            let far = self
                .images
                .keys()
                .copied()
                .filter(|p| !wanted.contains(p))
                .max_by_key(|p| p.abs_diff(self.page));
            let Some(image) = far.and_then(|p| self.images.remove(&p)) else {
                break;
            };
            total -= image.bytes;
        }
        self.request_words();
    }

    /// After pointer movement, request text for visible pages. Include all pages in the
    /// selection. For a search, also request the remaining pages starting from the current
    /// page.
    fn request_words(&mut self) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        let mut wanted = Vec::new();
        if self.pointed {
            wanted.extend(self.shown.clone());
        }
        if let Some(s) = &self.selection {
            wanted.extend(s.range.0.page..=s.range.1.page);
        }
        if !self.sought().is_empty() {
            wanted.extend(self.page..self.words.len());
            wanted.extend(0..self.page);
        }
        let mut missing: Vec<bool> = self.words.iter().map(Option::is_none).collect();
        wanted.retain(|&p| missing.get_mut(p).is_some_and(std::mem::take));
        if wanted != self.asked {
            renderer.set_texts(self.document, wanted.clone());
            self.asked = wanted;
        }
    }

    pub fn query(&mut self) -> &mut TextEdit {
        self.search_bar.field()
    }

    pub fn search_height(&self) -> f32 {
        self.search_bar.height()
    }

    /// The active query, or an empty string when the search bar is closed.
    fn sought(&self) -> &str {
        match self.search_bar.is_open() {
            true => self.search_bar.query(),
            false => "",
        }
    }

    /// Searches again if the query has changed.
    pub fn typed(&mut self) {
        if self.searched != self.search_bar.query() {
            self.search();
        }
    }

    /// Search the available text now and each remaining page as its text arrives.
    fn search(&mut self) {
        if self.searched != self.search_bar.query() {
            self.searched = self.search_bar.query().to_owned();
            self.current = None;
        }
        let find = |w: &Option<Words>| w.as_ref().map_or(Vec::new(), |w| w.find(self.sought()));
        self.found = self.words.iter().map(find).collect();
        self.request_words();
    }

    pub fn open_search(&mut self, tx: &mut Tx) {
        let selected = self.selected();
        self.search_bar.focus(self.id, selected.as_deref(), tx);
        self.show_search(tx);
    }

    fn show_search(&mut self, tx: &mut Tx) {
        let down = self.search_bar.open();
        self.make_room(down, tx);
        self.search();
        tx.instant();
    }

    /// Clear the highlights and stop extracting text from pages requested only for search.
    /// Keep the current match so F3 can resume the search.
    pub fn close_search(&mut self, tx: &mut Tx) {
        let up = self.search_bar.close();
        self.make_room(-up, tx);
        self.search();
        tx.blur();
        tx.instant();
    }

    /// Move the top of the viewport by `height` points and adjust the scroll offset
    /// to keep the pages in place. A negative value moves the top up.
    fn make_room(&mut self, height: f32, tx: &mut Tx) {
        if height != 0.0 {
            self.viewport.1 -= height;
            self.go(self.across, self.scroll + height, tx);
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

    /// Start of a match in content coordinates, in points.
    fn area(&self, (page, n): Match) -> Option<[f32; 4]> {
        let words = self.words.get(page)?.as_ref()?;
        let area = *words.areas(self.found[page].get(n)?.clone()).first()?;
        self.on_content(page, area)
    }

    /// A place on a page, in points of the content.
    fn on_content(&self, page: usize, area: Area) -> Option<[f32; 4]> {
        let r = self.layout.pages.get(page)?;
        let at = |from: u32, size: u32, part: f32| (from as f32 + part * size as f32) / self.scale;
        Some([
            at(r.x, r.w, area[0]),
            at(r.y, r.h, area[1]),
            at(r.x, r.w, area[2]),
            at(r.y, r.h, area[3]),
        ])
    }

    /// Shows the next or the previous match, starting at the top of the window.
    pub fn find(&mut self, forward: bool, tx: &mut Tx) {
        let pages = self.found.iter().enumerate();
        let all: Vec<Match> = pages
            .flat_map(|(page, found)| (0..found.len()).map(move |n| (page, n)))
            .collect();
        if all.is_empty() {
            return;
        }
        let next = match self.current {
            Some(current) => all.partition_point(|m| *m < current) + usize::from(forward),
            None => {
                let below = |m: &Match| {
                    m.0 > self.page || self.area(*m).is_some_and(|a| a[1] >= self.scroll)
                };
                all.iter().position(below).unwrap_or(all.len())
            }
        };
        let next = if forward {
            next % all.len()
        } else {
            (next + all.len() - 1) % all.len()
        };
        self.current = Some(all[next]);
        if let Some(area) = self.area(all[next]) {
            self.reveal(area, tx);
        }
    }

    /// Whether the viewer is loading or reloading the PDF.
    pub fn is_reading(&self) -> bool {
        self.reading
    }

    /// Whether the file may have changed while the viewer was not on screen.
    pub fn may_have_changed(&self) -> bool {
        self.watch.as_ref().is_some_and(Watch::changed)
    }

    /// Whether a new version of the file loaded since the last call.
    pub fn take_replaced(&mut self) -> bool {
        std::mem::take(&mut self.replaced)
    }

    /// Return the page, page coordinates in PDF points, and nearby words for a position in the
    /// document.
    pub fn point(&self, x: f32, y: f32) -> Option<(usize, (f32, f32), Around)> {
        let (page, across, down) = self.layout.at(x, y)?;
        let size = self.sizes.get(page)?;
        let words = self.position(x, y).filter(|p| p.1).and_then(|(p, _)| {
            let words = self.words.get(p.page)?.as_ref()?;
            Some(Around::new(&words.text, p.at))
        });
        let at = Point::new((across * size.0).into(), (down * size.1).into());
        let at = self.turns.get(page)?.inverse() * at;
        Some((page, (at.x as f32, at.y as f32), words.unwrap_or_default()))
    }

    /// Mark locations in page coordinates (points) and jump to the first.
    pub fn mark(&mut self, areas: Vec<(usize, synctex::Area)>, tx: &mut Tx) {
        // SyncTeX can have coordinates outside the page.
        let part = |(page, a): (usize, synctex::Area)| {
            let (&(w, h), turn) = (self.sizes.get(page)?, self.turns.get(page)?);
            let [x0, y0, x1, y1] = a.map(f64::from);
            let a = turn.transform_rect_bbox(Rect { x0, y0, x1, y1 });
            let part = [
                a.x0 as f32 / w,
                a.y0 as f32 / h,
                a.x1 as f32 / w,
                a.y1 as f32 / h,
            ];
            Some((page, part.map(|p| p.clamp(0.0, 1.0))))
        };
        self.marked = areas.into_iter().filter_map(part).collect();
        self.selection = None;
        self.aiming = true;
        self.aim(tx);
    }

    /// Wait for the first frame to establish the viewport size before showing the first mark.
    fn aim(&mut self, tx: &mut Tx) {
        if !self.aiming || !self.drawn {
            return;
        }
        self.aiming = false;
        let first = self.marked.first();
        if let Some(area) = first.and_then(|&(page, area)| self.on_content(page, area)) {
            self.reveal(area, tx);
        }
    }

    /// Center the target in the viewport unless it is already visible.
    fn reveal(&mut self, area: [f32; 4], tx: &mut Tx) {
        let place = |from: f32, to: f32, scroll: f32, size: f32| {
            if from >= scroll && to <= scroll + size {
                scroll
            } else {
                (from + to - size) / 2.0
            }
        };
        let x = place(area[0], area[2], self.across, self.viewport.0);
        let y = place(area[1], area[3], self.scroll, self.viewport.1);
        if (x, y) != (self.across, self.scroll) {
            self.go(x, y, tx);
            self.request();
        }
    }

    /// Nearest text position to a point in the document and whether the point hits text.
    fn position(&self, x: f32, y: f32) -> Option<(Position, bool)> {
        let (page, x, y) = self.layout.at(x, y)?;
        let (at, on_text) = self.words.get(page)?.as_ref()?.position(x, y)?;
        Some((Position { page, at }, on_text))
    }

    fn pointed(&mut self, x: f32, y: f32, tx: &mut Tx) {
        if !self.pointed {
            self.pointed = true;
            self.request_words();
        }
        let on_text = self.position(x, y).is_some_and(|p| p.1);
        if on_text == self.on_text {
            tx.live_only();
        }
        self.on_text = on_text;
    }

    fn dragged(&mut self, drag: &Drag, tx: &mut Tx) {
        match drag.phase {
            Phase::Down => {
                self.selecting = true;
                self.marked.clear();
                self.copying = None;
                if tx.mods().shift && self.selection.is_some() {
                    self.select(drag.x, drag.y, 1);
                } else {
                    self.selection = None;
                    self.select(drag.x, drag.y, drag.clicks);
                }
            }
            // The press went to the source.
            Phase::Move if !self.selecting => return,
            Phase::Move => {
                self.select(drag.x, drag.y, drag.clicks);
                let (x, y) = (drag.x - self.across, drag.y - self.scroll);
                let inside =
                    (0.0..=self.viewport.0).contains(&x) && (0.0..=self.viewport.1).contains(&y);
                let resting = self.pulled_to().is_none();
                self.pull = (!inside).then_some((x, y));
                self.pull_again(resting, tx);
            }
            Phase::Up => {
                self.selecting = false;
                self.pull = None;
            }
        }
        self.request_words();
    }

    /// Extend the selection from the drag anchor to a point in the document.
    fn select(&mut self, x: f32, y: f32, clicks: u32) {
        let Some((at, _)) = self.position(x, y) else {
            return;
        };
        let clicks = self.selection.as_ref().map_or(clicks, |s| s.clicks);
        let mut to = (at, at);
        if let Some(words) = self.words[at.page].as_ref().filter(|_| clicks > 1) {
            let around = match clicks {
                2 => words.word(at.at),
                _ => words.paragraph(at.at),
            };
            to.0.at = around.start;
            to.1.at = around.end;
        }
        let from = self.selection.as_ref().map_or(to, |s| s.from);
        self.selection = Some(Selection {
            from,
            clicks,
            range: (from.0.min(to.0), from.1.max(to.1)),
        });
    }

    /// Next scroll position while dragging outside the viewport. Scroll faster as the pointer moves
    /// farther out. Return `None` at the scroll limit in that direction.
    fn pulled_to(&self) -> Option<(f32, f32)> {
        let (x, y) = self.pull?;
        let by =
            |at: f32, size: f32| (at.min(0.0) + (at - size).max(0.0)).clamp(-200.0, 200.0) / 4.0;
        let (across, down) = (by(x, self.viewport.0), by(y, self.viewport.1));
        let to = self.within(self.across + across, self.scroll + down);
        (to != (self.across, self.scroll)).then_some(to)
    }

    /// Starts the timer of [`Self::pull`] if the pages were `resting` and can move now.
    fn pull_again(&self, resting: bool, tx: &mut Tx) {
        if resting && self.pulled_to().is_some() {
            tx.wake_after_key(PULL_KEY, PULL);
        }
    }

    /// Moves the pages and the end of the selection during a drag past the edge of the window.
    /// Returns whether either changed. The timer runs only while the pages can move.
    fn pull(&mut self, tx: &mut Tx) -> bool {
        let Some((x, y)) = self.pull else {
            return false;
        };
        let to = self.pulled_to();
        if let Some((across, down)) = to {
            self.go(across, down, tx);
        }
        let before = self.selected_range();
        self.select(x + self.across, y + self.scroll, 1);
        self.pull_again(true, tx);
        to.is_some() || self.selected_range() != before
    }

    fn select_all(&mut self) {
        let from = Position::default();
        let to = Position {
            page: self.words.len().saturating_sub(1),
            at: usize::MAX,
        };
        self.selection = Some(Selection {
            from: (from, from),
            clicks: 1,
            range: (from, to),
        });
        self.request_words();
    }

    fn selected_range(&self) -> Option<(Position, Position)> {
        let range = self.selection.as_ref()?.range;
        (range.0 < range.1).then_some(range)
    }

    fn has_selection(&self) -> bool {
        self.selected_range().is_some()
    }

    /// Selected text, or `None` while any selected page still lacks text.
    fn selected(&self) -> Option<String> {
        let selection = self.selection.as_ref()?;
        let mut text = String::new();
        for page in selection.range.0.page..=selection.range.1.page {
            let words = self.words.get(page)?.as_ref()?;
            let Some(range) = selection.on(page) else {
                continue;
            };
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&words.text[range.start..range.end.min(words.text.len())]);
        }
        Some(text)
    }

    fn copy(&mut self, wanted: Wanted, tx: &mut Tx) {
        let Some(text) = self.selected() else {
            self.copying = Some(wanted);
            return;
        };
        let text = match wanted {
            Wanted::Text => text,
            Wanted::Reference(path) => {
                let place = path + &reference::on_pages(&self.places());
                reference::with_excerpt(place, "Text", &text)
            }
        };
        if !text.is_empty() {
            tx.copy(text);
        }
    }

    pub fn copy_text(&mut self, tx: &mut Tx) {
        self.copy(Wanted::Text, tx);
    }

    /// Start and end of the selected text. Omit the end if one area covers the whole selection.
    fn places(&self) -> Vec<(usize, Option<Area>)> {
        let Some(selection) = &self.selection else {
            return Vec::new();
        };
        let pages = selection.range.0.page..=selection.range.1.page;
        let regions = |page: usize| {
            let words = self.words.get(page)?.as_ref()?;
            let range = selection.on(page)?;
            let part = words
                .text
                .get(range.start..range.end.min(words.text.len()))?;
            let part = reference::trimmed(part);
            let range = range.start + part.start..range.start + part.end;
            (!part.is_empty()).then(|| (page, words.regions(range)))
        };
        let Some((first, regions_there)) = pages.clone().find_map(regions) else {
            // Only white space is selected.
            return vec![(selection.range.0.page, None)];
        };
        let start = regions_there.first().copied();
        let (last, end) = match pages.rev().find_map(regions) {
            Some((page, regions)) if page > first => (page, regions.last().copied()),
            _ => (first, regions_there.get(1).copied()),
        };
        let mut places = vec![(first, start)];
        places.extend((last > first || end.is_some()).then_some((last, end)));
        places
    }

    /// Target of the context menu at this point, either the selection or the page.
    pub fn part(&self, x: f32, y: f32) -> Option<Part> {
        Some(Part {
            document: self.document,
            page: self.layout.at(x, y)?.0,
            selection: self.selected_range(),
        })
    }

    pub fn selected_part(&self) -> Option<Part> {
        let selection = self.selected_range()?;
        Some(Part {
            document: self.document,
            page: selection.0.page,
            selection: Some(selection),
        })
    }

    pub fn menu_of_part(&self) -> PopupMenu {
        let selected = self.has_selection();
        let copy = PopupItem::new(COPY, language::copy())
            .key_equivalent("ctrl+c".parse().expect("valid copy shortcut"));
        PopupMenu::new()
            .item(copy.enabled(selected))
            .item(reference::item(selected))
    }

    /// Copies a reference to the part that the menu was opened on, or tells why not.
    pub fn copy_reference(&mut self, part: Part, path: String, tx: &mut Tx) -> Result<(), String> {
        if let Some(message) = &self.message {
            return Err(message.clone());
        }
        if (part.document, part.selection) != (self.document, self.selected_range()) {
            return Err(language::selection_changed().to_owned());
        }
        match part.selection {
            Some(_) => self.copy(Wanted::Reference(path), tx),
            None => tx.copy(path + &reference::on_pages(&[(part.page, None)])),
        }
        Ok(())
    }

    /// Why a reference was not copied after all. Each problem is told once.
    pub fn take_problem(&mut self) -> Option<String> {
        self.problem.take()
    }

    pub fn on_key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        match key.key {
            Key::Command('f') => self.open_search(tx),
            Key::Function(3) => self.search_on(!key.mods.shift, tx),
            Key::Command('c') if self.has_selection() => self.copy_text(tx),
            Key::Command('a') => self.select_all(),
            Key::Escape if !self.marked.is_empty() => self.marked.clear(),
            Key::Escape if self.has_selection() => self.selection = None,
            Key::Escape if self.search_bar.is_open() => self.close_search(tx),
            _ => return false,
        }
        true
    }

    fn set_zoom(&mut self, zoom: Zoom, at: Option<(f32, f32)>, tx: &mut Tx) {
        self.zoom = zoom;
        self.relayout_around(at.unwrap_or((self.viewport.0 / 2.0, 0.0)), tx);
        self.request();
    }

    /// Keep the point under the pointer fixed during zoom. If the pointer position is unknown,
    /// preserve the top of the viewport.
    pub fn step(&mut self, by: Step, at: Option<(f32, f32)>, tx: &mut Tx) {
        // The first page layout determines the initial zoom level.
        let now = (!self.layout.pages.is_empty()).then_some(self.layout.factor);
        let next = |up| step(now?, up).map(Zoom::Factor);
        let zoom = match by {
            Step::Reset => Some(Zoom::FitWidth),
            Step::Larger => next(true),
            Step::Smaller => next(false),
        };
        if let Some(zoom) = zoom {
            self.set_zoom(zoom, at, tx);
        }
    }

    fn percent(&self) -> String {
        percent(self.layout.factor).to_string()
    }

    /// Zoom levels for the menu. [`Self::choose`] parses the item identifiers as percentages.
    pub fn menu(&self) -> PopupMenu {
        let zooms = ZOOMS.map(|z| (z.to_string(), format!("{z}%")));
        PopupMenu::picker(zooms, &self.percent())
    }

    pub fn choose(&mut self, percent: &str, tx: &mut Tx) {
        if let Ok(percent) = percent.parse::<u16>() {
            self.set_zoom(Zoom::Factor(f32::from(percent) / 100.0), None, tx);
        }
    }

    fn scrolled(&mut self, at: ScrollPos, tx: &mut Tx) {
        let viewport = (at.viewport[0], at.viewport[1]);
        let resting = self.pulled_to().is_none();
        [self.across, self.scroll] = at.offset;
        self.pull_again(resting, tx);
        self.drawn = true;
        if let Some(anchor) = self.start.take() {
            // The first draw establishes the viewport size.
            self.viewport = viewport;
            self.relayout(tx);
            let middle = self.layout.right_of_middle(0.0) - self.viewport.0 / 2.0;
            self.go(middle, self.layout.offset(anchor), tx);
            self.request();
            self.aim(tx);
            return;
        }
        if viewport != self.viewport {
            self.viewport = viewport;
            self.relayout(tx);
            self.request();
            self.aim(tx);
            return;
        }
        let before = (self.page, self.shown.clone());
        self.moved();
        self.request();
        self.aim(tx);
        if before == (self.page, self.shown.clone()) {
            // Nothing drawn by the view changed.
            tx.live_only();
        }
    }

    /// Process pending file events only while the viewer is visible. Events that arrive while
    /// hidden wait for the next poll without waking the app again.
    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        if self.scale != tx.scale() {
            self.scale = tx.scale();
            self.relayout(tx);
            changed = true;
        }
        let mut events = Vec::new();
        if let Some(r) = &self.renderer {
            if self.watch.as_ref().is_some_and(Watch::take) {
                r.reload();
                self.reading = true;
            }
            events.extend(std::iter::from_fn(|| r.next_event()));
        }
        for event in events {
            if matches!(event, Event::Same) {
                self.reading = false;
                continue;
            }
            changed = true;
            match event {
                Event::Loaded {
                    document,
                    sizes,
                    turns,
                } => {
                    self.reading = false;
                    self.replaced = !self.sizes.is_empty();
                    self.marked.clear();
                    self.document = document;
                    self.message = None;
                    // Old images stay on screen until the new ones are ready.
                    self.images.retain(|&p, _| p < sizes.len());
                    // Discard the extracted text because the new PDF can contain different
                    // text.
                    self.words = vec![None; sizes.len()];
                    self.asked.clear();
                    self.selection = None;
                    if let Some(Wanted::Reference(_)) = self.copying.take() {
                        self.problem = Some(language::selection_changed().to_owned());
                    }
                    self.current = None;
                    self.search();
                    self.sizes = sizes;
                    self.turns = turns;
                    self.relayout(tx);
                }
                Event::Rendered(p) if p.job.document == self.document => {
                    let bytes = p.rgba.len() as u64;
                    let pixels = Pixels::from_rgba(p.width, p.height, p.rgba);
                    self.images.insert(
                        p.job.page,
                        Image {
                            job: p.job,
                            pixels,
                            bytes,
                        },
                    );
                }
                Event::Read { document, pages } if document == self.document => {
                    for (page, words) in pages {
                        self.found[page] = words.find(self.sought());
                        self.words[page] = Some(words);
                    }
                    if let Some(wanted) = self.copying.take() {
                        self.copy(wanted, tx);
                    }
                }
                Event::Rendered(_) | Event::Read { .. } | Event::Same => {}
                Event::Failed(message) => {
                    self.reading = false;
                    self.message = Some(message);
                }
            }
        }
        // Pages that no longer move are selected as soon as their text arrives.
        changed |= self.pull(tx);
        self.request();
        changed
    }

    /// Frees the images while another tab is on screen.
    pub fn hide(&mut self) {
        self.images.clear();
        self.asked.clear();
        self.pointed = false;
        self.selecting = false;
        self.pull = None;
        if let Some(r) = &self.renderer {
            r.set_jobs(Vec::new());
            r.set_texts(self.document, Vec::new());
        }
    }

    /// Assign new keys to the PDF view elements.
    pub fn rename(&mut self, key: String) {
        self.key = key;
    }

    /// Restore the position saved before [`Self::hide`].
    pub fn show(&mut self, tx: &mut Tx) {
        tx.scroll_to_instant(self.key.as_str(), self.across, self.scroll);
    }

    pub fn view(&self, k: &Kit) -> El {
        let root = col().w_full().h_full().fill(k.c.bg_deep);
        if self.layout.pages.is_empty() {
            let message = self.message.clone().unwrap_or_default();
            return root.center().child(note(k, message));
        }
        let id = self.id;
        let pt = |px: u32| px as f32 / self.layout.scale;
        let mut pages = el()
            .w(pt(self.layout.width))
            .h(pt(self.layout.height))
            .cursor(if self.on_text {
                Cursor::Text
            } else {
                Cursor::Default
            })
            .on_pointer_move_local(move |s: &mut App, at, tx| {
                if let Some(pdf) = s.pdf_in(id) {
                    pdf.pointed(at.x, at.y, tx);
                }
            })
            .on_drag(move |s: &mut App, drag, tx| {
                if drag.phase == Phase::Down && tx.mods().ctrl {
                    s.go_to_source(id, (drag.x, drag.y), tx);
                } else if let Some(pdf) = s.pdf_in(id) {
                    pdf.dragged(drag, tx);
                }
            })
            .on_secondary_press_local(move |s: &mut App, at, tx| {
                s.page_menu(id, (at.x, at.y), at.window(), tx);
            });
        // One page more on each side: scrolling to it does not draw the view again.
        let near = self.shown.start.saturating_sub(1)..self.shown.end + 1;
        for (i, r) in self.layout.pages.iter().enumerate() {
            let page = el()
                .key(format!("page{i}"))
                .role("img")
                .label(language::page(i + 1))
                .absolute(pt(r.x), pt(r.y))
                .size(pt(r.w), pt(r.h))
                .fill(k.c.white);
            let page = match self.images.get(&i) {
                Some(image) => page.pixels(&image.pixels),
                None => page,
            };
            let marks = near.contains(&i).then(|| self.marks(i, (pt(r.w), pt(r.h))));
            pages = pages.child(page.children(marks.flatten()));
        }
        let viewport = col()
            .key(self.key.as_str())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll_xy()
            .on_scroll_offset_state(move |s: &mut App, at, tx: &mut Tx| {
                if let Some(pdf) = s.pdf_in(id) {
                    pdf.scrolled(at, tx);
                }
            })
            .child(pages);
        // Enlarged pages reach below the bars, and white would hide them.
        let style = scroll_style(k).track(k.c.bg_deep).track_inset(0.0);
        let over = |size: u32, shown| size as f32 / self.scale > shown;
        let corner = (over(self.layout.width, self.viewport.0)
            && over(self.layout.height, self.viewport.1))
        .then(|| {
            // Neither bar covers the corner where they meet.
            el().pin(None, None, Some(0.0), Some(0.0))
                .size(style.strip(), style.strip())
                .fill(k.c.bg_deep)
        });
        root.child(self.bar(k))
            .children(self.search_bar.view(k, id, self.count()))
            .child(viewport.scroll_bars_xy_styled(style, style))
            .children(corner)
    }

    /// The selection, the matches and the marks on a page of `size`, over its image.
    fn marks(&self, page: usize, size: (f32, f32)) -> Option<El> {
        // Pages are white under a dark theme as well.
        let k = Kit::neutral(false);
        let colours = k.find_highlight_colors();
        let mark = |a: Area, fill| {
            el().absolute(a[0] * size.0, a[1] * size.1)
                .size((a[2] - a[0]) * size.0, (a[3] - a[1]) * size.1)
                .fill(fill)
        };
        let marked = self.marked.iter().filter(|m| m.0 == page);
        let mut marks: Vec<El> = marked.map(|m| mark(m.1, colours.current_bg)).collect();
        let words = self.words.get(page).and_then(Option::as_ref);
        let found = words.map(|w| (w, self.found[page].iter().enumerate()));
        for (words, (n, found)) in found.into_iter().flat_map(|(w, f)| f.map(move |f| (w, f))) {
            let fill = if self.current == Some((page, n)) {
                colours.current_bg
            } else {
                colours.bg
            };
            marks.extend(
                words
                    .areas(found.clone())
                    .into_iter()
                    .map(|a| mark(a, fill)),
            );
        }
        let selected = self.selection.as_ref().and_then(|s| s.on(page));
        if let Some((words, range)) = words.zip(selected) {
            let areas = words.areas(range).into_iter();
            marks.extend(areas.map(|a| mark(a, k.selection())));
        }
        // Multiply blending preserves black text. A translucent overlay would lighten the text.
        let all = || el().absolute(0.0, 0.0).size(size.0, size.1);
        (!marks.is_empty()).then(|| all().blend_mode(BlendMode::Multiply).children(marks))
    }

    /// Format the match count and the current match number, if any.
    fn count(&self) -> String {
        if self.sought().is_empty() {
            return String::new();
        }
        let count: usize = self.found.iter().map(Vec::len).sum();
        if self.words.iter().any(Option::is_none) {
            return language::searching(count);
        }
        if self.words.iter().flatten().all(|w| w.text.is_empty()) {
            return language::no_text().to_owned();
        }
        match self.current {
            Some((page, n)) => {
                let before: usize = self.found[..page].iter().map(Vec::len).sum();
                format!("{} / {count}", before + n + 1)
            }
            None => language::matches(count),
        }
    }

    fn bar(&self, k: &Kit) -> El {
        let status = |t: String| text(t).nowrap().color(k.c.text_muted);
        let pages = self.layout.pages.len();
        let page = status(format!("{} / {pages}", self.page + 1));
        // Reserve space for the widest number so adjacent controls stay put.
        let page = col()
            .min_w(24.0 + 16.0 * pages.to_string().len() as f32)
            .child(page);
        let first = vec![page, search_button(k, self.id)];
        let mut items = row();
        if let Some(message) = &self.message {
            items = items.child(status(language::old_contents(message)));
        }
        let id = self.id;
        let fit = button(k, language::fit_width(), language::fit_width()).on_press(
            move |s: &mut App, tx: &mut Tx| {
                s.step(id, Step::Reset, None, tx);
            },
        );
        let sizes = row()
            .gap(12.0)
            .items_center()
            .child(sizes(
                k,
                id,
                language::zoom(),
                format!("{}%", self.percent()),
            ))
            .child(fit);
        bar(k, first, items, sizes)
    }
}
