//! Reads images and turns them into pixels on one background thread.
//!
//! The thread waits on a condition variable when it has no work. It does not poll for jobs.

use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rune::{ImageLimits, probe_raster, raster_rgba_contain};

use crate::document::Text;
use crate::language;
use crate::source::{self, Loaded, Location, RETRY, SETTLE, Stamp};
use crate::svg::{self, Drawing, Lacks};

/// The largest file that is read, in bytes.
const MOST_FILE: u64 = 256 << 20;
/// Limits for the pixels in a file. Many files can be reduced while they are read, so these are
/// higher than what is kept in memory.
const MOST_SIDE: u32 = 65_535;
const MOST_PIXELS: u64 = 400_000_000;
/// The largest buffer for the pixels of a whole image. It exists only while a part is needed.
const MOST_DECODED: u64 = 256 << 20;
/// The longest side of an image for the GPU.
pub const MOST_TEXTURE: u32 = 8192;

/// How long the zoom has to stay the same before the picture is drawn at its new size.
const STILL: Duration = Duration::from_millis(120);
/// How long buffers for the next part stay in memory.
const KEEP: Duration = Duration::from_secs(5);
/// How long a picture stays without a message while its new file cannot be drawn.
const PATIENCE: Duration = Duration::from_secs(1);
/// A local file larger than this is read again when it is needed.
const LARGE_FILE: usize = 32 << 20;
/// All files from servers that hidden tabs keep in memory, in bytes.
const MOST_KEPT: u64 = 64 << 20;
static KEPT: AtomicU64 = AtomicU64::new(0);

/// What the viewer has to know about a picture before it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// Counts the pictures that the thread has read.
    pub version: u64,
    /// In pixels, or in CSS pixels for a drawing.
    pub size: (f32, f32),
    /// An SVG file, which has no pixels of its own.
    pub is_drawing: bool,
    /// Whether a part can be drawn without the rest.
    pub has_parts: bool,
    pub lacks: Lacks,
}

/// What to draw. All numbers are pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Area {
    /// The whole picture in this size.
    Whole(u32, u32),
    /// Left, top, width and height in a picture of the size `of`.
    Part { of: (u32, u32), at: [u32; 4] },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Job {
    pub version: u64,
    pub area: Area,
}

/// What a picture with transparent pixels needs behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Board {
    Light,
    /// All visible pixels are light.
    Dark,
}

pub struct Image {
    pub job: Job,
    /// Left, top, width and height as shares of the picture.
    pub at: [f64; 4],
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8, top row first.
    pub rgba: Vec<u8>,
    /// Known for the whole picture. `None` if it has no transparent pixels.
    pub board: Option<Board>,
}

pub enum Event {
    /// Another picture. It comes with its pixels if the size on screen is known.
    Loaded(Info, Option<Image>),
    Drawn(Image),
    /// This job cannot be done.
    Refused(Job),
    /// The file is the one loaded before.
    Same,
    /// The picture cannot be shown. Keep the previous one available.
    Failed(String),
}

#[derive(Default)]
struct Queue {
    reload: bool,
    text: Option<Arc<Text>>,
    /// The tab is hidden.
    release: bool,
    /// The tab is closed, and the thread has to end.
    closed: bool,
    jobs: Vec<Job>,
    /// When to begin with them.
    due: Option<Instant>,
    running: Option<Job>,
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

pub struct Decoder {
    shared: Arc<Shared>,
    events: Receiver<Event>,
}

impl Decoder {
    /// Starts the thread. It loads the file `at`, or waits for the text of an SVG file. `wake` is
    /// called after each event.
    pub fn start(at: Option<Location>, wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        shared.lock().reload = at.is_some();
        let (tx, events) = channel();
        let worker = Worker {
            shared: shared.clone(),
            out: Output {
                tx,
                wake: Box::new(wake),
            },
            at,
            stamp: None,
            contents: Contents::Missing,
            drawing: None,
            version: 0,
            size: None,
            decoded: None,
            free: None,
            retry: None,
            settle: false,
            failure: None,
        };
        std::thread::Builder::new()
            .name("image".into())
            .spawn(move || worker.run())?;
        Ok(Self { shared, events })
    }

