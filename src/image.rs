//! The image viewer: state, input and drawing. It also draws the preview of SVG files.

use std::sync::Arc;

use rune::{
    Cursor, Drag, El, ImageFilter, Phase, Pixels, PopupMenu, ScrollPos, Tx, col, el, row, text,
};
use rune_kit::{Kit, ScrollBar};

use crate::app::{App, Wake, bar, button, document_key, note, sizes};
use crate::decode::{Area, Board, Decoder, Event, Image, Info, Job, MOST_TEXTURE, largest};
use crate::document::Text;
use crate::language;
use crate::look::{Step, scroll_style};
use crate::session::{Place, View};
use crate::source::Location;
use crate::svg::{self, Lacks};
use crate::watch::Watch;

/// The files that this viewer opens. SVG files open in the text viewer, which has a preview.
pub const EXTENSIONS: [&str; 12] = [
    "png", "apng", "jpg", "jpeg", "jfif", "webp", "bmp", "gif", "ico", "cur", "icns", "svgz",
];

/// Zoom levels in percent.
const ZOOMS: [u16; 24] = [
    1, 2, 3, 5, 7, 10, 15, 20, 25, 33, 50, 67, 75, 90, 100, 125, 150, 200, 300, 400, 600, 800,
    1600, 3200,
];
/// The levels in the menu.
const MENU: [u16; 13] = [
    10, 25, 50, 75, 100, 125, 150, 200, 300, 400, 800, 1600, 3200,
];
/// Space around a picture, in points.
const MARGIN: f32 = 12.0;
/// A small drawing fills the window up to this zoom.
const MOST_FIT: f32 = 8.0;
/// From this zoom on, the pixels of an image are drawn as squares.
const SQUARES: f32 = 3.0;

/// Memory for the whole picture and for the part on screen, in bytes. A part that fills a large
/// screen can take more.
const WHOLE_BYTES: u64 = 32 << 20;
const PART_BYTES: u64 = 32 << 20;

/// Where a picture is on screen, in device pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Frame {
    /// Device pixels for each pixel of the picture.
    factor: f32,
    /// The size of the picture.
    size: (u32, u32),
    /// The size of what is scrolled, with the margins.
    content: (u32, u32),
    /// Where the picture starts in it.
    at: (u32, u32),
    /// Device pixels per point.
    scale: f32,
}

impl Frame {
    /// `zoom` is `None` to fit the picture into `viewport`, which is in points. At a zoom of 1.0 a
    /// pixel of an image is one pixel of the screen, and a CSS pixel of a drawing is one point.
    fn new(info: &Info, zoom: Option<f32>, viewport: (f32, f32), scale: f32) -> Self {
        let own = if info.is_drawing { scale } else { 1.0 };
        let margin = (MARGIN * scale).round() as u32;
        let room = [viewport.0, viewport.1].map(|v| (v * scale).floor() as u32);
        let factor = match zoom {
            Some(zoom) => zoom * own,
            None => {
                let along =
                    |room: u32, size: f32| (room.saturating_sub(2 * margin)).max(1) as f32 / size;
                let most = if info.is_drawing { MOST_FIT } else { 1.0 };
                let fit = along(room[0], info.size.0).min(along(room[1], info.size.1));
                fit.min(most * own)
            }
        };
        // One side decides the other one, as in the decoder.
        let round = |v: f32| (v.round() as u32).max(1);
        let (w, h) = info.size;
        let size = if w >= h {
            let width = round(w * factor);
            (width, round(h * width as f32 / w))
        } else {
            let height = round(h * factor);
            (round(w * height as f32 / h), height)
        };
        let content = (
            (size.0 + 2 * margin).max(room[0]),
            (size.1 + 2 * margin).max(room[1]),
        );
        Frame {
            factor,
            size,
            content,
            at: ((content.0 - size.0) / 2, (content.1 - size.1) / 2),
            scale,
        }
    }

    /// The share of the picture that is left of and above a position in the scrolled content, in
    /// points.
    fn share(&self, x: f32, y: f32) -> (f32, f32) {
        let along = |v: f32, at: u32, size: u32| (v * self.scale - at as f32) / size as f32;
        (
            along(x, self.at.0, self.size.0),
            along(y, self.at.1, self.size.1),
        )
    }

