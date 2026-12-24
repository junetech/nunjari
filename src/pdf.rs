//! The PDF viewer: state, input and drawing.

use std::collections::HashMap;

use rune::{El, Key, KeyEvent, Pixels, ScrollPos, Tx, col, el, row, text};
use rune_kit::Kit;

use crate::app::{App, BAR, Wake, button, note};
use crate::layout::{Anchor, Layout, Zoom, step};
use crate::render::{Event, Job, Renderer};
use crate::session::Place;
use crate::source::Location;
use crate::watch::Watch;

/// Limit for the rendered pages kept. Only the pages on screen may exceed it.
const CACHE_BYTES: u64 = 64 << 20;

struct Image {
    job: Job,
    pixels: Pixels,
    bytes: u64,
}

pub struct Pdf {
    /// The key of the scrolled element.
    key: String,
    renderer: Option<Renderer>,
    watch: Option<Watch>,
    message: Option<String>,
    document: u64,
    sizes: Vec<(f32, f32)>,
    zoom: Zoom,
    layout: Layout,
    viewport: (f32, f32),
    scale: f32,
    scroll: f32,
    page: usize,
    images: HashMap<usize, Image>,
    /// Where to start, until the pages have been drawn once.
    start: Option<Anchor>,
}

impl Pdf {
    pub fn open(at: Location, key: String, wake: Wake, place: &Place) -> Self {
        // Watch first, so that no change after the first read is missed.
        let watch = Watch::start(&at, {
            let wake = wake.clone();
            move || wake()
        });
        let (renderer, message) = match Renderer::start(at, move || wake()) {
            Ok(r) => (Some(r), "여는 중입니다.".to_owned()),
            Err(e) => (None, format!("시작할 수 없습니다: {e}")),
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
            key,
            renderer,
            watch: watch.ok(),
            message: Some(message),
            document: 0,
            sizes: Vec::new(),
            zoom: zoom.map_or(Zoom::FitWidth, Zoom::Factor),
            layout: Layout::default(),
            // The first drawing reports the real size.
            viewport: (900.0, 900.0),
            scale: 1.0,
            scroll: 0.0,
            page: 0,
            images: HashMap::new(),
            start,
        }
    }

    #[cfg(test)]
    pub fn pages(&self) -> usize {
        self.layout.pages.len()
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

    /// Places the pages again and keeps the part of the document at the top of the window.
    fn relayout(&mut self, tx: &mut Tx) {
        let new = Layout::new(&self.sizes, self.zoom, self.viewport.0, self.scale);
        if new == self.layout {
            return;
        }
        let anchor = self.layout.anchor(self.scroll);
        self.layout = new;
        if let Some(anchor) = anchor {
            self.go(anchor, tx);
        }
        self.page = self.layout.current(self.scroll, self.viewport.1);
    }

    fn go(&mut self, anchor: Anchor, tx: &mut Tx) {
        let limit = self.layout.height as f32 / self.scale - self.viewport.1;
        self.scroll = self.layout.offset(anchor).min(limit).max(0.0);
        tx.scroll_to_y(self.key.as_str(), self.scroll);
        self.page = self.layout.current(self.scroll, self.viewport.1);
    }

    /// Asks for the pages on screen, then for one page after and before them.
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
    }

    fn set_zoom(&mut self, zoom: Zoom, tx: &mut Tx) {
        self.zoom = zoom;
        self.relayout(tx);
        self.request();
    }

    fn scrolled(&mut self, at: ScrollPos, tx: &mut Tx) {
        let viewport = (at.viewport[0], at.viewport[1]);
        self.scroll = at.offset[1];
        if let Some(anchor) = self.start.take() {
            // The first drawing: only now is the size of the window known.
            self.viewport = viewport;
            self.relayout(tx);
            self.go(anchor, tx);
            self.request();
            return;
        }
        if viewport != self.viewport {
            self.viewport = viewport;
            self.relayout(tx);
            self.request();
            return;
        }
        let page = self.layout.current(self.scroll, self.viewport.1);
        self.request();
        if page == self.page {
            // Nothing drawn by the view changed.
            tx.live_only();
        }
        self.page = page;
    }

