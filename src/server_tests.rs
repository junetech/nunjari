//! Set `NUNJARI_SERVER` to the SSH host name.
//! Run `cargo test --release --locked server -- --ignored`.
//! The tests create temporary directories under `/tmp` on the server and remove them on exit.

use std::any::Any;
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use crate::changes::tests::summary;
use crate::folder::Folder;
use crate::servers::{Found, find};
use crate::source::{Loaded, Location, load};
use crate::ssh;
use crate::synctex::{Around, Links};
use crate::watch::Watch;
use crate::worktree::{self, Worktree};

/// The files of one server share a connection, which starts again when any test opens or closes one.
static TURN: RwLock<()> = RwLock::new(());

pub struct Server {
    pub host: String,
    pub folder: String,
    _turn: Box<dyn Any>,
}

impl Server {
    fn new() -> Self {
        Self::with(Box::new(TURN.read().unwrap_or_else(|e| e.into_inner())))
    }

    /// No other test uses a server until this one ends.
    pub fn alone() -> Self {
        Self::with(Box::new(TURN.write().unwrap_or_else(|e| e.into_inner())))
    }

    fn with(turn: Box<dyn Any>) -> Self {
        let host = std::env::var("NUNJARI_SERVER")
            .expect("Set NUNJARI_SERVER to the SSH host name for these tests.");
        let done = ssh::run(&host, "mktemp -d /tmp/nunjari-test-XXXXXXXX", &[]).unwrap();
        let folder = String::from_utf8(done.output).unwrap().trim().to_owned();
        assert!(folder.starts_with("/tmp/nunjari-test-"), "{}", done.error);
        Server {
            host,
            folder,
            _turn: turn,
        }
    }

    /// Runs a script in the folder.
    pub fn run(&self, script: &str) -> String {
        let script = format!("cd \"$1\" || exit 1\n{script}");
        let done = ssh::run(&self.host, &script, &[&self.folder]).unwrap();
        assert_eq!(done.code, 0, "{}", done.error);
        String::from_utf8(done.output).unwrap()
    }

    /// Copy a sample file to the test directory on the server.
    pub fn send(&self, name: &str, to: &str) {
        let script = "cat > \"$1\"";
        let path = format!("{}/{to}", self.folder);
        let mut command = ssh::command(&self.host, script, &[&path]);
        let file = std::fs::File::open(crate::synctex::tests::sample(name)).unwrap();
        assert!(command.stdin(file).status().unwrap().success());
    }

    pub fn at(&self, path: &str) -> Location {
        Location::parse(format!("{}:{}", self.host, self.folder).as_ref(), None).join(path)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let script = "case $1 in /tmp/nunjari-test-*) rm -rf -- \"$1\" ;; esac";
        let _ = ssh::run(&self.host, script, &[&self.folder]);
    }
}

fn wait(rx: &Receiver<()>, what: &str) {
    rx.recv_timeout(Duration::from_secs(20)).expect(what);
}

#[test]
#[ignore = "needs a server"]
fn server_files_load_once() {
    let server = Server::new();
    server.run("printf 'a\\0\\n\\nb' > \"가 나's \\$(touch x).bin\"; ls > list");
    let file = server.at("가 나's $(touch x).bin");
    let start = Instant::now();
    let Ok(Loaded::Data(stamp, data)) = load(&file, None, None) else {
        panic!("not loaded")
    };
    println!("one file: {:?}", start.elapsed());
    assert_eq!(data, b"a\0\n\nb");
    assert!(matches!(load(&file, Some(stamp), None), Ok(Loaded::Same)));
    let large = load(&file, None, Some(4));
    assert!(matches!(large, Ok(Loaded::Large(s)) if s == stamp));
    let missing = load(&server.at("없음"), None, None).err().unwrap();
    assert!(missing.contains("찾을 수 없습니다"), "{missing}");
    let folder = load(&server.at(""), None, None).err().unwrap();
    assert!(folder.contains("폴더를 열려면"), "{folder}");
    // The file name did not run as a command.
    assert_eq!(server.run("ls x 2>/dev/null; true"), "");
    let nowhere = Location::parse("nunjari-no-such-host.invalid:/a.b".as_ref(), None);
    let error = load(&nowhere, None, None).err().unwrap();
    assert!(error.contains("연결할 수 없습니다"), "{error}");
}

