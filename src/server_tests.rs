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

/// Tests share one watch connection per server. Opening or closing a file restarts it.
static TURN: RwLock<()> = RwLock::new(());

pub struct Server {
    pub host: String,
    pub folder: String,
    _turn: Box<dyn Any>,
}

impl Server {
    pub fn new() -> Self {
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

    /// Writes a small file in the test directory.
    pub fn write(&self, name: &str, data: &[u8]) {
        let bytes: String = data.iter().map(|b| format!("\\0{b:03o}")).collect();
        self.run(&format!("printf '%b' '{bytes}' > 'new' && mv new '{name}'"));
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
    assert!(missing.message.contains("찾을 수 없습니다"), "{missing:?}");
    assert!(!missing.is_connection);
    let folder = load(&server.at(""), None, None).err().unwrap();
    assert!(folder.message.contains("폴더를 열려면"), "{folder:?}");
    // The file name did not run as a command.
    assert_eq!(server.run("ls x 2>/dev/null; true"), "");
    let nowhere = Location::parse("nunjari-no-such-host.invalid:/a.b".as_ref(), None);
    let error = load(&nowhere, None, None).err().unwrap();
    assert!(error.message.contains("연결할 수 없습니다"), "{error:?}");
    assert!(error.is_connection);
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
        r#"echo '/.nunjari.jsonc' >> .git/info/exclude
echo '{"fileScanInclusions":["*.pdf"]}' > .nunjari.jsonc"#,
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
printf '결과/\n*.pdf\n.nunjari.jsonc\n' > .gitignore
touch '결과/run 1/test.sol' '결과/run 1/test.log' "결과/it's \$run.txt" root.pdf other.pdf
cat > .nunjari.jsonc <<'JSON'
// Include results from all runs.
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
    let inner = list("결과/run 1/");
    assert_eq!(inner.files().unwrap(), ["test.sol"]);
    assert_eq!(inner.inclusion("test.sol"), Some("결과/**/*.sol"));

    assert_eq!(
        crate::folder::has_visibility_config(&server.at("결과/run 1")),
        Ok(true)
    );
    server.run("mv .nunjari.jsonc .nunjari.json && echo /.nunjari.json >> .git/info/exclude");
    assert_eq!(
        crate::folder::has_visibility_config(&server.at("")),
        Ok(false)
    );
    assert!(
        !list("")
            .files()
            .unwrap()
            .iter()
            .any(|f| f.ends_with(".pdf"))
    );

    server.run("printf 'bad\\0json' > .nunjari.jsonc");
    let invalid = list("");
    assert_eq!(
        invalid.message(),
        Some(crate::language::invalid_inclusions())
    );
    assert_eq!(invalid.files().unwrap(), [".gitignore"]);
}

/// Commands started so far for this folder on the server.
fn started(server: &Server) -> usize {
    let started = ssh::STARTED.lock().unwrap();
    let here = started.iter().filter(|c| c.contains(&server.folder));
    here.count()
}

/// Handles every reply until nothing is being read.
fn settle(folder: &mut Folder, rx: &Receiver<()>) {
    while folder.is_busy() {
        wait(rx, "a reply");
        folder.poll();
    }
}

#[test]
#[ignore = "needs a server"]
fn server_tex_outputs_use_bounded_batches_and_skip_links() {
    let server = Server::new();
    server.run(
        r#"git init -q
mkdir -p '원고/build' '원고/출력 1' '원고/maps' outside
printf '*.pdf\nbuild/\nmaps/\n' > .gitignore
cd 원고
for i in $(seq 1 50); do touch "part$i.tex"; done
touch main.tex '출력 1/a.pdf' '출력 1/b.pdf' '출력 1/c.pdf' '출력 1/d.pdf'
printf 'PWD ..\nINPUT main.tex\nOUTPUT 출력 1/a.pdf\n' > build/a.fls
printf 'Input:1:./main.tex\nContent:\n' | gzip > maps/b.synctex.gz
printf 'Input:1:./other.tex\nContent:\n' | gzip > maps/c.synctex.gz
printf "\$out_dir = '출력 1';\n\$aux_dir = 'maps';\n" > .latexmkrc
echo 'system("touch EXECUTED");' >> .latexmkrc
touch ../outside/bad.pdf
ln -s ../outside linked
ln -s ../../outside/bad.pdf '출력 1/link.pdf'
printf 'PWD ..\nINPUT main.tex\nOUTPUT linked/bad.pdf\n' > build/bad.fls
printf 'PWD ..\nINPUT main.tex\nOUTPUT 출력 1/link.pdf\n' > build/link.fls"#,
    );
    let before = started(&server);
    let (tx, rx) = channel();
    let mut folder = Folder::open(
        server.at("원고/"),
        Arc::new(move || tx.send(()).unwrap_or_default()),
    );
    settle(&mut folder, &rx);
    assert!(started(&server) - before <= 5);
    let files = folder
        .files()
        .unwrap()
        .iter()
        .filter(|p| p.ends_with(".pdf"))
        .collect::<Vec<_>>();
    assert_eq!(files, ["출력 1/a.pdf", "출력 1/b.pdf"]);
    assert_eq!(folder.tex_output("출력 1/a.pdf"), Some("build/a.fls"));
    assert_eq!(folder.tex_output("출력 1/b.pdf"), Some("maps/b.synctex.gz"));
    assert_eq!(
        server.run("test ! -e 원고/EXECUTED && echo ok").trim(),
        "ok"
    );
}

#[test]
#[ignore = "needs a server"]
fn server_all_files_need_few_connections() {
    let server = Server::new();
    server.run(
        r#"git init -q
mkdir -p .github .venv build 'output/run 01' output/run02 'target/debug/깊은 곳' many
printf '*.pdf\nbuild/\noutput/\ntarget/\n.venv/\nmany/\n' > .gitignore
echo '{"fileScanInclusions":["build/*.pdf","output/**/*.sol"]}' > .nunjari.jsonc
touch main.tex main.pdf build/paper.pdf build/paper.aux .venv/pyvenv.cfg
touch 'output/run 01/result.sol' 'output/run 01/debug.log' output/run02/result.sol
touch "output/run 01/한글 [x]#1 & 'y'.log" 'target/debug/깊은 곳/a.o'
ln -s / away; ln -s .. output/loop; mkfifo output/pipe"#,
    );
    let open = |path: &str| {
        let (tx, rx) = channel();
        let wake = Arc::new(move || tx.send(()).unwrap_or_default());
        // Count the Git and directory requests in isolation. TeX batches are tested above.
        let mut folder = Folder::with_tex(server.at(path), wake, false);
        settle(&mut folder, &rx);
        (folder, rx)
    };
    let marked = |folder: &Folder| {
        let rows = folder.rows().iter();
        let mark = |extra| if extra { "*" } else { "" };
        let rows = rows.map(|r| format!("{}{}", mark(r.extra), r.path));
        rows.collect::<Vec<_>>()
    };
    let before = started(&server);
    let (mut folder, rx) = open("");
    folder.toggle("output");
    folder.toggle("output/run 01");
    assert_eq!(started(&server), before + 1);
    let rules = marked(&folder);
    assert_eq!(
        rules,
        [
            "build",
            "output",
            "output/run 01",
            "output/run 01/result.sol",
            "output/run02",
            ".gitignore",
            ".nunjari.jsonc",
            "away",
            "main.tex"
        ]
    );

    // One connection reads the three folders that are open. Changing one's mind adds none.
    for all in [true, false, true, false, true] {
        folder.show_all(all);
    }
    assert_eq!(folder.message(), Some(crate::language::reading_files()));
    assert_eq!(folder.rows().len(), rules.len());
    settle(&mut folder, &rx);
    assert_eq!(folder.message(), None);
    assert_eq!(started(&server), before + 2);
    let every = [
        "*.github",
        "*.venv",
        "build",
        "*many",
        "output",
        "output/run 01",
        "*output/run 01/debug.log",
        "output/run 01/result.sol",
        "*output/run 01/한글 [x]#1 & 'y'.log",
        "output/run02",
        "*output/loop",
        "*output/pipe",
        "*target",
        ".gitignore",
        ".nunjari.jsonc",
        "away",
        "*main.pdf",
        "main.tex",
    ];
    let mut rows = marked(&folder);
    // List the folder link without following it.
    for link in ["away", "output/loop"] {
        let row = folder.rows().iter().find(|r| r.path == link);
        assert!(!row.expect(link).dir, "{link}");
    }
    rows.sort();
    let mut expected = every.map(str::to_owned).to_vec();
    expected.sort();
    assert_eq!(rows, expected);
    folder.show_all(false);
    assert_eq!(marked(&folder), rules);
    folder.show_all(true);
    assert_eq!(started(&server), before + 2);

    // Folders opened while a request runs share the next one.
    for path in ["target", "many", "build"] {
        folder.toggle(path);
    }
    settle(&mut folder, &rx);
    assert_eq!(started(&server), before + 4);
    assert!(marked(&folder).contains(&"*build/paper.aux".to_owned()));
    // A refresh reads the list of Git and the open folders over one connection.
    server.run("touch new.md output/run02/new.log many/x");
    let before = started(&server);
    folder.refresh();
    settle(&mut folder, &rx);
    assert_eq!(started(&server), before + 1);
    let rows = marked(&folder);
    assert!(rows.contains(&"new.md".to_owned()) && rows.contains(&"*many/x".to_owned()));

    // The finder: one connection for the list and the search, and none for the choice.
    folder.find_files();
    settle(&mut folder, &rx);
    for all in [false, true, false, true] {
        folder.show_all(all);
    }
    settle(&mut folder, &rx);
    assert_eq!(started(&server), before + 2);
    let files = folder.files().unwrap();
    assert!(!folder.files_cut());
    for (file, extra) in [
        ("main.tex", false),
        ("new.md", false),
        ("build/paper.pdf", false),
        ("build/paper.aux", true),
        (".venv/pyvenv.cfg", true),
        ("output/run 01/한글 [x]#1 & 'y'.log", true),
        ("target/debug/깊은 곳/a.o", true),
    ] {
        assert!(files.contains(&file.to_owned()), "{file}");
        assert_eq!(folder.is_extra(file), extra, "{file}");
    }
    let away = |f: &String| f.contains("loop") || f.starts_with("away") || f.contains("pipe");
    assert!(!files.iter().any(|f| away(f) || f.starts_with(".git/")));
    folder.stop_finding();

    // Test a subfolder, an empty folder, and a folder that disappeared.
    let (mut inner, rx) = open("output/run 01/");
    inner.show_all(true);
    settle(&mut inner, &rx);
    assert_eq!((inner.rows().len(), inner.is_git()), (3, true));
    let (mut empty, rx) = open(".github/");
    empty.show_all(true);
    settle(&mut empty, &rx);
    assert!(empty.rows().is_empty() && empty.message().is_none());
    server.run("rm -r .github");
    empty.refresh();
    settle(&mut empty, &rx);
    assert!(
        empty
            .message()
            .is_some_and(|m| m.contains("읽을 수 없습니다"))
    );

    // Without Git, there is no choice. One connection still reads all open folders again.
    server.run("rm -rf .git");
    let (mut plain, rx) = open("");
    plain.show_all(true);
    assert!(!plain.is_git() && !plain.shows_all());
    for path in ["output", "output/loop"] {
        plain.toggle(path);
        settle(&mut plain, &rx);
    }
    let rows = marked(&plain);
    assert!(
        rows.contains(&"output/loop/main.pdf".to_owned()),
        "{rows:?}"
    );
    let before = started(&server);
    plain.refresh();
    settle(&mut plain, &rx);
    assert_eq!((started(&server), marked(&plain)), (before + 1, rows));
}

#[test]
#[ignore = "needs a server"]
fn server_requests_that_nobody_needs_end() {
    let server = Server::new();
    // A command ends at once on this computer.
    let stop = ssh::Stop::default();
    let later = stop.clone();
    let stopping = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        later.stop();
    });
    let start = Instant::now();
    let _ = ssh::run_until(&server.host, "sleep 9", &[], &stop);
    assert!(
        start.elapsed() < Duration::from_secs(4),
        "{:?}",
        start.elapsed()
    );
    stopping.join().unwrap();
    // Cancel a pending command before it starts.
    let before = started(&server);
    assert!(ssh::run_until(&server.host, "true", &[&server.folder], &stop).is_err());
    assert!(started(&server) == before + 1 && start.elapsed() < Duration::from_secs(4));

