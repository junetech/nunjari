//! Loads the PDF and renders pages on one background thread.
//!
//! The render thread waits on a condition variable when it has no work. It does not poll for jobs.

use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use hayro::hayro_interpret::{InterpreterCache, InterpreterSettings};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use crate::source::{self, Loaded, Location, RETRY, SETTLE, Stamp};
use crate::synctex;
use crate::words::Words;

/// Time limit for each batch of text extraction so that rendering can resume between batches.
const SHARE: Duration = Duration::from_millis(50);

/// Render a page at `width` device pixels. The `document` ID prevents reuse of page numbers from a
/// previous version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    pub document: u64,
    pub page: usize,
    pub width: u32,
}

pub struct Page {
    pub job: Job,
    pub width: u32,
    pub height: u32,
    /// Opaque RGBA8, top row first.
    pub rgba: Vec<u8>,
}

pub enum Event {
    /// The document is ready. `sizes` gives page dimensions in PDF points. `turns` maps TeX
    /// coordinates to the displayed pages.
    Loaded {
        document: u64,
        sizes: Vec<(f32, f32)>,
        turns: Vec<Affine>,
    },
    Rendered(Page),
    /// The text of some pages.
    Read {
        document: u64,
        pages: Vec<(usize, Words)>,
    },
    /// The file is unchanged since the previous load.
    Same,
    /// The read failed. Keep the previous document available.
    Failed(String),
}

#[derive(Default)]
struct Queue {
    /// Stop the thread when the tab closes.
    closed: bool,
    reload: bool,
    jobs: Vec<Job>,
    running: Option<Job>,
    /// Document ID and stack of pages awaiting text extraction. Process the last entry first.
    texts: (u64, Vec<usize>),
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Renderer {
    shared: Arc<Shared>,
    events: Receiver<Event>,
}

impl Renderer {
    /// Starts the thread and loads a file. `wake` is called after each event.
    pub fn start(at: Location, wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        shared.lock().reload = true;
        let (tx, events) = channel();
        let worker = Worker {
            shared: shared.clone(),
            at,
            out: Output {
                tx,
                wake: Box::new(wake),
            },
            loaded: None,
            documents: 0,
            retry: None,
            settle: false,
        };
        std::thread::Builder::new()
            .name("render".into())
            .spawn(move || worker.run())?;
        Ok(Self { shared, events })
    }

    /// Reads the file again if it has changed.
    pub fn reload(&self) {
        self.shared.lock().reload = true;
        self.shared.changed.notify_one();
    }

    /// Replaces the pages waiting to be rendered, most urgent first.
    pub fn set_jobs(&self, mut jobs: Vec<Job>) {
        let mut queue = self.shared.lock();
        jobs.retain(|j| queue.running != Some(*j));
        queue.jobs = jobs;
        if !queue.jobs.is_empty() {
            self.shared.changed.notify_one();
        }
    }

    /// Replace the text extraction queue, with the highest priority page first. Pending render
    /// jobs take priority over text extraction.
    pub fn set_texts(&self, document: u64, mut pages: Vec<usize>) {
        pages.reverse();
        let mut queue = self.shared.lock();
        queue.texts = (document, pages);
        if !queue.texts.1.is_empty() {
            self.shared.changed.notify_one();
        }
    }

    pub fn next_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// Count the owners of the queue: the renderer and its thread.
    #[cfg(test)]
    pub fn owners(&self) -> impl Fn() -> usize + use<> {
        let shared = Arc::downgrade(&self.shared);
        move || shared.strong_count()
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.changed.notify_one();
    }
}

struct Output {
    tx: Sender<Event>,
    wake: Box<dyn Fn() + Send>,
}

impl Output {
    /// Exit the loop when the window closes.
    fn send(&self, event: Event) -> ControlFlow<()> {
        if self.tx.send(event).is_err() {
            return ControlFlow::Break(());
        }
        (self.wake)();
        ControlFlow::Continue(())
    }
}

enum Work {
    Load,
    Render(Job),
    Read,
}

struct Worker {
    shared: Arc<Shared>,
    at: Location,
    out: Output,
    loaded: Option<Stamp>,
    documents: u64,
    /// Next retry time and number of failed attempts.
    retry: Option<(Instant, usize)>,
    /// Whether to wait [`SETTLE`] before loading; the first load starts at once.
    settle: bool,
}

impl Worker {
    fn run(mut self) {
        let mut next = self.serve(None);
        while let ControlFlow::Continue(pdf) = next {
            self.documents += 1;
            let sizes = pdf.pages().iter().map(|p| p.render_dimensions()).collect();
            let turns = pdf.pages().iter().map(synctex::shown).collect();
            if self
                .out
                .send(Event::Loaded {
                    document: self.documents,
                    sizes,
                    turns,
                })
                .is_break()
            {
                return;
            }
            let cache = RenderCache::new();
            next = self.serve(Some((&pdf, &cache)));
        }
    }

