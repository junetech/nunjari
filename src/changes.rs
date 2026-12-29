//! Show uncommitted changes in a Git worktree. Run Git on short-lived threads when the tab opens,
//! the window regains focus, the worktree changes, or the user requests an update.

use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::ops::Range;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::{
    Color, El, Icon, Key, KeyEvent, ScrollAnchor, SelectedText, TextSelection, Tx, col, icon, row,
    rule, text,
};
use rune_kit::diff::{
    DiffLine, DiffMode, DiffRowKind, DiffState, DiffView, EXPAND_STEP, Expand, FileDiff,
    FileStatus, LineKind, LineRange, LineRef, Side, parse, parse_folded,
};
use rune_kit::headless::diff::word_diff_ranges;
use rune_kit::{Kit, SegmentedControl, TextRole};

use crate::app::{App, MARK, ROW, Wake, bar, button, sizes};
use crate::language;
use crate::look::{scroll_style, sized};
use crate::reference;
use crate::settings::Settings;
use crate::source::Location;
use crate::ssh::{self, CREATE_NO_WINDOW};
use crate::worktree::Worktree;

/// Use a single column when the diff view is narrower than this width.
const SPLIT_WIDTH: f32 = 700.0;
/// Font size in points for code in `DiffView`.
pub const FONT: f32 = 13.0;
/// Number of context lines Git shows around each change.
const CONTEXT: u32 = 3;
/// Offset below the top of the view for the first line after a collapsed section. Keep the expand
/// control visible above that line.
const GAP: f32 = 24.0;
/// Vertical offset for the target line. Leave room for the file header.
const LANDING: f32 = 64.0;
/// View key.
const KEY: &str = "changes";
/// Row list in `DiffView` and maximum number of rows to inspect.
const ROWS: &str = "diff/scroll-scroll-area/scroll/rows";
const MOST_ROWS: usize = 200;

/// Custom repository and branch icons match the style and stroke width of Rune's icons.
static REPOSITORY: Icon = Icon {
    name: "repository",
    view: 16.0,
    body: r#"<path d="M3.5 12.5V3.5A2 2 0 0 1 5.5 1.5H12.5V14.5H5.5A2 2 0 0 1 3.5 12.5A2 2 0 0 1 5.5 10.5H12.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static BRANCH: Icon = Icon {
    name: "branch",
    view: 16.0,
    body: r#"<circle cx="4.5" cy="3.5" r="2" stroke="currentColor"/><circle cx="4.5" cy="12.5" r="2" stroke="currentColor"/><circle cx="11.5" cy="5.5" r="2" stroke="currentColor"/><path d="M4.5 5.5V10.5M11.5 7.5C11.5 9.5 4.5 8 4.5 10.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scope {
    All,
    Staged,
    Unstaged,
}

const SCOPES: [Scope; 3] = [Scope::All, Scope::Staged, Scope::Unstaged];

impl Scope {
    /// Source of each side of the diff and its description in a reference.
    fn in_reference(self, side: Side) -> (&'static str, &'static str) {
        match (self, side) {
            (Scope::All, Side::Old) => ("HEAD", "uncommitted changes"),
            (Scope::All, Side::New) => ("worktree", "uncommitted changes"),
            (Scope::Staged, Side::Old) => ("HEAD", "staged changes"),
            (Scope::Staged, Side::New) => ("index", "staged changes"),
            (Scope::Unstaged, Side::Old) => ("index", "unstaged changes"),
            (Scope::Unstaged, Side::New) => ("worktree", "unstaged changes"),
        }
    }
}

/// A changed file that has no diff to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Other {
    Untracked,
    /// Git reports conflicts in a different format or omits them.
    Conflict,
}

#[derive(Debug)]
struct Report {
    scope: Scope,
    /// Worktree root. File paths in this report are relative to this directory.
    top: Location,
    /// The Git directory of the worktree, on the same computer.
    git_dir: String,
    /// Branch name or, in detached HEAD mode, `HEAD` followed by a short commit hash.
    branch: String,
    files: Vec<FileDiff>,
    others: Vec<(Other, String)>,
    /// Paths of files with unresolved conflicts in the diff.
    conflicts: HashSet<String>,
    /// Ignored paths in a local worktree. On a server, the script queries Git.
    ignored: HashSet<PathBuf>,
    /// File indices and contents for files with expanded context between changes.
    texts: Vec<(usize, String)>,
}

enum Message {
    /// Request ID and the result of the Git query.
    Report(u64, Box<Result<Report, String>>),
    /// File index and optional contents after the change.
    Text(usize, Option<String>),
}

/// A row of the file list.
pub enum Item<'a> {
    /// A file in the diff and a flag for unresolved conflicts.
    File(&'a FileDiff, bool),
    Other(Other, &'a str),
}

impl Item<'_> {
    /// File status code, English name, and theme color for both display languages.
    pub fn state(&self, k: &Kit) -> (&'static str, &'static str, Color) {
        let status = match self {
            Item::File(_, true) | Item::Other(Other::Conflict, _) => {
                return ("!", "Conflict", k.role_color(TextRole::Error));
            }
            Item::Other(Other::Untracked, _) => {
                return ("U", "Untracked", k.role_color(TextRole::Added));
            }
            Item::File(file, false) => file.status,
        };
        match status {
            FileStatus::Modified => ("M", "Modified", k.c.warning.fg),
            FileStatus::Added => ("A", "Added", k.role_color(TextRole::Added)),
            FileStatus::Deleted => ("D", "Deleted", k.role_color(TextRole::Removed)),
            FileStatus::Renamed => ("R", "Renamed", k.c.info.fg),
            FileStatus::Copied => ("C", "Copied", k.c.info.fg),
        }
    }
}