    // Close the finder and then the folder during a search.
    server.run("git init -q; mkdir a; touch a/b; echo a > .gitignore");
    let (tx, rx) = channel();
    let wake = Arc::new(move || tx.send(()).unwrap_or_default());
    let mut folder = Folder::open(server.at(""), wake);
    settle(&mut folder, &rx);
    folder.find_files();
    settle(&mut folder, &rx);
    folder.show_all(true);
    // Long enough for the search to start on the server.
    std::thread::sleep(Duration::from_millis(400));
    folder.stop_finding();
    settle(&mut folder, &rx);
    // The tree still gets the folder that it needs.
    assert!(
        folder
            .rows()
            .iter()
            .any(|r| r.path == "a" && r.dir && r.extra)
    );
    assert!(!folder.has_files());
    folder.find_files();
    std::thread::sleep(Duration::from_millis(400));
    drop(folder);
    let find = format!("pgrep -f -- 'sh -c .*{}'", server.folder);
    let start = Instant::now();
    loop {
        let script = format!("{find} | grep -vx $$ | wc -l");
        if server.run(&script).trim() == "0" {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "still running");
        std::thread::sleep(Duration::from_millis(500));
    }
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
    // The server already waited for changes to settle.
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

#[test]
#[ignore = "needs a server"]
fn server_finds_the_pdf_among_unrelated_ones() {
    use crate::synctex::discover::{LIST, Search};
    let server = Server::alone();
    server.run("mkdir -p '문서 1/절'; : > '문서 1/절/child[1].tex'; : > '문서 1/own.tex'");
    server.send("paper.synctex.gz", "문서 1/sample.gz");
    // main.pdf is made from the child. own.pdf and copy.pdf are made from own.tex.
    server.run(
        r#"cd '문서 1' || exit 1
        zcat sample.gz | sed "s|^Input:1:.*|Input:9999:$1/문서 1/main.tex\nInput:1:$1/문서 1/절/child[1].tex|" | gzip > main.synctex.gz
        zcat sample.gz | sed "s|^Input:1:.*|Input:1:$1/문서 1/own.tex|" | gzip > own.synctex.gz
        cp own.synctex.gz copy.synctex.gz
        for i in $(seq -w 12); do cp sample.gz "그림 $i.synctex.gz"; : > "그림 $i.pdf"; done
        : > main.pdf; : > own.pdf; : > copy.pdf"#,
    );
    let (tx, rx) = channel();
    let wake: crate::app::Wake = Arc::new(move || tx.send(()).unwrap_or_default());
    let find = |name: &str| {
        let mut links = Links::default();
        let (before, start) = (started(&server), Instant::now());
        let mut search = Search::start(
            server.at(name),
            31,
            vec![server.at("문서 1")],
            Vec::new(),
            wake.clone(),
        );
        wait(&rx, "PDF discovery");
        let found = search.poll(&mut links).unwrap();
        let connections = started(&server) - before;
        println!("{name}: {connections} connections, {:?}", start.elapsed());
        (found, connections)
    };
    let child = find("문서 1/절/child[1].tex");
    let own = find("문서 1/own.tex");
    assert_eq!(child.0, Ok(vec![server.at("문서 1/main.pdf")]));
    assert_eq!(own.0, Ok(vec![server.at("문서 1/own.pdf")]));
    // One for the list, one for the data and one for the sources in it.
    assert!(child.1 <= 3 && own.1 <= 3, "{} {}", child.1, own.1);

    // Without the commands, or with broken data, Nunjari reads the data itself.
    let folder = server.at("문서 1").path();
    let list = |script: &str| {
        let sibling = format!("{folder}/none.pdf");
        let args = [&sibling, "child[1].tex", "1", "32", &folder];
        let done = ssh::run(&server.host, script, &args).unwrap();
        assert_eq!(done.code, 0, "{}", done.error);
        let text = String::from_utf8(done.output).unwrap();
        let pdfs = text.split('\0').filter_map(|r| r.strip_prefix('p'));
        pdfs.map(|p| p.rsplit('/').next().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(list(LIST), ["main.pdf"]);
    assert_eq!(list(&format!("PATH=/nowhere\n{LIST}")).len(), 15);
    server.run("cd '문서 1'; head -c 2000 sample.gz > broken.synctex.gz; : > broken.pdf");
    assert_eq!(list(LIST), ["broken.pdf", "main.pdf"]);

    // An unrelated PDF named after the child does not hide the right one.
    server.run("cd '문서 1'; cp sample.gz '절/child[1].synctex.gz'; : > '절/child[1].pdf'");
    let child = find("문서 1/절/child[1].tex");
    assert_eq!(child.0, Ok(vec![server.at("문서 1/main.pdf")]));
    // More than can be checked matter only without a PDF named after the source.
    server.run("cd '문서 1'; for i in $(seq 33); do : > $i.pdf; : > $i.synctex.gz; done");
    let (child, own) = (find("문서 1/절/child[1].tex"), find("문서 1/own.tex"));
    let too_many = crate::language::too_many_pdfs().to_owned();
    assert_eq!(child.0, Err(too_many));
    assert_eq!(own.0, Ok(vec![server.at("문서 1/own.pdf")]));
}

#[test]
#[ignore = "needs a server"]
fn server_finds_parent_pdf_for_a_child_source() {
    use crate::synctex::discover::Search;
    let server = Server::alone();
    server
        .run("mkdir -p '문서 1/sections'; : > '문서 1/sections/child.tex'; : > '문서 1/main.pdf'");
    server.send("paper.synctex.gz", "문서 1/sample.gz");
    server.run(r#"cd '문서 1' || exit 1
        zcat sample.gz | sed "s|^Input:1:.*|Input:9999:$1/문서 1/main.tex\\nInput:1:$1/문서 1/sections/child.tex|" | gzip > main.synctex.gz"#);
    let (tx, rx) = channel();
    let wake: crate::app::Wake = Arc::new(move || tx.send(()).unwrap_or_default());
    let source = server.at("문서 1/sections/child.tex");
    let pdf = server.at("문서 1/main.pdf");
    let mut links = Links::default();
    let mut search = Search::start(
        source.clone(),
        31,
        vec![server.at("문서 1")],
        Vec::new(),
        wake.clone(),
    );
    wait(&rx, "PDF discovery");
    assert_eq!(
        search.poll(&mut links).unwrap().unwrap(),
        std::slice::from_ref(&pdf)
    );
    // No further SSH request is needed for the jump.
    let sync = links.get(&pdf, &wake).unwrap().as_ref().unwrap();
    assert_eq!(sync.areas(&source, 31)[0].0, 0);
}

#[test]
#[ignore = "needs a server"]
fn server_finds_a_renamed_pdf_and_separate_auxiliary_file() {
    use crate::synctex::discover::Search;
    let server = Server::alone();
    server.run(r#"mkdir -p '문서/sections' '문서/최종 파일' '문서/aux-data'
        : > '문서/sections/child.tex'; : > '문서/main.tex'; : > '문서/최종 파일/report.pdf'
        printf '%s\n' "\$out_dir = '최종 파일';" "\$aux_dir = 'aux-data';" 'system("touch marker");' > '문서/.latexmkrc'"#);
    server.send("paper.synctex.gz", "문서/sample.gz");
    server.run(r#"cd 문서 || exit 1
        zcat sample.gz | sed 's|^Input:1:.*|Input:9999:./main.tex\nInput:1:./sections/child.tex|' | gzip > aux-data/report.synctex.gz"#);
    let source = server.at("문서/sections/child.tex");
    let pdf = server.at("문서/최종 파일/report.pdf");
    let (tx, rx) = channel();
    let wake: crate::app::Wake = Arc::new(move || tx.send(()).unwrap_or_default());
    let mut links = Links::default();
    let mut search = Search::start(
        source.clone(),
        31,
        vec![server.at("문서")],
        Vec::new(),
        wake.clone(),
    );
    wait(&rx, "separate output directories");
    assert_eq!(
        search.poll(&mut links).unwrap().unwrap(),
        std::slice::from_ref(&pdf)
    );
    let sync = links.get(&pdf, &wake).unwrap().as_ref().unwrap();
    let (page, area) = sync.areas(&source, 31)[0];
    let origin = sync
        .origin(page, (area[0] + 1.0, area[1] + 1.0), Around::default())
        .unwrap();
    assert_eq!(origin.file, source);
    server.run("test ! -e marker && test ! -e 문서/marker");
}

#[test]
#[ignore = "needs a server"]
fn server_offers_both_jobs_for_a_shared_source_but_skips_linked_folders() {
    use crate::synctex::discover::Search;
    let server = Server::alone();
    server.run(
        r#"mkdir -p project/.vscode project/out project/appendix project/build elsewhere
        : > project/chapter.tex
        : > project/out/body.pdf
        : > project/appendix/extra.pdf
        : > elsewhere/linked.pdf
        ln -s ../elsewhere project/link
        cat > project/.vscode/settings.json <<'JSON'
        { "latex-workshop.latex.tools": [
            { "args": ["-outdir=out","-jobname=body","-auxdir=build"] },
            { "args": ["-outdir=appendix","-jobname=extra","-auxdir=build"] },
            { "args": ["-outdir=link","-jobname=linked","-auxdir=build"] },
        ] }
JSON"#,
    );
    server.send("paper.synctex.gz", "project/test.gz");
    server.run(
        r#"cd project || exit 1
        zcat test.gz | sed 's|^Input:1:.*|Input:1:./chapter.tex|' | gzip > build/body.synctex.gz
        cp build/body.synctex.gz build/extra.synctex.gz
        cp build/body.synctex.gz build/linked.synctex.gz"#,
    );
    let source = server.at("project/chapter.tex");
    let appendix = server.at("project/appendix/extra.pdf");
    let (tx, rx) = channel();
    let wake: crate::app::Wake = Arc::new(move || tx.send(()).unwrap_or_default());
    let mut links = Links::default();
    let mut search = Search::start(
        source.clone(),
        31,
        vec![server.at("project")],
        Vec::new(),
        wake.clone(),
    );
    wait(&rx, "two jobs");
    assert_eq!(
        search.poll(&mut links).unwrap().unwrap(),
        [appendix.clone(), server.at("project/out/body.pdf")]
    );
    links.choose(&appendix);
    if links.get(&appendix, &wake).is_none() {
        wait(&rx, "selected job")
    }
    let sync = links.get(&appendix, &wake).unwrap().as_ref().unwrap();
    assert_eq!(sync.areas(&source, 31)[0].0, 0);
}