    /// The opposite of [`Self::share`].
    fn position(&self, share: (f32, f32)) -> (f32, f32) {
        let along = |v: f32, at: u32, size: u32| (v * size as f32 + at as f32) / self.scale;
        (
            along(share.0, self.at.0, self.size.0),
            along(share.1, self.at.1, self.size.1),
        )
    }

    /// The part of the picture in the window: left, top, width and height.
    fn shown(&self, scroll: (f32, f32), viewport: (f32, f32)) -> [u32; 4] {
        let along = |scroll: f32, viewport: f32, at: u32, size: u32| {
            let start = scroll * self.scale - at as f32;
            let end = start + viewport * self.scale;
            let start = start.floor().clamp(0.0, size as f32 - 1.0) as u32;
            (
                start,
                (end.ceil().clamp(1.0, size as f32) as u32).max(start + 1) - start,
            )
        };
        let (x, w) = along(scroll.0, viewport.0, self.at.0, self.size.0);
        let (y, h) = along(scroll.1, viewport.1, self.at.1, self.size.1);
        [x, y, w, h]
    }
}

/// `part` with more around it, so that a short way does not need new pixels. Up to `side` pixels on
/// each side and `bytes` in all, unless `part` itself is larger than that.
fn around(part: [u32; 4], size: (u32, u32), side: u32, bytes: u64) -> [u32; 4] {
    let [x, y, w, h] = part;
    let along = |start: u32, length: u32, size: u32, share: u32| {
        let length = length.min(side);
        let more = (length / 8 * share).min((side - length) / 2);
        let from = start.saturating_sub(more);
        (from, (start + length + more).min(size) - from)
    };
    let sizes = (0..=4).rev().map(|share| {
        let ((x, w), (y, h)) = (along(x, w, size.0, share), along(y, h, size.1, share));
        [x, y, w, h]
    });
    let fits = |part: &[u32; 4]| u64::from(part[2]) * u64::from(part[3]) * 4 <= bytes;
    let mut sizes = sizes.filter(fits);
    let least = [x, y, w.min(side), h.min(side)];
    sizes.next().unwrap_or(least)
}

fn covers(outer: [u32; 4], inner: [u32; 4]) -> bool {
    let along =
        |i: usize| outer[i] <= inner[i] && outer[i] + outer[i + 2] >= inner[i] + inner[i + 2];
    along(0) && along(1)
}

/// Pixels on screen.
struct Drawn {
    job: Job,
    at: [f64; 4],
    width: u32,
    pixels: Pixels,
}

impl Drawn {
    fn new(image: Image) -> Self {
        Drawn {
            job: image.job,
            at: image.at,
            width: image.width,
            pixels: Pixels::from_rgba(image.width, image.height, image.rgba),
        }
    }

    /// The width that the whole picture would have in this resolution.
    fn resolution(&self) -> f64 {
        f64::from(self.width) / self.at[2]
    }
}

pub struct ImageView {
    /// The tab it is in.
    id: u64,
    /// The key of the scrolled element.
    key: String,
    /// What a screen reader says.
    name: String,
    decoder: Option<Decoder>,
    /// `None` for the preview of a text, which the text viewer reads.
    watch: Option<Watch>,
    info: Option<Info>,
    /// Why there is no picture, or why it may be out of date.
    message: Option<String>,
    /// `None` fits the picture into the window. 1.0 is 100%.
    zoom: Option<f32>,
    /// The share of the picture in the middle of the window.
    middle: (f32, f32),
    frame: Frame,
    /// Zero until the first frame.
    viewport: (f32, f32),
    scale: f32,
    scroll: (f32, f32),
    /// The scroll position that belongs to `middle`.
    placed: (f32, f32),
    /// Where it was scrolled to when a drag began.
    grabbed: Option<(f32, f32)>,
    whole: Option<Drawn>,
    part: Option<Drawn>,
    /// Squares behind transparent pixels.
    board: Option<(Board, Pixels)>,
    /// What could not be drawn, so that it is not asked for again.
    refused: Option<Job>,
    /// Parts cannot be drawn, because the whole image would need too much memory.
    no_parts: bool,
    /// The size for which the pixels were asked last.
    asked: (u32, u32),
    /// A text that arrived while the preview was not on screen.
    text: Option<Arc<Text>>,
    hidden: bool,
}

