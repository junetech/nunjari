//! Show uncommitted changes in a Git worktree. Run Git on short-lived threads when the tab opens,
//! the window regains focus, or the user requests an update.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::{El, Key, KeyEvent, Tx, col, row, text};
use rune_kit::diff::{
    DiffLabel, DiffLine, DiffMode, DiffRowKind, DiffState, DiffView, FileDiff, FileStatus,
    LineKind, LineRef, Side, parse, parse_folded,
};
use rune_kit::headless::diff::word_diff_ranges;
use rune_kit::{Kit, SegmentedControl};

use crate::app::{App, SIZE, Wake, bar, button, sizes};
use crate::look::{scroll_style, sized};
use crate::source::Location;
use crate::ssh::{self, CREATE_NO_WINDOW};

/// Use a single column when the diff view is narrower than this width.
const SPLIT_WIDTH: f32 = 700.0;
/// The size that `DiffView` gives to code, in points of the screen.
pub const FONT: f32 = 13.0;
/// Unchanged lines around a change, as Git shows.
const CONTEXT: u32 = 3;
/// Offset below the top of the view for the first line after a collapsed section. Keep the expand
/// control visible above that line.
const GAP: f32 = 24.0;
/// Vertical offset for the target line. Leave room for the file header.
const LANDING: f32 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scope {
    All,
    Staged,
    Unstaged,
}

const SCOPES: [Scope; 3] = [Scope::All, Scope::Staged, Scope::Unstaged];

/// A changed file that has no diff to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Other {
    Untracked,
    /// Git writes a conflict in another form, or not at all.
    Conflict,
}

#[derive(Debug)]
struct Report {
    /// Root of the Git worktree. File paths are relative to this directory.
    top: Location,
    files: Vec<FileDiff>,
    others: Vec<(Other, String)>,
}

enum Message {
    /// Request ID and the result of the Git query.
    Report(u64, Result<Report, String>),
    /// The file list revision, file index, and optional contents of the file after the change.
    Text(u64, usize, Option<String>),
}

