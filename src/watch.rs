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

/// Each server uses one SSH connection to monitor all watched files. When the last file of a server
/// closes, the server leaves this map and its thread ends. Lock the map before a server's state,
/// and the state before [`SCREEN`].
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
        // Hold the map until the server has the file, so that the server cannot end before that.
        let mut servers = lock(&SERVERS);
        let server = servers.entry(host.to_owned()).or_default().clone();
        let mut state = lock(&server.state);
        let is_new = state.files.is_empty();
        state.next_id += 1;
        state.version += 1;
        let id = state.next_id;
        state.files.insert(id, file);
        drop(state);
        if is_new {
            let (thread, host) = (server.clone(), host.to_owned());
            // If the thread fails to start, the initial read still works.
            let _ = std::thread::Builder::new()
                .name("watch".into())
                .spawn(move || thread.run(&host));
        }
        drop(servers);
        server.changed.notify_all();
        Registration { server, id }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut servers = lock(&SERVERS);
        let mut state = lock(&self.server.state);
        state.files.remove(&self.id);
        state.version += 1;
        if state.files.is_empty() {
            servers.retain(|_, server| !Arc::ptr_eq(server, &self.server));
        }
        drop(state);
        drop(servers);
        self.server.changed.notify_all();
    }
}

impl Server {
    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(state).unwrap_or_else(|e| e.into_inner())
    }

    /// Keep the connection open while watching files. End after the last one closes.
    fn run(self: Arc<Self>, host: &str) {
        let mut wait = Duration::from_secs(1);
        loop {
            let mut state = lock(&self.state);
            while !state.files.is_empty() && lock(&SCREEN).hidden.is_some() {
                state = self.wait(state);
            }
            if state.files.is_empty() {
                return;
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
    use std::process::Command;
    use std::sync::Weak;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;
    use crate::render::tests::TempDir;

    /// Longer than two failed connections, which can take 10 s each, and the pauses around them.
    const LIMIT: Duration = Duration::from_secs(60);

    /// [`SERVERS`] and [`SCREEN`] belong to the whole process. Run the test again in a process of
    /// its own, and return true there.
    fn is_alone(test: &str) -> bool {
        const ALONE: &str = "NUNJARI_TEST_ALONE";
        if std::env::var_os(ALONE).is_some() {
            return true;
        }
        let mut command = Command::new(std::env::current_exe().unwrap());
        let name = format!("watch::tests::{test}");
        command.args(["--exact", &name]).env(ALONE, "1");
        let done = command.output().unwrap();
        let text = String::from_utf8_lossy(&done.stdout);
        assert!(done.status.success() && text.contains("1 passed"), "{text}");
        false
    }

    /// No server starts `ssh` while this window is hidden.
    fn hidden_window() -> Window {
        let window = Window::default();
        window.set_visible(false);
        window
    }

    fn register(host: &str, path: &str) -> Registration {
        let file = File {
            path: path.to_owned(),
            seen: None,
            answered: Arc::default(),
            notify: Box::new(|_| {}),
        };
        Registration::new(host, file)
    }

    /// Whether new files on `host` would share the server of `file`.
    fn is_current(host: &str, file: &Registration) -> bool {
        let servers = lock(&SERVERS);
        servers
            .get(host)
            .is_some_and(|s| Arc::ptr_eq(s, &file.server))
    }

    /// Whether `done` becomes true.
    fn happens(done: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        while !done() {
            if start.elapsed() > LIMIT {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    /// Wait for the threads of a server to end. Each of them owns the server.
    fn ends(server: &Weak<Server>) -> bool {
        happens(|| server.strong_count() == 0)
    }

    #[test]
    fn a_server_ends_with_its_last_file() {
        if !is_alone("a_server_ends_with_its_last_file") {
            return;
        }
        let (_window, other) = (hidden_window(), hidden_window());
        let mut files = vec![
            register("a", "/1"),
            register("a", "/1"),
            register("a", "/2"),
        ];
        let server = Arc::downgrade(&files[0].server);
        drop(other);
        loop {
            // The map, the thread, and every file own the server.
            assert_eq!(server.strong_count(), 2 + files.len());
            assert!(files.iter().all(|f| is_current("a", f)));
            assert_eq!(lock(&files[0].server.state).files.len(), files.len());
            files.remove(0);
            if files.is_empty() {
                break;
            }
        }
        assert!(ends(&server), "still running");
        assert!(lock(&SERVERS).is_empty());
        assert!(ssh::STARTED.lock().unwrap().is_empty());
    }

    #[test]
    fn a_file_opened_after_the_last_one_gets_a_new_server() {
        if !is_alone("a_file_opened_after_the_last_one_gets_a_new_server") {
            return;
        }
        let _window = hidden_window();
        for _ in 0..100 {
            let file = register("a", "/1");
            let old = Arc::downgrade(&file.server);
            drop(file);
            let file = register("a", "/1");
            assert!(ends(&old), "still running");
            // The old thread left the new server alone.
            assert!(is_current("a", &file));
            assert_eq!(Arc::strong_count(&file.server), 3);
            let new = Arc::downgrade(&file.server);
            drop(file);
            assert!(ends(&new), "still running");
        }
        assert!(lock(&SERVERS).is_empty());
    }

    #[test]
    fn servers_do_not_accumulate() {
        if !is_alone("servers_do_not_accumulate") {
            return;
        }
        let _window = hidden_window();
        for _ in 0..3 {
            let files: Vec<_> = (0..10).map(|i| register(&format!("s{i}"), "/1")).collect();
            let servers: Vec<_> = files.iter().map(|f| Arc::downgrade(&f.server)).collect();
            assert_eq!(lock(&SERVERS).len(), 10);
            drop(files);
            assert!(servers.iter().all(ends), "still running");
            assert!(lock(&SERVERS).is_empty());
        }
    }

    #[test]
    fn a_file_opens_while_the_last_one_closes() {
        if !is_alone("a_file_opens_while_the_last_one_closes") {
            return;
        }
        let _window = hidden_window();
        for opens_first in [true, false].repeat(20) {
            let first = register("a", "/1");
            let server = first.server.clone();
            let owners = Arc::strong_count(&server);
            let is_map_held = || SERVERS.try_lock().is_err();
            // Neither thread can go on before this lock is released.
            let state = lock(&server.state);
            let (file, is_held) = std::thread::scope(|scope| {
                let open = || register("a", "/1");
                let close = || drop(first);
                let (opening, closing, is_held);
                if opens_first {
                    opening = scope.spawn(open);
                    // After it finds the server, it must keep the map until the server has its file.
                    is_held = happens(|| Arc::strong_count(&server) > owners) && is_map_held();
                    closing = scope.spawn(close);
                } else {
                    closing = scope.spawn(close);
                    is_held = happens(is_map_held);
                    opening = scope.spawn(open);
                }
                drop(state);
                seen_again(Some(Duration::ZERO));
                closing.join().unwrap();
                (opening.join().unwrap(), is_held)
            });
            assert!(is_held, "the map was free");
            // The server goes on with the new file, or it ends and the file gets a new one.
            assert_eq!(Arc::ptr_eq(&server, &file.server), opens_first);
            assert!(is_current("a", &file));
            let (old, new) = (Arc::downgrade(&server), Arc::downgrade(&file.server));
            drop(server);
            assert!(opens_first || ends(&old), "still running");
            // The map, the thread, and the file own the server.
            assert_eq!(new.strong_count(), 3);
            drop(file);
            assert!(ends(&new), "still running");
        }
        assert!(lock(&SERVERS).is_empty());
    }

    #[test]
    fn a_server_that_cannot_connect_ends_with_its_last_file() {
        if !is_alone("a_server_that_cannot_connect_ends_with_its_last_file") {
            return;
        }
        // Close the file before the first connection, during it, and between later ones.
        for connections in 0..3 {
            let file = register("nunjari-no-such-host.invalid", "/1");
            let server = Arc::downgrade(&file.server);
            let is_ready = || {
                let state = lock(&file.server.state);
                state.connection >= connections && (connections < 2 || !state.connected)
            };
            assert!(happens(is_ready), "no connection {connections}");
            drop(file);
            assert!(ends(&server), "still running: {connections}");
        }
        assert!(lock(&SERVERS).is_empty());
    }

    #[test]
    #[ignore = "needs a server"]
    fn server_connections_end_with_their_last_file() {
        let server = crate::server_tests::Server::alone();
        server.run("echo 1 > a; echo 1 > b");
        let (tx, rx) = channel();
        let watch = |name: &str| {
            let tx = tx.clone();
            let wake = move || tx.send(()).unwrap_or_default();
            Watch::start(&server.at(name), wake).unwrap()
        };
        let shared = |watch: &Watch| match &watch._source {
            Source::Remote(file) => Arc::downgrade(&file.server),
            Source::Local(_) => panic!("not on a server"),
        };
        let wait_for_change = |watch: &Watch| {
            while !watch.take() {
                rx.recv_timeout(LIMIT).expect("a report");
            }
        };
        let (a, b) = (watch("a"), watch("b"));
        wait_for_change(&a);
        wait_for_change(&b);
        let first = shared(&a);
        assert!(first.ptr_eq(&shared(&b)));
        drop(a);
        server.run("echo 22 > b");
        wait_for_change(&b);
        assert!(first.ptr_eq(&shared(&b)));

        drop(b);
        let b = watch("b");
        let second = shared(&b);
        assert!(!first.ptr_eq(&second));
        // The thread that reads the output of `ssh` owns the server until `ssh` ends.
        assert!(ends(&first), "still running");
        wait_for_change(&b);
        server.run("echo 333 > b");
        wait_for_change(&b);
        let find = format!("pgrep -f -- 'python3 -c .*{}'", server.folder);
        let count = || {
            let script = format!("{find} | grep -vx $$ | wc -l");
            server.run(&script).trim().parse::<usize>().unwrap()
        };
        assert!(count() > 0, "not found on the server");
        drop(b);
        assert!(ends(&second), "still running");
        assert!(happens(|| count() == 0), "still running on the server");
    }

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