/// Identify a row across diff updates. A deleted line and the line beside it have different text.
struct Line {
    path: String,
    sides: Vec<(LineRef, String)>,
}

impl Line {
    /// Long enough to tell it from most other lines.
    fn is_telling(&self) -> bool {
        self.sides.iter().any(|(_, text)| text.trim().len() > 3)
    }
}

/// Content at the top of the viewport.
#[derive(Clone)]
struct Place {
    path: String,
    /// Line and its distance from the top of the viewport.
    line: Option<(LineRef, f32)>,
}

pub struct Changes {
    root: Location,
    scope: Scope,
    /// Visible diff scope. Keep it until Git returns the new diff.
    compared: Scope,
    /// Whether the user selected a side-by-side diff.
    split: bool,
    /// Whether the view is wide enough for two columns.
    wide: bool,
    top: Location,
    git_dir: String,
    branch: String,
    ignored: HashSet<PathBuf>,
    /// Notices changes while the diff or the list of files is on screen.
    tree: Option<Worktree>,
    /// The worktree cannot be watched.
    off: bool,
    state: DiffState,
    others: Vec<(Other, String)>,
    conflicts: HashSet<String>,
    /// Why the diff is empty or possibly out of date.
    message: Option<String>,
    loaded: bool,
    /// Last change the user navigated to.
    stepped: Option<DiffLine>,
    /// ID of the most recent request.
    request: u64,
    /// ID of the most recent response.
    answered: u64,
    /// Pending diff, held until the visible row positions are known.
    arrived: Option<Report>,
    /// How many files are being read to show their unchanged lines.
    fetching: usize,
    /// Read the changes again when the files have been read.
    again: bool,
    /// The place in the current diff if it has not been on screen yet.
    unseen: Option<Place>,
    /// File list revision counter.
    revision: u64,
    /// The rows on screen, to which the selection belongs.
    drawn: Cell<(u64, usize)>,
    wake: Wake,
    tx: Sender<Message>,
    rx: Receiver<Message>,
}