    /// Reads the file again if it has changed.
    pub fn reload(&self) {
        self.shared.lock().reload = true;
        self.shared.changed.notify_one();
    }

    /// Shows this SVG file.
    pub fn set_text(&self, text: Arc<Text>) {
        self.shared.lock().text = Some(text);
        self.shared.changed.notify_one();
    }

    /// Replaces the areas waiting to be drawn, most urgent first. They wait until the zoom is
    /// `still`, unless they are the same as before.
    pub fn set_jobs(&self, mut jobs: Vec<Job>, still: bool) {
        let mut queue = self.shared.lock();
        jobs.retain(|j| queue.running != Some(*j));
        if jobs == queue.jobs {
            return;
        }
        let now = Instant::now();
        queue.due = match still {
            // The last change of the zoom can be a moment ago.
            true => queue.due.filter(|&due| due > now),
            false => Some(now + STILL),
        };
        queue.jobs = jobs;
        if !queue.jobs.is_empty() {
            self.shared.changed.notify_one();
        }
    }

    /// Frees the memory while another tab is on screen. The next job brings the picture back.
    pub fn release(&self) {
        let mut queue = self.shared.lock();
        queue.jobs.clear();
        queue.release = true;
        self.shared.changed.notify_one();
    }

    pub fn next_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

impl Drop for Decoder {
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
    Text(Arc<Text>),
    Draw(Job),
    Release,
    /// [`KEEP`] is over.
    Free,
    /// [`PATIENCE`] is over.
    Fail(String),
}

/// Counts bytes in [`KEPT`].
struct Kept(u64);

impl Kept {
    fn new(bytes: u64) -> Option<Self> {
        let within = |all: u64| (all + bytes <= MOST_KEPT).then_some(all + bytes);
        let kept = KEPT.try_update(Ordering::Relaxed, Ordering::Relaxed, within);
        kept.is_ok().then(|| Kept(bytes))
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        KEPT.fetch_sub(self.0, Ordering::Relaxed);
    }
}

enum Contents {
    Missing,
    File(Vec<u8>, Option<Kept>),
    Text(Arc<Text>),
}

/// The pixels of a large image, for parts of it.
struct Decoded {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    /// The size that it was reduced to, unless the image itself is smaller.
    within: (u32, u32),
}

impl Decoded {
    /// Whether decoding with another size would give the same pixels.
    fn serves(&self, within: (u32, u32)) -> bool {
        let longer = |size: (u32, u32)| size.0.max(size.1);
        let own = longer((self.width, self.height));
        self.within == within || (own < longer(self.within) && own <= longer(within))
    }
}

struct Worker {
    shared: Arc<Shared>,
    out: Output,
    /// `None` if the text of an SVG file comes from the text viewer.
    at: Option<Location>,
    stamp: Option<Stamp>,
    contents: Contents,
    drawing: Option<Drawing>,
    version: u64,
    /// The size of the whole picture in the last job.
    size: Option<(u32, u32)>,
    decoded: Option<Decoded>,
    /// When to free what only the next part needs.
    free: Option<Instant>,
    /// When to try the file again, and how many attempts have failed.
    retry: Option<(Instant, usize)>,
    /// Whether to wait [`SETTLE`] before loading; the first load starts at once.
    settle: bool,
    /// When to report that the text cannot be drawn.
    failure: Option<(Instant, String)>,
}

impl Worker {
    fn run(mut self) -> ControlFlow<()> {
        loop {
            match self.wait()? {
                Work::Load => self.load()?,
                Work::Text(text) => self.take_text(text)?,
                Work::Draw(job) => {
                    let done = self.draw(job);
                    self.shared.lock().running = None;
                    done?;
                }
                Work::Release => self.release(),
                Work::Free => self.free_buffers(),
                Work::Fail(message) => self.out.send(Event::Failed(message))?,
            }
        }
    }

