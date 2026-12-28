//! Watch local files through Windows notifications. Each server uses one SSH connection. The
//! server script polls every five seconds if it cannot use notifications.
//!
//! The `notify` crate is not used: on Windows it wakes up every 100 ms for each watcher.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rune_fs_watch::{RecursiveMode, WatchEvent, Watcher};

use crate::source::Location;
use crate::ssh;

/// Watches one file until it is dropped.
pub struct Watch {
    changed: Arc<AtomicBool>,
    /// Highest connection ID for which the server reported this file's state. Zero for local files.
    answered: Arc<AtomicU64>,
    _source: Source,
}

enum Source {
    Local(#[allow(dead_code)] Watcher),
    Remote(#[allow(dead_code)] Registration),
}

impl Watch {
    /// Call `wake` on the first possible change after each [`Self::take`]. Also wake when a new
    /// connection reports the same file state.
    pub fn start(at: &Location, wake: impl Fn() + Send + 'static) -> rune_fs_watch::Result<Self> {
        let changed = Arc::new(AtomicBool::new(false));
        let flag = changed.clone();
        let notify = move |is_changed: bool| {
            if !is_changed || !flag.swap(true, Ordering::AcqRel) {
                wake();
            }
        };
        let answered = Arc::new(AtomicU64::new(0));
        let source = match at {
            Location::Local(path) => Source::Local(local(path, move || notify(true))?),
            Location::Remote { host, path } => Source::Remote(Registration::new(
                host,
                File {
                    path: path.clone(),
                    seen: None,
                    answered: answered.clone(),
                    notify: Box::new(notify),
                },
            )),
        };
        Ok(Self {
            changed,
            answered,
            _source: source,
        })
    }

    /// Whether [`Self::take`] would report a possible change.
    pub fn changed(&self) -> bool {
        self.changed.load(Ordering::Acquire)
    }

    /// Whether the file may have changed since the last call.
    pub fn take(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }

    /// The connection ID increases when the server reports this file on a new connection.
    /// Use it to retry reads that failed on an earlier connection.
    pub fn connection(&self) -> u64 {
        self.answered.load(Ordering::Acquire)
    }
}

/// Watch the parent directory so the watcher also detects file replacements.
fn local(path: &Path, changed: impl Fn() + Send + 'static) -> rune_fs_watch::Result<Watcher> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase());
    let mut watcher = Watcher::new(move |event: rune_fs_watch::Result<WatchEvent>| {
        let relevant = match &event {
            // Lost events or an error: the file may have changed.
            Err(_) => true,
            Ok(e) if e.need_rescan() => true,
            Ok(e) => e
                .paths
                .iter()
                .any(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()) == name),
        };
        if relevant {
            changed();
        }
    })?;
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    watcher.watch(folder, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

/// Use change notifications when available. Otherwise, check file status every five seconds.
const SCRIPT: &str = concat!(include_str!("network.sh"), include_str!("watch.sh"));
const PROGRAM: &str = include_str!("watch.py");
/// Group file opens and closes within this interval to avoid repeated reconnects.
const GATHER: Duration = Duration::from_millis(300);
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// Each server uses one SSH connection to monitor all watched files.
static SERVERS: Mutex<BTreeMap<String, Arc<Server>>> = Mutex::new(BTreeMap::new());
/// Pause reconnection attempts while no window is on screen.
static SCREEN: Mutex<Screen> = Mutex::new(Screen {
    windows: BTreeMap::new(),
    next_id: 0,
    hidden: None,
});

struct Screen {
    /// Whether each open window is on screen.
    windows: BTreeMap<u64, bool>,
    next_id: u64,
    /// Time when the last visible window became hidden.
    hidden: Option<Instant>,
}

impl Screen {
    /// When a window becomes visible again, return how long all windows were hidden.
    fn update(&mut self) -> Option<Duration> {
        let hidden = !self.windows.is_empty() && self.windows.values().all(|visible| !visible);
        if !hidden {
            return self.hidden.take().map(|h| h.elapsed());
        }
        self.hidden.get_or_insert_with(Instant::now);
        None
    }
}

/// Track visibility until the window closes and drops this handle.
pub struct Window(u64);

impl Default for Window {
    fn default() -> Self {
        let mut screen = lock(&SCREEN);
        screen.next_id += 1;
        Window(screen.next_id)
    }
}

impl Window {
    /// Report whether this window is visible.
    pub fn set_visible(&self, visible: bool) {
        let mut screen = lock(&SCREEN);
        if screen.windows.insert(self.0, visible) != Some(visible) {
            let hidden = screen.update();
            drop(screen);
            seen_again(hidden);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let mut screen = lock(&SCREEN);
        screen.windows.remove(&self.0);
        let hidden = screen.update();
        drop(screen);
        seen_again(hidden);
    }
}

#[derive(Default)]
struct Server {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    files: BTreeMap<u64, File>,
    next_id: u64,
    /// Count changes to `files` and other events that require a new connection.
    version: u64,
    /// ID of the current or most recent connection.
    connection: u64,
    connected: bool,
}

struct File {
    path: String,
    /// The last state that the server reported.
    seen: Option<String>,
    answered: Arc<AtomicU64>,
    /// Pass `true` for a possible change or `false` for a new connection with no change.
    notify: Box<dyn Fn(bool) + Send>,
}

struct Registration {
    server: Arc<Server>,
    id: u64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Resume watching after all windows were hidden for the given duration.
fn seen_again(hidden: Option<Duration>) {
    let Some(hidden) = hidden else { return };
    let long = hidden > LONGEST_WAIT;
    for server in lock(&SERVERS).values() {
        let mut state = lock(&server.state);
        if long || !state.connected {
            // After the computer wakes from sleep, SSH can take time to detect a lost connection.
            state.version += 1;
        }
        drop(state);
        server.changed.notify_all();
    }
}

impl Registration {
    fn new(host: &str, file: File) -> Self {
        let server = lock(&SERVERS)
            .entry(host.to_owned())
            .or_insert_with(|| {
                let server = Arc::new(Server::default());
                let (thread, host) = (server.clone(), host.to_owned());
                // If the thread fails to start, the initial read still works.
                let _ = std::thread::Builder::new()
                    .name("watch".into())
                    .spawn(move || thread.run(&host));
                server
            })
            .clone();
        let id = {
            let mut state = lock(&server.state);
            state.next_id += 1;
            state.version += 1;
            let id = state.next_id;
            state.files.insert(id, file);
            id
        };
        server.changed.notify_all();
        Registration { server, id }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        {
            let mut state = lock(&self.server.state);
            state.files.remove(&self.id);
            state.version += 1;
        }
        self.server.changed.notify_all();
    }
}

impl Server {
    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(state).unwrap_or_else(|e| e.into_inner())
    }

    /// Keep the connection open while watching files. Sleep otherwise.
    fn run(self: Arc<Self>, host: &str) {
        let mut wait = Duration::from_secs(1);
        loop {
            let mut state = lock(&self.state);
            while state.files.is_empty() || lock(&SCREEN).hidden.is_some() {
                state = self.wait(state);
            }
            drop(state);
            std::thread::sleep(GATHER);

            let mut state = lock(&self.state);
            let version = state.version;
            let mut paths: Vec<String> = state.files.values().map(|f| f.path.clone()).collect();
            paths.sort();
            paths.dedup();
            if paths.is_empty() {
                continue;
            }
            state.connection += 1;
            state.connected = true;
            let connection = state.connection;
            drop(state);

            let started = Instant::now();
            let input = self.connect(host, connection, &paths);
            let mut state = lock(&self.state);
            if input.is_none() {
                state.connected = false;
            }
            while state.connected && state.version == version {
                state = self.wait(state);
            }
            // Closing the input ends the program on the server.
            drop(input);
            if state.version != version {
                wait = Duration::from_secs(1);
                continue;
            }
            if started.elapsed() > LONGEST_WAIT {
                wait = Duration::from_secs(1);
            }
            let rest = self
                .changed
                .wait_timeout_while(state, wait, |s| s.version == version);
            drop(rest.unwrap_or_else(|e| e.into_inner()));
            wait = (wait * 2).min(LONGEST_WAIT);
        }
    }

    /// Start `ssh` and a thread to read its output.
    fn connect(
        self: &Arc<Self>,
        host: &str,
        connection: u64,
        paths: &[String],
    ) -> Option<ChildStdin> {
        let mut args = vec![PROGRAM];
        args.extend(paths.iter().map(String::as_str));
        let mut child = ssh::command(host, SCRIPT, &args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        ssh::end_with_nunjari(&child);
        let input = child.stdin.take();
        let output = child.stdout.take()?;
        let server = self.clone();
        let reader = std::thread::Builder::new().name("watch".into());
        let spawned = reader.spawn(move || {
            let mut output = BufReader::new(output);
            let mut line = Vec::new();
            while output.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let text = String::from_utf8_lossy(&line);
                if let Some((state, path)) = text.trim_end_matches('\n').split_once('\t') {
                    server.report(connection, path, state);
                }
                line.clear();
            }
            let _ = child.kill();
            let _ = child.wait();
            let mut state = lock(&server.state);
            if state.connection == connection {
                state.connected = false;
                drop(state);
                server.changed.notify_all();
            }
        });
        spawned.ok()?;
        input
    }

    fn report(&self, connection: u64, path: &str, seen: &str) {
        let mut state = lock(&self.state);
        for file in state.files.values_mut().filter(|f| f.path == path) {
            // Late reports from an older connection must not lower the ID.
            let is_new = file.answered.fetch_max(connection, Ordering::AcqRel) < connection;
            // The first report counts too: the file may have changed since it was read.
            let is_changed = file.seen.as_deref() != Some(seen);
            if is_changed {
                file.seen = Some(seen.to_owned());
            }
            if is_new || is_changed {
                (file.notify)(is_changed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;
    use crate::render::tests::TempDir;

    #[test]
    fn the_screen_is_empty_only_if_every_window_is_hidden() {
        let mut screen = Screen {
            windows: BTreeMap::new(),
            next_id: 0,
            hidden: None,
        };
        let mut set = |id, visible: Option<bool>| {
            match visible {
                Some(visible) => screen.windows.insert(id, visible),
                None => screen.windows.remove(&id),
            };
            let back = screen.update().is_some();
            (screen.hidden.is_some(), back)
        };
        assert_eq!(set(1, Some(true)), (false, false));
        assert_eq!(set(2, Some(true)), (false, false));
        assert_eq!(set(1, Some(false)), (false, false), "2 is on screen");
        assert_eq!(set(2, Some(false)), (true, false));
        assert_eq!(set(2, Some(false)), (true, false));
        assert_eq!(set(1, Some(true)), (false, true));
        assert_eq!(set(1, None), (true, false), "only 2 is left");
        assert_eq!(set(2, None), (false, true));
    }

    #[test]
    fn a_new_connection_is_reported_even_without_a_change() {
        let server = Server::default();
        let (tx, rx) = channel();
        let answered = Arc::new(AtomicU64::new(0));
        let file = File {
            path: "/a".to_owned(),
            seen: None,
            answered: answered.clone(),
            notify: Box::new(move |is_changed| tx.send(is_changed).unwrap()),
        };
        lock(&server.state).files.insert(1, file);
        let report = |connection, seen| {
            server.report(connection, "/a", seen);
            rx.try_iter().collect::<Vec<_>>()
        };
        assert_eq!(report(1, "x"), [true]);
        assert_eq!(report(1, "x"), [false; 0]);
        assert_eq!(report(3, "x"), [false]);
        assert_eq!(report(1, "x"), [false; 0], "a late line");
        assert_eq!(answered.load(Ordering::Acquire), 3);
        assert_eq!(report(3, "y"), [true]);
    }

    #[test]
    fn reports_writes_and_replacements_of_the_file_only() {
        let dir = TempDir::new("watch 감시");
        let path = dir.0.join("원고.pdf");
        std::fs::write(&path, "1").unwrap();
        let (tx, rx) = channel();
        let watch =
            Watch::start(&Location::Local(path.clone()), move || tx.send(()).unwrap()).unwrap();
        let wait = Duration::from_secs(5);

        std::fs::write(dir.0.join("other.txt"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());

        std::fs::write(&path, "22").unwrap();
        rx.recv_timeout(wait)
            .expect("expected a file change notification after a write");
        std::thread::sleep(Duration::from_millis(200));
        assert!(watch.take());
        assert!(!watch.take());

        std::fs::write(dir.0.join("new.tmp"), "333").unwrap();
        std::fs::rename(dir.0.join("new.tmp"), &path).unwrap();
        rx.recv_timeout(wait)
            .expect("expected a file change notification after replacement");
        assert!(watch.take());
    }
}