impl Changes {
    pub fn open(root: Location, wake: Wake, settings: &Settings) -> Self {
        let (tx, rx) = channel();
        let mut state = DiffState::new(Vec::new());
        state.set_wrap(settings.word_wrap);
        let mut changes = Changes {
            top: root.clone(),
            git_dir: String::new(),
            branch: String::new(),
            ignored: HashSet::new(),
            tree: None,
            off: false,
            root,
            scope: Scope::All,
            compared: Scope::All,
            split: settings.split_diff,
            wide: false,
            state,
            others: Vec::new(),
            conflicts: HashSet::new(),
            message: Some(language::reading_changes().to_owned()),
            loaded: false,
            stepped: None,
            request: 0,
            answered: 0,
            arrived: None,
            fetching: 0,
            again: false,
            unseen: None,
            revision: 0,
            drawn: Cell::default(),
            wake,
            tx,
            rx,
        };
        // Restoring a visible tab at startup does not call show or require a focus event.
        changes.refresh();
        changes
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
            Some(f) => Some(Item::File(f, self.conflicts.contains(f.path()))),
            None => self
                .others
                .get(i - files.len())
                .map(|(o, p)| Item::Other(*o, p)),
        }
    }

    pub fn full_path(&self, path: &str) -> Location {
        self.top.join(path)
    }

    /// Worktree root once Git reports it.
    pub fn top(&self) -> Option<&Location> {
        self.loaded.then_some(&self.top)
    }

    /// Whether the selected text is in the diff.
    pub fn has(selected: &TextSelection) -> bool {
        let mut texts = selected.texts().iter();
        texts.any(|t| t.path().split('/').any(|part| part == KEY))
    }

    fn version(&self) -> (u64, usize) {
        (self.revision, self.state.row_count())
    }

    /// Format the selected line ranges by file and add an excerpt. `path` formats each file path.
    pub fn reference(
        &self,
        selected: &TextSelection,
        path: impl Fn(&Location) -> Result<String, String>,
    ) -> Result<String, String> {
        if let Some(message) = &self.message {
            return Err(message.clone());
        }
        let changed = || language::selection_changed().to_owned();
        if self.drawn.get() != self.version() {
            return Err(changed());
        }
        // Blank lines at the ends of the selection are not in its text.
        let texts = selected.texts();
        let ends = texts.first().zip(texts.last());
        let ends = ends.and_then(|(a, b)| Some((self.row_with(a)?, self.row_with(b)?)));
        let (first, last) = ends.ok_or_else(changed)?;
        let rows = first..last + 1;
        let sides = match side_of(texts) {
            Side::Old => [Side::Old, Side::New],
            Side::New => [Side::New, Side::Old],
        };
        let find = |side| Some((side, self.selected_lines(rows.clone(), side, selected)?));
        let (side, lines) = sides.into_iter().find_map(find).ok_or_else(changed)?;
        let (version, compared) = self.compared.in_reference(side);
        let mut places = Vec::new();
        for lines in lines.chunk_by(|a, b| a.0 == b.0) {
            let file = &self.state.files()[lines[0].0];
            let name = match side {
                Side::Old => &file.old_path,
                Side::New => &file.new_path,
            };
            let name = name.as_deref().unwrap_or(file.path());
            let path = path(&self.full_path(name))?;
            let lines: Vec<u32> = lines.iter().map(|l| l.1).collect();
            let mut all = file.hunks.iter().flat_map(|h| &h.lines);
            let is_removed = |l: &rune_kit::diff::Line| {
                l.new.is_none() && l.old.is_some_and(|n| lines.binary_search(&n).is_ok())
            };
            let removed = match side == Side::Old && all.any(is_removed) {
                true => "removed lines, ",
                false => "",
            };
            let lines = reference::ranges(&lines);
            places.push(format!("{path}:{lines} in {version} ({removed}{compared})"));
        }
        let places = reference::shortened(places, |rest| match rest {
            1 => "… 1 more file".to_owned(),
            rest => format!("… {rest} more files"),
        });
        Ok(reference::with_excerpt(
            places.join("\n"),
            "Text",
            selected.text(),
        ))
    }

    /// The row on screen with the selected text.
    fn row_with(&self, text: &SelectedText) -> Option<usize> {
        let (file, at) = line_of(text)?;
        self.state.row_of_line(file, at.side, at.line)
    }

    /// File and selected line numbers on `side`, excluding leading and trailing blank lines.
    /// Return `None` if the text on these lines differs from the selection.
    fn selected_lines(
        &self,
        rows: Range<usize>,
        side: Side,
        selected: &TextSelection,
    ) -> Option<Vec<(usize, u32)>> {
        let rows = rows.filter_map(|r| self.state.row_meta(r));
        let mut lines: Vec<(usize, u32)> = rows
            .filter(|r| r.kind == DiffRowKind::Line)
            .filter_map(|r| {
                let line = match side {
                    Side::Old => r.old_line,
                    Side::New => r.new_line,
                };
                Some((r.file, line?))
            })
            .collect();
        let parts: Vec<&str> = selected.text().split('\n').collect();
        if selected.truncated() {
            // Rune copies only the first part of a very long selection.
            lines.truncate(parts.len());
        }
        let last = parts.len() - 1;
        let is_same = |(i, (&(file, line), part)): (usize, (&(usize, u32), &&str))| {
            let line = self.state.line_text(file, LineRef::new(side, line));
            line.is_some_and(|line| match i {
                0 if last == 0 => line.contains(part),
                0 => line.ends_with(part),
                i if i == last => line.starts_with(part),
                _ => line == *part,
            })
        };
        let mut both = lines.iter().zip(&parts).enumerate();
        if lines.len() != parts.len() || !both.all(is_same) {
            return None;
        }
        let is_text = |part: &&str| !part.trim().is_empty();
        let range = match (
            parts.iter().position(is_text),
            parts.iter().rposition(is_text),
        ) {
            (Some(first), Some(last)) => first..last + 1,
            // Only white space. The selection can end before the first character of a line.
            _ => 0..parts.len() - usize::from(last > 0 && parts[last].is_empty()),
        };
        Some(lines[range].to_vec())
    }

    pub fn state(&self) -> &DiffState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut DiffState {
        &mut self.state
    }

    /// Run `job` on a new thread and send its result. Return true if the thread started.
    fn spawn(&mut self, job: impl FnOnce() -> Message + Send + 'static) -> bool {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new()
            .name("diff".into())
            .spawn(move || {
                if tx.send(job()).is_ok() {
                    wake();
                }
            });
        if let Err(e) = &spawned {
            self.message = Some(language::changes_not_started(&e.to_string()));
        }
        spawned.is_ok()
    }

    /// Refresh the diff. Keep the current content visible until Git responds.
    pub fn refresh(&mut self) {
        if let Some(tree) = &self.tree {
            tree.take();
        }
        self.request += 1;
        let (n, root, scope) = (self.request, self.root.clone(), self.scope);
        let files = self.state.files().iter().enumerate();
        let open = files.filter(|(i, _)| self.state.attached_text(*i).is_some());
        let open: Vec<String> = open.map(|(_, f)| f.path().to_owned()).collect();
        if !self.spawn(move || Message::Report(n, Box::new(read(&root, scope, &open)))) {
            self.answered = n;
        }
    }

    /// Refresh the diff when it becomes visible again.
    pub fn look_again(&mut self) {
        if self.loaded && self.tree.is_none() {
            self.watch();
        } else if self.waiting() && !self.off {
            // Opening a tab can be followed immediately by show or a focus event.
            return;
        }
        self.refresh();
    }

    // The first response tells us which worktree to watch.
    fn watch(&mut self) {
        let (ignored, wake) = (self.ignored.clone(), self.wake.clone());
        self.tree = Some(Worktree::start(&self.top, &self.git_dir, ignored, wake));
    }

    /// Keep the diff up to date while it is on screen. Return whether the view must change.
    pub fn follow(&mut self, on_screen: bool, tx: &mut Tx) -> bool {
        if !on_screen {
            self.tree = None;
            return false;
        }
        if self.tree.is_none() && self.loaded {
            self.watch();
            self.refresh();
        }
        let Some(tree) = &self.tree else {
            return false;
        };
        let was_off = std::mem::replace(&mut self.off, tree.is_off());
        match tree.due() {
            Some(rest) if !rest.is_zero() => tx.wake_after(rest),
            // Run only one Git query at a time.
            Some(_) if !self.waiting() => self.refresh(),
            _ => {}
        }
        self.off != was_off
    }

    /// Reads the whole file, to show the unchanged lines between two changes.
    pub fn fetch(&mut self, file: usize) {
        let Some(shown) = self.state.files().get(file).cloned() else {
            return;
        };
        let (root, scope) = (self.root.clone(), self.scope);
        let started = self.spawn(move || {
            let text = whole_texts(&root, scope, &[&shown]).pop().flatten();
            Message::Text(file, text)
        });
        self.fetching += usize::from(started);
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::Report(n, report) if n == self.request => {
                    self.answered = n;
                    changed |= self.take(*report, tx);
                }
                // Ignore stale responses.
                Message::Report(..) => {}
                Message::Text(file, text) => {
                    changed = true;
                    self.fetching -= 1;
                    match text {
                        Some(text) => {
                            self.state.attach_file_text(file, text);
                        }
                        None => {
                            // Refresh the diff if Git cannot supply matching file contents.
                            self.state.fail_file_text(file);
                            self.again = true;
                        }
                    }
                    if self.fetching == 0 && std::mem::take(&mut self.again) {
                        self.refresh();
                    }
                }
            }
        }
        changed
    }

    fn take(&mut self, report: Result<Report, String>, tx: &mut Tx) -> bool {
        let mut report = match report {
            Ok(r) => r,
            Err(e) => {
                let e = Some(e);
                let changed = self.message != e;
                self.message = e;
                return changed;
            }
        };
        // The repository or branch can change even when the diff and file list stay the same.
        let switched = (&self.top, &self.branch) != (&report.top, &report.branch);
        if (&self.top, &self.git_dir) != (&report.top, &report.git_dir) {
            self.tree = None;
            self.top = report.top.clone();
            self.git_dir = report.git_dir.clone();
        }
        self.branch = std::mem::take(&mut report.branch);
        self.ignored = std::mem::take(&mut report.ignored);
        if let Some(tree) = &self.tree {
            tree.set_ignored(self.ignored.clone());
        }
        let same = self.loaded
            && self.message.is_none()
            && (&self.others, &self.conflicts) == (&report.others, &report.conflicts);
        self.loaded = true;
        self.message = None;
        if self.state.files() == report.files {
            self.compared = report.scope;
            self.others = report.others;
            self.conflicts = report.conflicts;
            self.revision += u64::from(!same);
            return !same || switched;
        }
        if self.fetching > 0 {
            // The answer is about the files on screen.
            self.again = true;
            return !same || switched;
        }
        self.arrived = Some(report);
        // The selection is not available when the positions are.
        let texts = tx.text_selection().map(|t| t.texts().to_vec());
        let texts = texts.unwrap_or_default();
        tx.read_anchors(ROWS, MOST_ROWS, move |s: &mut App, anchors, tx| {
            if let Some(c) = s.changes_mut() {
                c.replace(&anchors, &texts, tx);
            }
        });
        true
    }

    /// Display the new diff without losing the current reading position.
    fn replace(&mut self, anchors: &[ScrollAnchor], texts: &[SelectedText], tx: &mut Tx) {
        let Some(report) = self.arrived.take() else {
            return;
        };
        let place = self.place();
        let seen = self.seen(anchors);
        // Rune keeps selected text while its row has the same key and the same text.
        let part = match texts {
            [one] => seen.iter().find_map(|(key, _, _)| {
                let (above, below) = one.path().split_once(&format!("/{key}/"))?;
                // A context line that changed may still exist as a deletion. Restore the
                // selection only on the side it came from, even if both sides are selectable.
                let side = side_of(texts);
                let mut line = self.line(self.row_with(one)?, side)?;
                line.sides.retain(|(at, _)| at.side == side);
                Some((above.to_owned(), key, line, below.to_owned(), one.range()))
            }),
            _ => None,
        };
        let state = &self.state;
        // The key has the position of the file in the list, where another file can be now.
        let files = state.files();
        let selected_files: Vec<(usize, String)> = texts
            .iter()
            .filter_map(file_of)
            .filter_map(|i| Some((i, files.get(i)?.path().to_owned())))
            .collect();
        let line = |at: DiffLine| {
            self.line(
                state.row_of_line(at.file, at.at.side, at.at.line)?,
                at.at.side,
            )
        };
        let stepped = self.stepped.and_then(line);
        let cursor = state.cursor().and_then(line);
        let mut rows = state.visible_rows();
        let top = match &self.unseen {
            Some(place) if rows.is_empty() => {
                let file = state.file_index(&place.path);
                file.and_then(|file| {
                    line(DiffLine {
                        file,
                        at: place.line?.0,
                    })
                })
            }
            _ => rows.find_map(|row| self.line(row, Side::Old)),
        };
        let selected = state.selection().map(LineRange::lines);
        let selected = selected.and_then(|l| Some((line(l.start)?, line(l.end)?)));
        let old = |file: usize| state.file_index(report.files[file].path());
        let texts = report.texts.iter();
        let shown: Vec<_> = texts
            .map(|(i, _)| old(*i).map(|f| self.shown_lines(f)))
            .collect();
        let collapsed: Vec<String> = (0..state.files().len())
            .filter(|&i| state.collapsed(i))
            .map(|i| state.files()[i].path().to_owned())
            .collect();

        self.compared = report.scope;
        self.others = report.others;
        self.conflicts = report.conflicts;
        self.revision += 1;
        self.state.set_files(report.files);
        for path in collapsed {
            if let Some(i) = self.state.file_index(&path) {
                self.state.set_collapsed(i, true);
            }
        }
        for ((file, text), lines) in report.texts.into_iter().zip(shown) {
            if let Some(lines) = lines {
                self.state.attach_file_text(file, text);
                self.expand(file, &lines);
            }
        }
        self.stepped = stepped.and_then(|l| self.find(&l));
        self.state.set_cursor(cursor.and_then(|l| self.find(&l)));
        let ends = selected.and_then(|(a, b)| Some((self.find(&a)?, self.find(&b)?)));
        self.state.set_selection(ends.map(|(start, end)| LineRange {
            file: start.file,
            start: start.at,
            end: end.at,
        }));
        if let Some((above, key, line, below, range)) = part
            && let Some(line) = self.find(&line)
            && let Some(new) = self.row_key(line)
            && new != *key
        {
            tx.select_text(format!("{above}/{new}/{below}"), range);
        } else {
            let files = self.state.files();
            let is_same =
                |(i, path): &(usize, String)| files.get(*i).is_some_and(|f| f.path() == path);
            if !selected_files.iter().all(is_same) {
                tx.clear_text_selection();
            }
        }
        let top = top.and_then(|l| Some((self.find(&l)?, l.path)));
        // The line may have another number now.
        let place = match (place, top) {
            (
                Some(Place {
                    line: Some(old), ..
                }),
                Some((line, path)),
            ) => {
                let line = Some((line.at, old.1));
                Some(Place { path, line })
            }
            (place, _) => place,
        };
        let kept = seen.iter().find_map(|(_, l, y)| Some((self.find(l)?, *y)));
        if !kept.is_some_and(|(line, y)| self.land(line, y, tx)) {
            self.go(place.clone(), tx);
        }
        self.unseen = place;
    }

    /// The numbers and texts of a row, starting with `side`.
    fn line(&self, row: usize, side: Side) -> Option<Line> {
        let row = self
            .state
            .row_meta(row)
            .filter(|r| r.kind == DiffRowKind::Line)?;
        let old = row.old_line.map(|n| LineRef::new(Side::Old, n));
        let new = row.new_line.map(|n| LineRef::new(Side::New, n));
        let mut sides: Vec<(LineRef, String)> = [old, new]
            .into_iter()
            .flatten()
            .filter_map(|at| Some((at, self.state.line_text(row.file, at)?.to_owned())))
            .collect();
        // The old line numbers of a row stay the same until the next commit.
        if sides.len() == 2 && sides[0].1 != sides[1].1 {
            sides.retain(|(at, _)| at.side == side);
        }
        Some(Line {
            path: self.state.files()[row.file].path().to_owned(),
            sides,
        })
    }

    /// Where the line is in the current diff.
    fn find(&self, line: &Line) -> Option<DiffLine> {
        let file = self.state.file_index(&line.path)?;
        let shows = |at: LineRef| self.state.row_of_line(file, at.side, at.line).is_some();
        let same = |(at, text): &&(LineRef, String)| {
            shows(*at) && self.state.line_text(file, *at) == Some(text.as_str())
        };
        if let Some(&(at, _)) = line.sides.iter().find(same) {
            return Some(DiffLine { file, at });
        }
        if !line.is_telling() {
            return None;
        }
        // Lines were added or removed above it. Take the nearest line with the same text.
        let lines = || self.state.files()[file].hunks.iter().flat_map(|h| &h.lines);
        line.sides.iter().find_map(|(at, text)| {
            let number = |l: &rune_kit::diff::Line| match at.side {
                Side::Old => l.old,
                Side::New => l.new,
            };
            let same = lines().filter(|l| l.text == *text).filter_map(number);
            let nearest = same.min_by_key(|n| n.abs_diff(at.line))?;
            let at = LineRef::new(at.side, nearest);
            shows(at).then_some(DiffLine { file, at })
        })
    }

    /// The rows of lines on screen: the key, the line, and how far it is below the top. The lines
    /// that are easy to find come first.
    fn seen(&mut self, anchors: &[ScrollAnchor]) -> Vec<(String, Line, f32)> {
        let mut seen = Vec::new();
        for row in self.state.visible_rows() {
            let Some(meta) = self.state.row_meta(row) else {
                break;
            };
            let old = meta.old_line.map(|n| LineRef::new(Side::Old, n));
            let new = meta.new_line.map(|n| LineRef::new(Side::New, n));
            let Some(at) = old.or(new).filter(|_| meta.kind == DiffRowKind::Line) else {
                continue;
            };
            let file = meta.file;
            if let Some(key) = self.row_key(DiffLine { file, at })
                && let Some(anchor) = anchors.iter().find(|a| a.key == key)
                && let Some(line) = self.line(row, at.side)
            {
                seen.push((key, line, -anchor.local_offset as f32));
            }
        }
        seen.sort_by_key(|(_, line, _)| !line.is_telling());
        seen
    }

    /// Old line numbers of the unchanged lines that the file shows between its hunks.
    fn shown_lines(&self, file: usize) -> BTreeSet<u32> {
        let hunks = &self.state.files()[file].hunks;
        let in_hunk = |n: &u32| {
            let mut hunks = hunks.iter();
            hunks.any(|h| (h.old_start..h.old_start + h.old_count).contains(n))
        };
        let rows = (0..self.state.row_count()).filter_map(|r| self.state.row_meta(r));
        rows.filter(|r| r.file == file && r.new_line.is_some())
            .filter_map(|r| r.old_line)
            .filter(|n| !in_hunk(n))
            .collect()
    }

    /// Show the unchanged lines that were on screen before. `lines` are old line numbers.
    fn expand(&mut self, file: usize, lines: &BTreeSet<u32>) {
        let mut gaps = Vec::new();
        let mut next = 1;
        for h in &self.state.files()[file].hunks {
            // The start of an empty range is the line before it.
            let start = h.old_start + u32::from(h.old_count == 0);
            gaps.push(next..start);
            next = start + h.old_count;
        }
        let last = gaps.len();
        gaps.push(next..next + self.state.hidden(file, last).unwrap_or(0));
        for (i, gap) in gaps.into_iter().enumerate() {
            let Some(&end) = lines.range(gap.clone()).next_back() else {
                continue;
            };
            // Only one part of a gap can be hidden. Hide the longest one. After the last hunk, it
            // is always at the end.
            let mut hidden = end + 1..gap.end;
            let mut start = gap.start;
            for &line in lines.range(gap.clone()).filter(|_| i < last) {
                if (start..line).len() > hidden.len() {
                    hidden = start..line;
                }
                start = line + 1;
            }
            if hidden.is_empty() {
                self.state.expand(file, i, Expand::All);
                continue;
            }
            for _ in 0..(hidden.start - gap.start).div_ceil(EXPAND_STEP) {
                self.state.expand(file, i, Expand::Down);
            }
            for _ in 0..(gap.end - hidden.end).div_ceil(EXPAND_STEP) {
                self.state.expand(file, i, Expand::Up);
            }
        }
    }

    fn place(&self) -> Option<Place> {
        if self.state.visible_rows().is_empty() {
            return self.unseen.clone();
        }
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

    /// Number of requests to Git for changes.
    #[cfg(test)]
    pub fn requests(&self) -> u64 {
        self.request
    }

    #[cfg(test)]
    pub fn branch(&self) -> &str {
        &self.branch
    }

    #[cfg(test)]
    pub fn is_watched(&self) -> bool {
        self.tree.is_some() && !self.off
    }

    #[cfg(test)]
    pub fn diff_files(&self) -> usize {
        self.state.files().len()
    }

    #[cfg(test)]
    pub fn old_lines(&self, file: usize) -> BTreeSet<u32> {
        self.shown_lines(file)
    }

    /// Key of the visible row for this line.
    #[cfg(test)]
    pub fn key_of(&mut self, path: &str, text: &str) -> Option<String> {
        let file = self.state.file_index(path)?;
        let at = self.state.visible_rows().find_map(|r| {
            let row = self.state.row_meta(r).filter(|r| r.file == file)?;
            let old = row.old_line.map(|n| LineRef::new(Side::Old, n));
            let new = row.new_line.map(|n| LineRef::new(Side::New, n));
            let mut sides = [new, old].into_iter().flatten();
            sides.find(|at| self.state.line_text(file, *at) == Some(text))
        })?;
        self.key(DiffLine { file, at })
    }

    /// Git has not yet answered the latest request.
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
        self.key(line).map(|key| tx.scroll_key_to(key, y)).is_some()
    }

    /// The key of the row that shows the line. In two columns, `key` also names the column.
    fn row_key(&mut self, line: DiffLine) -> Option<String> {
        let key = self.key(line)?;
        Some(key.split('/').next().unwrap_or_default().to_owned())
    }

    /// The key of the element that shows the line.
    fn key(&mut self, line: DiffLine) -> Option<String> {
        // The cursor is only used to learn the key.
        let cursor = self.state.cursor();
        self.state.set_cursor(Some(line));
        let key = self.state.cursor_key();
        self.state.set_cursor(cursor);
        key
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
        self.look_again();
    }

    /// Restore the scroll position after a refresh or font size change.
    pub fn resized(&mut self, tx: &mut Tx) {
        let place = self.place();
        self.go(place, tx);
    }

    /// Switch diff layouts without losing the reading position.
    pub fn set_split(&mut self, split: bool, tx: &mut Tx) {
        let place = self.place();
        self.split = split;
        self.arrange();
        self.go(place.clone(), tx);
        // Save the position in case another tab hides the diff.
        self.unseen = place;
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
            _ => return self.state.key(key, tx),
        }
        true
    }

    /// Show the repository and branch names as read-only labels above the file list.
    /// Return `None` until Git reports the repository root.
    pub fn heading(&self, k: &Kit) -> Option<El> {
        let line = |sign, label: String, name: El| {
            let sign = icon(sign, 16.0).color(k.c.text_muted);
            row()
                .w_full()
                .h(ROW)
                .px(8.0)
                .gap(8.0)
                .items_center()
                .role("group")
                .label(label)
                .child(col().w(MARK).items_center().child(sign))
                .child(name.truncate().color(k.c.text_base))
        };
        let (top, name) = (self.top()?, self.top.name());
        let repository = language::repository(&name);
        let branch = language::branch(&self.branch);
        let name = text(name).help(top.full());
        let head = text(self.branch.clone()).help_when_truncated(self.branch.clone());
        let lines = col()
            .key("heading")
            .w_full()
            .child(line(&REPOSITORY, repository, name))
            .child(line(&BRANCH, branch, head));
        Some(lines.child(rule(1.0, k.c.border_muted)))
    }

    pub fn view(&self, id: u64, s: &App, k: &Kit) -> El {
        self.drawn.set(self.version());
        let root = col()
            .key(KEY)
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
                None if self.others.is_empty() => language::no_changes(),
                None => language::nothing_to_compare(),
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
            .word_break(s.settings().word_break())
            .scroll_bar_styled(scroll_style(k))
            .labels(language::diff_label)
            .on_fetch_text(|s: &mut App, file, _| {
                if let Some(c) = s.changes_mut() {
                    c.fetch(file);
                }
            })
            .build(s, &print);
        let diff = col().w_full().grow(1.0).min_h(0.0).child(diff);
        root.child(reference::with_menu(diff))
    }

    fn bar(&self, k: &Kit, id: u64, size: f32) -> El {
        let scope = SCOPES.iter().position(|&s| s == self.scope);
        let names = [
            language::all_changes(),
            language::staged(),
            language::unstaged(),
        ];
        let scopes = SegmentedControl::new(&names, scope)
            .label(language::scope())
            .fit()
            .on_pick(|s: &mut App, i, _: &mut Tx| {
                if let Some(c) = s.changes_mut() {
                    c.scope = SCOPES[i];
                    c.refresh();
                }
            });
        let names = [language::unified(), language::side_by_side()];
        let modes = SegmentedControl::new(&names, Some(self.split as usize))
            .label(language::diff_layout())
            .fit()
            .on_pick(|s: &mut App, i, tx: &mut Tx| s.split_diff(i == 1, tx));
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
            .child(step(
                language::previous(),
                language::previous_change(),
                false,
            ))
            .child(step(language::next(), language::next_change(), true));
        let items = match &self.message {
            Some(m) if self.loaded => {
                let m = language::old_contents(m);
                items.child(text(m).nowrap().color(k.c.text_muted))
            }
            _ => items,
        };
        let items = if self.off {
            let off = language::no_automatic_refresh();
            items.child(text(off).nowrap().color(k.c.text_muted))
        } else {
            items
        };
        bar(
            k,
            Vec::new(),
            items,
            sizes(k, id, language::font_size(), format!("{size} pt")),
        )
    }
}

