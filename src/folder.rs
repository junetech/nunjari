//! File lists for the open folder. Short-lived threads run Git and read directories.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

mod inclusions;

use crate::language;
use crate::source::Location;
use crate::ssh::{self, CREATE_NO_WINDOW, Stop};
use crate::synctex::visibility::{self, Outputs};

/// File count and time limits for a recursive search. Git lists its files without them.
const MOST: usize = 20_000;
const LONGEST: Duration = Duration::from_secs(5);
/// Bytes of folder names in one remote command. Windows allows 32,767 characters in a command line.
const MOST_NAMES: usize = 16_000;

/// Paths are relative to the folder and use `/`. The folder itself is `""`.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    /// A folder, or a link to one.
    pub dir: bool,
    pub link: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub path: String,
    pub depth: usize,
    pub dir: bool,
    pub open: bool,
    /// Only the view of all files has this row.
    pub extra: bool,
}

impl Row {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

type Children = HashMap<String, Vec<Entry>>;
type Markers = HashMap<String, Arc<str>>;

/// Files below a folder, nearest first.
#[derive(Debug, Default, PartialEq)]
struct Below {
    files: Vec<String>,
    /// The search reached a file count or time limit.
    cut: bool,
}

/// Partial or complete file list for one view of the folder.
#[derive(Default)]
struct View {
    children: Children,
    /// Every file for the finder.
    files: Option<Below>,
    /// Why the last attempt to read `files` failed.
    error: Option<String>,
    /// Shown above the tree.
    message: Option<String>,
}

/// Pending Git and directory reads share one connection. TeX probes follow in batches.
#[derive(Default)]
struct Want {
    /// The list of Git, or the top folder without Git.
    list: bool,
    /// Individual directory listings as they appear on disk.
    folders: BTreeSet<String>,
    /// Every file below the folder. This is the only recursive search.
    below: bool,
}

/// A request that runs. Only one does at a time, so replies cannot overtake each other.
struct Request {
    number: u64,
    /// Outstanding requests.
    rest: Want,
    stop: Stop,
}

impl Drop for Request {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

struct Reply {
    request: u64,
    parts: Vec<Part>,
    last: bool,
}

enum Part {
    /// Every folder of a Git work tree, the root of the work tree, and a warning.
    Git(Children, Option<Location>, Option<&'static str>, Markers),
    /// The top folder if Git does not list it, or why nothing could be read.
    Top(Result<Vec<Entry>, String>),
    Folder(String, Result<Vec<Entry>, String>),
    /// Why the server returned no directory listings.
    Unread(String),
    Below(Result<Below, String>),
    Tex(Outputs),
}

pub struct Folder {
    root: Location,
    /// The folder is in a Git work tree.
    git: bool,
    /// Git worktree root, possibly an ancestor of the open folder.
    top: Option<Location>,
    markers: Markers,
    show_tex: bool,
    outputs: Outputs,
    jumps: Outputs,
    /// Files visible under Git and project rules, or all files outside Git.
    listed: View,
    /// All files in a Git worktree. The tree loads each folder as it opens.
    every: View,
    /// Show `every`. This choice applies only to Git worktrees and is never saved to disk.
    all: bool,
    open: HashSet<String>,
    rows: Vec<Row>,
    /// The finder needs a recursive listing of the open folder.
    finding: bool,
    /// Whether the current search has covered all files.
    searched: bool,
    /// Revision counter for `rows`.
    revision: u64,
    want: Want,
    request: Option<Request>,
    /// Counts the requests.
    requests: u64,
    wake: Arc<dyn Fn() + Send + Sync>,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
}

impl Folder {
    #[cfg(test)]
    pub fn open(root: Location, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::with_tex(root, wake, true)
    }

    pub fn with_tex(root: Location, wake: Arc<dyn Fn() + Send + Sync>, show_tex: bool) -> Self {
        let (tx, rx) = channel();
        let mut folder = Folder {
            root,
            git: false,
            top: None,
            markers: Markers::new(),
            show_tex,
            outputs: Outputs::new(),
            jumps: Outputs::new(),
            listed: View {
                message: Some(language::reading_files().to_owned()),
                ..View::default()
            },
            every: View::default(),
            all: false,
            open: HashSet::new(),
            rows: Vec::new(),
            finding: false,
            searched: false,
            revision: 0,
            want: Want::default(),
            request: None,
            requests: 0,
            wake,
            tx,
            rx,
        };
        folder.refresh();
        folder
    }

    pub fn root(&self) -> &Location {
        &self.root
    }

    /// Whether the folder is in a Git work tree.
    pub fn is_git(&self) -> bool {
        self.git
    }

    /// The root of the Git work tree, once the list has been read.
    pub fn top(&self) -> Option<&Location> {
        self.top.as_ref()
    }

    pub fn inclusion(&self, path: &str) -> Option<&str> {
        self.markers.get(path).map(AsRef::as_ref)
    }

    pub fn tex_output(&self, path: &str) -> Option<&str> {
        self.outputs.get(path).map(String::as_str)
    }

    pub fn show_tex(&mut self, show: bool) {
        self.show_tex = show;
        if !show {
            self.jumps.clear();
        }
        // The initial Git query may still be running with the previous preference.
        if self.git || self.waits(|want| want.list) {
            self.refresh();
        }
    }