    /// Handles what has happened to the file. Runs only while the viewer is on screen: what
    /// arrives earlier waits, and does not wake the program again.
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
            }
            events.extend(std::iter::from_fn(|| r.next_event()));
        }
        changed |= !events.is_empty();
        for event in events {
            match event {
                Event::Loaded { document, sizes } => {
                    self.document = document;
                    self.message = None;
                    // Old images stay on screen until the new ones are ready.
                    self.images.retain(|&p, _| p < sizes.len());
                    self.sizes = sizes;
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
                Event::Rendered(_) => {}
                Event::Failed(message) => self.message = Some(message),
            }
        }
        self.request();
        changed
    }

    /// Frees the images while another tab is on screen.
    pub fn hide(&mut self) {
        self.images.clear();
        if let Some(r) = &self.renderer {
            r.set_jobs(Vec::new());
        }
    }

    /// Goes back to the position from before [`Self::hide`].
    pub fn show(&mut self, tx: &mut Tx) {
        tx.scroll_to_y(self.key.as_str(), self.scroll);
    }

    pub fn on_key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        match key.key {
            Key::Command('+' | '=') => {
                self.set_zoom(Zoom::Factor(step(self.layout.factor, true)), tx);
            }
            Key::Command('-') => {
                self.set_zoom(Zoom::Factor(step(self.layout.factor, false)), tx);
            }
            Key::Command('0') => self.set_zoom(Zoom::FitWidth, tx),
            _ => return false,
        }
        true
    }

    pub fn view(&self, k: &Kit) -> El {
        let root = col().w_full().h_full().fill(k.c.bg_deep);
        if self.layout.pages.is_empty() {
            let message = self.message.clone().unwrap_or_default();
            return root.center().child(note(k, message));
        }
        let pt = |px: u32| px as f32 / self.layout.scale;
        let mut pages = el().w(pt(self.layout.width)).h(pt(self.layout.height));
        for (i, r) in self.layout.pages.iter().enumerate() {
            let page = el()
                .key(format!("page{i}"))
                .absolute(pt(r.x), pt(r.y))
                .size(pt(r.w), pt(r.h))
                .fill(k.c.white);
            pages = pages.child(match self.images.get(&i) {
                Some(image) => page.pixels(&image.pixels),
                None => page,
            });
        }
        let viewport = col()
            .key(self.key.as_str())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll_xy()
            .on_scroll_offset_state(|s: &mut App, at, tx: &mut Tx| {
                if let Some(pdf) = s.pdf() {
                    pdf.scrolled(at, tx);
                }
            })
            .child(pages);
        root.child(self.bar(k)).child(k.scroll_bar(viewport))
    }

    fn bar(&self, k: &Kit) -> El {
        let zoom = |label, help, zoom: fn(&Pdf) -> Zoom| {
            button(k, help, label).on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(pdf) = s.pdf() {
                    pdf.set_zoom(zoom(pdf), tx);
                }
            })
        };
        let status = |t: String| text(t).color(k.c.text_muted);
        let mut bar = row()
            .w_full()
            .h(BAR)
            .px(12.0)
            .gap(12.0)
            .items_center()
            .fill(k.c.page)
            .child(status(format!(
                "{} / {}",
                self.page + 1,
                self.layout.pages.len()
            )))
            .child(zoom("−", "축소", |p| {
                Zoom::Factor(step(p.layout.factor, false))
            }))
            .child(status(format!("{:.0}%", self.layout.factor * 100.0)))
            .child(zoom("+", "확대", |p| {
                Zoom::Factor(step(p.layout.factor, true))
            }))
            .child(zoom("폭 맞춤", "폭 맞춤", |_| Zoom::FitWidth));
        if let Some(message) = &self.message {
            bar = bar.child(status(format!("{message} 이전 내용을 표시합니다.")));
        }
        bar
    }
}