/// The side of the selected lines. In one column, the key of a row starts with `o` for a removed
/// line and with `n` for an added line. In two columns, the key of the column follows.
fn side_of(texts: &[SelectedText]) -> Side {
    let side = |t: &SelectedText| {
        let (row, column) = row_of(t)?;
        match (column, row.split_once('.')?.1.chars().next()?) {
            ("old", _) => Some(Side::Old),
            ("new", _) => Some(Side::New),
            (_, 'o') => Some(Side::Old),
            (_, 'n') => Some(Side::New),
            _ => None,
        }
    };
    // Unchanged lines are the same on both sides.
    texts.iter().find_map(side).unwrap_or(Side::New)
}

/// The key of the row of a selected text, and the key of the element in it.
fn row_of(text: &SelectedText) -> Option<(&str, &str)> {
    let mut parts = text.path().split('/').skip_while(|p| *p != "rows").skip(1);
    Some((parts.next()?, parts.next()?))
}

/// Index of the file containing the selection.
fn file_of(text: &SelectedText) -> Option<usize> {
    Some(line_of(text)?.0)
}

/// The file and a line of the row with the selected text. The key of a row is `df0.c12`, with the
/// old number of an unchanged or a removed line, or the new number of an added one.
fn line_of(text: &SelectedText) -> Option<(usize, LineRef)> {
    let (file, line) = row_of(text)?.0.strip_prefix("df")?.split_once('.')?;
    let side = match line.chars().next()? {
        'c' | 'o' => Side::Old,
        'n' => Side::New,
        _ => return None,
    };
    let line = line.get(1..)?.parse().ok()?;
    Some((file.parse().ok()?, LineRef::new(side, line)))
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
                    .map_err(|e| language::git_not_started(&e.to_string()))?;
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
    crate::command_error(language::git_failed(), line)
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
    branch: String,
    others: Vec<(Other, String)>,
    ignored: HashSet<PathBuf>,
}