    fn wait(&mut self) -> ControlFlow<(), Work> {
        let shared = self.shared.clone();
        let mut queue = shared.lock();
        loop {
            let now = Instant::now();
            if queue.closed {
                return ControlFlow::Break(());
            }
            if std::mem::take(&mut queue.reload) {
                self.retry = None;
                return ControlFlow::Continue(Work::Load);
            }
            if let Some(text) = queue.text.take() {
                return ControlFlow::Continue(Work::Text(text));
            }
            if std::mem::take(&mut queue.release) {
                return ControlFlow::Continue(Work::Release);
            }
            if !queue.jobs.is_empty() && queue.due.is_none_or(|due| now >= due) {
                let job = queue.jobs.remove(0);
                queue.running = Some(job);
                return ControlFlow::Continue(Work::Draw(job));
            }
            if self.retry.is_some_and(|r| now >= r.0) {
                return ControlFlow::Continue(Work::Load);
            }
            if self.failure.as_ref().is_some_and(|f| now >= f.0)
                && let Some((_, message)) = self.failure.take()
            {
                return ControlFlow::Continue(Work::Fail(message));
            }
            if self.free.is_some_and(|free| now >= free) {
                self.free = None;
                return ControlFlow::Continue(Work::Free);
            }
            let times = [
                queue.due.filter(|_| !queue.jobs.is_empty()),
                self.retry.map(|r| r.0),
                self.failure.as_ref().map(|f| f.0),
                self.free,
            ];
            queue = match times.into_iter().flatten().min() {
                Some(next) => {
                    let left = next.saturating_duration_since(now);
                    let waited = shared.changed.wait_timeout(queue, left);
                    waited.unwrap_or_else(|e| e.into_inner()).0
                }
                None => (shared.changed.wait(queue)).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }

    fn load(&mut self) -> ControlFlow<()> {
        let Some(at) = self.at.clone() else {
            return ControlFlow::Continue(());
        };
        if self.settle && self.retry.is_none() {
            std::thread::sleep(SETTLE);
            self.shared.lock().reload = false;
        }
        self.settle = true;
        let failed = self.retry.map_or(0, |(_, n)| n);
        let result = match source::load(&at, self.stamp, Some(MOST_FILE)) {
            Ok(Loaded::Same) => {
                self.retry = None;
                return self.out.send(Event::Same);
            }
            Ok(Loaded::Large(stamp)) => Err(language::large_image_file(stamp.1 as f64 / 1e6)),
            Ok(Loaded::Data(stamp, data)) => self.open(data).map(|opened| (stamp, opened)),
            Err(message) => Err(message),
        };
        match result {
            Ok((stamp, (info, image))) => {
                self.retry = None;
                self.stamp = Some(stamp);
                self.out.send(Event::Loaded(info, image))
            }
            Err(message) => {
                self.retry = (RETRY.get(failed)).map(|&wait| (Instant::now() + wait, failed + 1));
                // Without a picture there is nothing to keep on screen.
                let is_empty = matches!(self.contents, Contents::Missing);
                if self.retry.is_none() || (is_empty && failed == 0) {
                    // The same file must load again to clear the message.
                    self.stamp = None;
                    self.out.send(Event::Failed(message))?;
                }
                ControlFlow::Continue(())
            }
        }
    }

    /// Replaces the picture if `data` can be drawn. Otherwise the previous one stays.
    fn open(&mut self, data: Vec<u8>) -> Result<(Info, Option<Image>), String> {
        let text;
        let drawing = match text_of(&data)? {
            Some(read) => {
                text = read;
                Some(compile(&text)?)
            }
            None => None,
        };
        let size = match &drawing {
            Some(drawing) => drawing.size,
            None => size_of(&data)?,
        };
        let info = Info {
            version: self.version + 1,
            size,
            is_drawing: drawing.is_some(),
            has_parts: drawing.as_ref().is_none_or(|d| d.has_parts),
            lacks: drawing
                .as_ref()
                .map_or(Lacks::default(), |d| d.lacks.clone()),
        };
        // The new pixels replace the old ones at once, and an incomplete file fails here.
        let image = self.size.map(|(width, height)| {
            let (width, height) = same_box(size, (width, height));
            let area = Area::Whole(width, height);
            let version = info.version;
            whole(
                drawing.as_ref(),
                &data,
                Job { version, area },
                (width, height),
            )
        });
        let image = image.transpose()?;
        self.version = info.version;
        self.drawing = drawing;
        self.decoded = None;
        if data.len() > LARGE_FILE && self.is_local() {
            self.free_later();
        }
        self.contents = Contents::File(data, None);
        Ok((info, image))
    }

    fn is_local(&self) -> bool {
        self.at.as_ref().is_some_and(|at| at.server().is_none())
    }

    fn take_text(&mut self, text: Arc<Text>) -> ControlFlow<()> {
        let opened = compile(&text.body).and_then(|drawing| {
            let version = self.version + 1;
            let info = Info {
                version,
                size: drawing.size,
                is_drawing: true,
                has_parts: drawing.has_parts,
                lacks: drawing.lacks.clone(),
            };
            let image = self.size.map(|size| {
                let (width, height) = same_box(drawing.size, size);
                let area = Area::Whole(width, height);
                whole(Some(&drawing), &[], Job { version, area }, (width, height))
            });
            Ok((drawing, info, image.transpose()?))
        });
        match opened {
            Ok((drawing, info, image)) => {
                self.failure = None;
                self.version = info.version;
                self.drawing = Some(drawing);
                self.contents = Contents::Text(text);
                self.out.send(Event::Loaded(info, image))
            }
            // Another program can still be writing the file. Its next change brings a new text.
            Err(message) if self.version > 0 => {
                self.failure = Some((Instant::now() + PATIENCE, message));
                ControlFlow::Continue(())
            }
            Err(message) => self.out.send(Event::Failed(message)),
        }
    }

    fn draw(&mut self, job: Job) -> ControlFlow<()> {
        if let Area::Whole(width, height) = job.area {
            self.size = Some((width, height));
        }
        if job.version != self.version {
            return ControlFlow::Continue(());
        }
        if let Contents::File(_, kept) = &mut self.contents {
            *kept = None;
        }
        let drawn = match (&self.contents, job.area) {
            (Contents::Missing, _) => {
                // The picture gets another version, which has its pixels.
                self.stamp = None;
                self.settle = false;
                return self.load();
            }
            (Contents::Text(text), _) if self.drawing.is_none() => compile(&text.body).map(Some),
            (Contents::File(data, _), _) if self.drawing.is_none() => {
                text_of(data).and_then(|text| text.as_deref().map(compile).transpose())
            }
            _ => Ok(None),
        };
        let result = drawn.and_then(|drawing| {
            self.drawing = drawing.or(self.drawing.take());
            let data: &[u8] = match &self.contents {
                Contents::File(data, _) => data,
                _ => &[],
            };
            match job.area {
                Area::Whole(width, height) => {
                    whole(self.drawing.as_ref(), data, job, (width, height))
                }
                Area::Part { of, at } => match &self.drawing {
                    Some(drawing) => part_of_drawing(drawing, job, of, at),
                    None => part_of_image(&mut self.decoded, data, job, of, at),
                },
            }
        });
        let has_buffers = match &self.contents {
            Contents::File(data, _) => data.len() > LARGE_FILE && self.is_local(),
            _ => false,
        };
        if has_buffers || self.decoded.is_some() {
            self.free_later();
        }
        match (result, job.area) {
            (Ok(image), _) => self.out.send(Event::Drawn(image)),
            (Err(_), Area::Part { .. }) => self.out.send(Event::Refused(job)),
            (Err(message), Area::Whole(..)) => {
                if self.at.is_some() {
                    // The first drawing of an incomplete file.
                    self.stamp = None;
                    self.retry.get_or_insert((Instant::now() + RETRY[0], 1));
                }
                self.out.send(Event::Failed(message))?;
                self.out.send(Event::Refused(job))
            }
        }
    }

    fn free_later(&mut self) {
        self.free = Some(Instant::now() + KEEP);
    }

    fn free_buffers(&mut self) {
        self.decoded = None;
        let is_local = self.is_local();
        if matches!(&self.contents, Contents::File(data, _) if data.len() > LARGE_FILE && is_local)
        {
            self.contents = Contents::Missing;
        }
    }

    fn release(&mut self) {
        self.free = None;
        self.decoded = None;
        self.drawing = None;
        let is_local = self.is_local();
        if let Contents::File(data, kept) = &mut self.contents {
            // Files from servers are not transferred again.
            *kept = (!is_local).then(|| Kept::new(data.len() as u64)).flatten();
            if kept.is_none() {
                self.contents = Contents::Missing;
            }
        }
    }
}

/// The largest size for `of` within the longer side of `size`, which was for another picture.
fn same_box(of: (f32, f32), size: (u32, u32)) -> (u32, u32) {
    let side = size.0.max(size.1) as f32;
    let scale = side / of.0.max(of.1);
    let fit = |v: f32| ((v * scale).round() as u32).max(1);
    (fit(of.0), fit(of.1))
}

/// Runs a decoder, which could have a bug that a damaged file reaches.
fn safely<T>(run: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(run))
        .unwrap_or_else(|_| Err(language::image_not_shown(language::damaged())))
}

fn compile(text: &str) -> Result<Drawing, String> {
    safely(|| Drawing::new(text).map_err(|e| language::image_not_shown(&e)))
}

/// The text of an SVG or SVGZ file. `None` for an image with pixels.
fn text_of(data: &[u8]) -> Result<Option<String>, String> {
    let problem = |e: &str| language::image_not_shown(e);
    let unzipped;
    let data = if data.starts_with(&[0x1f, 0x8b]) {
        unzipped = svg::unzip(data).map_err(|e| problem(&e))?;
        &unzipped
    } else {
        data
    };
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let start = data.iter().find(|b| !b.is_ascii_whitespace());
    if start != Some(&b'<') {
        return Ok(None);
    }
    match std::str::from_utf8(data) {
        Ok(text) => Ok(Some(text.to_owned())),
        Err(_) => Err(problem(language::not_text())),
    }
}

fn limits() -> ImageLimits {
    ImageLimits::new()
        .with_first_frame_only(true)
        .with_mips(false)
        .with_max_source_side(MOST_SIDE)
        .with_max_source_pixels(MOST_PIXELS)
        .with_max_source_alloc(MOST_DECODED)
}

/// The upright size in pixels, from the start of the file where that is possible.
fn size_of(data: &[u8]) -> Result<(f32, f32), String> {
    safely(|| {
        let (width, height) = match probe(data) {
            Ok(size) => size,
            Err(_) if data.starts_with(b"icns") => {
                let (width, height, _) = decode(data, (u32::MAX, u32::MAX))?;
                (width, height)
            }
            Err(problem) => return Err(language::image_not_shown(&problem)),
        };
        let is_large = |side: u32| side > MOST_SIDE;
        let pixels = u64::from(width) * u64::from(height);
        if is_large(width) || is_large(height) || pixels > MOST_PIXELS {
            return Err(language::large_image(width, height));
        }
        Ok((width as f32, height as f32))
    })
}

/// The size in the file, however large it is.
fn probe(data: &[u8]) -> Result<(u32, u32), String> {
    let limits = limits()
        .with_max_source_side(u32::MAX)
        .with_max_source_pixels(u64::MAX)
        .with_max_source_alloc(u64::MAX);
    let info = probe_raster(data, limits).map_err(|e| e.0)?;
    let [width, height] = info.upright_size.unwrap_or(info.encoded_size);
    Ok((width, height))
}

/// Reads an image and reduces it to `within`. The result has the size of the image or less.
fn decode(data: &[u8], within: (u32, u32)) -> Result<(u32, u32, Vec<u8>), String> {
    safely(|| {
        // One side decides the size. Rounding the other one as well could make both smaller.
        let within = match within.0 >= within.1 {
            true => (within.0, u32::MAX),
            false => (u32::MAX, within.1),
        };
        raster_rgba_contain(data, within.0, within.1, limits()).map_err(|e| {
            let needed = |w: u32, h: u32| u64::from(w) * u64::from(h) * 3;
            match probe(data) {
                // Some formats cannot be reduced while they are read.
                Ok((w, h)) if e.0.contains("exceed") && needed(w, h) > MOST_DECODED / 2 => {
                    language::large_image(w, h)
                }
                _ => language::image_not_shown(&e.0),
            }
        })
    })
}

/// Draws the whole picture.
fn whole(
    drawing: Option<&Drawing>,
    data: &[u8],
    job: Job,
    size: (u32, u32),
) -> Result<Image, String> {
    let (width, height, rgba) = match drawing {
        Some(drawing) => {
            let (width, height) = size;
            let draw = || drawing.draw(size, [0, 0, width, height]);
            let rgba = safely(|| draw().map_err(|e| language::image_not_shown(&e)))?;
            (width, height, rgba)
        }
        None => decode(data, size)?,
    };
    Ok(Image {
        job,
        at: [0.0, 0.0, 1.0, 1.0],
        width,
        height,
        board: board(&rgba),
        rgba,
    })
}

fn part_of_drawing(
    drawing: &Drawing,
    job: Job,
    of: (u32, u32),
    at: [u32; 4],
) -> Result<Image, String> {
    let rgba = safely(|| drawing.draw(of, at))?;
    Ok(Image {
        job,
        at: shares(at, of),
        width: at[2],
        height: at[3],
        rgba,
        board: None,
    })
}

fn shares([x, y, w, h]: [u32; 4], of: (u32, u32)) -> [f64; 4] {
    let (width, height) = (f64::from(of.0), f64::from(of.1));
    [
        f64::from(x) / width,
        f64::from(y) / height,
        f64::from(w) / width,
        f64::from(h) / height,
    ]
}

/// Cuts a part out of an image. The whole image has to be decoded for it, in the size `of` or in
/// the largest size that fits in [`MOST_DECODED`].
fn part_of_image(
    decoded: &mut Option<Decoded>,
    data: &[u8],
    job: Job,
    of: (u32, u32),
    at: [u32; 4],
) -> Result<Image, String> {
    let within = largest(of, MOST_TEXTURE, MOST_DECODED);
    if !decoded.as_ref().is_some_and(|d| d.serves(within)) {
        // Two large buffers do not exist at the same time.
        *decoded = None;
        let (width, height, rgba) = decode(data, within)?;
        *decoded = Some(Decoded {
            width,
            height,
            rgba,
            within,
        });
    }
    let Some(image) = decoded else {
        return Err(String::new());
    };
    // The pixels that `at` touches.
    let along = |from: u32, size: u32, all: u32, of: u32| {
        let scale = f64::from(all) / f64::from(of);
        let start = (f64::from(from) * scale + 1e-6).floor() as u32;
        let end = (f64::from(from + size) * scale - 1e-6).ceil() as u32;
        (start.min(all - 1), end.clamp(1, all))
    };
    let (left, right) = along(at[0], at[2], image.width, of.0);
    let (top, bottom) = along(at[1], at[3], image.height, of.1);
    let row = |y: u32| {
        let start = (y as usize * image.width as usize + left as usize) * 4;
        &image.rgba[start..start + (right - left) as usize * 4]
    };
    let rgba: Vec<u8> = (top..bottom).flat_map(row).copied().collect();
    let (width, height) = (right - left, bottom - top);
    Ok(Image {
        job,
        at: shares([left, top, width, height], (image.width, image.height)),
        width,
        height,
        rgba,
        board: None,
    })
}

/// The largest size with the shape of `size`, but not more than it, whose sides have up to `side`
/// pixels and whose pixels take up to `bytes`.
pub fn largest(size: (u32, u32), side: u32, bytes: u64) -> (u32, u32) {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let by_side = f64::from(side) / w.max(h);
    let by_bytes = (bytes as f64 / 4.0 / (w * h)).sqrt();
    let scale = by_side.min(by_bytes);
    if scale >= 1.0 {
        return size;
    }
    // Rounded up only if that is an error of the calculation.
    let fit = |v: f64| ((v * scale + 1e-6).floor() as u32).max(1);
    (fit(w), fit(h))
}

/// Chooses what goes behind transparent pixels, so that text in one colour can be read.
fn board(rgba: &[u8]) -> Option<Board> {
    let (mut clear, mut dark, mut light, mut seen) = (false, 0u64, 0u64, 0u64);
    for pixel in rgba.as_chunks::<4>().0 {
        let [r, g, b, a] = pixel.map(u32::from);
        clear |= a < 255;
        if a >= 128 {
            let luma = (2126 * r + 7152 * g + 722 * b) / 10_000;
            seen += 1;
            // Only nearly black pixels disappear on a dark board.
            dark += u64::from(luma < 48);
            light += u64::from(luma >= 208);
        }
    }
    clear.then_some(if light * 5 >= seen && dark * 200 <= seen && seen > 0 {
        Board::Dark
    } else {
        Board::Light
    })
}

#[cfg(test)]
#[path = "decode_tests.rs"]
pub mod tests;