/// A row of the file list.
pub enum Item<'a> {
    File(&'a FileDiff),
    Other(Other, &'a str),
}

/// What is at the top of the window.
struct Place {
    path: String,
    /// A line, and how far below the top it is.
    line: Option<(LineRef, f32)>,
}

pub struct Changes {
    root: Location,
    scope: Scope,
    /// Whether the user selected a side-by-side diff.
    split: bool,
    /// Whether the view is wide enough for two columns.
    wide: bool,
    top: Location,
    state: DiffState,
    others: Vec<(Other, String)>,
    /// Why there is nothing to show, or why it may be out of date.
    message: Option<String>,
    loaded: bool,
    /// The change that the user went to last.
    stepped: Option<DiffLine>,
    /// ID of the most recent request.
    request: u64,
    /// ID of the most recent response.
    #[cfg(test)]
    answered: u64,
    /// Counts the changes of the file list.
    revision: u64,
    wake: Wake,
    tx: Sender<Message>,
    rx: Receiver<Message>,
}

impl Changes {
    pub fn open(root: Location, wake: Wake, wrap: bool) -> Self {
        let (tx, rx) = channel();
        let mut state = DiffState::new(Vec::new());
        state.set_wrap(wrap);
        Changes {
            top: root.clone(),
            root,
            scope: Scope::All,
            split: false,
            wide: false,
            state,
            others: Vec::new(),
            message: Some("변경 내용을 읽는 중입니다.".to_owned()),
            loaded: false,
            stepped: None,
            request: 0,
            #[cfg(test)]
            answered: 0,
            revision: 0,
            wake,
            tx,
            rx,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.state.files().len() + self.others.len()
    }

    pub fn item(&self, i: usize) -> Option<Item<'_>> {
        let files = self.state.files();
        match files.get(i) {
            Some(f) => Some(Item::File(f)),
            None => self
                .others
                .get(i - files.len())
                .map(|(o, p)| Item::Other(*o, p)),
        }
    }

    pub fn full_path(&self, path: &str) -> Location {
        self.top.join(path)
    }

    pub fn state(&self) -> &DiffState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut DiffState {
        &mut self.state
    }

    /// Runs `job` on its own thread and sends what it returns.
    fn spawn(&mut self, job: impl FnOnce() -> Message + Send + 'static) {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new()
            .name("diff".into())
            .spawn(move || {
                if tx.send(job()).is_ok() {
                    wake();
                }
            });
        if let Err(e) = spawned {
            self.message = Some(format!(
                "변경 내용을 불러오는 작업을 시작하지 못했습니다: {e}"
            ));
        }
    }

    /// Refresh the diff. Keep the current content visible until Git responds.
    pub fn refresh(&mut self) {
        self.request += 1;
        let (n, root, scope) = (self.request, self.root.clone(), self.scope);
        self.spawn(move || Message::Report(n, read(&root, scope)));
    }

    /// Reads the whole file, to show the unchanged lines between two changes.
    fn fetch(&mut self, file: usize) {
        let Some(shown) = self.state.files().get(file).cloned() else {
            return;
        };
        let (n, root, scope) = (self.revision, self.root.clone(), self.scope);
        self.spawn(move || Message::Text(n, file, whole_text(&root, scope, &shown)));
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::Report(n, report) if n == self.request => {
                    #[cfg(test)]
                    {
                        self.answered = n;
                    }
                    changed |= self.take(report, tx);
                }
                Message::Text(n, file, text) if n == self.revision => {
                    changed = true;
                    match text {
                        Some(text) => {
                            self.state.attach_file_text(file, text);
                        }
                        None => {
                            // Refresh the diff if Git cannot supply matching file contents.
                            self.state.fail_file_text(file);
                            self.refresh();
                        }
                    }
                }
                // Ignore stale responses.
                Message::Report(..) | Message::Text(..) => {}
            }
        }
        changed
    }

    fn take(&mut self, report: Result<Report, String>, tx: &mut Tx) -> bool {
        let report = match report {
            Ok(r) => r,
            Err(e) => {
                let e = Some(e);
                let changed = self.message != e;
                self.message = e;
                return changed;
            }
        };
        let same = self.loaded
            && self.message.is_none()
            && self.top == report.top
            && self.others == report.others
            && self.state.files() == report.files;
        if same {
            return false;
        }
        let place = self.place();
        let collapsed: Vec<String> = (0..self.state.files().len())
            .filter(|&i| self.state.collapsed(i))
            .map(|i| self.state.files()[i].path().to_owned())
            .collect();
        self.top = report.top;
        self.others = report.others;
        self.message = None;
        self.loaded = true;
        self.revision += 1;
        if self.state.files() != report.files {
            self.state.set_files(report.files);
            self.stepped = None;
            for path in collapsed {
                if let Some(i) = self.state.file_index(&path) {
                    self.state.set_collapsed(i, true);
                }
            }
            self.go(place, tx);
        }
        true
    }

    fn place(&self) -> Option<Place> {
        let row = self.state.row_meta(self.state.visible_rows().start)?;
        // At the very top of a file its header is on screen.
        let line = match row.kind {
            DiffRowKind::FileHeader | DiffRowKind::FileNote => None,
            // The change after it is the nearest line.
            DiffRowKind::Gap(gap) => self.state.files()[row.file].hunks.get(gap).map(|h| {
                let at = if h.new_count > 0 {
                    LineRef::new(Side::New, h.new_start)
                } else {
                    LineRef::new(Side::Old, h.old_start)
                };
                (at, GAP)
            }),
            DiffRowKind::Line => (row.new_line.map(|n| LineRef::new(Side::New, n)))
                .or(row.old_line.map(|n| LineRef::new(Side::Old, n)))
                .map(|at| (at, 0.0)),
        };
        Some(Place {
            path: self.state.files()[row.file].path().to_owned(),
            line,
        })
    }

    #[cfg(test)]
    pub fn top_line(&self) -> Option<(String, u32)> {
        self.place()
            .map(|p| (p.path, p.line.map_or(0, |(l, _)| l.line)))
    }

    /// Line number and row key of the most recently selected change.
    #[cfg(test)]
    pub fn stepped(&mut self) -> Option<(u32, String)> {
        let line = self.stepped?;
        self.state.set_cursor(Some(line));
        let key = self.state.cursor_key();
        self.state.set_cursor(None);
        Some((line.at.line, key?))
    }

    /// Git has not answered the last request yet.
    #[cfg(test)]
    pub fn waiting(&self) -> bool {
        self.answered != self.request
    }

    fn go(&mut self, place: Option<Place>, tx: &mut Tx) {
        let Some(place) = place else { return };
        let Some(file) = self.state.file_index(&place.path) else {
            return;
        };
        let landed = place.line.is_some_and(|(at, y)| {
            // The line may be gone.
            self.land(DiffLine { file, at }, y, tx)
        });
        if !landed {
            self.state.scroll_to_file(file, tx);
        }
    }

    /// Puts a line `y` points below the top. Returns whether the line is there.
    fn land(&mut self, line: DiffLine, y: f32, tx: &mut Tx) -> bool {
        // The cursor is only used to learn the name of the row.
        let cursor = self.state.cursor();
        self.state.set_cursor(Some(line));
        let key = self.state.cursor_key();
        self.state.set_cursor(cursor);
        key.map(|key| tx.scroll_key_to(key, y)).is_some()
    }

    /// Scrolls to the first changed line of the next or the previous hunk.
    fn step(&mut self, forward: bool, tx: &mut Tx) {
        let state = &self.state;
        let starts: Vec<DiffLine> = (state.files().iter().enumerate())
            .filter(|(i, _)| !state.collapsed(*i))
            .flat_map(|(file, f)| f.hunks.iter().map(move |h| (file, h)))
            .filter_map(|(file, h)| {
                let line = h.lines.iter().find(|l| l.kind != LineKind::Context)?;
                let at = match line.new {
                    Some(n) => LineRef::new(Side::New, n),
                    None => LineRef::new(Side::Old, line.old?),
                };
                Some(DiffLine { file, at })
            })
            .collect();
        let shows = |row: usize, l: &DiffLine| {
            state.row_meta(row).is_some_and(|r| {
                let line = match l.at.side {
                    Side::Old => r.old_line,
                    Side::New => r.new_line,
                };
                r.file == l.file && line == Some(l.at.line)
            })
        };
        let rows = state.visible_rows();
        // Use the most recently selected change as the navigation anchor while it is visible. The
        // last change may be too close to the end to scroll to the top.
        let last = self.stepped.filter(|l| rows.clone().any(|r| shows(r, l)));
        let last = last.and_then(|l| starts.iter().position(|s| *s == l));
        let next = match last {
            Some(i) if forward => i + 1,
            Some(i) => i.wrapping_sub(1),
            None => {
                let mut below = rows.start..state.row_count();
                let after = below.find_map(|r| starts.iter().position(|l| shows(r, l)));
                let after = after.unwrap_or(starts.len());
                if forward {
                    after
                } else {
                    after.wrapping_sub(1)
                }
            }
        };
        let Some(&line) = starts.get(next) else {
            return;
        };
        self.stepped = Some(line);
        self.land(line, LANDING, tx);
    }

    pub fn show(&mut self, tx: &mut Tx) {
        self.resized(tx);
        self.refresh();
    }

    /// Restore the scroll position after a refresh or font size change.
    pub fn resized(&mut self, tx: &mut Tx) {
        let place = self.place();
        self.go(place, tx);
    }

    /// Enable or disable line wrapping in the diff view.
    pub fn set_wrap(&mut self, wrap: bool) {
        self.state.set_wrap(wrap);
    }

    pub fn go_to_file(&mut self, file: usize, tx: &mut Tx) {
        self.state.set_collapsed(file, false);
        self.state.scroll_to_file(file, tx);
    }

    fn arrange(&mut self) {
        let mode = if self.split && self.wide {
            DiffMode::Split
        } else {
            DiffMode::Unified
        };
        if self.state.mode() != mode {
            self.state.set_mode(mode);
        }
    }

    pub fn on_key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        // These shortcuts also work when a Korean input method is active.
        match key.key {
            Key::Function(7) => self.step(!key.mods.shift, tx),
            Key::Function(8) => {
                self.state.next_file(!key.mods.shift, tx);
            }
            _ => return self.state.key(key, tx),
        }
        true
    }

    pub fn view(&self, id: u64, s: &App, k: &Kit) -> El {
        let root = col()
            .key("changes")
            .w_full()
            .h_full()
            .fill(k.c.bg_base)
            .on_layout(|s: &mut App, [_, _, width, _]| {
                if let Some(c) = s.changes_mut() {
                    c.wide = width >= SPLIT_WIDTH;
                    c.arrange();
                }
            })
            .child(self.bar(k, id, s.settings().code.now));
        if self.state.files().is_empty() {
            let message = match &self.message {
                Some(m) => m,
                None if self.others.is_empty() => "선택한 범위에 변경 내용이 없습니다.",
                None => "선택한 범위에서 비교할 내용이 없습니다. 왼쪽 목록에서 파일을 선택하세요.",
            };
            return root.child(
                col()
                    .w_full()
                    .grow(1.0)
                    .center()
                    .child(text(message.to_owned()).color(k.c.text_muted)),
            );
        }
        let print = sized(k, FONT, s.settings().code.now);
        let diff = DiffView::new(App::diff, App::diff_mut)
            .scroll_bar_styled(scroll_style(k))
            .labels(label)
            .on_fetch_text(|s: &mut App, file, _| {
                if let Some(c) = s.changes_mut() {
                    c.fetch(file);
                }
            })
            .build(s, &print);
        root.child(col().w_full().grow(1.0).min_h(0.0).child(diff))
    }

    fn bar(&self, k: &Kit, id: u64, size: f32) -> El {
        let scope = SCOPES.iter().position(|&s| s == self.scope);
        let scopes = SegmentedControl::new(&["전체", "스테이징함", "스테이징 안 함"], scope)
            .label("비교 범위")
            .fit()
            .on_pick(|s: &mut App, i, _: &mut Tx| {
                if let Some(c) = s.changes_mut() {
                    c.scope = SCOPES[i];
                    c.refresh();
                }
            });
        let modes = SegmentedControl::new(&["합쳐 보기", "나눠 보기"], Some(self.split as usize))
            .label("보기 방식")
            .fit()
            .on_pick(|s: &mut App, i, tx: &mut Tx| {
                if let Some(c) = s.changes_mut() {
                    let place = c.place();
                    c.split = i == 1;
                    c.arrange();
                    c.go(place, tx);
                }
            });
        let step = |label, help, forward| {
            button(k, help, label).on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(c) = s.changes_mut() {
                    c.step(forward, tx);
                }
            })
        };
        let items = row()
            .child(scopes.build(k))
            .child(modes.build(k))
            .child(step("이전", "이전 변경", false))
            .child(step("다음", "다음 변경", true));
        let items = match &self.message {
            Some(m) if self.loaded => {
                let m = format!("{m} 이전 내용을 표시합니다.");
                items.child(text(m).nowrap().color(k.c.text_muted))
            }
            _ => items,
        };
        bar(
            k,
            Vec::new(),
            items,
            sizes(k, id, SIZE, format!("{size} pt")),
        )
    }
}

