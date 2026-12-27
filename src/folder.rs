//! The file list of a folder. Git and folder reads run on short-lived threads.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

mod inclusions;

use crate::language;
use crate::source::Location;
use crate::ssh::{self, CREATE_NO_WINDOW};

/// File count and time limits for a recursive search outside a Git worktree.
const MOST: usize = 20_000;
const LONGEST: Duration = Duration::from_secs(5);

/// Paths are relative to the folder and use `/`. The folder itself is `""`.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    pub dir: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub path: String,
    pub depth: usize,
    pub dir: bool,
    pub open: bool,
}

impl Row {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

type Children = HashMap<String, Vec<Entry>>;

enum Listing {
    /// Every folder of a Git work tree, and the root of the work tree.
    Git(Children, Option<Location>, Option<&'static str>),
    /// One folder, read when it is opened.
    Folder(String, Result<Vec<Entry>, String>),
    /// Every file below a folder without Git, read when the user looks for one.
    Files(Result<Below, String>),
}

/// The files below a folder, those closest to it first.
#[derive(Debug, Default, PartialEq)]
struct Below {
    files: Vec<String>,
    /// The search reached a file count or time limit.
    cut: bool,
}

pub struct Folder {
    root: Location,
    git: bool,
    /// The root of the Git work tree, which can be above the folder.
    top: Option<Location>,
    children: Children,
    open: HashSet<String>,
    rows: Vec<Row>,
    message: Option<String>,
    /// The user looks for a file, which needs every file below the folder.
    finding: bool,
    below: Option<Result<Below, String>>,
    /// Counts the changes of `rows`.
    revision: u64,
    wake: Arc<dyn Fn() + Send + Sync>,
    tx: Sender<Listing>,
    rx: Receiver<Listing>,
}

impl Folder {
    pub fn open(root: Location, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = channel();
        let mut folder = Folder {
            root,
            git: false,
            top: None,
            children: HashMap::new(),
            open: HashSet::new(),
            rows: Vec::new(),
            message: Some(language::reading_files().to_owned()),
            finding: false,
            below: None,
            revision: 0,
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

    /// Whether the list comes from Git.
    pub fn is_git(&self) -> bool {
        self.git
    }

    /// The root of the Git work tree, once the list has been read.
    pub fn top(&self) -> Option<&Location> {
        self.top.as_ref()
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    pub fn full_path(&self, path: &str) -> Location {
        self.root.join(path)
    }

    /// Reads the list again. Folders that are open stay open.
    pub fn refresh(&mut self) {
        self.list(String::new(), true);
    }

    /// Every file below the folder, once [`Self::find_files`] has read them.
    pub fn files(&self) -> Option<&[String]> {
        let below = self.below.as_ref()?.as_ref().ok()?;
        Some(&below.files)
    }

    pub fn files_error(&self) -> Option<&str> {
        match &self.below {
            Some(Err(e)) => Some(e),
            _ => None,
        }
    }

    /// Whether some files were left out.
    pub fn files_cut(&self) -> bool {
        matches!(&self.below, Some(Ok(below)) if below.cut)
    }

    /// List files recursively. Keep the current list available until the new list is ready.
    pub fn find_files(&mut self) {
        self.finding = true;
        if self.git || self.children.is_empty() {
            // Ask Git for files under the open folder, even if the initial folder scan is
            // still in progress.
            self.refresh();
        } else {
            self.search();
        }
    }

    pub fn stop_finding(&mut self) {
        self.finding = false;
    }

    fn search(&mut self) {
        let root = self.root.clone();
        self.spawn(move || {
            Listing::Files(match &root {
                Location::Local(root) => below(root, MOST, LONGEST),
                Location::Remote { host, path } => below_remote(host, path),
            })
        });
    }

    pub fn toggle(&mut self, path: &str) {
        if !self.open.remove(path) {
            self.open.insert(path.to_owned());
            if !self.git {
                self.list(path.to_owned(), false);
            }
        }
        self.arrange();
    }

    fn list(&mut self, path: String, try_git: bool) {
        let root = self.root.clone();
        self.spawn(move || read(&root, path, try_git));
    }

    fn spawn(&mut self, job: impl FnOnce() -> Listing + Send + 'static) {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new()
            .name("list".into())
            .spawn(move || {
                if tx.send(job()).is_ok() {
                    wake();
                }
            });
        if let Err(e) = spawned {
            self.message = Some(language::files_not_read(&e.to_string()));
        }
    }

    /// Process pending directory listings and report whether the list changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(listing) = self.rx.try_recv() {
            changed = true;
            let listing = match listing {
                Listing::Files(below) => {
                    self.below = Some(below);
                    continue;
                }
                listing => listing,
            };
            self.message = None;
            match listing {
                Listing::Files(_) => {}
                Listing::Git(children, top, warning) => {
                    self.message = warning.map(str::to_owned);
                    self.git = true;
                    self.top = top;
                    self.below = Some(Ok(all(&children)));
                    self.children = children;
                }
                Listing::Folder(path, Ok(entries)) => {
                    if path.is_empty() {
                        // A new start: open folders are read again too.
                        if self.git {
                            self.below = None;
                        }
                        self.git = false;
                        self.top = None;
                        if self.finding {
                            self.search();
                        }
                        self.children.clear();
                        for open in self.open.clone() {
                            self.list(open, false);
                        }
                    }
                    self.children.insert(path, entries);
                }
                Listing::Folder(path, Err(e)) => {
                    self.children.remove(&path);
                    if path.is_empty() && self.finding && self.below.is_none() {
                        self.below = Some(Err(e.clone()));
                    }
                    // An open folder may have been deleted; only the root matters then.
                    if path.is_empty() || self.rows.iter().any(|r| r.path == path) {
                        self.message = Some(e);
                    }
                }
            }
        }
        if changed {
            self.arrange();
        }
        changed
    }

    fn arrange(&mut self) {
        let mut rows = Vec::new();
        self.add_rows("", 0, &mut rows);
        self.rows = rows;
        self.revision += 1;
    }

    fn add_rows(&self, folder: &str, depth: usize, rows: &mut Vec<Row>) {
        for entry in self.children.get(folder).into_iter().flatten() {
            let open = entry.dir && self.open.contains(&entry.path);
            rows.push(Row {
                path: entry.path.clone(),
                depth,
                dir: entry.dir,
                open,
            });
            if open {
                self.add_rows(&entry.path, depth + 1, rows);
            }
        }
    }
}

fn read(root: &Location, path: String, try_git: bool) -> Listing {
    match root {
        Location::Local(root) => match try_git.then(|| git_files(root)).flatten() {
            Some(listing) => listing,
            None => {
                let entries = read_folder(&root.join(&path), &path);
                Listing::Folder(path, entries)
            }
        },
        Location::Remote { host, path: root } => read_remote(host, root, path, try_git),
    }
}

/// Send the project file first so both local and SSH listings use the same JSON parser.
/// A missing file needs no reply. Replace raw NULs (invalid JSON) with another invalid
/// control character so a file cannot end the header or inject paths into the listing.
const LIST: &str = r#"cd -- "$1" || exit 1
if [ "$2" ] && top=$(git -c core.fsmonitor=false rev-parse --show-toplevel 2>/dev/null); then
    config=$top/.nunjari.json
    limit=$3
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
    find . -mindepth 1 -maxdepth 1 -printf '%Y%f\0'
fi"#;

fn read_remote(host: &str, root: &str, path: String, try_git: bool) -> Listing {
    let full = if path.is_empty() {
        root.to_owned()
    } else {
        format!("{}/{path}", root.trim_end_matches('/'))
    };
    let flag = if try_git { "git" } else { "" };
    let mut warning = None;
    let max = (inclusions::LIMIT + 1).to_string();
    let done = ssh::run_with_reply(
        host,
        LIST,
        &[&full, flag, &max],
        inclusions::LIMIT + 2,
        |header, input| {
            if let Some(bytes) = header.strip_prefix(b"+") {
                match inclusions::parse(bytes) {
                    Ok(specs) => {
                        for spec in specs {
                            writeln!(input, "{spec}")?;
                        }
                    }
                    Err(message) => warning = Some(message),
                }
            } else if !header.is_empty() {
                warning = Some(language::project_not_read());
            }
            Ok(())
        },
    );
    let done = match done {
        Ok(done) => done,
        Err(e) => return Listing::Folder(path, Err(e)),
    };
    let output = String::from_utf8_lossy(&done.output);
    let mut names = output.split_terminator('\0');
    match names.next() {
        Some("git") if matches!(done.code, 0 | 2) => {
            let top = names.next().and_then(|top| Location::remote(host, top));
            let mut files: Vec<String> = list(&mut names);
            let deleted: HashSet<String> = list(&mut names);
            files.retain(|f| !deleted.contains(f));
            if done.code == 2 {
                warning = Some(language::inclusions_failed());
            } else {
                files.extend(names.filter(|p| inclusions::inside(p)).map(str::to_owned));
            }
            Listing::Git(tree(&files), top, warning)
        }
        Some("folder") => {
            let entry = |name: &str| {
                let (kind, name) = name.split_at_checked(1)?;
                Some(Entry {
                    path: if path.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{path}/{name}")
                    },
                    dir: kind == "d",
                })
            };
            let mut entries: Vec<Entry> = names.filter_map(entry).collect();
            sort(&mut entries);
            Listing::Folder(path, Ok(entries))
        }
        _ => {
            let error = crate::command_error(language::folder_not_read(), &done.error);
            Listing::Folder(path, Err(error))
        }
    }
}

/// The files of a work tree in the order of their paths.
fn all(children: &Children) -> Below {
    let mut files: Vec<String> = children
        .values()
        .flatten()
        .filter(|e| !e.dir)
        .map(|e| e.path.clone())
        .collect();
    files.sort_by_cached_key(|f| (f.to_lowercase(), f.clone()));
    Below { files, cut: false }
}

/// Traverse directories breadth-first from `root`. Skip directories whose names start with a dot
/// and skip directory symlinks to avoid cycles.
fn below(root: &Path, most: usize, longest: Duration) -> Result<Below, String> {
    let start = Instant::now();
    let mut below = Below::default();
    let mut folders = VecDeque::from([String::new()]);
    while let Some(folder) = folders.pop_front() {
        let entries = match read_folder(&root.join(&folder), &folder) {
            Ok(entries) => entries,
            Err(e) if folder.is_empty() => return Err(e),
            // Skip unreadable subfolders.
            Err(_) => continue,
        };
        for entry in entries {
            let name = entry.path.rsplit('/').next().unwrap_or_default();
            if !entry.dir {
                below.files.push(entry.path);
            } else if !name.starts_with('.') {
                let kind = root.join(&entry.path).symlink_metadata();
                if kind.is_ok_and(|k| !k.is_symlink()) {
                    folders.push_back(entry.path);
                }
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

/// Run the remote equivalent of [`below`]. Each path follows its depth and a space. An empty path
/// indicates a timeout.
const BELOW: &str = r#"cd -- "$1" || exit 1
{
    timeout 5 find . -mindepth 1 -name '.*' -type d -prune -o -xtype f -printf '%d %P\0' 2>/dev/null
    [ $? = 124 ] && printf '0 \0'
} | head -z -n 200000 | sort -z -s -n -k 1,1 | head -z -n "$2""#;

fn below_remote(host: &str, root: &str) -> Result<Below, String> {
    // An empty name signals a timeout. One extra file tells us whether the list exceeds the limit.
    let done = ssh::run(host, BELOW, &[root, &(MOST + 2).to_string()])?;
    if done.code != 0 {
        return Err(crate::command_error(
            language::folder_not_read(),
            &done.error,
        ));
    }
    let output = String::from_utf8_lossy(&done.output);
    let mut below = Below::default();
    for line in output.split_terminator('\0') {
        match line.split_once(' ') {
            Some((_, "")) => below.cut = true,
            Some((_, file)) => below.files.push(file.to_owned()),
            None => {}
        }
    }
    below.cut |= below.files.len() > MOST;
    below.files.truncate(MOST);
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
fn git_files(root: &Path) -> Option<Listing> {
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
    if let Some(Location::Local(path)) = &top {
        match inclusions::local(path) {
            Ok(specs) if !specs.is_empty() => {
                match git().args(["-oi", "--"]).args(specs).output() {
                    Ok(extra) if extra.status.success() => {
                        files.extend(
                            String::from_utf8_lossy(&extra.stdout)
                                .split_terminator('\0')
                                .filter(|p| inclusions::inside(p))
                                .map(str::to_owned),
                        );
                    }
                    _ => warning = Some(language::inclusions_failed()),
                }
            }
            Ok(_) => {}
            Err(message) => warning = Some(message),
        }
    }
    Some(Listing::Git(tree(&files), top, warning))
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
        let name = entry.file_name().to_string_lossy().into_owned();
        entries.push(Entry {
            path: if path.is_empty() {
                name
            } else {
                format!("{path}/{name}")
            },
            // Follows links, so that a linked folder opens as one.
            dir: entry.path().is_dir(),
        });
    }
    sort(&mut entries);
    Ok(entries)
}

/// Folders first, then by name without regard to case.
fn sort(entries: &mut [Entry]) {
    entries.sort_by_cached_key(|e| (!e.dir, e.path.to_lowercase(), e.path.clone()));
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
        });
    }
    for entries in children.values_mut() {
        sort(entries);
    }
    children
}

#[cfg(test)]
mod tests {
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
        // Before it is known whether there is Git.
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
        let cut = below(&dir.0, 2, LONGEST).unwrap();
        assert_eq!((cut.files.len(), cut.cut), (2, true));
        let error = below(&dir.0.join("없음"), 2, LONGEST).unwrap_err();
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
        write(".gitignore", "*.pdf\n결과/\n.nunjari.json\n");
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
        assert!(!dir.0.join(".nunjari.json").exists());

        // An ignored config still works. Overlapping patterns must not duplicate rows.
        write(
            ".nunjari.json",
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

        write(
            ".nunjari.json",
            r#"{"fileScanInclusions":["*.pdf", "../outside"]}"#,
        );
        folder.refresh();
        wait(&mut folder, &rx);
        assert_eq!(folder.message(), Some(language::invalid_inclusions()));
        assert_eq!(folder.files().unwrap(), [".gitignore", "tracked.pdf"]);

        std::fs::remove_file(dir.0.join(".nunjari.json")).unwrap();
        folder.refresh();
        wait(&mut folder, &rx);
        assert_eq!(folder.message(), None);
        assert_eq!(names(&folder), [".gitignore", "tracked.pdf"]);
    }
}
