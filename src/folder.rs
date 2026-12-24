//! The file list of a folder. Git and folder reads run on short-lived threads.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    /// Every folder of a Git work tree.
    Git(Children),
    /// One folder, read when it is opened.
    Folder(String, Result<Vec<Entry>, String>),
}

pub struct Folder {
    root: PathBuf,
    git: bool,
    children: Children,
    open: HashSet<String>,
    rows: Vec<Row>,
    message: Option<String>,
    /// Counts the changes of `rows`.
    revision: u64,
    wake: Arc<dyn Fn() + Send + Sync>,
    tx: Sender<Listing>,
    rx: Receiver<Listing>,
}

impl Folder {
    pub fn open(root: PathBuf, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = channel();
        let mut folder = Folder {
            root,
            git: false,
            children: HashMap::new(),
            open: HashSet::new(),
            rows: Vec::new(),
            message: Some("목록을 읽는 중입니다.".to_owned()),
            revision: 0,
            wake,
            tx,
            rx,
        };
        folder.refresh();
        folder
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether the list comes from Git.
    pub fn is_git(&self) -> bool {
        self.git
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

    pub fn full_path(&self, path: &str) -> PathBuf {
        // Joining the parts gives Windows separators, so that equal paths compare equal.
        path.split('/')
            .fold(self.root.clone(), |p, part| p.join(part))
    }

    /// Reads the list again. Folders that are open stay open.
    pub fn refresh(&mut self) {
        self.list(String::new(), true);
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
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let (root, full) = (self.root.clone(), self.full_path(&path));
        let spawned = std::thread::Builder::new()
            .name("list".into())
            .spawn(move || {
                let listing = match try_git.then(|| git_files(&root)).flatten() {
                    Some(files) => Listing::Git(tree(&files)),
                    None => Listing::Folder(path.clone(), read_folder(&full, &path)),
                };
                if tx.send(listing).is_ok() {
                    wake();
                }
            });
        if let Err(e) = spawned {
            self.message = Some(format!("목록을 읽을 수 없습니다: {e}"));
        }
    }

    /// Takes the results that have arrived. Returns whether the list changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(listing) = self.rx.try_recv() {
            changed = true;
            self.message = None;
            match listing {
                Listing::Git(children) => {
                    self.git = true;
                    self.children = children;
                }
                Listing::Folder(path, Ok(entries)) => {
                    if path.is_empty() {
                        // A new start: open folders are read again too.
                        self.git = false;
                        self.children.clear();
                        for open in self.open.clone() {
                            self.list(open, false);
                        }
                    }
                    self.children.insert(path, entries);
                }
                Listing::Folder(path, Err(e)) => {
                    self.children.remove(&path);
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

/// The files Git knows or would add, and the PDFs directly in `root`, which `.gitignore` often
/// leaves out. `None` when `root` is not in a work tree or Git can't run.
fn git_files(root: &Path) -> Option<Vec<String>> {
    let output = Command::new("git")
        // The setting could start another program.
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(root)
        .args(["ls-files", "-z", "-co", "--exclude-standard"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let mut files: Vec<String> = output
        .stdout
        .split(|&b| b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        // The index also names files that have been deleted.
        .filter(|p| root.join(p).symlink_metadata().is_ok())
        .collect();
    if let Ok(entries) = read_folder(root, "") {
        let pdf = |e: &Entry| !e.dir && e.path.to_lowercase().ends_with(".pdf");
        files.extend(entries.into_iter().filter(pdf).map(|e| e.path));
    }
    Some(files)
}

fn read_folder(folder: &Path, path: &str) -> Result<Vec<Entry>, String> {
    let error = |e| format!("폴더를 읽을 수 없습니다: {e}");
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
        (Folder::open(root.to_owned(), wake), rx)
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
        assert_eq!(names(&folder), ["절/", "a.pdf", "B.md"]);
        folder.toggle("절");
        wait(&mut folder, &rx);
        assert_eq!(names(&folder), ["절/", " 서론.tex", "a.pdf", "B.md"]);
        assert_eq!(
            folder.full_path("절/서론.tex"),
            dir.0.join("절").join("서론.tex")
        );
        folder.toggle("절");
        assert_eq!(names(&folder), ["절/", "a.pdf", "B.md"]);
    }

    #[test]
    fn follows_gitignore_but_keeps_pdfs_of_the_root() {
        let dir = TempDir::new("git 목록");
        let git = Command::new("git")
            .args(["init", "-q"])
            .arg(&dir.0)
            .status();
        assert!(git.unwrap().success());
        std::fs::create_dir(dir.0.join("out")).unwrap();
        for (name, body) in [
            (".gitignore", "*.pdf\n*.log\n"),
            ("원고.pdf", ""),
            ("a.log", ""),
            ("out/fig.pdf", ""),
            ("out/본문.tex", ""),
        ] {
            std::fs::write(dir.0.join(name), body).unwrap();
        }
        let (mut folder, rx) = open(&dir.0);
        wait(&mut folder, &rx);
        folder.toggle("out");
        assert_eq!(
            names(&folder),
            ["out/", " 본문.tex", ".gitignore", "원고.pdf"]
        );
    }
}