fn label(label: DiffLabel<'_>) -> Option<String> {
    Some(match label {
        DiffLabel::List => "변경 내용".into(),
        DiffLabel::NoNewlineAtEndOfFile => "파일 끝에 줄바꿈 없음".into(),
        DiffLabel::UnchangedLines(n) => format!("변경되지 않은 {n}줄"),
        DiffLabel::ShowHiddenLines(n) | DiffLabel::ShowAllLines(n) => format!("{n}줄 모두 펼치기"),
        DiffLabel::ShowMoreLinesAbove(n) => format!("위로 {n}줄 펼치기"),
        DiffLabel::ShowMoreLinesBelow(n) => format!("아래로 {n}줄 펼치기"),
        DiffLabel::ExpandFile => "파일 펼치기".into(),
        DiffLabel::CollapseFile => "파일 접기".into(),
        DiffLabel::FileStatus(status) => status_name(status).into(),
        DiffLabel::BinaryFile => "바이너리 파일의 내용은 표시하지 않습니다.".into(),
        DiffLabel::MovedWithoutChanges => "내용은 그대로이고 경로만 바뀌었습니다.".into(),
        DiffLabel::ModeChanged => "파일 모드가 변경됐습니다.".into(),
        DiffLabel::EmptyFile => "빈 파일".into(),
        DiffLabel::NoChanges => "변경 내용 없음".into(),
        _ => return None,
    })
}