impl ImageView {
    /// Opens an image file.
    pub fn open(at: Location, id: u64, wake: Wake, place: &Place) -> Self {
        // Watch first, so that no change after the first read is missed.
        let watch = Watch::start(&at, {
            let wake = wake.clone();
            move || wake()
        });
        let view = match place {
            Place::Picture(view) => *view,
            _ => View::default(),
        };
        let decoder = Decoder::start(Some(at.clone()), move || wake());
        ImageView {
            watch: watch.ok(),
            ..Self::new(&at, id, decoder, view)
        }
    }

    /// The preview of an SVG file. [`Self::set_text`] gives it the text.
    pub fn preview(at: &Location, id: u64, wake: Wake, view: View) -> Self {
        let decoder = Decoder::start(None, move || wake());
        let mut preview = Self::new(at, id, decoder, view);
        preview.rename(&document_key(id));
        preview
    }

    fn new(at: &Location, id: u64, decoder: std::io::Result<Decoder>, view: View) -> Self {
        let (decoder, message) = match decoder {
            Ok(decoder) => (Some(decoder), language::opening().to_owned()),
            Err(e) => (None, language::image_not_shown(&e.to_string())),
        };
        ImageView {
            id,
            key: document_key(id),
            name: at.name(),
            decoder,
            watch: None,
            info: None,
            message: Some(message),
            zoom: view
                .zoom
                .filter(|z| z.is_finite())
                .map(|z| z.clamp(0.001, 32.0)),
            middle: (view.x, view.y),
            frame: Frame::default(),
            viewport: (0.0, 0.0),
            scale: 1.0,
            scroll: (0.0, 0.0),
            placed: (0.0, 0.0),
            grabbed: None,
            whole: None,
            part: None,
            board: None,
            refused: None,
            no_parts: false,
            asked: (0, 0),
            text: None,
            hidden: false,
        }
    }

    pub fn view_place(&self) -> View {
        View {
            zoom: self.zoom,
            x: self.middle.0,
            y: self.middle.1,
        }
    }

    pub fn place(&self) -> Place {
        Place::Picture(self.view_place())
    }

    /// Assign a new key to the scrolled element. The preview of a text differs from its source.
    pub fn rename(&mut self, document: &str) {
        self.key = match self.watch {
            Some(_) => document.to_owned(),
            None => format!("{document}-picture"),
        };
    }

    /// Shows another version of an SVG file.
    pub fn set_text(&mut self, text: Arc<Text>) {
        match &self.decoder {
            Some(decoder) if !self.hidden => decoder.set_text(text),
            _ => self.text = Some(text),
        }
    }

    /// Frees the pixels while something else is on screen.
    pub fn hide(&mut self) {
        self.hidden = true;
        self.grabbed = None;
        self.whole = None;
        self.part = None;
        self.asked = (0, 0);
        if let Some(decoder) = &self.decoder {
            decoder.release();
        }
    }

    pub fn show(&mut self, tx: &mut Tx) {
        self.hidden = false;
        if let (Some(decoder), Some(text)) = (&self.decoder, self.text.take()) {
            decoder.set_text(text);
        }
        tx.scroll_to_instant(self.key.as_str(), self.scroll.0, self.scroll.1);
        self.request();
    }

