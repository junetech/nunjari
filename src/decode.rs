//! Read and decode images on a dedicated worker thread.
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

/// Maximum input file size in bytes.
const MOST_FILE: u64 = 256 << 20;
/// Source dimensions can exceed the in-memory limits because some decoders downsample as they read.
const MOST_SIDE: u32 = 65_535;
const MOST_PIXELS: u64 = 400_000_000;
/// Maximum size in bytes of the full bitmap buffer used for cropping.
const MOST_DECODED: u64 = 256 << 20;
/// Maximum GPU texture dimension in pixels.
pub const MOST_TEXTURE: u32 = 8192;

/// Wait for the zoom level to stabilize before rendering at the new size.
const STILL: Duration = Duration::from_millis(120);
/// How long to retain buffers for the next region.
const KEEP: Duration = Duration::from_secs(5);
/// Delay before reporting a failed update while the previous image remains visible.
const PATIENCE: Duration = Duration::from_secs(1);
/// Reread larger local files on demand.
const LARGE_FILE: usize = 32 << 20;
/// Total byte budget for remote files cached by hidden tabs.
const MOST_KEPT: u64 = 64 << 20;
static KEPT: AtomicU64 = AtomicU64::new(0);

/// Image metadata available before rendering.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// Image revision number on this worker.
    pub version: u64,
    /// Dimensions in bitmap pixels or SVG CSS pixels.
    pub size: (f32, f32),
    /// Whether the image is an SVG.
    pub is_drawing: bool,
    /// Whether the renderer can draw a region independently.
    pub has_parts: bool,
    pub lacks: Lacks,
}

/// Requested image or region, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Area {
    /// Full image at the requested dimensions.
    Whole(u32, u32),
    /// Region (left, top, width, height) in an image scaled to `of`.
    Part { of: (u32, u32), at: [u32; 4] },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Job {
    pub version: u64,
    pub area: Area,
}

/// Checkerboard behind transparent pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Board {
    Light,
    /// Use a dark background to make light content visible.
    Dark,
}

pub struct Image {
    pub job: Job,
    /// Left, top, width, and height relative to the full image dimensions.
    pub at: [f64; 4],
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8, top row first.
    pub rgba: Vec<u8>,
    /// Chosen for the whole image. `None` if all pixels are opaque.
    pub board: Option<Board>,
}

pub enum Event {
    /// New image metadata, plus pixels if the display size is known.
    Loaded(Info, Option<Image>),
    Drawn(Image),
    /// The decoder cannot render this job.
    Refused(Job),
    /// The file is unchanged since the last load.
    Same,
    /// Keep the previous image visible if the new one fails to load.
    Failed(String),
}

#[derive(Default)]
struct Queue {
    reload: bool,
    text: Option<Arc<Text>>,
    /// The tab is hidden.
    release: bool,
    /// Stop the worker when the tab closes.
    closed: bool,
    jobs: Vec<Job>,
    /// Earliest start time for pending jobs.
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
    /// Start a worker to load `at` or wait for SVG source from the text viewer. Call `wake` after
    /// each event.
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

    /// Queue new SVG source for the worker.
    pub fn set_text(&self, text: Arc<Text>) {
        self.shared.lock().text = Some(text);
        self.shared.changed.notify_one();
    }

    /// Replace pending jobs in priority order. If the list changes while zooming, wait for the zoom
    /// to settle.
    pub fn set_jobs(&self, mut jobs: Vec<Job>, still: bool) {
        let mut queue = self.shared.lock();
        jobs.retain(|j| queue.running != Some(*j));
        if jobs == queue.jobs {
            return;
        }
        let now = Instant::now();
        queue.due = match still {
            // Honor any delay left from the last zoom change.
            true => queue.due.filter(|&due| due > now),
            false => Some(now + STILL),
        };
        queue.jobs = jobs;
        if !queue.jobs.is_empty() {
            self.shared.changed.notify_one();
        }
    }