#[test]
#[ignore = "needs a server"]
fn server_folders_and_changes() {
    let server = Server::new();
    server.run(
        "git init -q -b main .; git config user.name t; git config user.email t@example.com
        git config commit.gpgsign false; mkdir '절 1'
        seq 1 100 > '절 1/본문.tex'; echo a > 삭제.txt; echo '*.pdf' > .gitignore
        git add -A; git commit -qm a
        sed -i 's/^50$/오십/' '절 1/본문.tex'; rm 삭제.txt; echo b > '추적 안 함.txt'
        touch 원고.pdf '절 1/그림.pdf'",
    );
    let index = "sha256sum .git/index; stat -c %y .git/index";
    let before = server.run(index);
    let names = |at: Location| {
        let (tx, rx) = channel();
        let wake = Arc::new(move || tx.send(()).unwrap_or_default());
        let mut folder = Folder::open(at, wake);
        wait(&rx, "a list");
        folder.poll();
        folder.toggle("절 1");
        if !folder.is_git() {
            wait(&rx, "a list below");
            folder.poll();
        }
        let rows = folder.rows().iter();
        rows.map(|r| r.path.clone()).collect::<Vec<_>>()
    };
    assert_eq!(
        names(server.at("")),
        ["절 1", "절 1/본문.tex", ".gitignore", "추적 안 함.txt"]
    );
    // Including a file in Nunjari does not add it to the changes reported by Git.
    server.run(
        r#"echo '/.nunjari.json' >> .git/info/exclude
echo '{"fileScanInclusions":["*.pdf"]}' > .nunjari.json"#,
    );
    assert_eq!(
        names(server.at("")),
        [
            "절 1",
            "절 1/본문.tex",
            ".gitignore",
            "원고.pdf",
            "추적 안 함.txt"
        ]
    );
    let start = Instant::now();
    let (files, others, text) = summary(&server.at("절 1"));
    println!("changes and one whole file: {:?}", start.elapsed());
    assert_eq!(files, ["삭제.txt +0 -1", "절 1/본문.tex +1 -1"]);
    assert_eq!(others, ["추적 안 함.txt"]);
    assert_eq!(text.unwrap(), server.run("cat '절 1/본문.tex'"));
    assert_eq!(server.run(index), before);

    server.run("rm -rf .git");
    let plain = names(server.at(""));
    assert_eq!(plain[..3], ["절 1", "절 1/그림.pdf", "절 1/본문.tex"]);
}

#[test]
#[ignore = "needs a server"]
fn server_inclusions_use_one_connection_and_stay_inside_the_open_folder() {
    let server = Server::new();
    server.run(
        r#"git init -q
mkdir -p '결과/run 1'
printf '결과/\n*.pdf\n.nunjari.json\n' > .gitignore
touch '결과/run 1/test.sol' '결과/run 1/test.log' "결과/it's \$run.txt" root.pdf other.pdf
cat > .nunjari.json <<'JSON'
{"fileScanInclusions":["결과/**/*.sol","결과/it's $run.txt","root.pdf"]}
JSON"#,
    );
    let list = |path: &str| {
        let count = || {
            ssh::STARTED
                .lock()
                .unwrap()
                .iter()
                .filter(|cmd| cmd.contains(&server.folder))
                .count()
        };
        let before = count();
        let (tx, rx) = channel();
        let mut folder = Folder::open(
            server.at(path),
            Arc::new(move || tx.send(()).unwrap_or_default()),
        );
        wait(&rx, "a Git file list");
        folder.poll();
        assert_eq!(count(), before + 1);
        assert!(folder.is_git(), "{:?}", folder.message());
        folder
    };
    let mut folder = list("");
    assert_eq!(folder.message(), None);
    assert_eq!(
        folder.files().unwrap(),
        [
            ".gitignore",
            "root.pdf",
            "결과/it's $run.txt",
            "결과/run 1/test.sol"
        ]
    );
    folder.toggle("결과");
    folder.toggle("결과/run 1");
    assert!(
        folder
            .rows()
            .iter()
            .any(|row| row.path == "결과/run 1/test.sol")
    );
    assert_eq!(list("결과/run 1/").files().unwrap(), ["test.sol"]);

    server.run("printf 'bad\\0json' > .nunjari.json");
    let invalid = list("");
    assert_eq!(
        invalid.message(),
        Some(crate::language::invalid_inclusions())
    );
    assert_eq!(invalid.files().unwrap(), [".gitignore"]);
}