    /// Recheck the path on disk, including intermediate links, before showing a new PDF.
    pub fn mapped_pdf(&mut self, source: &Location, pdf: &Location) {
        if !self.show_tex || !self.git {
            return;
        }
        let root = self.root.clone().normal();
        let Some(source) = crate::reference::below(&source.clone().normal(), &root) else {
            return;
        };
        let Some(pdf) = crate::reference::below(&pdf.clone().normal(), &root) else {
            return;
        };
        if self.listed.files.as_ref().is_some_and(|list| {
            list.files
                .binary_search_by_key(&by_name(&pdf), |f| by_name(f))
                .is_ok()
        }) {
            return;
        }
        if self.jumps.len() >= 24 {
            self.jumps.pop_first();
        }
        self.jumps.insert(pdf, source);
        self.refresh();
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn message(&self) -> Option<&str> {
        self.view().message.as_deref()
    }

    pub fn full_path(&self, path: &str) -> Location {
        self.root.join(path)
    }

    fn view(&self) -> &View {
        if self.all { &self.every } else { &self.listed }
    }

    /// Whether the tree and the finder show the files that the rules hide.
    pub fn shows_all(&self) -> bool {
        self.all
    }

    /// Toggle between all files and the filtered list in a Git worktree. Reuse cached lists when
    /// switching back.
    pub fn show_all(&mut self, all: bool) {
        if !self.git || self.all == all {
            return;
        }
        self.all = all;
        if all {
            let read = self.every.children.contains_key("");
            if !read && matches!(self.root, Location::Remote { .. }) {
                // A server takes long enough for the user to wonder.
                self.every.message = Some(language::reading_files().to_owned());
            }
            self.want_missing();
            if self.finding && !self.searched {
                self.searched = true;
                self.want.below = true;
            }
            self.ask();
        }
        self.arrange();
    }

    /// Reads the list again. Folders that are open stay open.
    pub fn refresh(&mut self) {
        self.stop();
        self.want.list = true;
        if !self.git {
            self.want.folders.extend(self.open.iter().cloned());
        } else if self.all {
            let open = &self.open;
            let shown = |folder: &str| folder.is_empty() || open.contains(folder);
            self.every.children.retain(|folder, _| shown(folder));
            self.want.folders.insert(String::new());
            self.want.folders.extend(self.open.iter().cloned());
        } else {
            // Read all files anew when the user next asks for them.
            self.every = View::default();
            self.searched = false;
            self.want.folders.clear();
        }
        self.ask();
    }

    /// Every file that the finder can show, once [`Self::find_files`] has read them. While it looks
    /// for all files, these are the files that the rules let through.
    pub fn files(&self) -> Option<&[String]> {
        let read = self.view().files.as_ref();
        let below = read.or(self.listed.files.as_ref())?;
        Some(&below.files)
    }

    pub fn files_error(&self) -> Option<&str> {
        self.view().error.as_deref()
    }

    /// Whether some files were left out.
    pub fn files_cut(&self) -> bool {
        self.view().files.as_ref().is_some_and(|below| below.cut)
    }

    /// Whether [`Self::files`] has a list for the current view, even if it is stale.
    pub fn has_files(&self) -> bool {
        self.view().files.is_some()
    }

    /// Whether a newer list of files is on its way.
    pub fn is_reading_files(&self) -> bool {
        match (self.git, self.all) {
            (true, true) => self.waits(|want| want.below),
            (true, false) => self.waits(|want| want.list),
            (false, _) => self.waits(|want| want.list || want.below),
        }
    }

    /// Whether anything is still being read.
    #[cfg(test)]
    pub fn is_busy(&self) -> bool {
        self.request.is_some()
    }

    fn waits(&self, what: impl Fn(&Want) -> bool) -> bool {
        what(&self.want) || self.request.as_ref().is_some_and(|r| what(&r.rest))
    }

    /// Whether this entry in [`Self::files`] appears only when the filter is off.
    pub fn is_extra(&self, file: &str) -> bool {
        let Some(listed) = self.listed.files.as_ref().filter(|_| self.all) else {
            return false;
        };
        let name = by_name(file);
        let found = listed.files.binary_search_by(|f| by_name(f).cmp(&name));
        found.is_err()
    }

    /// List files recursively. Keep the current list available until the new list is ready.
    pub fn find_files(&mut self) {
        self.finding = true;
        self.searched = self.all;
        let known = self.git || self.listed.children.contains_key("");
        self.want.below |= self.all || (known && !self.git);
        // Ask Git for files under the open folder before we know whether it is a worktree. Reuse
        // any request already in progress.
        self.want.list |= (self.git || !known) && !self.waits(|want| want.list);
        self.ask();
    }

    /// Stop a search that nobody waits for.
    pub fn stop_finding(&mut self) {
        self.finding = false;
        if self.request.as_ref().is_some_and(|r| r.rest.below) {
            self.stop();
            // It would only have been newer for the finder.
            self.want.list = false;
        }
        self.want.below = false;
        self.ask();
    }

    pub fn toggle(&mut self, path: &str) {
        if !self.open.remove(path) {
            self.open.insert(path.to_owned());
            if self.all {
                self.want_missing();
            }
            if (self.all || !self.git) && !self.waits(|want| want.folders.contains(path)) {
                self.want.folders.insert(path.to_owned());
            }
            self.ask();
        }
        self.arrange();
    }

    /// The view of all files needs the folders that are open and have not been read.
    fn want_missing(&mut self) {
        let open = self.open.iter().map(String::as_str);
        let missing = std::iter::once("").chain(open).filter(|&folder| {
            !self.every.children.contains_key(folder)
                && !self.waits(|want| want.folders.contains(folder))
        });
        let missing: Vec<String> = missing.map(str::to_owned).collect();
        self.want.folders.extend(missing);
    }

    /// Cancel the current request and queue any outstanding reads again.
    fn stop(&mut self) {
        if let Some(mut request) = self.request.take() {
            let mut rest = std::mem::take(&mut request.rest);
            self.want.list |= rest.list;
            self.want.below |= rest.below;
            self.want.folders.append(&mut rest.folders);
        }
    }

    /// Start pending reads unless a request is in progress. [`Self::poll`] retries in that case.
    fn ask(&mut self) {
        if self.request.is_some() {
            return;
        }
        let mut want = std::mem::take(&mut self.want);
        if let Location::Remote { .. } = self.root {
            let mut length = 0;
            let late = want.folders.iter().find(|folder| {
                let before = length;
                length += ssh::quote(folder).len() + 1;
                before > 0 && length > MOST_NAMES
            });
            if let Some(late) = late.cloned() {
                self.want.folders = want.folders.split_off(&late);
            }
        }
        if !want.list && !want.below && want.folders.is_empty() {
            return;
        }
        self.requests += 1;
        let stop = Stop::default();
        self.request = Some(Request {
            number: self.requests,
            rest: Want {
                list: want.list,
                folders: want.folders.clone(),
                below: want.below,
            },
            stop: stop.clone(),
        });
        let (request, root, every) = (self.requests, self.root.clone(), self.git);
        let tex = (want.list && self.show_tex).then(|| self.jumps.clone());
        // Keep the previous PDF list available during refresh and Ctrl+P searches.
        let first = self.outputs.is_empty();
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new()
            .name("list".into())
            .spawn(move || {
                let deliver = |parts, last| {
                    let reply = Reply {
                        request,
                        parts,
                        last,
                    };
                    if !stop.is_stopped() && tx.send(reply).is_ok() {
                        wake();
                    }
                };
                let send = |mut parts: Vec<Part>, last| {
                    if let Some(jumps) = &tex
                        && let Some(Part::Git(children, ..)) = parts.first()
                    {
                        let names = tex_sources(children);
                        if !names.is_empty() || !jumps.is_empty() {
                            // Git and explicit inclusions take precedence. Do not read maps
                            // just to decide whether to display an already visible PDF.
                            let visible: HashSet<_> = children
                                .values()
                                .flatten()
                                .filter(|e| {
                                    !e.dir
                                        && e.path
                                            .rsplit_once('.')
                                            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
                                })
                                .map(|e| visibility::key(&root, &e.path))
                                .collect();
                            if first {
                                deliver(std::mem::take(&mut parts), false);
                            }
                            parts.push(Part::Tex(visibility::find(
                                &root, &names, jumps, &visible, &stop,
                            )));
                        }
                    }
                    deliver(parts, last);
                };
                match &root {
                    Location::Local(root) => read(root, &want, every, &stop, send),
                    Location::Remote { host, path } => {
                        send(read_remote(host, path, &want, every, &stop), true);
                    }
                }
            });
        if let Err(e) = spawned {
            self.request = None;
            let message = Some(language::files_not_read(&e.to_string()));
            let view = if self.all {
                &mut self.every
            } else {
                &mut self.listed
            };
            view.error.clone_from(&message);
            view.message = message;
        }
    }

    /// Process pending directory listings and report whether the list changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(reply) = self.rx.try_recv() {
            // A canceled request can still have a reply in the queue.
            let Some(request) = &mut self.request else {
                continue;
            };
            if request.number != reply.request {
                continue;
            }
            changed = true;
            // A Git listing can arrive before TeX discovery or a recursive search.
            request.rest = Want {
                list: !reply.last && reply.parts.iter().any(|p| matches!(p, Part::Git(..))),
                below: request.rest.below
                    && !reply.last
                    && !reply.parts.iter().any(|p| matches!(p, Part::Below(..))),
                ..Want::default()
            };
            if reply.last {
                self.request = None;
            }
            if reply.parts.iter().any(|p| matches!(p, Part::Folder(..))) {
                self.on_disk().message = None;
            }
            for part in reply.parts {
                self.take(part);
            }
        }
        if changed {
            self.ask();
            self.arrange();
        }
        changed
    }

    /// The unfiltered view of the folders on disk.
    fn on_disk(&mut self) -> &mut View {
        if self.git {
            &mut self.every
        } else {
            &mut self.listed
        }
    }