    /// Handles what has happened to the file. Runs only while the viewer is on screen, as
    /// [`crate::pdf::Pdf::poll`] does.
    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        if self.scale != tx.scale() {
            self.scale = tx.scale();
            self.relayout(tx);
            changed = true;
        }
        let mut events = Vec::new();
        if let Some(decoder) = &self.decoder {
            if self.watch.as_ref().is_some_and(Watch::take) {
                decoder.reload();
            }
            events.extend(std::iter::from_fn(|| decoder.next_event()));
        }
        for event in events {
            match event {
                Event::Same => continue,
                Event::Loaded(info, image) => {
                    self.message = None;
                    self.refused = None;
                    self.no_parts = false;
                    self.info = Some(info);
                    self.relayout(tx);
                    if let Some(image) = image {
                        // The part belongs to the previous picture.
                        self.part = None;
                        self.take(image);
                    }
                }
                Event::Drawn(image) => self.take(image),
                Event::Refused(job) => match job.area {
                    Area::Whole(..) => self.refused = Some(job),
                    Area::Part { .. } => {
                        let version = self.info.as_ref().map(|i| i.version);
                        self.no_parts |= version == Some(job.version);
                    }
                },
                Event::Failed(message) => self.message = Some(message),
            }
            changed = true;
        }
        self.request();
        changed
    }

    fn take(&mut self, image: Image) {
        // A picture that has been replaced or hidden in the meantime.
        let is_current = |i: &Info| i.version == image.job.version;
        if self.hidden || !self.info.as_ref().is_some_and(is_current) {
            return;
        }
        if let Area::Whole(..) = image.job.area {
            if self.board.as_ref().map(|b| b.0) != image.board {
                self.board = image.board.map(|b| (b, tile(b)));
            }
            self.whole = Some(Drawn::new(image));
        } else {
            self.part = Some(Drawn::new(image));
        }
    }

    /// Places the picture again and keeps the middle of the window.
    fn relayout(&mut self, tx: &mut Tx) {
        let Some(frame) = self.new_frame() else {
            return;
        };
        self.frame = frame;
        let (x, y) = frame.position(self.middle);
        let (w, h) = self.viewport;
        self.go(x - w / 2.0, y - h / 2.0, tx);
        // In a larger window, the picture can be moved less. The middle stays as the user left it
        // for when the window is small again.
        self.placed = self.scroll;
    }

    fn new_frame(&self) -> Option<Frame> {
        let info = self.info.as_ref()?;
        let has_room = self.viewport.0 > 0.0 && self.viewport.1 > 0.0;
        has_room.then(|| Frame::new(info, self.zoom, self.viewport, self.scale))
    }

    fn go(&mut self, x: f32, y: f32, tx: &mut Tx) {
        // Otherwise the picture would grow or shrink to its new size over many frames.
        tx.instant();
        let limit = |v: f32, size: u32, viewport: f32| {
            v.clamp(0.0, (size as f32 / self.scale - viewport).max(0.0))
        };
        self.scroll = (
            limit(x, self.frame.content.0, self.viewport.0),
            limit(y, self.frame.content.1, self.viewport.1),
        );
        tx.scroll_to_instant(self.key.as_str(), self.scroll.0, self.scroll.1);
    }

    fn scrolled(&mut self, at: ScrollPos, tx: &mut Tx) {
        let viewport = (at.viewport[0], at.viewport[1]);
        self.scroll = (at.offset[0], at.offset[1]);
        if viewport != self.viewport {
            self.viewport = viewport;
            self.relayout(tx);
        } else {
            self.note_move();
            // Nothing drawn by the view changed.
            tx.live_only();
        }
        self.request();
    }

    /// The share of the picture that is in the middle of the window now.
    fn now_in_middle(&self) -> (f32, f32) {
        let (x, y) = self.scroll;
        let (w, h) = self.viewport;
        self.frame.share(x + w / 2.0, y + h / 2.0)
    }

    /// Notes the place in the directions in which the picture was moved.
    fn note_move(&mut self) {
        if self.info.is_none() {
            return;
        }
        let middle = self.now_in_middle();
        if (self.scroll.0 - self.placed.0).abs() >= 1.0 {
            self.middle.0 = middle.0;
            self.placed.0 = self.scroll.0;
        }
        if (self.scroll.1 - self.placed.1).abs() >= 1.0 {
            self.middle.1 = middle.1;
            self.placed.1 = self.scroll.1;
        }
    }

    /// What to draw: the whole picture, and the part on screen if the whole one would need too
    /// much memory at this zoom.
    fn wanted(&self) -> Option<(Job, Option<Job>)> {
        let info = self.info.as_ref()?;
        let frame = self.new_frame()?;
        let version = info.version;
        let side = if info.is_drawing {
            svg::MAX_SIDE
        } else {
            MOST_TEXTURE
        };
        // More pixels than an image has would add nothing.
        let own = (info.size.0 as u32, info.size.1 as u32);
        let full = match info.is_drawing || frame.size.0 <= own.0 {
            true => frame.size,
            false => own,
        };
        let most = largest(full, side, WHOLE_BYTES);
        let job = |(w, h)| Job {
            version,
            area: Area::Whole(w, h),
        };
        if most == full {
            return Some((job(full), None));
        }
        let shown = frame.shown(self.scroll, self.viewport);
        let is_drawn = |part: &&Drawn| match part.job.area {
            Area::Part { of, at } => {
                part.job.version == version && of == frame.size && covers(at, shown)
            }
            Area::Whole(..) => false,
        };
        if !info.has_parts || self.no_parts {
            return Some((job(most), None));
        }
        let part = match self.part.as_ref().filter(is_drawn) {
            Some(part) => part.job,
            None => Job {
                version,
                area: Area::Part {
                    of: frame.size,
                    at: around(shown, frame.size, side, PART_BYTES),
                },
            },
        };
        // The part covers what is on screen, and this is for the way to the next part.
        let room = |v: f32| (v * self.scale) as u32;
        let screen = room(self.viewport.0).max(room(self.viewport.1)).max(1);
        Some((
            job(largest(full, screen.min(side), WHOLE_BYTES)),
            Some(part),
        ))
    }

    fn request(&mut self) {
        let Some(decoder) = self.decoder.as_ref().filter(|_| !self.hidden) else {
            return;
        };
        let Some((whole, part)) = self.wanted() else {
            return;
        };
        if part.is_none() && self.whole.as_ref().is_some_and(|w| w.job == whole) {
            self.part = None;
        }
        let is_new = |job: &Job, drawn: &Option<Drawn>| {
            drawn.as_ref().is_none_or(|d| d.job != *job) && self.refused != Some(*job)
        };
        let mut jobs: Vec<Job> = Vec::new();
        jobs.extend(Some(whole).filter(|job| is_new(job, &self.whole)));
        jobs.extend(part.filter(|job| is_new(job, &self.part)));
        if self.whole.is_some() {
            // The part on screen is more urgent.
            jobs.reverse();
        }
        // The size of a picture changes many times while the user zooms or resizes the window.
        let is_still = self.whole.is_none() || self.asked == self.frame.size;
        decoder.set_jobs(jobs, is_still);
        self.asked = self.frame.size;
    }

    fn set_zoom(&mut self, zoom: Option<f32>, at: Option<(f32, f32)>, tx: &mut Tx) {
        self.zoom = zoom;
        let Some(frame) = self.new_frame() else {
            return;
        };
        let (w, h) = self.viewport;
        let at = at.unwrap_or((w / 2.0, h / 2.0));
        let share = self.frame.share(self.scroll.0 + at.0, self.scroll.1 + at.1);
        self.frame = frame;
        // Outside of the picture there is nothing to keep in place.
        let (x, y) = frame.position((share.0.clamp(0.0, 1.0), share.1.clamp(0.0, 1.0)));
        self.go(x - at.0, y - at.1, tx);
        self.middle = self.now_in_middle();
        self.placed = self.scroll;
        self.request();
    }

    /// The zoom on screen. 1.0 is 100%.
    fn now(&self) -> Option<f32> {
        let info = self.info.as_ref()?;
        let own = if info.is_drawing { self.scale } else { 1.0 };
        (self.frame.factor > 0.0).then_some(self.frame.factor / own)
    }

    /// Keep the point under the pointer fixed during zoom.
    pub fn step(&mut self, by: Step, at: Option<(f32, f32)>, tx: &mut Tx) {
        let Some(now) = self.now() else { return };
        // As the toolbar shows it, so that each step changes the number there.
        let now = (now * 100.0).round() as u16;
        let next = match by {
            Step::Reset => return self.set_zoom(None, None, tx),
            Step::Larger => ZOOMS.into_iter().find(|&z| z > now),
            Step::Smaller => ZOOMS.into_iter().rfind(|&z| z < now),
        };
        if let Some(next) = next {
            self.set_zoom(Some(f32::from(next) / 100.0), at, tx);
        }
    }

    fn percent(&self) -> String {
        let percent = self.now().unwrap_or(1.0) * 100.0;
        match percent < 1.0 {
            true => format!("{percent:.1}"),
            false => format!("{percent:.0}"),
        }
    }

    pub fn menu(&self) -> PopupMenu {
        let zooms = MENU.map(|z| (z.to_string(), format!("{z}%")));
        PopupMenu::picker(zooms, &self.percent())
    }

    pub fn choose(&mut self, percent: &str, tx: &mut Tx) {
        if let Ok(percent) = percent.parse::<u16>() {
            self.set_zoom(Some(f32::from(percent) / 100.0), None, tx);
        }
    }

    fn can_move(&self) -> bool {
        let over = |size: u32, viewport: f32| size as f32 / self.scale > viewport + 0.5;
        over(self.frame.content.0, self.viewport.0) || over(self.frame.content.1, self.viewport.1)
    }

    fn dragged(&mut self, drag: &Drag, tx: &mut Tx) {
        match drag.phase {
            Phase::Down => self.grabbed = self.can_move().then_some(self.scroll),
            Phase::Move => match self.grabbed {
                Some((x, y)) => {
                    self.go(x - drag.dx, y - drag.dy, tx);
                    self.note_move();
                    self.request();
                }
                None => tx.live_only(),
            },
            Phase::Up => self.grabbed = None,
        }
    }

    /// The pixels on screen are fewer than the image has for this place.
    fn is_reduced(&self) -> bool {
        let Some((whole, part)) = self.wanted() else {
            return false;
        };
        let Some(info) = &self.info else { return false };
        let own = if info.is_drawing {
            f64::MAX
        } else {
            f64::from(info.size.0)
        };
        let needed = own.min(f64::from(self.frame.size.0));
        let (job, drawn) = match part {
            Some(part) => (part, &self.part),
            None => (whole, &self.whole),
        };
        // Otherwise more pixels are on their way.
        let is_last = |d: &&Drawn| d.job == job || self.refused == Some(job);
        let drawn = drawn.as_ref().filter(is_last);
        drawn.is_some_and(|d| d.resolution() < needed * 0.98)
    }

    /// The bar and the picture. `first` is a button to put before the size.
    pub fn view(&self, k: &Kit, first: Option<El>) -> El {
        let root = col().w_full().h_full().fill(k.c.bg_deep);
        let Some(info) = &self.info else {
            let message = note(k, self.message.clone().unwrap_or_default());
            return match first {
                Some(first) => {
                    let bar = bar(k, vec![first], row(), row().key("sizes"));
                    root.child(bar).child(centered(message))
                }
                None => root.child(centered(message)),
            };
        };
        if let Some(message) = self.message.as_ref().filter(|_| self.whole.is_none()) {
            let message = note(k, message.clone());
            return root
                .child(self.bar(k, info, first))
                .child(centered(message));
        }
        let id = self.id;
        let pt = |px: u32| px as f32 / self.scale;
        let mut content = el()
            .w(pt(self.frame.content.0))
            .h(pt(self.frame.content.1))
            .on_drag(move |s: &mut App, drag, tx| {
                if let Some(image) = s.image_in(id) {
                    image.dragged(drag, tx);
                }
            });
        if self.can_move() {
            content = content.cursor(match self.grabbed {
                Some(_) => Cursor::Grabbing,
                None => Cursor::Grab,
            });
        }
        let (left, top) = (pt(self.frame.at.0), pt(self.frame.at.1));
        let (width, height) = (pt(self.frame.size.0), pt(self.frame.size.1));
        let mut picture = el()
            .key("picture")
            .role("img")
            .label(self.name.clone())
            .absolute(left, top)
            .size(width, height);
        if let Some((_, tile)) = self.board.as_ref().filter(|_| self.whole.is_some()) {
            let tiled = picture.pixels_tile(tile, [16.0, 16.0]);
            picture = tiled.image_filter(ImageFilter::Nearest);
        }
        if self.whole.is_none() {
            let opening = note(k, language::opening().to_owned()).key("opening");
            picture = picture.center().child(opening);
        }
        // Zoomed in, the user wants to see the pixels of an image.
        let filter = match !info.is_drawing && self.frame.factor >= SQUARES {
            true => ImageFilter::Nearest,
            false => ImageFilter::Linear,
        };
        for (key, drawn) in [("whole", &self.whole), ("part", &self.part)] {
            let Some(drawn) = drawn else { continue };
            let [x, y, w, h] = drawn.at;
            let along =
                |share: f64, size: u32| (share * f64::from(size) / f64::from(self.scale)) as f32;
            let (size, scale) = (self.frame.size, f64::from(self.scale));
            // Whole device pixels, so that nothing is blurred.
            let snap = |v: f32| ((f64::from(v) * scale).round() / scale) as f32;
            let is_exact = drawn.resolution().round() == f64::from(size.0);
            let place = |v: f32| if is_exact { snap(v) } else { v };
            picture = picture.child(
                el().key(key)
                    .absolute(place(along(x, size.0)), place(along(y, size.1)))
                    .size(place(along(w, size.0)), place(along(h, size.1)))
                    .pixels(&drawn.pixels)
                    .image_filter(filter),
            );
        }
        let viewport = col()
            .key(self.key.as_str())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll_xy()
            .on_scroll_offset_state(move |s: &mut App, at, tx: &mut Tx| {
                if let Some(image) = s.image_in(id) {
                    image.scrolled(at, tx);
                }
            })
            .child(content.child(picture));
        let style = scroll_style(k).track(k.c.bg_deep).track_inset(0.0);
        let over = |size: u32, shown: f32| pt(size) > shown + 0.5;
        let corner = (over(self.frame.content.0, self.viewport.0)
            && over(self.frame.content.1, self.viewport.1))
        .then(|| {
            // Neither bar covers the corner where they meet.
            el().pin(None, None, Some(0.0), Some(0.0))
                .size(style.strip(), style.strip())
                .fill(k.c.bg_deep)
        });
        root.child(self.bar(k, info, first))
            .child(viewport.scroll_bars_xy_styled(style, style))
            .children(corner)
    }

    fn bar(&self, k: &Kit, info: &Info, first: Option<El>) -> El {
        let status = |t: String| text(t).nowrap().color(k.c.text_muted);
        let mut first: Vec<El> = first.into_iter().collect();
        let (w, h) = (info.size.0.round(), info.size.1.round());
        first.push(status(format!("{w} × {h}")).key("size"));
        let mut items = row();
        let old = self.message.as_ref().filter(|_| self.whole.is_some());
        for (key, note) in [
            ("old", old.map(|m| language::old_contents(m))),
            ("lacks", lacks(&info.lacks)),
            (
                "reduced",
                (self.is_reduced()).then(|| language::reduced().to_owned()),
            ),
        ] {
            items = items.children(note.map(|n| status(n).key(key)));
        }
        let id = self.id;
        let fit = button(k, language::fit_picture(), language::fit_picture())
            .on_press(move |s: &mut App, tx: &mut Tx| s.step(id, Step::Reset, None, tx));
        let own =
            button(k, language::own_size(), "1:1").on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(image) = s.image_in(id) {
                    image.choose("100", tx);
                }
            });
        let shown = format!("{}%", self.percent());
        let sizes = row()
            .key("sizes")
            .gap(12.0)
            .items_center()
            .child(sizes(k, id, language::zoom(), shown))
            .child(own)
            .child(fit);
        bar(k, first, items, sizes)
    }

    #[cfg(test)]
    pub fn is_drawn(&self) -> bool {
        self.whole.is_some()
    }

    /// Everything that was asked for has arrived.
    #[cfg(test)]
    pub fn is_settled(&self) -> bool {
        let Some((whole, part)) = self.wanted() else {
            return false;
        };
        let has = |drawn: &Option<Drawn>, job| drawn.as_ref().is_some_and(|d| d.job == job);
        has(&self.whole, whole) && part.is_none_or(|part| has(&self.part, part))
    }

    #[cfg(test)]
    pub fn state(&self) -> (Option<&Info>, Option<&str>, [Option<Job>; 2]) {
        let jobs = [&self.whole, &self.part].map(|d| d.as_ref().map(|d| d.job));
        (self.info.as_ref(), self.message.as_deref(), jobs)
    }
}

