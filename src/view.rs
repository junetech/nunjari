//! The PDF window: state, input and drawing.

use std::collections::HashMap;
use std::path::PathBuf;

use rune::{Cx, El, Key, KeyEvent, Pixels, ScrollPos, Tx, Waker, col, el, row, text};
use rune_kit::Kit;

use crate::layout::{Layout, Zoom, step};
use crate::render::{Event, Job, Renderer};
use crate::watch::Watch;

const PAGES: &str = "pages";
const BAR: f32 = 40.0;
/// Limit for the rendered pages kept. Only the pages on screen may exceed it.
const CACHE_BYTES: u64 = 64 << 20;

struct Image {
    job: Job,
    pixels: Pixels,
    bytes: u64,
}

pub struct State {
    path: Option<PathBuf>,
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
    /// The file changed while the window was hidden.
    stale: bool,
    visible: bool,
}

impl State {
    pub fn new(path: Option<PathBuf>, window: (f32, f32)) -> Self {
        let message = match path {
            Some(_) => "여는 중입니다.",
            None => "사용법: natjang <PDF 파일 경로>",
        };
        State {
            path,
            renderer: None,
            watch: None,
            message: Some(message.to_owned()),
            document: 0,
            sizes: Vec::new(),
            zoom: Zoom::FitWidth,
            layout: Layout::default(),
            viewport: (window.0, window.1 - BAR),
            scale: 1.0,
            scroll: 0.0,
            page: 0,
            images: HashMap::new(),
            stale: false,
            visible: true,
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
            let limit = self.layout.height as f32 / self.scale - self.viewport.1;
            self.scroll = self.layout.offset(anchor).min(limit).max(0.0);
            tx.scroll_to_y(PAGES, self.scroll);
        }
        self.page = self.layout.current(self.scroll, self.viewport.1);
    }

    /// Asks for the pages on screen, then for one page after and before them.
    fn request(&mut self) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        let shown = self.layout.visible(self.scroll, self.viewport.1);
        let wanted = self.layout.wanted(shown, CACHE_BYTES);
        let jobs = if self.visible {
            wanted
                .iter()
                .map(|&page| Job {
                    document: self.document,
                    page,
                    width: self.layout.pages[page].w,
                })
                .filter(|job| self.images.get(&job.page).is_none_or(|i| i.job != *job))
                .collect()
        } else {
            Vec::new()
        };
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
}

pub fn setup(s: &mut State, wake: Waker) {
    let Some(path) = s.path.clone() else { return };
    let waker = wake.clone();
    // Watch first, so that no change after the first read is missed.
    s.watch = Watch::start(&path, move || waker()).ok();
    match Renderer::start(path, move || wake()) {
        Ok(r) => s.renderer = Some(r),
        Err(e) => s.message = Some(format!("시작할 수 없습니다: {e}")),
    }
}

pub fn poll(s: &mut State, _: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let visible = tx.window_visible();
    let shown = visible && !s.visible;
    s.visible = visible;
    s.stale |= s.watch.as_ref().is_some_and(Watch::take);
    if s.scale != tx.scale() {
        s.scale = tx.scale();
        s.relayout(tx);
        changed = true;
    }
    let mut events = Vec::new();
    if let Some(r) = &s.renderer {
        if visible && std::mem::take(&mut s.stale) {
            r.reload();
        }
        events.extend(std::iter::from_fn(|| r.next_event()));
    }
    for event in events {
        changed = true;
        match event {
            Event::Loaded { document, sizes } => {
                s.document = document;
                s.message = None;
                // Old images stay on screen until the new ones are ready.
                s.images.retain(|&p, _| p < sizes.len());
                s.sizes = sizes;
                s.relayout(tx);
            }
            Event::Rendered(p) if p.job.document == s.document => {
                let bytes = p.rgba.len() as u64;
                let pixels = Pixels::from_rgba(p.width, p.height, p.rgba);
                s.images.insert(
                    p.job.page,
                    Image {
                        job: p.job,
                        pixels,
                        bytes,
                    },
                );
            }
            Event::Rendered(_) => {}
            Event::Failed(message) => s.message = Some(message),
        }
    }
    if changed || shown {
        s.request();
    }
    changed
}

pub fn on_key(s: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
    match key.key {
        Key::Command('+' | '=') => s.set_zoom(Zoom::Factor(step(s.layout.factor, true)), tx),
        Key::Command('-') => s.set_zoom(Zoom::Factor(step(s.layout.factor, false)), tx),
        Key::Command('0') => s.set_zoom(Zoom::FitWidth, tx),
        _ => return false,
    }
    true
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let k = Kit::neutral(cx.system_dark());
    let root = col().w_full().h_full().fill(k.c.bg_deep);
    if s.layout.pages.is_empty() {
        let message = s.message.clone().unwrap_or_default();
        return root.center().child(text(message).color(k.c.text_base));
    }
    let pt = |px: u32| px as f32 / s.layout.scale;
    let mut pages = el().w(pt(s.layout.width)).h(pt(s.layout.height));
    for (i, r) in s.layout.pages.iter().enumerate() {
        let page = el()
            .key(format!("page{i}"))
            .absolute(pt(r.x), pt(r.y))
            .size(pt(r.w), pt(r.h))
            .fill(k.c.white);
        pages = pages.child(match s.images.get(&i) {
            Some(image) => page.pixels(&image.pixels),
            None => page,
        });
    }
    let viewport = col()
        .key(PAGES)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll_xy()
        .on_scroll_offset_state(State::scrolled)
        .child(pages);
    root.child(bar(s, &k)).child(k.scroll_bar(viewport))
}

fn bar(s: &State, k: &Kit) -> El {
    let button = |label: &'static str, help: &'static str, zoom: fn(&State) -> Zoom| {
        col()
            .key(help)
            .role("button")
            .label(help)
            .focusable(true)
            .padding(6.0)
            .on_press(move |s: &mut State, tx: &mut Tx| s.set_zoom(zoom(s), tx))
            .child(text(label).color(k.c.text_base))
    };
    let status = |t: String| text(t).color(k.c.text_muted);
    let mut bar = row()
        .w_full()
        .h(BAR)
        .px(12.0)
        .gap(12.0)
        .items_center()
        .fill(k.c.page)
        .child(status(format!("{} / {}", s.page + 1, s.layout.pages.len())))
        .child(button("−", "축소", |s| {
            Zoom::Factor(step(s.layout.factor, false))
        }))
        .child(status(format!("{:.0}%", s.layout.factor * 100.0)))
        .child(button("+", "확대", |s| {
            Zoom::Factor(step(s.layout.factor, true))
        }))
        .child(button("폭 맞춤", "폭 맞춤", |_| Zoom::FitWidth));
    if let Some(message) = &s.message {
        bar = bar.child(status(format!("{message} 이전 내용을 표시합니다.")));
    }
    bar
}