    fn take(&mut self, part: Part) {
        match part {
            Part::Git(children, top, warning, markers) => {
                self.markers = markers;
                self.outputs.clear();
                if !self.git {
                    self.git = true;
                    self.want.folders.clear();
                    self.want.below = false;
                }
                self.top = top;
                self.listed = View {
                    files: Some(all(&children)),
                    message: warning.map(str::to_owned),
                    children,
                    error: None,
                };
            }
            Part::Top(Ok(entries)) => {
                if self.git {
                    // The folder has left Git, and with it the choice between two views.
                    self.git = false;
                    self.all = false;
                    self.top = None;
                    self.markers.clear();
                    self.outputs.clear();
                    self.jumps.clear();
                    self.every = View::default();
                    self.listed = View::default();
                    self.want.folders = self.open.iter().cloned().collect();
                }
                self.listed.message = None;
                self.listed.error = None;
                self.want.below |= self.finding;
                let open = &self.open;
                self.listed.children.retain(|path, _| open.contains(path));
                self.listed.children.insert(String::new(), entries);
            }
            Part::Top(Err(e)) => {
                self.listed.children.remove("");
                self.listed.error = Some(e.clone());
                self.listed.message = Some(e);
            }
            Part::Folder(path, Ok(entries)) => {
                self.on_disk().children.insert(path, entries);
            }
            Part::Folder(path, Err(e)) => {
                // An open folder may have been deleted; only the root matters then.
                let shown = path.is_empty() || self.rows.iter().any(|r| r.path == path);
                let view = self.on_disk();
                view.children.insert(path, Vec::new());
                if shown {
                    view.message = Some(e);
                }
            }
            Part::Unread(e) => self.on_disk().message = Some(e),
            Part::Tex(outputs) => self.add_outputs(outputs),
            Part::Below(Ok(mut below)) => {
                if let Some(listed) = self.listed.files.as_ref().filter(|_| self.git && below.cut) {
                    // The limits must not hide a file that the rules show.
                    let found: HashSet<&String> = below.files.iter().collect();
                    let missing = listed.files.iter().filter(|f| !found.contains(f));
                    let missing: Vec<String> = missing.cloned().collect();
                    below.files.extend(missing);
                }
                let view = self.on_disk();
                view.files = Some(below);
                view.error = None;
            }
            Part::Below(Err(e)) => {
                self.searched = false;
                self.on_disk().error = Some(e);
            }
        }
    }

    fn add_outputs(&mut self, outputs: Outputs) {
        if outputs.is_empty() {
            return;
        }
        let Some(files) = &mut self.listed.files else {
            return;
        };
        self.outputs = outputs;
        let added: Vec<_> = self.outputs.keys().cloned().collect();
        // Keep directory-only entries such as nested repositories in the Git tree.
        for (parent, entries) in tree(&added) {
            let rows = self.listed.children.entry(parent).or_default();
            for entry in entries {
                if !rows.iter().any(|r| r.path == entry.path) {
                    rows.push(entry);
                }
            }
            sort(rows);
        }
        files.files.extend(added);
        files.files.sort_by_cached_key(|f| by_name(f));
        if let Some(all) = &mut self.every.files {
            for name in self.outputs.keys() {
                if !all.files.contains(name) {
                    all.files.push(name.clone());
                }
            }
        }
    }

    fn arrange(&mut self) {
        let mut rows = Vec::new();
        self.add_rows("", 0, &mut rows);
        self.rows = rows;
        self.revision += 1;
    }

    fn add_rows(&self, folder: &str, depth: usize, rows: &mut Vec<Row>) {
        let listed = self.listed.children.get(folder);
        // Show known entries until the full directory listing arrives.
        let read = self.every.children.get(folder).filter(|_| self.all);
        let known: Option<HashSet<&str>> = read.map(|_| {
            let listed = listed.into_iter().flatten();
            listed.map(|e| e.path.as_str()).collect()
        });
        for entry in read.or(listed).into_iter().flatten() {
            // The view of all files must not lead out of the folder, as a link can.
            let dir = entry.dir && !(self.all && entry.link);
            let open = dir && self.open.contains(&entry.path);
            rows.push(Row {
                path: entry.path.clone(),
                depth,
                dir,
                open,
                extra: known.as_ref().is_some_and(|k| !k.contains(&*entry.path)),
            });
            if open {
                self.add_rows(&entry.path, depth + 1, rows);
            }
        }
    }
}

/// Read a local folder. `every` says that Git listed it before, and that all of its files are asked
/// for. Send what is ready before a recursive search.
fn read(root: &Path, want: &Want, every: bool, stop: &Stop, send: impl Fn(Vec<Part>, bool)) {
    let mut parts = Vec::new();
    if want.list {
        let list = git_files(root).unwrap_or_else(|| Part::Top(read_folder(root, "")));
        let same = matches!(list, Part::Git(..)) == every;
        parts.push(list);
        if !same {
            // The rest was meant for the other kind of folder.
            return send(parts, true);
        }
    }
    for path in &want.folders {
        let entries = read_folder(&root.join(path), path);
        parts.push(Part::Folder(
            path.clone(),
            entries.map(|e| visible(e, every)),
        ));
    }
    if want.below {
        if !parts.is_empty() {
            send(std::mem::take(&mut parts), false);
        }
        parts.push(Part::Below(below(root, every, MOST, LONGEST, stop)));
    }
    send(parts, true);
}

/// Leave out the data of Git, and the file that names their place in an added work tree.
fn visible(mut entries: Vec<Entry>, every: bool) -> Vec<Entry> {
    entries.retain(|e| !(every && is_git_data(&e.path)));
    entries
}

fn is_git_data(path: &str) -> bool {
    path.rsplit('/').next() == Some(".git")
}

/// Send the project file first so both local and SSH listings use the same JSON parser.
/// A missing file needs no reply. Replace raw NULs (invalid JSON) with another invalid
/// control character so a file cannot end the header or inject paths into the listing.
const LIST: &str = r#"
if top=$(git -c core.fsmonitor=false rev-parse --show-toplevel 2>/dev/null); then
    config=$top/.nunjari.jsonc
    limit=$2
    set --
    if [ ! -e "$config" ] && [ ! -L "$config" ]; then
        printf '\0'
    elif [ -f "$config" ] && [ ! -L "$config" ] && [ -r "$config" ]; then
        printf '+'
        head -c "$limit" "$config" | LC_ALL=C tr '\000' '\001'
        printf '\0'
        while IFS= read -r spec; do set -- "$@" "$spec"; done
    else
        printf 'error\0'
    fi
    printf 'git\0%s\0' "$top"
    git -c core.fsmonitor=false ls-files -z -co --exclude-standard || exit 1
    printf '\0'
    git -c core.fsmonitor=false ls-files -z -d || exit 1
    printf '\0'
    if [ "$#" -gt 0 ]; then
        git -c core.fsmonitor=false ls-files -z -oi --exclude-standard -- "$@" || exit 2
    fi
else
    printf '\0folder\0'
    find . -mindepth 1 -maxdepth 1 -printf '%y%Y%f\0'
    exit 0
fi"#;

/// Print the folders after the fourth argument. One character ends each of them and says whether it
/// could be read.
const FOLDERS: &str = r#"
every=$3 most=$4
shift 4
for folder do
    find "./$folder/" -mindepth 1 -maxdepth 1 -printf '%y%Y%f\0' 2>/dev/null &&
        printf '+\0' || printf -- '-\0'
done
[ "$most" ] || exit 0"#;

/// Run the remote equivalent of [`below`]. Each path follows its depth and a space. An empty path
/// indicates a timeout.
const BELOW: &str = r#"
{
    if [ "$every" ]; then
        timeout 5 find . -mindepth 1 -name .git -prune -o -xtype f -printf '%d %P\0' 2>/dev/null
    else
        timeout 5 find . -mindepth 1 -name '.*' -type d -prune -o -xtype f -printf '%d %P\0' 2>/dev/null
    fi
    [ $? = 124 ] && printf '0 \0'
} | head -z -n 200000 | sort -z -s -n -k 1,1 | head -z -n "$most""#;

/// Read everything over one connection. See [`read`].
fn read_remote(host: &str, root: &str, want: &Want, every: bool, stop: &Stop) -> Vec<Part> {
    let mut script = r#"cd -- "$1" || exit 1"#.to_owned();
    if want.list {
        // LIST replaces the arguments of its own shell only. Its exit code follows its output.
        script += &format!("\n({LIST}\n)\ncode=$?\n[ $code = 1 ] && exit 1\n");
        script += r"printf '\0%s\0' $code";
    }
    script += FOLDERS;
    script += BELOW;
    let max = (inclusions::LIMIT + 1).to_string();
    // An empty name signals a timeout. One extra file tells us whether the list exceeds the limit.
    let most = (MOST + 2).to_string();
    let mut args = vec![root, &max, if every { "every" } else { "" }];
    args.push(if want.below { &most } else { "" });
    args.extend(want.folders.iter().map(String::as_str));

    let mut warning = None;
    let mut patterns = Vec::new();
    let done = if want.list {
        let limit = inclusions::LIMIT + 2;
        ssh::run_with_reply(host, &script, &args, limit, stop, |header, input| {
            if let Some(bytes) = header.strip_prefix(b"+") {
                match inclusions::parse(bytes) {
                    Ok(specs) => {
                        patterns = specs;
                        for spec in &patterns {
                            writeln!(input, "{spec}")?;
                        }
                    }
                    Err(message) => warning = Some(message),
                }
            } else if !header.is_empty() {
                warning = Some(language::project_not_read());
            }
            Ok(())
        })
    } else {
        ssh::run_until(host, &script, &args, stop)
    };
    let done = done.and_then(|done| match done.code {
        0 => Ok(done.output),
        _ => Err(crate::command_error(
            language::folder_not_read(),
            &done.error,
        )),
    });
    let output = match done {
        Ok(output) => output,
        Err(e) => {
            let mut parts = Vec::new();
            if want.list {
                parts.push(Part::Top(Err(e.clone())));
            }
            if !want.folders.is_empty() {
                parts.push(Part::Unread(e.clone()));
            }
            if want.below {
                parts.push(Part::Below(Err(e)));
            }
            return parts;
        }
    };
    let output = String::from_utf8_lossy(&output);
    let mut names = output.split_terminator('\0');
    let mut parts = Vec::new();
    if want.list {
        let git = names.next() == Some("git");
        if git {
            let top = names.next().and_then(|top| Location::remote(host, top));
            let mut files: Vec<String> = list(&mut names);
            let deleted: HashSet<String> = list(&mut names);
            files.retain(|f| !deleted.contains(f));
            let included: Vec<String> = list(&mut names);
            let mut markers = Markers::new();
            if names.next() == Some("0") {
                if let Some(top) = &top {
                    let at = Location::remote(host, root).unwrap();
                    markers = inclusions::markers(&at, top, &patterns, &included);
                }
                files.extend(included.into_iter().filter(|p| inclusions::inside(p)));
            } else {
                warning = Some(language::inclusions_failed());
            }
            parts.push(Part::Git(tree(&files), top, warning, markers));
        } else {
            let entries = names.by_ref().take_while(|n| !n.is_empty());
            parts.push(Part::Top(Ok(remote_entries("", entries))));
            names.next();
        }
        if git != every {
            return parts;
        }
    }
    for path in &want.folders {
        let mut end = "";
        let entries = names.by_ref().take_while(|n| {
            end = n;
            n.len() > 1
        });
        let entries = remote_entries(path, entries);
        let entries = if end == "+" || !entries.is_empty() {
            Ok(visible(entries, every))
        } else {
            Err(format!("{}.", language::folder_not_read()))
        };
        parts.push(Part::Folder(path.clone(), entries));
    }
    if want.below {
        parts.push(Part::Below(Ok(remote_below(names))));
    }
    parts
}

/// Each name follows the type of the entry and the type that a link leads to.
fn remote_entries<'a>(folder: &str, names: impl Iterator<Item = &'a str>) -> Vec<Entry> {
    let entry = |name: &str| {
        let (kinds, name) = name.split_at_checked(2)?;
        Some(Entry {
            path: join(folder, name),
            dir: kinds.ends_with('d'),
            link: kinds.starts_with('l'),
        })
    };
    let mut entries: Vec<Entry> = names.filter_map(entry).collect();
    sort(&mut entries);
    entries
}

fn remote_below<'a>(names: impl Iterator<Item = &'a str>) -> Below {
    let mut below = Below::default();
    for line in names {
        match line.split_once(' ') {
            Some((_, "")) => below.cut = true,
            Some((_, file)) => below.files.push(file.to_owned()),
            None => {}
        }
    }
    below.cut |= below.files.len() > MOST;
    below.files.truncate(MOST);
    below
}