fn centered(message: El) -> El {
    let area = col().key("message").w_full().grow(1.0).min_h(0.0);
    area.center().child(message)
}

/// Squares behind transparent pixels.
fn tile(board: Board) -> Pixels {
    let shades: [u8; 2] = match board {
        Board::Light => [255, 236],
        Board::Dark => [38, 54],
    };
    let pixel = |i: usize| {
        let shade = shades[(i + i / 2) % 2];
        [shade, shade, shade, 255]
    };
    Pixels::from_rgba(2, 2, (0..4).flat_map(pixel).collect::<Vec<u8>>())
}

/// Tells how a preview differs from what a browser shows.
fn lacks(lacks: &Lacks) -> Option<String> {
    let letters: String = lacks.letters.iter().take(5).collect();
    let names: Vec<&str> = lacks.names.iter().take(4).copied().collect();
    let items: Vec<String> = [
        (lacks.files > 0).then(|| language::outside_files(lacks.files)),
        (lacks.images > 0).then(|| language::broken_images(lacks.images)),
        lacks.text.then(|| language::missing_text().to_owned()),
        (!letters.is_empty()).then(|| language::letters_without_font(&letters)),
        lacks.html.then(|| language::html_as_text().to_owned()),
        lacks.curved.then(|| language::straight_text().to_owned()),
        lacks.animated.then(|| language::not_animated().to_owned()),
        lacks.scripts.then(|| language::no_scripts().to_owned()),
        lacks.fonts.then(|| language::other_fonts().to_owned()),
        (!names.is_empty()).then(|| language::unknown_names(&names.join(", "))),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!items.is_empty()).then(|| language::not_exact(&items.join(", ")))
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;
