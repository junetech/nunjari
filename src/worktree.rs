//! Watch a Git worktree while its uncommitted changes are on screen. Windows notifies about local
//! folders. On a server, a script receives the notifications and sends a line when it is time to
//! read the changes again.
//!
//! Nothing runs while nothing changes.

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rune_fs_watch::{EventKind, RecursiveMode, WatchEvent, Watcher};

use crate::app::Wake;
use crate::source::Location;
use crate::ssh;

/// Read the changes when nothing has changed for this time.
pub const QUIET: Duration = Duration::from_secs(1);
/// While changes keep coming, read them at this interval.
pub const LONGEST: Duration = Duration::from_secs(5);
/// The longest pause between attempts to connect to a server.
const LONGEST_PAUSE: Duration = Duration::from_secs(60);

pub const SCRIPT: &str = concat!(include_str!("network.sh"), include_str!("worktree.sh"));
const PROGRAM: &str = include_str!("worktree.py");

/// Watches a worktree until it is dropped.
pub struct Worktree {
    seen: Arc<Seen>,
    _source: Source,
}

enum Source {
    Local(#[allow(dead_code)] Watcher),
    Remote(#[allow(dead_code)] Connection),
    Nothing,
}

struct Seen {
    state: Mutex<State>,
    wake: Wake,
}

#[derive(Default)]
struct State {
    /// When the first and the last change since [`Worktree::take`] were noticed.
    changes: Option<(Instant, Instant)>,
    /// The changes have already waited on the server.
    waited: bool,
    /// Files and folders that Git ignores, relative to the root of the worktree. An ignored folder
    /// stands for everything below it.
    ignored: HashSet<PathBuf>,
    /// There are no notifications.
    off: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Seen {
    /// Wakes the app for the first change only.
    fn change(&self, waited: bool) {
        let now = Instant::now();
        let mut state = lock(&self.state);
        let first = state.changes.map(|(first, _)| first);
        state.changes = Some((first.unwrap_or(now), now));
        state.waited |= waited;
        drop(state);
        if first.is_none() {
            (self.wake)();
        }
    }

    fn stop(&self) {
        lock(&self.state).off = true;
        (self.wake)();
    }
}

impl Worktree {
    /// Watches the files below `top` that Git does not ignore, and the state of the repository in
    /// `git_dir`. Both are on the same computer.
    pub fn start(top: &Location, git_dir: &str, ignored: HashSet<PathBuf>, wake: Wake) -> Self {
        let state = State {
            ignored,
            ..State::default()
        };
        let seen = Arc::new(Seen {
            state: Mutex::new(state),
            wake,
        });
        let source = match top {
            Location::Local(top) => match local(top, Path::new(git_dir), seen.clone()) {
                Ok(watcher) => Source::Local(watcher),
                Err(_) => {
                    seen.stop();
                    Source::Nothing
                }
            },
            Location::Remote { host, path } => {
                Source::Remote(Connection::start(host, path, git_dir, seen.clone()))
            }
        };
        Worktree {
            seen,
            _source: source,
        }
    }

    /// How long to wait before reading the changes again. `None` if nothing has changed.
    pub fn due(&self) -> Option<Duration> {
        let state = lock(&self.seen.state);
        let (first, last) = state.changes?;
        Some(if state.waited {
            Duration::ZERO
        } else {
            remaining(first, last, Instant::now())
        })
    }

    /// Forgets the changes so far, because they are about to be read.
    pub fn take(&self) {
        let mut state = lock(&self.seen.state);
        state.changes = None;
        state.waited = false;
    }

    pub fn set_ignored(&self, ignored: HashSet<PathBuf>) {
        lock(&self.seen.state).ignored = ignored;
    }

    /// The changes cannot be noticed.
    pub fn is_off(&self) -> bool {
        lock(&self.seen.state).off
    }
}

fn remaining(first: Instant, last: Instant, now: Instant) -> Duration {
    (last + QUIET)
        .min(first + LONGEST)
        .saturating_duration_since(now)
}

fn local(top: &Path, git_dir: &Path, seen: Arc<Seen>) -> rune_fs_watch::Result<Watcher> {
    let (root, repository) = (top.to_owned(), git_dir.to_owned());
    let mut watcher = Watcher::new(move |event: rune_fs_watch::Result<WatchEvent>| {
        let relevant = match event {
            // The watcher has ended.
            Err(_) => return seen.stop(),
            // Some notifications were lost.
            Ok(e) if e.need_rescan() => true,
            Ok(e) => {
                let ignored = &lock(&seen.state).ignored;
                let matters = |p: &PathBuf| matters(p, &root, &repository, ignored);
                // A folder is also modified when something inside it changes.
                let folder = |p: &PathBuf| e.kind == EventKind::Modify && p.is_dir();
                e.paths.iter().any(|p| matters(p) && !folder(p))
            }
        };
        if relevant {
            seen.change(false);
        }
    })?;
    watcher.watch(top, RecursiveMode::Recursive)?;
    // The Git directory of a linked worktree is elsewhere.
    if !git_dir.starts_with(top) {
        watcher.watch(git_dir, RecursiveMode::Recursive)?;
    }
    Ok(watcher)
}

/// Whether a change at `path` may change the output of Git.
fn matters(path: &Path, top: &Path, git_dir: &Path, ignored: &HashSet<PathBuf>) -> bool {
    // Staging replaces the index. Commits and other branches add a line to the log of HEAD.
    let state = || {
        path.file_name()
            .is_some_and(|n| n == "index" || n == "HEAD")
    };
    if path.starts_with(git_dir) {
        return state();
    }
    let Ok(below) = path.strip_prefix(top) else {
        return true;
    };
    if below.components().any(|c| c.as_os_str() == ".git") {
        return state();
    }
    !below.ancestors().any(|p| ignored.contains(p))
}

/// An SSH connection that is made again when it is lost.
struct Connection {
    link: Arc<(Mutex<Link>, Condvar)>,
}

#[derive(Default)]
struct Link {
    stopped: bool,
    /// Closing the input ends the program on the server.
    input: Option<ChildStdin>,
}

impl Connection {
    fn start(host: &str, top: &str, git_dir: &str, seen: Arc<Seen>) -> Self {
        let link = Arc::<(Mutex<Link>, Condvar)>::default();
        let (shared, host) = (link.clone(), host.to_owned());
        let seconds = [QUIET, LONGEST].map(|d| d.as_secs_f32().to_string());
        let [quiet, longest] = seconds;
        let args = [
            PROGRAM.to_owned(),
            top.into(),
            git_dir.into(),
            quiet,
            longest,
        ];
        let failed = seen.clone();
        let thread = std::thread::Builder::new().name("worktree".into());
        if thread
            .spawn(move || keep_connected(&host, &args, &shared, &seen))
            .is_err()
        {
            failed.stop();
        }
        Connection { link }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let mut link = lock(&self.link.0);
        link.stopped = true;
        link.input = None;
        drop(link);
        self.link.1.notify_all();
    }
}

fn keep_connected(host: &str, args: &[String], link: &(Mutex<Link>, Condvar), seen: &Seen) {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut pause = Duration::from_secs(1);
    loop {
        let started = Instant::now();
        let child = {
            let mut link = lock(&link.0);
            if link.stopped {
                return;
            }
            let child = ssh::command(host, SCRIPT, &args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            child.ok().map(|mut child| {
                ssh::end_with_natjang(&child);
                link.input = child.stdin.take();
                child
            })
        };
        if let Some(mut child) = child {
            let off = child.stdout.take().is_some_and(|o| listen(o, seen));
            let _ = child.kill();
            let _ = child.wait();
            if off {
                return seen.stop();
            }
        }
        if started.elapsed() > LONGEST_PAUSE {
            pause = Duration::from_secs(1);
        }
        let mut state = lock(&link.0);
        state.input = None;
        let rest = link.1.wait_timeout_while(state, pause, |l| !l.stopped);
        drop(rest.unwrap_or_else(|e| e.into_inner()));
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

/// Reads until the connection ends. Returns whether the server cannot notify about changes.
fn listen(output: ChildStdout, seen: &Seen) -> bool {
    for line in BufReader::new(output).lines().map_while(Result::ok) {
        match line.as_str() {
            "changed" => seen.change(true),
            "off" => return true,
            // A login message.
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::sync::mpsc::{Receiver, channel};

    use super::*;
    use crate::render::tests::TempDir;

    #[test]
    fn waits_until_the_changes_pause_but_not_for_long() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let left = |last, now| remaining(start, at(last), at(now)).as_millis();
        assert_eq!(left(0, 0), 1000);
        assert_eq!(left(700, 900), 800);
        assert_eq!(left(700, 1800), 0);
        // The changes do not pause.
        assert_eq!(left(4900, 4900), 100);
        assert_eq!(left(5200, 5200), 0);
    }

    #[test]
    fn notices_what_git_would_show() {
        let (top, git_dir) = (Path::new(r"C:\a"), Path::new(r"C:\a\.git"));
        // As Git writes the paths.
        let ignored = ["target/", "절 1/원고.log"].map(PathBuf::from).into();
        let matters = |path: &str| matters(&top.join(path), top, git_dir, &ignored);
        for path in ["b.txt", "절 1/원고.tex", ".gitignore", "target.txt"] {
            assert!(matters(path), "{path}");
        }
        for path in ["target", "target/debug/a.exe", "절 1/원고.log"] {
            assert!(!matters(path), "{path}");
        }
        for path in [".git/index", ".git/HEAD", ".git/logs/HEAD"] {
            assert!(matters(path), "{path}");
        }
        for path in [".git", ".git/index.lock", ".git/objects/ab/cd", "b/.git"] {
            assert!(!matters(path), "{path}");
        }
        assert!(matters("b/.git/index"));
        // A linked worktree.
        let git_dir = Path::new(r"C:\c\.git\worktrees\a");
        let outside = |name: &str| super::matters(&git_dir.join(name), top, git_dir, &ignored);
        assert!(outside("index") && outside(r"logs\HEAD"));
        assert!(!outside("ORIG_HEAD"));
    }

    fn git(dir: &TempDir, args: &[&str]) {
        let done = Command::new("git")
            .arg("-C")
            .arg(&dir.0)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output();
        assert!(done.unwrap().status.success(), "{args:?}");
    }

    /// Whether a wake-up comes soon. Forgets the changes.
    fn noticed(tree: &Worktree, rx: &Receiver<()>) -> bool {
        let woken = rx.recv_timeout(Duration::from_millis(500)).is_ok();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(tree.due().is_some(), woken);
        tree.take();
        woken
    }

    #[test]
    fn notices_edits_staging_and_commits_in_a_worktree() {
        let dir = TempDir::new("worktree 감시");
        git(&dir, &["init", "-q"]);
        std::fs::create_dir_all(dir.0.join("절 1")).unwrap();
        std::fs::create_dir_all(dir.0.join("target/debug")).unwrap();
        let (tx, rx) = channel();
        let wake: Wake = Arc::new(move || tx.send(()).unwrap_or_default());
        let git_dir = dir.0.join(".git");
        let ignored = HashSet::from([PathBuf::from("target/")]);
        let top = Location::Local(dir.0.clone());
        let tree = Worktree::start(&top, git_dir.to_str().unwrap(), ignored, wake);
        assert!(!tree.is_off() && !noticed(&tree, &rx));

        std::fs::write(dir.0.join("절 1/본문.tex"), "가").unwrap();
        assert!(noticed(&tree, &rx));
        std::fs::write(dir.0.join("target/debug/a.o"), "x").unwrap();
        assert!(!noticed(&tree, &rx));
        git(&dir, &["add", "절 1"]);
        assert!(noticed(&tree, &rx));
        git(&dir, &["commit", "-qm", "a"]);
        assert!(noticed(&tree, &rx));
        // Reading the changes does not look like a change.
        git(&dir, &["--no-optional-locks", "status"]);
        git(&dir, &["--no-optional-locks", "diff", "HEAD"]);
        assert!(!noticed(&tree, &rx));
        std::fs::rename(dir.0.join("절 1"), dir.0.join("절 2")).unwrap();
        assert!(noticed(&tree, &rx));
    }

    #[test]
    fn says_so_when_a_folder_cannot_be_watched() {
        let wake: Wake = Arc::new(|| {});
        let nowhere = Location::Local(r"C:\natjang-no-such-folder".into());
        let git_dir = r"C:\natjang-no-such-folder\.git";
        assert!(Worktree::start(&nowhere, git_dir, HashSet::new(), wake).is_off());
    }
}