/// The files of a work tree in the order of their paths.
fn all(children: &Children) -> Below {
    let mut files: Vec<String> = children
        .values()
        .flatten()
        .filter(|e| !e.dir)
        .map(|e| e.path.clone())
        .collect();
    files.sort_by_cached_key(|f| by_name(f));
    Below { files, cut: false }
}

/// Orders names without regard to case.
fn by_name(path: &str) -> (String, String) {
    (path.to_lowercase(), path.to_owned())
}

/// Traverse directories breadth-first from `root`. Do not follow links, to avoid cycles. Skip Git's
/// own data if `every`, and all directories whose names start with a dot otherwise.
fn below(
    root: &Path,
    every: bool,
    most: usize,
    longest: Duration,
    stop: &Stop,
) -> Result<Below, String> {
    let start = Instant::now();
    let mut below = Below::default();
    let mut folders = VecDeque::from([String::new()]);
    while let Some(folder) = folders.pop_front() {
        if stop.is_stopped() {
            break;
        }
        let entries = match read_folder(&root.join(&folder), &folder) {
            Ok(entries) => visible(entries, every),
            Err(e) if folder.is_empty() => return Err(e),
            // Skip unreadable subfolders.
            Err(_) => continue,
        };
        for entry in entries {
            let name = entry.path.rsplit('/').next().unwrap_or_default();
            if !entry.dir {
                below.files.push(entry.path);
            } else if !entry.link && (every || !name.starts_with('.')) {
                folders.push_back(entry.path);
            }
        }
        let late = start.elapsed() > longest && !folders.is_empty();
        if below.files.len() > most || late {
            below.files.truncate(most);
            below.cut = true;
            break;
        }
    }
    Ok(below)
}