    /// Renders pages of `document` until a newer version of the file is loaded.
    fn serve<'a>(&mut self, document: Option<(&'a Pdf, &RenderCache<'a>)>) -> ControlFlow<(), Pdf> {
        loop {
            match self.wait()? {
                Work::Load => {
                    if let Some(pdf) = self.load(document.is_some())? {
                        return ControlFlow::Continue(pdf);
                    }
                }
                Work::Render(job) => {
                    let page = document
                        .filter(|_| job.document == self.documents)
                        .and_then(|(pdf, cache)| {
                            catch_unwind(AssertUnwindSafe(|| render(pdf, cache, job)))
                                .ok()
                                .flatten()
                        });
                    self.shared.lock().running = None;
                    if let Some(page) = page {
                        self.out.send(Event::Rendered(page))?;
                    }
                }
                Work::Read => {
                    let pages = document.map_or(Vec::new(), |(pdf, _)| self.read_texts(pdf));
                    if !pages.is_empty() {
                        self.out.send(Event::Read {
                            document: self.documents,
                            pages,
                        })?;
                    }
                }
            }
        }
    }

    /// Reads the text of wanted pages until there is something more urgent to do.
    fn read_texts(&self, pdf: &Pdf) -> Vec<(usize, Words)> {
        let start = Instant::now();
        let cache = InterpreterCache::new();
        let mut pages = Vec::new();
        while start.elapsed() < SHARE {
            let page = {
                let mut queue = self.shared.lock();
                if queue.closed
                    || queue.reload
                    || !queue.jobs.is_empty()
                    || queue.texts.0 != self.documents
                {
                    break;
                }
                queue.texts.1.pop()
            };
            let Some(page) = page else { break };
            // Use an empty text result if extraction fails for this page.
            let words = catch_unwind(AssertUnwindSafe(|| Words::of(pdf, page, &cache)));
            pages.push((page, words.ok().flatten().unwrap_or_default()));
        }
        pages
    }