#[test]
#[ignore = "needs a server"]
fn server_reports_changes_and_nothing_stays_running() {
    let server = Server::new();
    server.run("echo 1 > 'a 가.tex'; echo 1 > b.tex");
    let (tx, rx) = channel();
    let watch = |name: &str| {
        let tx = tx.clone();
        let wake = move || tx.send(()).unwrap_or_default();
        Watch::start(&server.at(name), wake).unwrap()
    };
    let (a, b) = (watch("a 가.tex"), watch("b.tex"));
    wait(&rx, "a first report");
    wait(&rx, "another first report");
    assert!(a.take() && b.take());

    let quiet = |ms| rx.recv_timeout(Duration::from_millis(ms)).is_err();
    server.run("echo 22 > 'a 가.tex'");
    wait(&rx, "a write");
    assert!(a.take() && !b.take());
    server.run("echo 333 > new; mv new b.tex");
    wait(&rx, "a replacement");
    assert!(b.take() && !a.take());
    server.run("echo x > other");
    assert!(quiet(1500));
    server.run("rm b.tex");
    wait(&rx, "a deletion");
    assert!(b.take());

    // Interrupt the connection and check that the watcher reports changes after reconnecting.
    let find = format!("pgrep -f -- 'python3 -c .*{}'", server.folder);
    let count = || {
        let script = format!("{find} | grep -vx $$ | wc -l");
        server.run(&script).trim().parse::<usize>().unwrap()
    };
    assert!(count() > 0);
    server.run(&format!(
        "for p in $({find}); do [ $p = $$ ] || kill $p; done; echo 4444 > 'a 가.tex'"
    ));
    wait(&rx, "a report after connecting again");
    assert!(a.take());

    drop((a, b));
    let start = Instant::now();
    while count() > 0 {
        assert!(start.elapsed() < Duration::from_secs(15), "still running");
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[test]
#[ignore = "needs a server"]
fn server_reports_changes_of_a_worktree() {
    let server = Server::new();
    server.run(
        "git init -q -b main .; git config user.name t; git config user.email t@example.com
        git config commit.gpgsign false; mkdir -p '절 1/깊은 곳' build
        echo 1 > '절 1/깊은 곳/a.tex'; echo build/ > .gitignore; git add -A; git commit -qm a",
    );
    let (tx, rx) = channel();
    let wake: crate::app::Wake = Arc::new(move || tx.send(()).unwrap_or_default());
    let git_dir = format!("{}/.git", server.folder);
    let top = Location::remote(&server.host, &server.folder).unwrap();
    let tree = Worktree::start(&top, &git_dir, HashSet::new(), wake);
    // The server has already waited until the changes paused.
    let changed = |what: &str| {
        wait(&rx, what);
        assert_eq!(tree.due(), Some(Duration::ZERO), "{what}");
        tree.take();
    };
    changed("the start");
    for (what, script) in [
        ("an edit", "echo 2 > '절 1/깊은 곳/a.tex'"),
        ("a new folder", "mkdir -p 새/x; echo 1 > 새/x/a"),
        ("staging", "git add -A"),
        ("a commit", "git commit -qm b"),
    ] {
        server.run(script);
        changed(what);
    }
    server.run("echo 1 > build/a.o; git --no-optional-locks status; git diff HEAD");
    assert!(rx.recv_timeout(Duration::from_millis(2500)).is_err());
    assert!(!tree.is_off());

    let find = format!("pgrep -f -- 'python3 -c .*{}'", server.folder);
    let count = || {
        let script = format!("{find} | grep -vx $$ | wc -l");
        server.run(&script).trim().parse::<usize>().unwrap()
    };
    assert!(count() > 0);
    drop(tree);
    let start = Instant::now();
    while count() > 0 {
        assert!(start.elapsed() < Duration::from_secs(15), "still running");
        std::thread::sleep(Duration::from_millis(500));
    }

    // Without Python.
    let script = format!("PATH=/nowhere\n{}", worktree::SCRIPT);
    let done = ssh::run(&server.host, &script, &["", &server.folder, &git_dir]).unwrap();
    assert_eq!(done.output, b"off\n");
}

#[test]
#[ignore = "needs a server"]
fn server_folders_are_found() {
    let server = Server::new();
    server.run(
        "mkdir '가 나' .b; : > \"it's.md\"; : > Makefile; : > .a; mkfifo pipe; ln -s '가 나' z",
    );
    let find = |path: &str| find(&server.host, path);
    let start = Instant::now();
    let home = find("").expect("the home folder");
    println!(
        "the home folder, {} folders: {:?}",
        home.folders.len(),
        start.elapsed()
    );
    assert!(home.path.starts_with('/'));
    // Exclude the named pipe. Treat the link to a directory as a directory.
    let folder = Found {
        path: server.folder.clone(),
        folders: ["z", "가 나", ".b"].map(str::to_owned).to_vec(),
        files: 3,
    };
    assert_eq!(find(&server.folder), Ok(folder.clone()));
    let file = format!("{}/it's.md", server.folder);
    let indirect = format!("{}/가 나/../it's.md", server.folder);
    assert_eq!(find(&file), Ok(folder));
    assert!(find(&indirect).is_ok_and(|f| f.files == 3));
    let empty = find(&format!("{}/가 나", server.folder)).expect("a folder");
    assert_eq!((empty.folders.len(), empty.files), (0, 0));
    let error = find("/없는 폴더").unwrap_err();
    assert!(error.contains("열 수 없습니다"), "{error}");
}

#[test]
#[ignore = "needs a server"]
fn server_files_are_found_by_name() {
    let server = Server::new();
    server.run(
        "mkdir -p '절 1/깊은 곳' .cache; : > '절 1/깊은 곳/c d.tex'; : > '절 1/a.tex'
        : > b.md; : > .env; : > .cache/x; ln -s '절 1' link; ln -s b.md 링크.md; mkfifo pipe",
    );
    let find = |at: Location| {
        let (tx, rx) = channel();
        let mut folder = Folder::open(at, Arc::new(move || tx.send(()).unwrap_or_default()));
        let start = Instant::now();
        folder.find_files();
        while folder.files().is_none() {
            assert_eq!(folder.files_error(), None);
            wait(&rx, "the files");
            folder.poll();
        }
        println!(
            "{} files, cut: {}, in {:?}",
            folder.files().unwrap().len(),
            folder.files_cut(),
            start.elapsed()
        );
        folder
    };
    let folder = find(server.at(""));
    let files = folder.files().unwrap();
    let mut top = files[..3].to_vec();
    top.sort();
    assert_eq!(top, [".env", "b.md", "링크.md"]);
    assert_eq!(files[3..], ["절 1/a.tex", "절 1/깊은 곳/c d.tex"]);
    assert!(!folder.files_cut());
    // The home folder is only read.
    let home = ssh::run(&server.host, "pwd", &[]).unwrap().output;
    let home = String::from_utf8(home).unwrap();
    let home = Location::remote(&server.host, home.trim()).unwrap();
    assert!(!find(home).files().unwrap().is_empty());
}

#[test]
#[ignore = "needs a server"]
fn server_pages_lead_to_their_source() {
    let server = Server::new();
    server.run("mkdir -p '글 1/build'; : > '글 1/paper.tex'");
    server.send("paper.synctex.gz", "글 1/build/paper.synctex.gz");
    let read = |source: &str| {
        let (tx, rx) = channel();
        let wake: crate::app::Wake = Arc::new(move || tx.send(()).unwrap_or_default());
        let pdf = server.at("글 1/build/paper.pdf");
        let mut links = Links::default();
        let start = Instant::now();
        assert!(links.get(&pdf, &wake).is_none());
        wait(&rx, "the file of SyncTeX");
        println!("SyncTeX: {:?}", start.elapsed());
        let sync = links.get(&pdf, &wake).expect("an answer");
        let sync = sync.as_ref().unwrap();
        let (page, area) = sync.areas(&server.at(source), 31)[0];
        let origin = sync.origin(page, (area[0] + 1.0, area[1] + 1.0), Around::default());
        origin.unwrap()
    };
    // The original source path does not exist on this server. Look for the source file next to the
    // PDF.
    let beside = "글 1/build/paper.tex";
    let origin = read(beside);
    assert_eq!((origin.file, origin.lines), (server.at(beside), (31, 31)));
    server.run(
        "cd '글 1/build'; zcat paper.synctex.gz > a
        sed \"s#/samples/#$1/글 1/#\" a | gzip > paper.synctex.gz",
    );
    let above = "글 1/paper.tex";
    assert_eq!(read(above).file, server.at(above));
}