pub fn status_name(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Modified => "수정",
        FileStatus::Added => "추가",
        FileStatus::Deleted => "삭제",
        FileStatus::Renamed => "이름 변경",
        FileStatus::Copied => "복사",
    }
}

type Output = Result<Vec<u8>, String>;

/// Run Git once per argument list. Reuse a single SSH connection for all commands in this batch.
fn git(at: &Location, calls: &[Vec<&str>]) -> Vec<Output> {
    let mut options = vec!["--no-pager", "--no-optional-locks"];
    options.extend(["-c", "core.quotePath=false"]);
    // The setting could start another program.
    options.extend(["-c", "core.fsmonitor=false", "-C"]);
    match at {
        Location::Local(root) => {
            let run = |args: &Vec<&str>| {
                let output = Command::new("git")
                    .args(&options)
                    .arg(root)
                    .args(args)
                    .stdin(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .output()
                    .map_err(|e| format!("Git을 실행할 수 없습니다: {e}"))?;
                if output.status.success() {
                    return Ok(output.stdout);
                }
                let error = String::from_utf8_lossy(&output.stderr);
                Err(git_error(error.lines().next().unwrap_or_default()))
            };
            calls.iter().map(run).collect()
        }
        Location::Remote { host, path } => {
            // Append an x to each successful command's output before Base64 encoding. Send each
            // encoded result on a separate line.
            options.push(path);
            let mut script = String::new();
            for args in calls {
                let words = options.iter().chain(args);
                let words: Vec<String> = words.map(|w| ssh::quote(w)).collect();
                let git = words.join(" ");
                script += &format!("(git {git} && printf x) | base64 -w0; echo\n");
            }
            let done = match ssh::run(host, &script, &[]) {
                Ok(done) => done,
                Err(e) => return calls.iter().map(|_| Err(e.clone())).collect(),
            };
            let mut lines = done.output.split(|&b| b == b'\n');
            let read = |_| {
                let output = lines.next().and_then(decode_base64);
                output
                    .and_then(|mut o| (o.pop() == Some(b'x')).then_some(o))
                    .ok_or_else(|| git_error(&done.error))
            };
            calls.iter().map(read).collect()
        }
    }
}

fn git_error(line: &str) -> String {
    crate::command_error("Git 명령이 실패했습니다", line)
}

fn decode_base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for &b in text.iter().filter(|&&b| b != b'=') {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

fn diff_args<'a>(scope: Scope, more: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv"];
    // The user's settings could change these, and the parser expects them.
    args.extend(["--src-prefix=a/", "--dst-prefix=b/", "--submodule=short"]);
    match scope {
        Scope::All => args.push("HEAD"),
        Scope::Staged => args.push("--cached"),
        Scope::Unstaged => {}
    }
    args.extend(more);
    args
}

fn diff(at: &Location, scope: Scope, more: &[&str]) -> Result<String, String> {
    let output = git(at, &[diff_args(scope, more)]).remove(0)?;
    Ok(String::from_utf8_lossy(&output).into_owned())
}

#[derive(Debug, Default, PartialEq)]
struct Status {
    /// There is no commit yet.
    initial: bool,
    others: Vec<(Other, String)>,
}

/// Reads `git status --porcelain=v2 --branch -z`.
fn status(output: &str) -> Status {
    let mut status = Status::default();
    let mut entries = output.split('\0');
    while let Some(entry) = entries.next() {
        if entry == "# branch.oid (initial)" {
            status.initial = true;
        } else if let Some(path) = entry.strip_prefix("? ") {
            status.others.push((Other::Untracked, path.to_owned()));
        } else if entry.starts_with("u ") {
            // XY, sub, four modes and three hashes come before the path.
            if let Some(path) = entry.splitn(11, ' ').nth(10) {
                status.others.push((Other::Conflict, path.to_owned()));
            }
        } else if entry.starts_with("2 ") {
            // The path before the renaming.
            entries.next();
        }
    }
    status
}

fn read(at: &Location, scope: Scope) -> Result<Report, String> {
    let status_args = [
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--untracked-files=all",
    ];
    let calls = [
        vec!["rev-parse", "--show-toplevel"],
        status_args.to_vec(),
        diff_args(scope, &[]),
    ];
    let [top, listed, patch] = git(at, &calls).try_into().expect("an output for each call");
    let text = |o: Output| o.map(|o| String::from_utf8_lossy(&o).into_owned());
    let top = text(top)?;
    let top = top.trim_end_matches(['\r', '\n']);
    let top = match at {
        // Windows separators, so that equal paths compare equal.
        Location::Local(_) => Location::Local(top.replace('/', "\\").into()),
        Location::Remote { host, .. } => Location::Remote {
            host: host.clone(),
            path: top.to_owned(),
        },
    };
    let status = status(&text(listed)?);
    let patch = if scope == Scope::All && status.initial {
        // There is no commit to compare with.
        diff(at, Scope::Staged, &[])?
    } else {
        text(patch)?
    };
    let mut files = parse(&patch);
    mark_words(&mut files);
    let mut others = status.others;
    others.retain(|(other, path)| match other {
        Other::Untracked => scope != Scope::Staged,
        Other::Conflict => !files.iter().any(|f| f.path() == path),
    });
    Ok(Report { top, files, others })
}

/// Reconstruct the new file from a full diff. Return `None` if the changed lines differ from
/// the displayed diff or reconstruction fails.
fn whole_text(at: &Location, scope: Scope, shown: &FileDiff) -> Option<String> {
    let paths: Vec<String> = [&shown.old_path, &shown.new_path]
        .into_iter()
        .flatten()
        .map(|p| format!(":(top,literal){p}"))
        .collect();
    let mut args = vec!["-U1000000", "--"];
    args.extend(paths.iter().map(String::as_str));
    let patch = match diff(at, scope, &args) {
        // Perhaps there is no commit yet.
        Err(_) if scope == Scope::All => diff(at, Scope::Staged, &args).ok()?,
        patch => patch.ok()?,
    };
    let file = parse_folded(&patch, CONTEXT).into_iter().next()?;
    if !changed_lines(&file).eq(changed_lines(shown)) {
        return None;
    }
    file.text(Side::New).map(str::to_owned)
}

/// Mark changed words individually. The parser can merge separate changes into one range or skip
/// highlighting on long lines.
fn mark_words(files: &mut [FileDiff]) {
    for hunk in files.iter_mut().flat_map(|f| &mut f.hunks) {
        for i in 0..hunk.lines.len() {
            let old = &hunk.lines[i];
            let Some(j) = old.pair.filter(|_| old.kind == LineKind::Removed) else {
                continue;
            };
            let (a, b) = word_diff_ranges(&old.text, &hunk.lines[j].text);
            hunk.lines[i].changes = a;
            hunk.lines[j].changes = b;
        }
    }
}

fn changed_lines(file: &FileDiff) -> impl Iterator<Item = (Option<u32>, Option<u32>, &str)> {
    file.hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter(|l| l.kind != LineKind::Context)
        .map(|l| (l.old, l.new, l.text.as_str()))
}

#[cfg(test)]
pub mod tests {
    use std::path::Path;

    use super::*;
    use crate::render::tests::TempDir;

    fn run(root: &Path, args: &[&str]) {
        let settings = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(settings)
            .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        // A merge with a conflict fails.
        assert!(output.status.success() || args[0] == "merge", "{output:?}");
    }

    fn at(path: &Path) -> Location {
        Location::Local(path.to_owned())
    }

    fn lines(changed: usize) -> String {
        (1..=100)
            .map(|i| match i == changed {
                true => format!("바뀐 줄 {i}\n"),
                false => format!("줄 {i}\n"),
            })
            .collect()
    }

    fn sample(name: &str) -> TempDir {
        let dir = TempDir::new(name);
        let write = |name: &str, body: &str| std::fs::write(dir.0.join(name), body).unwrap();
        run(&dir.0, &["init", "-q", "-b", "main"]);
        run(&dir.0, &["config", "core.autocrlf", "false"]);
        // Settings of a user that would change the output.
        run(&dir.0, &["config", "diff.mnemonicPrefix", "true"]);
        std::fs::create_dir(dir.0.join("절")).unwrap();
        write("절/서론 1.tex", &lines(0));
        write("삭제.txt", "a\n");
        write("옛 이름.md", &lines(0));
        write("그림.bin", "\0a");
        write("충돌.txt", "가\n");
        run(&dir.0, &["add", "-A"]);
        run(&dir.0, &["commit", "-qm", "a"]);
        run(&dir.0, &["switch", "-qc", "b"]);
        write("충돌.txt", "나\n");
        run(&dir.0, &["commit", "-qam", "b"]);
        run(&dir.0, &["switch", "-q", "main"]);
        write("충돌.txt", "다\n");
        run(&dir.0, &["commit", "-qam", "c"]);
        run(&dir.0, &["merge", "b"]);
        write("절/서론 1.tex", &lines(50));
        std::fs::remove_file(dir.0.join("삭제.txt")).unwrap();
        run(&dir.0, &["mv", "옛 이름.md", "새 이름.md"]);
        write("그림.bin", "\0b");
        write("절/새 파일.py", "print(1)\n");
        run(&dir.0, &["add", "절/새 파일.py"]);
        write("추적 안 함.txt", "새\n");
        dir
    }

    fn files(report: &Report) -> Vec<(&str, FileStatus, usize, usize)> {
        let file = |f: &'_ FileDiff| (f.status, f.additions(), f.deletions());
        let all = report.files.iter().map(|f| (f.path(), file(f)));
        all.map(|(p, (s, a, d))| (p, s, a, d)).collect()
    }

    #[test]
    fn reads_every_kind_of_change_and_leaves_the_index_alone() {
        let dir = sample("변경 1");
        let index = || std::fs::read(dir.0.join(".git/index")).unwrap();
        let before = index();
        // From a folder below the top: paths still count from the top.
        let all = read(&at(&dir.0.join("절")), Scope::All).unwrap();
        assert_eq!(
            files(&all),
            [
                ("그림.bin", FileStatus::Modified, 0, 0),
                ("삭제.txt", FileStatus::Deleted, 0, 1),
                ("새 이름.md", FileStatus::Renamed, 0, 0),
                ("절/새 파일.py", FileStatus::Added, 1, 0),
                ("절/서론 1.tex", FileStatus::Modified, 1, 1),
                ("충돌.txt", FileStatus::Modified, 4, 0),
            ]
        );
        assert!(all.files[0].binary);
        let untracked = (Other::Untracked, "추적 안 함.txt".to_owned());
        let conflict = (Other::Conflict, "충돌.txt".to_owned());
        assert_eq!(all.others, std::slice::from_ref(&untracked));

        // Check that the displayed diff reproduces the Git output except for the hashes.
        let shown: String = all.files.iter().map(FileDiff::patch).collect();
        let written = diff(&at(&dir.0), Scope::All, &[]).unwrap();
        let written = written.lines().filter(|l| !l.starts_with("index "));
        // Git ends a path that has a space with a tab.
        let written = written.map(|l| l.trim_end_matches('\t'));
        assert!(shown.lines().eq(written), "{shown}");

        let staged = read(&at(&dir.0), Scope::Staged).unwrap();
        assert_eq!(
            files(&staged),
            [
                ("새 이름.md", FileStatus::Renamed, 0, 0),
                ("절/새 파일.py", FileStatus::Added, 1, 0),
            ]
        );
        assert_eq!(staged.others, std::slice::from_ref(&conflict));

        let unstaged = read(&at(&dir.0), Scope::Unstaged).unwrap();
        assert_eq!(
            files(&unstaged),
            [
                ("그림.bin", FileStatus::Modified, 0, 0),
                ("삭제.txt", FileStatus::Deleted, 0, 1),
                ("절/서론 1.tex", FileStatus::Modified, 1, 1),
            ]
        );
        assert_eq!(unstaged.others, [conflict, untracked]);
        assert_eq!(index(), before);
    }

    /// The files with a diff, the others, and the whole new text of the last file.
    pub fn summary(at: &Location) -> (Vec<String>, Vec<String>, Option<String>) {
        let report = read(at, Scope::All).unwrap();
        let file = |f: &FileDiff| format!("{} +{} -{}", f.path(), f.additions(), f.deletions());
        let files = report.files.iter().map(file).collect();
        let others = report.others.into_iter().map(|(_, p)| p).collect();
        let text = whole_text(at, Scope::All, report.files.last().unwrap());
        (files, others, text)
    }

    #[test]
    fn reads_base64() {
        assert_eq!(
            decode_base64("7JWIeA==".as_bytes()).unwrap(),
            "안x".as_bytes()
        );
        assert_eq!(decode_base64(b"a b"), None);
    }

    #[test]
    fn marks_each_changed_word() {
        let long = crate::app::tests::prose(300);
        let patch = format!(
            "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n\
             -하나 둘 셋 넷 다섯\n-{long}끝 {long}\n+하나 2 셋 넷 5\n+{long}마지막 {long}\n"
        );
        let mut files = parse(&patch);
        mark_words(&mut files);
        let marked = |i: usize| -> Vec<&str> {
            let line = &files[0].hunks[0].lines[i];
            let text = |r: &std::ops::Range<usize>| &line.text[r.clone()];
            line.changes.iter().map(text).collect()
        };
        assert_eq!(marked(0), ["둘", "다섯"]);
        assert_eq!(marked(2), ["2", "5"]);
        assert_eq!((marked(1), marked(3)), (vec!["끝"], vec!["마지막"]));
    }

    #[test]
    fn reads_the_unchanged_lines_of_one_file() {
        let dir = sample("변경 2");
        let report = read(&at(&dir.0), Scope::All).unwrap();
        let tex = report.files.iter().find(|f| f.path() == "절/서론 1.tex");
        let tex = tex.unwrap();
        let text = whole_text(&at(&dir.0.join("절")), Scope::All, tex);
        assert_eq!(text.as_deref(), Some(lines(50).as_str()));
        std::fs::write(dir.0.join("절/서론 1.tex"), lines(51)).unwrap();
        assert_eq!(whole_text(&at(&dir.0), Scope::All, tex), None);
    }

    #[test]
    fn git_errors_omit_the_separator_when_details_are_empty() {
        for detail in ["", "  \r\n"] {
            assert_eq!(git_error(detail), "Git 명령이 실패했습니다.");
        }
        assert_eq!(
            git_error("fatal: no repository"),
            "Git 명령이 실패했습니다: fatal: no repository"
        );
    }

    #[test]
    fn works_before_the_first_commit_and_explains_a_folder_without_git() {
        let dir = TempDir::new("변경 3");
        run(&dir.0, &["init", "-q"]);
        std::fs::write(dir.0.join("가.txt"), "가\n").unwrap();
        run(&dir.0, &["add", "가.txt"]);
        let report = read(&at(&dir.0), Scope::All).unwrap();
        assert_eq!(files(&report), [("가.txt", FileStatus::Added, 1, 0)]);
        // A `.git` that names no repository keeps Git from looking in the folders above.
        std::fs::create_dir(dir.0.join("밖")).unwrap();
        std::fs::write(dir.0.join("밖/.git"), "gitdir: 없음").unwrap();
        let error = read(&at(&dir.0.join("밖")), Scope::All).unwrap_err();
        assert!(error.starts_with("Git 명령이 실패했습니다"), "{error}");
    }
}