    /// Release buffers while the tab is hidden. Restore the image on the next request.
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

/// Decoded bitmap used to extract regions of a large image.
struct Decoded {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    /// Size limit used for decoding. The original image can be smaller.
    within: (u32, u32),
}

impl Decoded {
    /// Whether decoding at the new size would produce identical pixels.
    fn serves(&self, within: (u32, u32)) -> bool {
        let longer = |size: (u32, u32)| size.0.max(size.1);
        let own = longer((self.width, self.height));
        self.within == within || (own < longer(self.within) && own <= longer(within))
    }
}

struct Worker {
    shared: Arc<Shared>,
    out: Output,
    /// `None` when the text viewer supplies the SVG source.
    at: Option<Location>,
    stamp: Option<Stamp>,
    contents: Contents,
    drawing: Option<Drawing>,
    version: u64,
    /// Full image dimensions for the previous job.
    size: Option<(u32, u32)>,
    decoded: Option<Decoded>,
    /// Deadline for releasing buffers used to render regions.
    free: Option<Instant>,
    /// Next retry time and number of failed attempts.
    retry: Option<(Instant, usize)>,
    /// Wait [`SETTLE`] before reloading. The first load starts immediately.
    settle: bool,
    /// When to report an SVG rendering failure.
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
            Err(failure) => Err(failure.message),
        };
        match result {
            Ok((stamp, (info, image))) => {
                self.retry = None;
                self.stamp = Some(stamp);
                self.out.send(Event::Loaded(info, image))
            }
            Err(message) => {
                self.retry = (RETRY.get(failed)).map(|&wait| (Instant::now() + wait, failed + 1));
                // There is no previous image to display.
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

    /// Replace the current image only if `data` renders successfully.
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
        // Render immediately so an incomplete file cannot replace the previous image.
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
            // The next file change supplies fresh source if another program is still writing.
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
            // Cache remote files within the shared budget to avoid downloading them again.
            *kept = (!is_local).then(|| Kept::new(data.len() as u64)).flatten();
            if kept.is_none() {
                self.contents = Contents::Missing;
            }
        }
    }
}

/// Scale `of` to match the previous image's longest side, preserving the aspect ratio.
fn same_box(of: (f32, f32), size: (u32, u32)) -> (u32, u32) {
    let side = size.0.max(size.1) as f32;
    let scale = side / of.0.max(of.1);
    let fit = |v: f32| ((v * scale).round() as u32).max(1);
    (fit(of.0), fit(of.1))
}

/// Catch decoder panics triggered by malformed files.
fn safely<T>(run: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(run))
        .unwrap_or_else(|_| Err(language::image_not_shown(language::damaged())))
}

fn compile(text: &str) -> Result<Drawing, String> {
    safely(|| Drawing::new(text).map_err(|e| language::image_not_shown(&e)))
}

/// Extract SVG or SVGZ source. Return `None` for bitmaps.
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

/// Read the dimensions after orientation, using only the file header when possible.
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

/// Decode to fit `within` without upscaling.
fn decode(data: &[u8], within: (u32, u32)) -> Result<(u32, u32, Vec<u8>), String> {
    safely(|| {
        // Round one dimension first. Rounding both independently can shrink the image twice.
        let within = match within.0 >= within.1 {
            true => (within.0, u32::MAX),
            false => (u32::MAX, within.1),
        };
        raster_rgba_contain(data, within.0, within.1, limits()).map_err(|e| {
            let needed = |w: u32, h: u32| u64::from(w) * u64::from(h) * 3;
            match probe(data) {
                // Some formats require a full decode before downsampling.
                Ok((w, h)) if e.0.contains("exceed") && needed(w, h) > MOST_DECODED / 2 => {
                    language::large_image(w, h)
                }
                _ => language::image_not_shown(&e.0),
            }
        })
    })
}

/// Render the full image.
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

/// Crop a region from a full bitmap decoded at `of` or the largest size that fits both
/// [`MOST_TEXTURE`] and [`MOST_DECODED`].
fn part_of_image(
    decoded: &mut Option<Decoded>,
    data: &[u8],
    job: Job,
    of: (u32, u32),
    at: [u32; 4],
) -> Result<Image, String> {
    let within = largest(of, MOST_TEXTURE, MOST_DECODED);
    if !decoded.as_ref().is_some_and(|d| d.serves(within)) {
        // Drop the previous buffer before allocating its replacement.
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
    // Include all pixels touched by `at`.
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

/// Fit `size` within `side` pixels per axis and `bytes` total. Preserve the aspect ratio and never
/// upscale.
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

/// Choose a checkerboard that keeps single-color text legible.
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