/// The names up to an empty one.
fn list<'a, T: FromIterator<String>>(names: &mut impl Iterator<Item = &'a str>) -> T {
    names
        .take_while(|n| !n.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Ask Git for the normal list first. An invalid project file must not make us
/// fall back to an unfiltered directory listing.
fn git_files(root: &Path) -> Option<Part> {
    let git = || {
        let mut command = Command::new("git");
        command
            .args(["-c", "core.fsmonitor=false", "-C"])
            .arg(root)
            .args(["ls-files", "-z", "--exclude-standard"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        command
    };
    let output = git()
        .arg("-co")
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let top = work_tree(root);
    let mut files: Vec<String> = output
        .stdout
        .split(|&b| b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        // The index also names files that have been deleted.
        .filter(|p| root.join(p).symlink_metadata().is_ok())
        .collect();
    let mut warning = None;
    let mut markers = Markers::new();
    if let Some(at @ Location::Local(path)) = &top {
        match inclusions::local(path) {
            Ok(specs) if !specs.is_empty() => {
                match git().args(["-oi", "--"]).args(&specs).output() {
                    Ok(extra) if extra.status.success() => {
                        let included: Vec<_> = String::from_utf8_lossy(&extra.stdout)
                            .split_terminator('\0')
                            .filter(|p| inclusions::inside(p))
                            .map(str::to_owned)
                            .collect();
                        markers = inclusions::markers(
                            &Location::Local(root.to_owned()),
                            at,
                            &specs,
                            &included,
                        );
                        files.extend(included);
                    }
                    _ => warning = Some(language::inclusions_failed()),
                }
            }
            Ok(_) => {}
            Err(message) => warning = Some(message),
        }
    }
    Some(Part::Git(tree(&files), top, warning, markers))
}

/// Probe at copy time. The file may be ignored, or have changed since the last listing.
pub fn has_visibility_config(root: &Location) -> Result<bool, ()> {
    match root {
        Location::Local(dir) => {
            let Some(Location::Local(top)) = work_tree(dir) else {
                return Ok(false);
            };
            match top.join(inclusions::FILE).symlink_metadata() {
                Ok(meta) if meta.is_file() => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                _ => Err(()),
            }
        }
        Location::Remote { host, path } => {
            let script = r#"cd -- "$1" || exit 2
top=$(git -c core.fsmonitor=false rev-parse --show-toplevel 2>/dev/null) || exit 1
file=$top/$2
[ -x "$top" ] && [ ! -L "$file" ] || exit 2
[ -e "$file" ] || exit 1
[ -f "$file" ] || exit 2"#;
            match ssh::run(host, script, &[path, inclusions::FILE])
                .map_err(|_| ())?
                .code
            {
                0 => Ok(true),
                1 => Ok(false),
                _ => Err(()),
            }
        }
    }
}

/// The closest folder with `.git`, which is a file in a submodule or an added work tree.
fn work_tree(folder: &Path) -> Option<Location> {
    let mut above = folder.ancestors();
    let top = above.find(|f| f.join(".git").exists())?;
    Some(Location::Local(top.to_owned()))
}

fn read_folder(folder: &Path, path: &str) -> Result<Vec<Entry>, String> {
    let error = |e| format!("{}: {e}", language::folder_not_read());
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(error)?.flatten() {
        // Windows reports a directory junction as a link too.
        let kind = entry.file_type().ok();
        let link = kind.is_some_and(|k| k.is_symlink());
        entries.push(Entry {
            path: join(path, &entry.file_name().to_string_lossy()),
            dir: if link {
                entry.path().is_dir()
            } else {
                kind.is_some_and(|k| k.is_dir())
            },
            link,
        });
    }
    sort(&mut entries);
    Ok(entries)
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// Folders first, then by name without regard to case.
fn sort(entries: &mut [Entry]) {
    entries.sort_by_cached_key(|e| (!e.dir, e.path.to_lowercase(), e.path.clone()));
}

/// Keep the file cap deterministic even though the tree uses a hash map.
fn tex_sources(children: &Children) -> Vec<String> {
    let mut names = children
        .values()
        .flatten()
        .filter(|e| {
            !e.dir
                && e.path
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("tex"))
        })
        .map(|e| &e.path)
        .collect::<Vec<_>>();
    names.sort_by_key(|p| (p.matches('/').count(), *p));
    names
        .into_iter()
        .take(visibility::MAX_SOURCES)
        .cloned()
        .collect()
}

/// Groups file paths by folder.
fn tree(files: &[String]) -> Children {
    // The value says whether the path is a folder; the map removes duplicates.
    let mut all: BTreeMap<&str, bool> = BTreeMap::new();
    for file in files {
        // A trailing slash marks another repository inside this one.
        let nested = file.ends_with('/');
        let file = file.trim_end_matches('/');
        *all.entry(file).or_default() |= nested;
        let mut rest = file;
        while let Some((parent, _)) = rest.rsplit_once('/') {
            all.insert(parent, true);
            rest = parent;
        }
    }
    let mut children = Children::from([(String::new(), Vec::new())]);
    for (path, dir) in all {
        let parent = path.rsplit_once('/').map_or("", |(p, _)| p);
        children.entry(parent.to_owned()).or_default().push(Entry {
            path: path.to_owned(),
            dir,
            link: false,
        });
    }
    for entries in children.values_mut() {
        sort(entries);
    }
    children
}

#[cfg(test)]
pub mod tests {
    use std::time::Duration;

    use super::*;
    use crate::render::tests::TempDir;

    fn names(folder: &Folder) -> Vec<String> {
        let mark = |r: &Row| if r.dir { "/" } else { "" };
        folder
            .rows()
            .iter()
            .map(|r| format!("{}{}{}", " ".repeat(r.depth), r.name(), mark(r)))
            .collect()
    }

    fn open(root: &Path) -> (Folder, Receiver<()>) {
        let (tx, rx) = channel();
        let wake = Arc::new(move || tx.send(()).unwrap_or_default());
        (Folder::open(Location::Local(root.to_owned()), wake), rx)
    }

    fn wait(folder: &mut Folder, rx: &Receiver<()>) {
        rx.recv_timeout(Duration::from_secs(10)).expect("a list");
        folder.poll();
    }

    #[test]
    fn reads_a_plain_folder_one_level_at_a_time() {
        let dir = TempDir::new("list 목록");
        std::fs::create_dir(dir.0.join("절")).unwrap();
        std::fs::write(dir.0.join("절/서론.tex"), "").unwrap();
        std::fs::write(dir.0.join("B.md"), "").unwrap();
        std::fs::write(dir.0.join("a.pdf"), "").unwrap();
        let (mut folder, rx) = open(&dir.0);
        wait(&mut folder, &rx);
        assert_eq!(folder.top(), None);
        assert_eq!(names(&folder), ["절/", "a.pdf", "B.md"]);
        folder.toggle("절");
        wait(&mut folder, &rx);
        assert_eq!(names(&folder), ["절/", " 서론.tex", "a.pdf", "B.md"]);
        assert_eq!(
            folder.full_path("절/서론.tex"),
            Location::Local(dir.0.join("절").join("서론.tex"))
        );
        folder.toggle("절");
        assert_eq!(names(&folder), ["절/", "a.pdf", "B.md"]);
    }

    #[test]
    fn finds_the_files_below_a_plain_folder() {
        let dir = TempDir::new("below");
        for folder in ["절/깊은 곳", ".git", ".vscode"] {
            std::fs::create_dir_all(dir.0.join(folder)).unwrap();
        }
        for file in [
            "b.md",
            "절/깊은 곳/c.tex",
            "절/a.tex",
            ".vscode/x.json",
            ".env",
        ] {
            std::fs::write(dir.0.join(file), "").unwrap();
        }
        let (mut folder, rx) = open(&dir.0);
        // Before we know whether this is a Git worktree.
        folder.find_files();
        while folder.files().is_none() {
            wait(&mut folder, &rx);
        }
        let files = [".env", "b.md", "절/a.tex", "절/깊은 곳/c.tex"];
        assert_eq!(folder.files().unwrap(), files);
        assert!(!folder.files_cut());
        // A new file is found the next time.
        std::fs::write(dir.0.join("d.md"), "").unwrap();
        folder.find_files();
        while folder.files().unwrap().len() == 4 {
            wait(&mut folder, &rx);
        }
        assert!(folder.files().unwrap().contains(&"d.md".to_owned()));
        let stop = Stop::default();
        let cut = below(&dir.0, false, 2, LONGEST, &stop).unwrap();
        assert_eq!((cut.files.len(), cut.cut), (2, true));
        let error = below(&dir.0.join("없음"), false, 2, LONGEST, &stop).unwrap_err();
        assert!(error.contains("읽을 수 없습니다"), "{error}");
    }

    #[test]
    fn git_inclusions_are_shared_by_the_tree_and_file_finder() {
        let dir = TempDir::new("git 목록");
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .current_dir(&dir.0)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        git(&["init", "-q"]);
        let write = |name: &str, body: &str| std::fs::write(dir.0.join(name), body).unwrap();
        std::fs::create_dir_all(dir.0.join("결과/run 1")).unwrap();
        write(".gitignore", "*.pdf\n결과/\n.nunjari.jsonc\n");
        for file in [
            "tracked.pdf",
            "원고.pdf",
            "결과/a.sol",
            "결과/run 1/b.sol",
            "결과/run 1/b.log",
        ] {
            write(file, "");
        }
        git(&["add", "-f", "tracked.pdf"]);
        let (mut folder, rx) = open(&dir.0);
        wait(&mut folder, &rx);
        assert_eq!(names(&folder), [".gitignore", "tracked.pdf"]);
        assert_eq!(folder.files().unwrap(), [".gitignore", "tracked.pdf"]);
        assert!(!dir.0.join(".nunjari.jsonc").exists());

        // An ignored config still works. Overlapping patterns must not duplicate rows.
        write(
            ".nunjari.jsonc",
            r#"{"fileScanInclusions":["*.pdf","결과/**/*.sol","결과/run 1/b.sol"]}"#,
        );
        folder.find_files();
        wait(&mut folder, &rx);
        assert_eq!(folder.message(), None);
        assert_eq!(
            folder.files().unwrap(),
            [
                ".gitignore",
                "tracked.pdf",
                "결과/a.sol",
                "결과/run 1/b.sol",
                "원고.pdf"
            ]
        );
        assert_eq!(folder.inclusion("tracked.pdf"), None);
        assert_eq!(folder.inclusion("원고.pdf"), Some("*.pdf"));
        assert_eq!(folder.inclusion("결과"), None);
        assert_eq!(folder.inclusion("결과/run 1/b.sol"), Some("결과/**/*.sol"));
        folder.toggle("결과");
        folder.toggle("결과/run 1");
        assert_eq!(
            names(&folder),
            [
                "결과/",
                " run 1/",
                "  b.sol",
                " a.sol",
                ".gitignore",
                "tracked.pdf",
                "원고.pdf"
            ]
        );

        let (mut inner, inner_rx) = open(&dir.0.join("결과/run 1"));
        wait(&mut inner, &inner_rx);
        assert_eq!(inner.top(), Some(&Location::Local(dir.0.clone())));
        assert_eq!(names(&inner), ["b.sol"]);
        assert_eq!(inner.files().unwrap(), ["b.sol"]);
        assert_eq!(inner.inclusion("b.sol"), Some("결과/**/*.sol"));

        write(".nunjari.jsonc", r#"{"fileScanInclusions":["결과/**"]}"#);
        folder.refresh();
        wait(&mut folder, &rx);
        assert_eq!(folder.inclusion("결과"), Some("결과/**"));
        assert_eq!(folder.inclusion("결과/run 1/b.sol"), None);
        assert_eq!(folder.inclusion("원고.pdf"), None);

        write(
            ".nunjari.jsonc",
            r#"{"fileScanInclusions":["*.pdf", "../outside"]}"#,
        );
        folder.refresh();
        wait(&mut folder, &rx);
        assert_eq!(folder.message(), Some(language::invalid_inclusions()));
        assert_eq!(folder.inclusion("결과"), None);
        assert_eq!(folder.files().unwrap(), [".gitignore", "tracked.pdf"]);

        std::fs::remove_file(dir.0.join(".nunjari.jsonc")).unwrap();
        folder.refresh();
        wait(&mut folder, &rx);
        assert_eq!(folder.message(), None);
        assert_eq!(names(&folder), [".gitignore", "tracked.pdf"]);
    }

    /// A repository whose rules hide some files, as in docs/file-visibility.md.
    pub fn project(root: &Path) {
        let git = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["init", "-q"])
            .status();
        assert!(git.unwrap().success());
        let folders = [
            ".github",
            ".venv",
            "build",
            "output/run 01",
            "output/run02",
            "target/debug/깊은 곳",
        ];
        for folder in folders {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let config = r#"{"fileScanInclusions":["build/*.pdf","output/**/*.sol"]}"#;
        for (file, text) in [
            (".gitignore", "*.pdf\nbuild/\noutput/\ntarget/\n.venv/\n"),
            (".nunjari.jsonc", config),
            ("main.tex", "main"),
            ("main.pdf", ""),
            ("build/paper.pdf", ""),
            ("build/paper.aux", ""),
            ("output/run 01/result.sol", "optimal"),
            ("output/run 01/debug.log", "log"),
            ("output/run 01/한글 [x]#1 & 'y'.log", "log"),
            ("output/run02/result.sol", ""),
            ("target/debug/깊은 곳/a.o", ""),
            (".venv/pyvenv.cfg", ""),
        ] {
            std::fs::write(root.join(file), text).unwrap();
        }
    }

    /// Rows with a `*` next to files visible only in the unfiltered view.
    fn marked(folder: &Folder) -> Vec<String> {
        let mark = |r: &Row| if r.extra { "*" } else { "" };
        let rows = names(folder).into_iter().zip(folder.rows());
        rows.map(|(name, r)| format!("{}{name}", mark(r))).collect()
    }

    /// Handles every reply until no request runs.
    fn settle(folder: &mut Folder, rx: &Receiver<()>) {
        while folder.request.is_some() {
            wait(folder, rx);
        }
    }

    #[test]
    fn tex_outputs_merge_with_rules_and_follow_rebuilds() {
        let dir = TempDir::new("tex 목록");
        let root = &dir.0;
        project(root);
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        write(".latexmkrc", "$out_dir = 'build';\n$aux_dir = 'output';");
        write("build/main.pdf", "");
        write("build/renamed.pdf", "");
        write("output/renamed.synctex.gz", "");
        write("build/unrelated.pdf", "");
        write("build/main.log", "");
        write(
            ".nunjari.jsonc",
            r#"{"fileScanInclusions":["build/main.log","build/main.pdf"]}"#,
        );
        let (mut f, rx) = open(root);
        f.show_tex(false);
        settle(&mut f, &rx);
        assert!(f.outputs.is_empty());
        f.show_tex(true);
        settle(&mut f, &rx);
        f.toggle("build");
        let file = "build/renamed.pdf";
        assert_eq!(f.tex_output(file), Some(".latexmkrc"));
        assert_eq!(f.tex_output("build/main.pdf"), None);
        assert_eq!(f.inclusion("build/main.pdf"), Some("build/main.pdf"));
        assert!(f.inclusion("build/main.log").is_some());
        assert!(
            !f.files()
                .unwrap()
                .iter()
                .any(|p| p == "build/unrelated.pdf")
        );
        f.show_all(true);
        settle(&mut f, &rx);
        assert!(!f.is_extra(file) && f.is_extra("build/unrelated.pdf"));
        assert!(f.rows().iter().any(|r| r.path == file && !r.extra));
        f.show_all(false);
        write(".nunjari.jsonc", "{");
        f.refresh();
        settle(&mut f, &rx);
        assert_eq!(f.message(), Some(language::invalid_inclusions()));
        assert_eq!(f.tex_output("build/main.pdf"), Some(".latexmkrc"));
        assert!(f.tex_output(file).is_some());
        std::fs::remove_file(root.join(file)).unwrap();
        f.find_files();
        settle(&mut f, &rx);
        assert!(f.tex_output(file).is_none());
        assert!(!f.files().unwrap().iter().any(|p| p == file));
        write(".nunjari.jsonc", r#"{"fileScanInclusions":["build/**"]}"#);
        f.refresh();
        settle(&mut f, &rx);
        assert_eq!(f.inclusion("build"), Some("build/**"));
        assert!(f.tex_output("build/main.pdf").is_none());
    }

    #[test]
    fn tex_outputs_match_recorders_and_named_jobs_inside_the_open_folder() {
        let dir = TempDir::new("tex jobs");
        project(&dir.0);
        let sub = dir.0.join("원고");
        for name in ["build", "plots", ".vscode", "body", "extra"] {
            std::fs::create_dir_all(sub.join(name)).unwrap();
        }
        let write = |name: &str, text: &str| std::fs::write(sub.join(name), text).unwrap();
        write("main.tex", "\\documentclass{article}");
        write("supp.tex", "\\documentclass{article}");
        write("body/Body.pdf", "");
        write("extra/Appendix.pdf", "");
        write("plots/run-07.pdf", "");
        write("plots/stale.pdf", "");
        write(
            "build/job.fls",
            "PWD ..\r\nINPUT main.tex\r\nOUTPUT plots/run-07.pdf\r\n",
        );
        write(
            "build/other.fls",
            "PWD ..\nINPUT ../main.tex\nOUTPUT plots/stale.pdf\n",
        );
        write(
            "build/outside.fls",
            "PWD ..\nINPUT main.tex\nOUTPUT ../main.pdf\n",
        );
        write(
            ".vscode/settings.json",
            r#"{
            "latex-workshop.latex.tools": [
                {"args":["-output-directory=body","-jobname=Body","main.tex"]},
                {"args":["-outdir=extra","-jobname=Appendix","supp.tex"]},
                {"args":["-outdir=../","-jobname=main","main.tex"]},
            ]
        }"#,
        );
        let (mut f, rx) = open(&sub);
        settle(&mut f, &rx);
        assert_eq!(f.outputs.len(), 3, "{:?}", f.outputs);
        assert_eq!(f.tex_output("plots/run-07.pdf"), Some("build/job.fls"));
        for file in ["body/Body.pdf", "extra/Appendix.pdf"] {
            assert_eq!(f.tex_output(file), Some(".vscode/settings.json"));
        }
        write("plots/new.pdf", "");
        f.mapped_pdf(
            &Location::Local(sub.join("main.tex")),
            &Location::Local(sub.join("plots/new.pdf")),
        );
        settle(&mut f, &rx);
        assert_eq!(f.tex_output("plots/new.pdf"), Some("main.tex"));
        f.show_tex(false);
        settle(&mut f, &rx);
        assert!(f.outputs.is_empty());
        assert!(!f.files().unwrap().iter().any(|p| p.ends_with(".pdf")));
    }

    #[test]
    fn tex_outputs_disambiguate_pairs_and_preserve_tracked_pdfs() {
        use std::io::Write;
        let dir = TempDir::new("tex maps");
        project(&dir.0);
        let root = &dir.0;
        std::fs::write(root.join(".nunjari.jsonc"), "{}").unwrap();
        std::fs::write(
            root.join(".latexmkrc"),
            "$out_dir='build';\n$aux_dir='output';",
        )
        .unwrap();
        for (name, source) in [
            ("report", "main.tex"),
            ("paper", "other.tex"),
            ("tracked", "main.tex"),
        ] {
            std::fs::write(root.join(format!("build/{name}.pdf")), "").unwrap();
            let file =
                std::fs::File::create(root.join(format!("output/{name}.synctex.gz"))).unwrap();
            let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
            write!(gz, "SyncTeX Version:1\nInput:1:./{source}\nContent:\n").unwrap();
            gz.finish().unwrap();
        }
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["add", "-f", "build/tracked.pdf"])
                .status()
                .unwrap()
                .success()
        );
        let (mut f, rx) = open(root);
        settle(&mut f, &rx);
        assert_eq!(
            f.tex_output("build/report.pdf"),
            Some("output/report.synctex.gz")
        );
        assert_eq!(f.tex_output("build/tracked.pdf"), None);
        assert_eq!(
            f.files()
                .unwrap()
                .iter()
                .filter(|p| p.ends_with(".pdf"))
                .count(),
            2
        );
        f.refresh();
        f.show_tex(false);
        settle(&mut f, &rx);
        assert!(f.outputs.is_empty());
        assert!(f.files().unwrap().iter().any(|p| p == "build/tracked.pdf"));
    }

    #[test]
    fn all_files_are_shown_one_folder_at_a_time() {
        let dir = TempDir::new("all files 전체");
        project(&dir.0);
        let (mut folder, rx) = open(&dir.0);
        settle(&mut folder, &rx);
        assert!(folder.is_git() && !folder.shows_all());
        for path in ["build", "output", "output/run 01", "output/run02"] {
            folder.toggle(path);
        }
        assert_eq!(folder.requests, 1, "Git has listed every folder");
        let rules = [
            "build/",
            " paper.pdf",
            "output/",
            " run 01/",
            "  result.sol",
            " run02/",
            "  result.sol",
            ".gitignore",
            ".nunjari.jsonc",
            "main.tex",
        ];
        assert_eq!(marked(&folder), rules);
        let listed = folder.rows().to_vec();
        let files = folder.files().unwrap().to_vec();

        folder.show_all(true);
        // The tree stays as it is until the folders have been read.
        assert_eq!(names(&folder), rules);
        settle(&mut folder, &rx);
        assert_eq!(folder.requests, 2);
        let every = [
            "*.github/",
            "*.venv/",
            "build/",
            "* paper.aux",
            " paper.pdf",
            "output/",
            " run 01/",
            "*  debug.log",
            "  result.sol",
            "*  한글 [x]#1 & 'y'.log",
            " run02/",
            "  result.sol",
            "*target/",
            ".gitignore",
            ".nunjari.jsonc",
            "*main.pdf",
            "main.tex",
        ];
        assert_eq!(marked(&folder), every);
        // Only open folders have been read.
        let mut read: Vec<&str> = folder.every.children.keys().map(String::as_str).collect();
        read.sort_unstable();
        let open = ["", "build", "output", "output/run 01", "output/run02"];
        assert_eq!(read, open);
        assert!(folder.every.files.is_none());
        assert!(folder.is_git());
        assert_eq!(folder.top(), Some(&Location::Local(dir.0.clone())));

        folder.toggle("target");
        settle(&mut folder, &rx);
        assert!(marked(&folder).contains(&"* debug/".to_owned()));
        assert!(!folder.every.children.contains_key("target/debug"));

        // Going back and forth needs no request.
        let requests = folder.requests;
        folder.show_all(false);
        assert_eq!(folder.rows(), listed);
        assert_eq!(folder.files().unwrap(), files);
        folder.show_all(true);
        assert!(marked(&folder).contains(&"* debug/".to_owned()));
        assert_eq!(folder.requests, requests);

        // A refresh reads both lists, and the open folders only.
        std::fs::write(dir.0.join("new.md"), "").unwrap();
        std::fs::write(dir.0.join("output/run02/new.log"), "").unwrap();
        folder.refresh();
        settle(&mut folder, &rx);
        assert_eq!(folder.requests, requests + 1);
        let rows = marked(&folder);
        assert!(rows.contains(&"new.md".to_owned()), "{rows:?}");
        assert!(rows.contains(&"*  new.log".to_owned()), "{rows:?}");
        folder.show_all(false);
        assert!(names(&folder).contains(&"new.md".to_owned()));
        assert!(!names(&folder).contains(&"  new.log".to_owned()));
    }

    #[test]
    fn the_finder_searches_all_files_only_when_asked() {
        let dir = TempDir::new("find all");
        project(&dir.0);
        let (mut folder, rx) = open(&dir.0);
        settle(&mut folder, &rx);
        folder.find_files();
        settle(&mut folder, &rx);
        assert_eq!(folder.files().unwrap().len(), 6);
        folder.show_all(true);
        assert!(folder.is_reading_files() && !folder.has_files());
        // Meanwhile it offers what the rules show.
        assert_eq!(folder.files().unwrap().len(), 6);
        settle(&mut folder, &rx);
        assert!(folder.has_files() && !folder.is_reading_files());
        let mut files = folder.files().unwrap().to_vec();
        files.sort_unstable();
        assert_eq!(
            files,
            [
                ".gitignore",
                ".nunjari.jsonc",
                ".venv/pyvenv.cfg",
                "build/paper.aux",
                "build/paper.pdf",
                "main.pdf",
                "main.tex",
                "output/run 01/debug.log",
                "output/run 01/result.sol",
                "output/run 01/한글 [x]#1 & 'y'.log",
                "output/run02/result.sol",
                "target/debug/깊은 곳/a.o"
            ]
        );
        for (file, extra) in [("main.pdf", true), ("main.tex", false)] {
            assert_eq!(folder.is_extra(file), extra, "{file}");
        }
        assert!(!folder.is_extra("build/paper.pdf") && folder.is_extra("build/paper.aux"));

        // While the finder is open, one search is enough.
        let requests = folder.requests;
        for all in [false, true, false, true] {
            folder.show_all(all);
        }
        assert_eq!(folder.requests, requests);
        folder.show_all(false);
        assert_eq!(folder.files().unwrap().len(), 6);
        assert!(!folder.is_extra("main.pdf"));
        // Reopening the finder starts a new search and refreshes the Git list.
        folder.stop_finding();
        folder.show_all(true);
        std::fs::write(dir.0.join("new.md"), "").unwrap();
        folder.find_files();
        settle(&mut folder, &rx);
        assert_eq!(folder.requests, requests + 1);
        assert!(folder.files().unwrap().contains(&"new.md".to_owned()));
        assert!(!folder.is_extra("new.md"));
    }

    /// Changing one's mind must neither pile up requests nor bring an old list back.
    #[test]
    fn only_the_last_choice_counts() {
        let dir = TempDir::new("quick");
        project(&dir.0);
        let (mut folder, rx) = open(&dir.0);
        settle(&mut folder, &rx);
        let rules = names(&folder);
        folder.find_files();
        for all in [true, false, true, false, true, false] {
            folder.show_all(all);
        }
        // Get the Git list first, then all remaining files in one request.
        assert_eq!(folder.requests, 2);
        settle(&mut folder, &rx);
        assert_eq!(folder.requests, 3);
        assert_eq!(names(&folder), rules);
        assert_eq!(folder.files().unwrap().len(), 6);
        folder.show_all(true);
        settle(&mut folder, &rx);
        assert_eq!(folder.requests, 3);
        assert_eq!(folder.files().unwrap().len(), 12);

        // Closing the finder cancels the search and discards late replies.
        folder.find_files();
        let stop = folder.request.as_ref().unwrap().stop.clone();
        folder.stop_finding();
        assert!(stop.is_stopped() && folder.request.is_none());
        let late = Reply {
            request: folder.requests,
            parts: vec![Part::Below(Ok(Below::default()))],
            last: true,
        };
        folder.tx.send(late).unwrap();
        assert!(!folder.poll());
        assert_eq!(folder.files().unwrap().len(), 12);
        // A refresh replaces the one before it.
        folder.refresh();
        let first = folder.request.as_ref().unwrap().stop.clone();
        folder.refresh();
        assert!(first.is_stopped());
        settle(&mut folder, &rx);
        assert_eq!(folder.every.children.len(), 1);
        // With the rules, a refresh does not read all files that were asked for before.
        folder.show_all(false);
        folder.refresh();
        folder.show_all(true);
        folder.show_all(false);
        settle(&mut folder, &rx);
        assert!(folder.every.children.contains_key(""));
        folder.toggle("target");
        folder.show_all(true);
        folder.show_all(false);
        folder.refresh();
        settle(&mut folder, &rx);
        assert!(folder.every.children.is_empty());
        folder.toggle("target");
        // Folders that were asked for are not forgotten when a search ends early.
        folder.finding = true;
        folder.show_all(true);
        assert!(folder.request.as_ref().unwrap().rest.below);
        folder.stop_finding();
        settle(&mut folder, &rx);
        assert!(folder.every.children.contains_key("") && !folder.waits(|w| w.below));
        // Opening a different folder cancels pending reads for the previous folder.
        folder.find_files();
        let stop = folder.request.as_ref().unwrap().stop.clone();
        drop(folder);
        assert!(stop.is_stopped());
    }

    #[test]
    fn all_files_never_lead_out_of_the_folder() {
        let dir = TempDir::new("links");
        let (root, outside) = (dir.0.join("repo"), dir.0.join("outside"));
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "").unwrap();
        std::fs::write(root.join("a/b.txt"), "").unwrap();
        project(&root);
        let junction = |link: &Path, to: &Path| {
            let done = Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(link.to_str().unwrap().replace('/', r"\"))
                .arg(to)
                .stdout(Stdio::null())
                .status();
            assert!(done.unwrap().success());
        };
        junction(&root.join("away"), &outside);
        junction(&root.join("a/loop"), &root);
        let (mut folder, rx) = open(&root);
        settle(&mut folder, &rx);
        folder.find_files();
        folder.show_all(true);
        settle(&mut folder, &rx);
        let files = folder.files().unwrap();
        assert!(files.contains(&"a/b.txt".to_owned()), "{files:?}");
        assert!(
            !files
                .iter()
                .any(|f| f.contains("secret") || f.contains("loop"))
        );
        folder.stop_finding();
        folder.toggle("a");
        settle(&mut folder, &rx);
        // The links have rows, but do not open as folders.
        for link in ["away", "a/loop"] {
            let row = folder.rows().iter().find(|r| r.path == link);
            assert!(!row.expect(link).dir, "{link}");
        }
        // Without Git, a linked folder still opens as one.
        std::fs::rename(root.join(".git"), dir.0.join("git")).unwrap();
        folder.refresh();
        settle(&mut folder, &rx);
        assert!(!folder.is_git() && !folder.shows_all());
        folder.toggle("away");
        settle(&mut folder, &rx);
        assert!(names(&folder).contains(&" secret.txt".to_owned()));
        std::fs::remove_dir(root.join("away")).unwrap();
        std::fs::remove_dir(root.join("a/loop")).unwrap();
    }

    #[test]
    fn a_choice_exists_only_in_a_work_tree() {
        let dir = TempDir::new("choice");
        let root = dir.0.join("repo");
        std::fs::create_dir(&root).unwrap();
        project(&root);
        // A folder without Git.
        let (mut plain, rx) = open(&dir.0);
        settle(&mut plain, &rx);
        plain.show_all(true);
        assert!(!plain.is_git() && !plain.shows_all());
        assert_eq!(marked(&plain), ["repo/"]);
        plain.toggle("repo");
        settle(&mut plain, &rx);
        assert!(names(&plain).contains(&" .git/".to_owned()));

        // A subfolder, an empty folder that Git ignores, and an added work tree, where `.git` is
        // a file.
        let inner = |path: &str| {
            let (mut folder, rx) = open(&root.join(path));
            settle(&mut folder, &rx);
            let rules = marked(&folder);
            folder.show_all(true);
            settle(&mut folder, &rx);
            assert!(folder.is_git());
            (rules, marked(&folder))
        };
        let (rules, every) = inner("output/run 01");
        assert_eq!(rules, ["result.sol"]);
        assert_eq!(every.len(), 3);
        assert_eq!(inner(".github"), (vec![], vec![]));
        let git = |args: &[&str]| {
            let mut git = Command::new("git");
            git.arg("-C").arg(&root).args(["-c", "user.name=t"]);
            git.args([
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ]);
            assert!(git.args(args).status().unwrap().success());
        };
        git(&["add", "main.tex"]);
        git(&["commit", "-qm", "a"]);
        git(&["worktree", "add", "-q", "target/added"]);
        assert!(root.join("target/added/.git").is_file());
        std::fs::write(root.join("target/added/main.pdf"), "").unwrap();
        let (rules, every) = inner("target/added");
        // This work tree has its own rules, and no project file.
        assert_eq!(rules, ["main.pdf", "main.tex"]);
        assert_eq!(every, ["main.pdf", "main.tex"]);
    }

    /// Search limits must not hide files that match the rules.
    #[test]
    fn a_search_that_is_cut_short_keeps_the_files_of_the_rules() {
        let dir = TempDir::new("cut");
        project(&dir.0);
        let (mut folder, rx) = open(&dir.0);
        settle(&mut folder, &rx);
        folder.show_all(true);
        settle(&mut folder, &rx);
        let cut = below(&dir.0, true, 3, LONGEST, &Stop::default()).unwrap();
        assert_eq!((cut.files.len(), cut.cut), (3, true));
        folder.take(Part::Below(Ok(cut)));
        assert!(folder.files_cut());
        let files = folder.files().unwrap();
        assert!(files.contains(&"output/run02/result.sol".to_owned()));
        assert!(!files.contains(&"output/run 01/debug.log".to_owned()));
        let unique: HashSet<&String> = files.iter().collect();
        assert_eq!(unique.len(), files.len());
        // Enforce the time limit and stop canceled searches immediately.
        let late = below(&dir.0, true, MOST, Duration::ZERO, &Stop::default()).unwrap();
        assert!(late.cut);
        let stop = Stop::default();
        stop.stop();
        let none = below(&dir.0, true, MOST, LONGEST, &stop).unwrap();
        assert!(none.files.is_empty());
    }

    #[test]
    #[ignore = "prints timings for the work tree in NUNJARI_FOLDER"]
    fn times_a_work_tree() {
        let root = std::env::var("NUNJARI_FOLDER").expect("Set NUNJARI_FOLDER to a work tree.");
        let (mut folder, rx) = open(Path::new(&root));
        settle(&mut folder, &rx);
        assert!(folder.is_git());
        for _ in 0..3 {
            let mut time = |what: &str, change: &dyn Fn(&mut Folder)| {
                let start = Instant::now();
                change(&mut folder);
                settle(&mut folder, &rx);
                let (rows, files) = (folder.rows().len(), folder.files().unwrap().len());
                let cut = folder.files_cut();
                let time = start.elapsed();
                println!("{what}: {time:?}, {rows} rows, {files} files, cut: {cut}");
            };
            time("Git", &|f| f.refresh());
            time("all files, one folder", &|f| f.show_all(true));
            time("find in all files", &|f| f.find_files());
            time("the rules", &|f| {
                f.stop_finding();
                f.show_all(false);
            });
        }
    }
}