    fn wait(&mut self) -> ControlFlow<(), Work> {
        let mut queue = self.shared.lock();
        loop {
            if queue.closed {
                return ControlFlow::Break(());
            }
            if std::mem::take(&mut queue.reload) {
                self.retry = None;
                return ControlFlow::Continue(Work::Load);
            }
            if let Some((at, _)) = self.retry
                && Instant::now() >= at
            {
                return ControlFlow::Continue(Work::Load);
            }
            if !queue.jobs.is_empty() {
                let job = queue.jobs.remove(0);
                queue.running = Some(job);
                return ControlFlow::Continue(Work::Render(job));
            }
            if queue.texts.0 == self.documents && !queue.texts.1.is_empty() {
                return ControlFlow::Continue(Work::Read);
            }
            queue = match self.retry {
                Some((at, _)) => {
                    let left = at.saturating_duration_since(Instant::now());
                    self.shared
                        .changed
                        .wait_timeout(queue, left)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
                None => self
                    .shared
                    .changed
                    .wait(queue)
                    .unwrap_or_else(|e| e.into_inner()),
            };
        }
    }

    /// Returns the new document, or `None` if the file is unchanged or not ready.
    fn load(&mut self, has_document: bool) -> ControlFlow<(), Option<Pdf>> {
        if self.settle && self.retry.is_none() {
            std::thread::sleep(SETTLE);
            let mut queue = self.shared.lock();
            if queue.closed {
                return ControlFlow::Break(());
            }
            queue.reload = false;
        }
        self.settle = true;
        let failed = self.retry.map_or(0, |(_, n)| n);
        let last = failed == RETRY.len();
        // A build may still be in progress. Require an end-of-file marker until the final attempt.
        match read(&self.at, self.loaded, has_document && !last) {
            Ok(None) => {
                self.retry = None;
                self.out.send(Event::Same)?;
                ControlFlow::Continue(None)
            }
            Ok(Some((stamp, pdf))) => {
                self.retry = None;
                self.loaded = Some(stamp);
                ControlFlow::Continue(Some(pdf))
            }
            Err(message) => {
                self.retry = (!last).then(|| (Instant::now() + RETRY[failed], failed + 1));
                if last || (!has_document && failed == 0) {
                    // The same file must load again to clear the message.
                    self.loaded = None;
                    self.out.send(Event::Failed(message))?;
                }
                ControlFlow::Continue(None)
            }
        }
    }
}

fn read(
    at: &Location,
    loaded: Option<Stamp>,
    complete: bool,
) -> Result<Option<(Stamp, Pdf)>, String> {
    let (stamp, data) = match source::load(at, loaded, None)? {
        Loaded::Data(stamp, data) => (stamp, data),
        Loaded::Same | Loaded::Large(_) => return Ok(None),
    };
    let broken = || crate::language::not_a_pdf().to_owned();
    if complete && !has_end_marker(&data) {
        return Err(broken());
    }
    let pdf = catch_unwind(|| Pdf::new(data).ok())
        .ok()
        .flatten()
        .ok_or_else(broken)?;
    let pages = catch_unwind(AssertUnwindSafe(|| pdf.pages().len())).unwrap_or(0);
    if pages == 0 {
        return Err(broken());
    }
    Ok(Some((stamp, pdf)))
}

/// Whether `%%EOF` appears near the end of the PDF.
fn has_end_marker(data: &[u8]) -> bool {
    let tail = &data[data.len().saturating_sub(1024)..];
    tail.windows(5).any(|w| w == b"%%EOF")
}

fn render<'a>(pdf: &'a Pdf, cache: &RenderCache<'a>, job: Job) -> Option<Page> {
    let page = pdf.pages().get(job.page)?;
    // The renderer truncates sizes; the small excess keeps the width exact.
    let scale = (job.width as f32 + 0.01) / page.render_dimensions().0;
    let settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let pixmap = hayro::render(
        page,
        cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &settings,
    );
    let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    // The white background makes every pixel opaque, so premultiplied and straight alpha agree.
    let rgba = pixmap.data_as_u8_slice().to_vec();
    Some(Page {
        job,
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
pub mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::RecvTimeoutError;

    use super::*;

    /// A valid PDF with `pages` empty pages of 200 x 100 points.
    pub fn pdf(pages: usize) -> Vec<u8> {
        pdf_with(&vec![""; pages])
    }

    /// A valid PDF with a page of 200 x 100 points for each of `contents`, where `/F` is a font.
    pub fn pdf_with(contents: &[&str]) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let count = contents.len();
        let kids: String = (0..count).map(|i| format!("{} 0 R ", 2 * i + 4)).collect();
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
            format!(
                "<</Type/Pages/Count {count}/Kids[{kids}]/MediaBox[0 0 200 100]\
                 /Resources<</Font<</F 3 0 R>>>>>>"
            ),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_owned(),
        ];
        for (i, content) in contents.iter().enumerate() {
            objects.push(format!(
                "<</Type/Page/Parent 2 0 R/Contents {} 0 R>>",
                2 * i + 5
            ));
            objects.push(format!(
                "<</Length {}>>\nstream\n{content}\nendstream",
                content.len()
            ));
        }
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).bytes());
        for o in &offsets {
            out.extend(format!("{o:010} 00000 n \n").bytes());
        }
        out.extend(
            format!(
                "trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n",
                offsets.len() + 1
            )
            .bytes(),
        );
        out
    }

    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new(name: &str) -> Self {
            // Use a separate temporary directory for each concurrent test.
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let (id, n) = (std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
            let dir = std::env::temp_dir().join(format!("nunjari-{name}-{id}-{n}"));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            // A thread of the test may still be reading the folder.
            for _ in 0..20 {
                if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    fn event(r: &Renderer) -> Event {
        r.events
            .recv_timeout(Duration::from_secs(20))
            .expect("an event")
    }

    /// Start a renderer. The channel closes when its thread ends and drops `wake`.
    fn start(path: PathBuf) -> (Renderer, Receiver<()>) {
        let (tx, ended) = channel();
        let wake = move || tx.send(()).unwrap_or_default();
        (Renderer::start(Location::Local(path), wake).unwrap(), ended)
    }

    /// Whether the thread ends within `limit`.
    fn ends(ended: &Receiver<()>, limit: Duration) -> bool {
        let start = Instant::now();
        loop {
            match ended.recv_timeout(limit.saturating_sub(start.elapsed())) {
                Ok(()) => {}
                Err(e) => return e == RecvTimeoutError::Disconnected,
            }
        }
    }

    const LIMIT: Duration = Duration::from_secs(20);

    /// Start a renderer for three pages and return the requests for all of them.
    fn start_with_work(path: &Path) -> (Renderer, Receiver<()>, Vec<Job>, u64) {
        let (r, ended) = start(path.to_owned());
        let Event::Loaded { document, .. } = event(&r) else {
            panic!("not loaded")
        };
        let job = |page| Job {
            document,
            page,
            width: 50,
        };
        (r, ended, (0..3).map(job).collect(), document)
    }

    #[test]
    fn an_idle_thread_ends_with_the_tab() {
        let dir = TempDir::new("idle");
        let path = dir.0.join("a.pdf");
        std::fs::write(&path, pdf(3)).unwrap();
        for (renders, reads) in [(false, false), (true, false), (true, true)] {
            let (r, ended, jobs, document) = start_with_work(&path);
            let owners = r.owners();
            let mut left = 0;
            if renders {
                left += jobs.len();
                r.set_jobs(jobs);
            }
            if reads {
                left += 3;
                r.set_texts(document, vec![0, 1, 2]);
            }
            while left > 0 {
                left -= match event(&r) {
                    Event::Rendered(_) => 1,
                    Event::Read { pages, .. } => pages.len(),
                    _ => panic!("another event"),
                };
            }
            // Give the thread time to start waiting. It must end in either case.
            std::thread::sleep(Duration::from_millis(50));
            assert_eq!(owners(), 2);
            drop(r);
            assert!(ends(&ended, LIMIT), "still running: {renders} {reads}");
            assert_eq!(owners(), 0);
        }
    }

    #[test]
    fn a_busy_thread_ends_with_the_tab() {
        let dir = TempDir::new("busy");
        let path = dir.0.join("a.pdf");
        // Enough work to find the thread busy even on a busy computer.
        const PAGES: usize = 300;
        let line = "BT /F 3 Tf 9 50 Td (The quick brown fox jumps over the lazy dog) Tj ET\n";
        std::fs::write(&path, pdf_with(&[line.repeat(10).as_str(); PAGES])).unwrap();
        for renders in [true, false] {
            let (r, ended, jobs, document) = start_with_work(&path);
            let jobs: Vec<_> = jobs.iter().map(|j| Job { width: 4000, ..*j }).collect();
            let shared = r.shared.clone();
            let start = Instant::now();
            let left = loop {
                let mut queue = shared.lock();
                let (is_busy, left) = match renders {
                    true => (queue.running.is_some(), queue.jobs.len()),
                    false => (queue.texts.0 == document, queue.texts.1.len()),
                };
                if is_busy && (1..PAGES).contains(&left) {
                    // Close the tab before the thread can finish this work and take more.
                    queue.closed = true;
                    break left;
                }
                if !is_busy || left == 0 {
                    match renders {
                        true => queue.jobs = jobs.clone(),
                        false => queue.texts = (document, (0..PAGES).collect()),
                    }
                    shared.changed.notify_one();
                }
                drop(queue);
                assert!(start.elapsed() < LIMIT, "never busy: {renders}");
                std::thread::yield_now();
            };
            drop(r);
            assert!(ends(&ended, LIMIT), "still running: {renders}");
            // It took nothing else.
            let queue = shared.lock();
            let now = match renders {
                true => queue.jobs.len(),
                false => queue.texts.1.len(),
            };
            assert_eq!(now, left);
        }
    }

    #[test]
    fn a_closed_tab_starts_no_more_work() {
        let dir = TempDir::new("closed work");
        let path = dir.0.join("a.pdf");
        std::fs::write(&path, pdf(3)).unwrap();
        let (r, ended, jobs, document) = start_with_work(&path);
        let shared = r.shared.clone();
        {
            let mut queue = shared.lock();
            queue.closed = true;
            queue.reload = true;
            queue.jobs = jobs;
            queue.texts = (document, vec![0, 1, 2]);
        }
        drop(r);
        assert!(ends(&ended, LIMIT), "still running");
        let queue = shared.lock();
        assert!(queue.reload);
        assert_eq!((queue.jobs.len(), queue.texts.1.len()), (3, 3));
    }

    #[test]
    fn a_thread_that_waits_for_the_file_ends_with_the_tab() {
        let dir = TempDir::new("retry");
        let (r, ended) = start(dir.0.join("a.pdf"));
        assert!(matches!(event(&r), Event::Failed(_)));
        drop(r);
        // The thread must not go through the remaining attempts first.
        let all: Duration = RETRY.iter().sum();
        assert!(ends(&ended, all / 2), "still running");
    }

    fn render_ramp(width: u32, height: u32) -> Page {
        use std::fmt::Write;

        // The gradient fills the left half of a page measuring 200 × 100 points.
        let mut content =
            format!("q 100 0 0 100 0 0 cm BI /W {width} /H {height} /BPC 8 /CS /G /F /AHx ID ");
        for i in 0..width * height {
            write!(content, "{:02x}", 2 * i).unwrap();
        }
        content.push_str("> EI Q");
        let pdf = Pdf::new(pdf_with(&[&content])).ok().unwrap();
        let job = Job {
            document: 1,
            page: 0,
            width: 100,
        };
        let page = render(&pdf, &RenderCache::new(), job).unwrap();
        assert_eq!((page.width, page.height), (100, 50));
        page
    }

    fn check_ramp(shades: [u8; 50]) {
        // At half size, adjacent shades should differ by about 4.
        // Skipping a row or column makes the difference about 8.
        for (i, pair) in shades.windows(2).enumerate() {
            let step = pair[1].saturating_sub(pair[0]);
            assert!((2..=6).contains(&step), "at pixel {i}: {pair:?}");
        }
    }

    #[test]
    fn shrinking_a_pdf_image_keeps_each_output_row() {
        let page = render_ramp(1, 100);
        let width = page.width as usize;
        check_ramp(std::array::from_fn(|y| page.rgba[(y * width + 25) * 4]));
    }

    #[test]
    fn shrinking_a_pdf_image_keeps_each_output_column() {
        let page = render_ramp(100, 1);
        let width = page.width as usize;
        check_ramp(std::array::from_fn(|x| page.rgba[(25 * width + x) * 4]));
    }

    #[test]
    fn loads_renders_and_reloads() {
        let dir = TempDir::new("한글 공백");
        let path = dir.0.join("원고 1.pdf");
        std::fs::write(&path, pdf(2)).unwrap();
        let r = Renderer::start(Location::Local(path.clone()), || {}).unwrap();
        let Event::Loaded {
            document, sizes, ..
        } = event(&r)
        else {
            panic!("not loaded")
        };
        assert_eq!(sizes, [(200.0, 100.0); 2]);

        r.set_jobs(vec![Job {
            document,
            page: 1,
            width: 333,
        }]);
        let Event::Rendered(page) = event(&r) else {
            panic!("not rendered")
        };
        assert_eq!((page.job.page, page.width), (1, 333));
        assert_eq!(page.rgba.len(), (page.width * page.height * 4) as usize);
        assert!(page.rgba.iter().all(|&b| b == 255));

        // Display the completed file only after the partial write finishes.
        let new = pdf(3);
        std::fs::write(&path, &new[..new.len() - 30]).unwrap();
        r.reload();
        std::thread::sleep(Duration::from_millis(250));
        assert!(r.next_event().is_none());
        std::fs::write(&path, &new).unwrap();
        let Event::Loaded {
            document: second,
            sizes,
            ..
        } = event(&r)
        else {
            panic!("not reloaded")
        };
        assert_eq!((second, sizes.len()), (document + 1, 3));
    }

    #[test]
    fn reports_a_missing_file_and_opens_it_once_it_appears() {
        let dir = TempDir::new("missing");
        let path = dir.0.join("a.pdf");
        let r = Renderer::start(Location::Local(path.clone()), || {}).unwrap();
        assert!(matches!(event(&r), Event::Failed(_)));
        std::fs::write(&path, pdf(1)).unwrap();
        r.reload();
        assert!(matches!(event(&r), Event::Loaded { .. }));
    }

    #[test]
    fn ignores_jobs_of_a_replaced_document() {
        let dir = TempDir::new("stale");
        let path = dir.0.join("a.pdf");
        std::fs::write(&path, pdf(1)).unwrap();
        let r = Renderer::start(Location::Local(path), || {}).unwrap();
        let Event::Loaded { document, .. } = event(&r) else {
            panic!("not loaded")
        };
        let job = Job {
            document,
            page: 0,
            width: 50,
        };
        r.set_jobs(vec![
            Job {
                document: document + 7,
                ..job
            },
            Job { page: 9, ..job },
            job,
        ]);
        let Event::Rendered(page) = event(&r) else {
            panic!("not rendered")
        };
        assert_eq!(page.job, job);
    }
}