/// Reads `git status --porcelain=v2 --branch -z`.
fn status(output: &str) -> Status {
    let mut status = Status::default();
    let mut commit = "";
    let mut entries = output.split('\0');
    while let Some(entry) = entries.next() {
        if let Some(id) = entry.strip_prefix("# branch.oid ") {
            status.initial = id == "(initial)";
            commit = id;
        } else if let Some(name) = entry.strip_prefix("# branch.head ") {
            status.branch = match name {
                "(detached)" => format!("HEAD ({})", commit.get(..7).unwrap_or(commit)),
                name => name.to_owned(),
            };
        } else if let Some(path) = entry.strip_prefix("? ") {
            status.others.push((Other::Untracked, path.to_owned()));
        } else if let Some(path) = entry.strip_prefix("! ") {
            status.ignored.insert(path.into());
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

/// `open` are the paths of files whose contents are also needed.
fn read(at: &Location, scope: Scope, open: &[String]) -> Result<Report, String> {
    let mut status_args = vec!["status", "--porcelain=v2", "--branch", "-z"];
    status_args.push("--untracked-files=all");
    if matches!(at, Location::Local(_)) {
        // An ignored folder without the files in it.
        status_args.push("--ignored=matching");
    }
    let calls = [
        vec!["rev-parse", "--show-toplevel", "--absolute-git-dir"],
        status_args,
        diff_args(scope, &[]),
    ];
    let [top, listed, patch] = git(at, &calls).try_into().expect("an output for each call");
    let text = |o: Output| o.map(|o| String::from_utf8_lossy(&o).into_owned());
    let top = text(top)?;
    let mut paths = top.lines();
    let mut path = || paths.next().unwrap_or_default();
    let (top, git_dir) = match at {
        // Windows separators, so that equal paths compare equal.
        Location::Local(_) => {
            let mut path = || path().replace('/', "\\");
            (Location::Local(path().into()), path())
        }
        Location::Remote { host, .. } => {
            let top = Location::Remote {
                host: host.clone(),
                path: path().to_owned(),
            };
            (top, path().to_owned())
        }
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
    let (mut others, mut conflicts) = (status.others, HashSet::new());
    others.retain(|(other, path)| match other {
        Other::Untracked => scope != Scope::Staged,
        Other::Conflict => {
            let compared = files.iter().any(|f| f.path() == path);
            if compared {
                conflicts.insert(path.clone());
            }
            !compared
        }
    });
    let open: Vec<usize> = (0..files.len())
        .filter(|&i| open.iter().any(|p| p == files[i].path()))
        .collect();
    let shown: Vec<&FileDiff> = open.iter().map(|&i| &files[i]).collect();
    let texts = whole_texts(at, scope, &shown).into_iter();
    let texts = open.iter().zip(texts);
    let texts = texts.filter_map(|(&i, t)| Some((i, t?))).collect();
    Ok(Report {
        scope,
        top,
        git_dir,
        branch: status.branch,
        files,
        others,
        conflicts,
        ignored: status.ignored,
        texts,
    })
}

/// Reconstruct the new files from full diffs. An entry is `None` if the changed lines differ from
/// the displayed diff or reconstruction fails.
fn whole_texts(at: &Location, scope: Scope, shown: &[&FileDiff]) -> Vec<Option<String>> {
    if shown.is_empty() {
        return Vec::new();
    }
    let paths = |file: &FileDiff| -> Vec<String> {
        let paths = [&file.old_path, &file.new_path].into_iter().flatten();
        paths.map(|p| format!(":(top,literal){p}")).collect()
    };
    let paths: Vec<Vec<String>> = shown.iter().map(|f| paths(f)).collect();
    let ask = |scope| {
        let args = paths.iter().map(|paths| {
            let mut args = vec!["-U1000000", "--"];
            args.extend(paths.iter().map(String::as_str));
            diff_args(scope, &args)
        });
        git(at, &args.collect::<Vec<_>>())
    };
    let mut patches = ask(scope);
    if scope == Scope::All && patches.iter().any(Result::is_err) {
        // Perhaps there is no commit yet.
        patches = ask(Scope::Staged);
    }
    let text = |(patch, shown): (Output, &&FileDiff)| {
        let patch = patch.ok()?;
        let patch = String::from_utf8_lossy(&patch);
        let file = parse_folded(&patch, CONTEXT).into_iter().next()?;
        if !changed_lines(&file).eq(changed_lines(shown)) {
            return None;
        }
        file.text(Side::New).map(str::to_owned)
    };
    patches.into_iter().zip(shown).map(text).collect()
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

    use rune_kit::diff::FileStatus;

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

    fn whole_text(at: &Location, scope: Scope, shown: &FileDiff) -> Option<String> {
        whole_texts(at, scope, &[shown]).pop().flatten()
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
        let all = read(&at(&dir.0.join("절")), Scope::All, &[]).unwrap();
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
        assert_eq!(all.conflicts, HashSet::from(["충돌.txt".to_owned()]));
        assert_eq!(
            (all.top.name(), all.branch.as_str()),
            (at(&dir.0).name(), "main")
        );

        // Check that the displayed diff reproduces the Git output except for the hashes.
        let shown: String = all.files.iter().map(FileDiff::patch).collect();
        let written = diff(&at(&dir.0), Scope::All, &[]).unwrap();
        let written = written.lines().filter(|l| !l.starts_with("index "));
        // Git appends a tab to paths that contain spaces.
        let written = written.map(|l| l.trim_end_matches('\t'));
        assert!(shown.lines().eq(written), "{shown}");

        let staged = read(&at(&dir.0), Scope::Staged, &[]).unwrap();
        assert_eq!(
            files(&staged),
            [
                ("새 이름.md", FileStatus::Renamed, 0, 0),
                ("절/새 파일.py", FileStatus::Added, 1, 0),
            ]
        );
        assert_eq!(staged.others, std::slice::from_ref(&conflict));
        assert!(staged.conflicts.is_empty());

        let unstaged = read(&at(&dir.0), Scope::Unstaged, &[]).unwrap();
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
        let report = read(at, Scope::All, &[]).unwrap();
        let file = |f: &FileDiff| format!("{} +{} -{}", f.path(), f.additions(), f.deletions());
        let files = report.files.iter().map(file).collect();
        let others = report.others.into_iter().map(|(_, p)| p).collect();
        let text = whole_text(at, Scope::All, report.files.last().unwrap());
        (files, others, text)
    }

    /// Check the WCAG 2.1 minimum contrast ratio of 4.5:1 for normal text.
    #[test]
    fn states_are_readable_in_both_themes() {
        let patch = "diff --git a/m b/m\nindex 1..2 100644\nBinary files a/m and b/m differ\n\
             diff --git a/a b/a\nnew file mode 100644\nindex 0..1\n\
             diff --git a/d b/d\ndeleted file mode 100644\nindex 1..0\n\
             diff --git a/x b/r\nsimilarity index 100%\nrename from x\nrename to r\n\
             diff --git a/x b/c\nsimilarity index 100%\ncopy from x\ncopy to c\n";
        let files = parse(patch);
        let compared = files.iter().map(|f| Item::File(f, false));
        let others = [Other::Untracked, Other::Conflict].map(|o| Item::Other(o, ""));
        let items: Vec<Item> = compared.chain(others).collect();
        for dark in [false, true] {
            let k = Kit::neutral(dark);
            let letters: String = items.iter().map(|i| i.state(&k).0).collect();
            assert_eq!(letters, "MADRCU!");
            assert_eq!(Item::File(&files[0], true).state(&k).1, "Conflict");
            for item in &items {
                let (letter, _, color) = item.state(&k);
                let (a, b) = (color.luminance() + 0.05, k.c.page.luminance() + 0.05);
                let contrast = a.max(b) / a.min(b);
                assert!(contrast >= 4.5, "dark: {dark}, {letter}: {contrast:.2}");
            }
        }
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
        let report = read(&at(&dir.0), Scope::All, &[]).unwrap();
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
        let report = read(&at(&dir.0), Scope::All, &[]).unwrap();
        assert_eq!(files(&report), [("가.txt", FileStatus::Added, 1, 0)]);
        // An invalid `.git` entry stops Git from searching parent directories.
        std::fs::create_dir(dir.0.join("밖")).unwrap();
        std::fs::write(dir.0.join("밖/.git"), "gitdir: 없음").unwrap();
        let error = read(&at(&dir.0.join("밖")), Scope::All, &[]).unwrap_err();
        assert!(error.starts_with("Git 명령이 실패했습니다"), "{error}");
    }
}
