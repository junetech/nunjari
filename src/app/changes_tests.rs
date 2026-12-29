//! Tests for the list of changed files, diff layouts, and the toolbar.

use std::path::Path;
use std::sync::mpsc::Receiver;

use rune::{PopupEntry, Runtime};
use rune_kit::diff::DiffMode;

use super::tests::{begin, choose_look, compare, git, names, open_changes, press, wait_for};
use super::*;
use crate::render::tests::TempDir;
use crate::server_tests::Server;

const KOREAN: &str = "language ko";
const ENGLISH: &str = "language en";

fn frames(rt: &mut Runtime<App>) {
    for _ in 0..4 {
        rt.frame(0.1);
    }
}

/// Read the repository and branch names and their tooltips. Both labels must be read-only.
fn heading(rt: &Runtime<App>) -> [(String, Option<String>); 2] {
    let inside = |path: &str| path.split('/').any(|key| key == "heading");
    let elements = rt.elements().into_iter().filter(|e| inside(&e.path));
    let elements: Vec<_> = elements.collect();
    assert!(elements.iter().all(|e| !e.focusable && e.role != "button"));
    let texts = elements.into_iter().filter(|e| e.text.is_some());
    let texts: Vec<_> = texts.map(|e| (e.text.unwrap(), e.help)).collect();
    texts.try_into().expect("two names")
}

fn branch(rt: &Runtime<App>) -> String {
    heading(rt)[1].0.clone()
}

/// Wait for Git to report the expected branch.
fn wait_for_branch(rt: &mut Runtime<App>, name: &str) -> bool {
    let name = name.to_owned();
    wait_for(rt, 10.0, |c| !c.waiting() && c.branch() == name)
}

pub(super) fn mode(rt: &Runtime<App>) -> DiffMode {
    rt.state.changes().unwrap().state().mode()
}

/// Refresh the diff manually. Return `true` if the window needs a redraw.
fn read_again(rt: &mut Runtime<App>, rx: &Receiver<()>) -> bool {
    rt.update(|s, _| s.changes_mut().unwrap().refresh());
    let mut changed = false;
    while rt.state.changes().unwrap().waiting() {
        rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        rt.update(|s, tx| changed |= s.changes_mut().unwrap().poll(tx));
    }
    frames(rt);
    changed
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

/// Commit one file, then change one line in each block of 50 lines.
pub(super) fn repository(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    git(root, &["init", "-q", "-b", "main"]);
    let body = |mark: &str| -> String {
        let line = |i: usize| match i % 50 {
            25 => format!("{mark} {i}\n"),
            _ => format!("줄 {i}\n"),
        };
        (0..1000).map(line).collect()
    };
    write(root, "a.txt", &body("옛"));
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "a"]);
    write(root, "a.txt", &body("새"));
}

/// Open the diff for `root` with settings from the same directory as `store`.
fn changes(store: &Path, root: &Path, width: f32) -> (Runtime<App>, Receiver<()>) {
    let (mut rt, rx) = begin(store, vec![Location::Local(root.to_owned())]);
    rt.set_viewport((width, 900.0), 1.0);
    rt.update(|s, tx| s.show_changes(tx));
    compare(&mut rt, &rx);
    frames(&mut rt);
    (rt, rx)
}

#[test]
fn the_list_names_the_repository_and_the_branch() {
    let dir = TempDir::new("heading");
    let root = dir.0.join("저장소 1");
    let folder = root.join("절 1");
    std::fs::create_dir_all(&folder).unwrap();
    // Open an empty subfolder before the first commit.
    git(&root, &["init", "-q", "-b", "기능/첫-커밋"]);
    let (mut rt, rx) = open_changes(&folder);
    assert_eq!(rt.state.changes().unwrap().len(), 0);
    let [(name, path), (at, _)] = heading(&rt);
    assert_eq!((name.as_str(), at.as_str()), ("저장소 1", "기능/첫-커밋"));
    // Git resolves short names and links in the path.
    let path = std::fs::canonicalize(path.expect("the whole path")).unwrap();
    assert_eq!(path, std::fs::canonicalize(&root).unwrap());
    let named = |rt: &Runtime<App>, name: &str| {
        let mut all = rt.elements().into_iter();
        all.any(|e| e.accessible_name.as_deref() == Some(name))
    };
    assert!(named(&rt, "저장소: 저장소 1") && named(&rt, "브랜치: 기능/첫-커밋"));
    choose_look(&mut rt, ENGLISH);
    assert!(named(&rt, "Repository: 저장소 1") && named(&rt, "Branch: 기능/첫-커밋"));
    choose_look(&mut rt, KOREAN);
    assert_eq!(rt.state.title, "");

    let read = |rt: &mut Runtime<App>, rx: &Receiver<()>| {
        rt.update(|s, _| s.changes_mut().unwrap().refresh());
        compare(rt, rx);
        branch(rt)
    };
    for i in 0..100 {
        write(&root, &format!("{i}.txt"), "a\n");
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "a"]);
    git(&root, &["switch", "-q", "--detach"]);
    let id = std::fs::read_to_string(root.join(".git/HEAD")).unwrap();
    assert_eq!(read(&mut rt, &rx), format!("HEAD ({})", &id[..7]));

    // The tooltip shows the full branch name even when the label truncates it.
    let long = format!("feature/{}", "아주-긴-이름-".repeat(12));
    git(&root, &["switch", "-qc", &long]);
    for i in 0..100 {
        write(&root, &format!("{i}.txt"), "b\n");
    }
    assert_eq!(read(&mut rt, &rx), long);
    assert_eq!(heading(&rt)[1].1.as_deref(), Some(long.as_str()));
    let place = |rt: &Runtime<App>| {
        let mut all = rt.elements().into_iter();
        let found = all.find(|e| e.text.as_deref() == Some(long.as_str()));
        let found = found.unwrap();
        assert!(found.text_cut, "{:?}", found.rect);
        // Truncated text can end slightly before the edge of the sidebar.
        assert!(found.rect[0] + found.rect[2] <= SIDE, "{:?}", found.rect);
        [found.rect[0], found.rect[1]]
    };
    let before = place(&rt);
    // The names stay in place while the list scrolls.
    let first = |rt: &Runtime<App>| rt.find_by_role("button", "Modified 0.txt").is_ok();
    assert!(first(&rt));
    rt.wheel(100.0, 500.0, -1500.0);
    for _ in 0..20 {
        rt.frame(0.1);
    }
    assert!(!first(&rt), "the list has scrolled");
    assert_eq!(place(&rt), before);
}

#[test]
fn another_branch_with_the_same_files_is_noticed() {
    let dir = TempDir::new("same files");
    repository(&dir.0);
    let (mut rt, rx) = open_changes(&dir.0);
    let read = |rt: &mut Runtime<App>| read_again(rt, &rx);
    assert!(!read(&mut rt));
    let revision = rt.state.changes().unwrap().revision();
    git(&dir.0, &["switch", "-qc", "topic/a"]);
    assert!(read(&mut rt));
    assert!(!read(&mut rt));
    frames(&mut rt);
    assert_eq!(branch(&rt), "topic/a");
    assert_eq!(rt.state.changes().unwrap().revision(), revision);

    // Rely on the file watcher from here on.
    rt.poll = Some(poll);
    assert!(wait_for(&mut rt, 5.0, |c| c.is_watched() && !c.waiting()));
    assert!(!wait_for(&mut rt, 1.5, |_| false));
    let requests = |rt: &Runtime<App>| rt.state.changes().unwrap().requests();
    let before = requests(&rt);
    git(&dir.0, &["switch", "-q", "main"]);
    assert!(wait_for_branch(&mut rt, "main"));
    assert_eq!(branch(&rt), "main");
    git(&dir.0, &["branch", "-qm", "main", "trunk"]);
    assert!(wait_for_branch(&mut rt, "trunk"));
    // Allow one extra refresh for the two branch changes.
    assert!(!wait_for(&mut rt, 2.0, |_| false));
    let reads = requests(&rt) - before;
    assert!((2..=3).contains(&reads), "{reads}");
}

/// After `git init` in a subfolder, a refresh must show the new repository name.
/// Both repositories have an empty diff and the same branch name.
#[test]
fn another_repository_with_the_same_branch_is_noticed() {
    let dir = TempDir::new("same branch");
    let (outer, inner) = (dir.0.join("outer"), dir.0.join("outer/inner"));
    std::fs::create_dir_all(&inner).unwrap();
    git(&outer, &["init", "-q", "-b", "main"]);
    let (mut rt, rx) = open_changes(&inner);
    let shown = |rt: &Runtime<App>| heading(rt).map(|(name, _)| name);
    assert_eq!(shown(&rt), ["outer", "main"]);
    assert!(!read_again(&mut rt, &rx));
    git(&inner, &["init", "-q", "-b", "main"]);
    assert!(read_again(&mut rt, &rx));
    assert_eq!(shown(&rt), ["inner", "main"]);
    assert!(!read_again(&mut rt, &rx));
}

#[test]
#[ignore = "needs a server"]
fn a_server_repository_has_its_name_branch_and_host() {
    let server = Server::new();
    server.run(
        "mkdir -p '저장소 1/절 1'; cd '저장소 1'; git init -q -b 기능/첫-커밋 .
        git config user.name t; git config user.email t@example.com
        git config commit.gpgsign false",
    );
    let dir = TempDir::new("server heading");
    let store = dir.0.join("session.json");
    let (mut rt, rx) = begin(&store, vec![server.at("저장소 1/절 1")]);
    rt.update(|s, tx| s.show_changes(tx));
    compare(&mut rt, &rx);
    let [(name, path), (at, _)] = heading(&rt);
    assert_eq!((name.as_str(), at.as_str()), ("저장소 1", "기능/첫-커밋"));
    let whole = format!("{}:{}/저장소 1", server.host, server.folder);
    assert_eq!(path.as_deref(), Some(whole.as_str()));

    rt.poll = Some(poll);
    let run = |script: &str| server.run(&format!("cd '저장소 1'; {script}"));
    run("echo a > 절\\ 1/a.txt; git add -A; git commit -qm a; echo b > 절\\ 1/a.txt");
    assert!(wait_for(&mut rt, 20.0, |c| c.diff_files() == 1 && !c.waiting()));
    assert!(!wait_for(&mut rt, 7.0, |_| false));
    let requests = |rt: &Runtime<App>| rt.state.changes().unwrap().requests();
    let before = requests(&rt);
    // Switch branches without changing any files.
    run("git switch -qc main");
    assert!(wait_for_branch(&mut rt, "main"));
    assert_eq!(branch(&rt), "main");
    let id = run("git switch -q --detach; git rev-parse HEAD");
    assert!(wait_for_branch(&mut rt, &format!("HEAD ({})", &id[..7])));
    assert!(!wait_for(&mut rt, 7.0, |_| false));
    let reads = requests(&rt) - before;
    assert!((2..=4).contains(&reads), "{reads}");
}

#[test]
fn states_are_the_same_letters_in_both_languages() {
    let dir = TempDir::new("states");
    let root = &dir.0;
    git(root, &["init", "-q", "-b", "main"]);
    // Enable copy detection so the diff includes a copied file.
    git(root, &["config", "diff.renames", "copies"]);
    std::fs::create_dir(root.join("절")).unwrap();
    let text = |name: &str| (0..50).map(|i| format!("{name} {i}\n")).collect::<String>();
    for name in ["절/m.txt", "d.txt", "r.txt", "c.txt", "x.txt"] {
        write(root, name, &text(name));
    }
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "a"]);
    git(root, &["switch", "-qc", "b"]);
    write(root, "x.txt", "b\n");
    git(root, &["commit", "-qam", "b"]);
    git(root, &["switch", "-q", "main"]);
    write(root, "x.txt", "c\n");
    git(root, &["commit", "-qam", "c"]);
    let merge = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["merge", "-q", "b"])
        .output();
    assert!(!merge.unwrap().status.success(), "a conflict");
    write(root, "절/m.txt", &(text("절/m.txt") + "더\n"));
    std::fs::remove_file(root.join("d.txt")).unwrap();
    git(root, &["mv", "r.txt", "r2.txt"]);
    write(root, "c.txt", &(text("c.txt") + "더\n"));
    write(root, "c2.txt", &text("c.txt"));
    write(root, "a.txt", "a\n");
    git(root, &["add", "a.txt", "c.txt", "c2.txt"]);
    write(root, "u.txt", "u\n");

    let (mut rt, rx) = open_changes(root);
    let expected = [
        ("A", "Added", "a.txt"),
        ("M", "Modified", "c.txt"),
        ("C", "Copied", "c2.txt"),
        ("D", "Deleted", "d.txt"),
        ("R", "Renamed", "r2.txt"),
        ("!", "Conflict", "x.txt"),
        ("M", "Modified", "절/m.txt"),
        ("U", "Untracked", "u.txt"),
    ];
    let mut seen = Vec::new();
    for theme in [Theme::Dark, Theme::Light] {
        let k = Kit::neutral(theme == Theme::Dark);
        choose_look(&mut rt, theme.id());
        for language in [KOREAN, ENGLISH] {
            choose_look(&mut rt, language);
            let all = rt.elements();
            let rows = all.iter().filter(|e| e.role == "button");
            let rows = rows.filter(|e| {
                expected
                    .iter()
                    .any(|(_, state, path)| e.label.as_deref() == Some(&format!("{state} {path}")))
            });
            let rows: Vec<_> = rows.collect();
            assert_eq!(rows.len(), expected.len());
            let mut starts = Vec::new();
            for (row, (letter, state, path)) in rows.into_iter().zip(expected) {
                assert_eq!(row.label.as_deref(), Some(&*format!("{state} {path}")));
                let inside = format!("{}/", row.path);
                let texts = all.iter().filter(|e| e.path.starts_with(&inside));
                let texts: Vec<_> = texts.filter(|e| e.text.is_some()).collect();
                let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
                let shown = |i: usize| texts[i].text.as_deref().unwrap();
                assert_eq!((shown(0), shown(1)), (letter, name));
                assert_eq!(texts[0].text_color, texts[1].text_color, "{path}");
                assert_ne!(texts[1].text_color, Some(k.c.text_base), "{path}");
                if !folder.is_empty() {
                    assert_eq!(shown(2), folder);
                    assert_eq!(texts[2].text_color, Some(k.c.text_muted));
                }
                // The status code must not overlap the filename.
                assert!(texts[0].rect[0] + texts[0].rect[2] <= texts[1].rect[0]);
                starts.push(texts[1].rect[0]);
                seen.push((theme == Theme::Dark, letter, texts[0].text_color));
            }
            assert!(starts.iter().all(|x| *x == starts[0]), "{starts:?}");
            // The diff header uses the English status in both languages.
            assert!(all.iter().any(|e| e.text.as_deref() == Some("Added")));
        }
    }
    let half = seen.len() / 2;
    assert_ne!(seen[0].2, seen[half].2, "the themes have different colors");

    // Stage the file without editing it. Only its conflict status changes in the list.
    git(root, &["add", "x.txt"]);
    assert!(read_again(&mut rt, &rx));
    assert!(!read_again(&mut rt, &rx));
    rt.click_by_role("button", "Modified x.txt");
    // A file without a diff still opens in a tab.
    rt.click_by_role("button", "Untracked u.txt");
    rt.frame(0.1);
    assert!(names(&rt.state).contains(&"u.txt".to_owned()));
}

#[test]
fn the_layout_of_the_diff_is_kept() {
    let dir = TempDir::new("layout");
    let (root, store) = (dir.0.join("repo"), dir.0.join("session.json"));
    repository(&root);
    let file = store.with_file_name("settings.json");
    let saved = || std::fs::read_to_string(&file).unwrap();
    let place = |rt: &mut Runtime<App>| {
        let mut place = None;
        rt.update(|s, _| place = s.changes().unwrap().top_line());
        place.expect("a line")
    };
    let (mut rt, _rx) = changes(&store, &root, 1200.0);
    assert_eq!(mode(&rt), DiffMode::Unified);
    assert!(saved().contains("\"splitDiff\": false"));
    for _ in 0..5 {
        rt.click_by_role("button", "다음 변경");
        rt.frame(0.1);
        rt.frame(0.1);
    }
    let before = place(&mut rt);
    assert!(before.1 > 100, "{before:?}");
    rt.click_by_role("radio", "나눠 보기");
    frames(&mut rt);
    assert_eq!(mode(&rt), DiffMode::Split);
    assert_eq!(place(&mut rt), before);
    assert!(saved().contains("\"splitDiff\": true"));

    // A narrow window uses unified view without overwriting the saved layout.
    rt.set_viewport((800.0, 900.0), 1.0);
    frames(&mut rt);
    assert_eq!(mode(&rt), DiffMode::Unified);
    assert!(rt.state.settings.split_diff && saved().contains("\"splitDiff\": true"));
    rt.set_viewport((1200.0, 900.0), 1.0);
    frames(&mut rt);
    assert_eq!(mode(&rt), DiffMode::Split);

    // Close the tab and open it again.
    let id = rt.state.here().shown().unwrap().id;
    rt.update(|s, tx| s.close_tab(id, tx));
    frames(&mut rt);
    assert!(rt.state.changes().is_none());
    rt.update(|s, tx| s.show_changes(tx));
    frames(&mut rt);
    assert_eq!(mode(&rt), DiffMode::Split);

    // Quit with a narrow window and restart with a wide one.
    rt.set_viewport((800.0, 900.0), 1.0);
    frames(&mut rt);
    drop(rt);
    let (mut rt, rx) = changes(&store, &root, 1200.0);
    assert_eq!(mode(&rt), DiffMode::Split);
    for _ in 0..5 {
        rt.click_by_role("button", "다음 변경");
        rt.frame(0.1);
        rt.frame(0.1);
    }
    let before = place(&mut rt);

    // Simulate an external edit to settings.json while another tab is active.
    rt.update(|s, tx| s.open(vec![Location::Local(root.join("a.txt"))], tx));
    frames(&mut rt);
    std::fs::write(
        &file,
        saved().replace("\"splitDiff\": true", "\"splitDiff\": false"),
    )
    .unwrap();
    rt.window_focus(false);
    rt.window_focus(true);
    frames(&mut rt);
    assert!(!rt.state.settings.split_diff);
    rt.click_by_role("tab", "변경 내용");
    rt.frame(0.1);
    compare(&mut rt, &rx);
    assert_eq!((mode(&rt), place(&mut rt)), (DiffMode::Unified, before));
}

/// Simulate a left click at the given coordinates.
fn click(rt: &mut Runtime<App>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
}

/// Return the bounds of the Split or Join button and the Open and View buttons.
/// Each button must appear exactly once.
fn commands(rt: &Runtime<App>, split: &str) -> [[f32; 4]; 3] {
    [split, language::open(), language::view()].map(|name| {
        let all = rt.elements().into_iter();
        let same = all.filter(|e| e.role == "button" && e.label.as_deref() == Some(name));
        let [one] = same.collect::<Vec<_>>().try_into().expect(name);
        one.rect
    })
}

#[test]
fn the_commands_of_the_window_stay_at_the_top_right() {
    const SPLIT: &str = "좌우로 나누기";
    const JOIN: &str = "하나로 합치기";
    let dir = TempDir::new("commands");
    let paths = (0..12).map(|i| dir.0.join(format!("긴 이름의 파일 {i}.txt")));
    let paths: Vec<PathBuf> = paths.collect();
    paths.iter().for_each(|p| std::fs::write(p, "가").unwrap());
    let (mut rt, _rx) = begin(&dir.0.join("session.json"), Vec::new());
    // The tooltip appears only after a short hover.
    let help = |rt: &mut Runtime<App>, name: &str| -> String {
        let [x, y, w, h] = rt.find_by_role("button", name).unwrap().rect;
        rt.pointer_move(300.0, 300.0);
        rt.frame(0.1);
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.frame(0.01);
        assert!(rt.help_tooltip().is_none());
        rt.frame(1.0);
        rt.help_tooltip().expect("a tooltip").0.to_owned()
    };
    let disabled = |rt: &Runtime<App>, name| rt.find_by_role("button", name).unwrap().disabled;

    // An empty window has nothing to split.
    frames(&mut rt);
    assert!(disabled(&rt, SPLIT));
    let empty = commands(&rt, SPLIT);
    let [split, open, view] = empty;
    assert!((split[3] - open[3]).abs() < 0.5 && open[3] == view[3]);
    assert!(split[0] + split[2] < open[0] && open[0] + open[2] <= view[0]);
    assert_eq!(view[0] + view[2], 900.0);
    rt.click_by_role("button", SPLIT);
    assert_eq!(rt.state.halves.len(), 1);

    rt.update(|s, tx| s.open(paths.iter().cloned().map(Location::Local).collect(), tx));
    frames(&mut rt);
    assert_eq!(commands(&rt, SPLIT), empty, "many tabs");
    assert_eq!(help(&mut rt, SPLIT), format!("{SPLIT} Ctrl \\"));
    rt.click_by_role("button", SPLIT);
    frames(&mut rt);
    assert_eq!(rt.state.halves.len(), 2);
    assert_eq!(commands(&rt, JOIN), empty, "two panes");
    assert_eq!(help(&mut rt, JOIN), format!("{JOIN} Ctrl \\"));
    // The right tab strip must leave room for the toolbar.
    rt.update(|s, tx| s.open(paths.iter().cloned().map(Location::Local).collect(), tx));
    for width in [1400.0, 900.0, 620.0] {
        rt.set_viewport((width, 600.0), 1.0);
        // Let the layout settle after the resize.
        (0..8).for_each(|_| frames(&mut rt));
        let [split, _, view] = commands(&rt, JOIN);
        assert_eq!(view[0] + view[2], width);
        assert_eq!(
            (view[0] - split[0]).round(),
            (empty[2][0] - empty[0][0]).round()
        );
        // Each strip clips tabs that extend past its right edge.
        let strips = rt.elements().into_iter();
        let strips = strips.filter(|e| e.key.as_deref() == Some("tabs") && e.clips);
        let ends: Vec<f32> = strips.map(|e| e.rect[0] + e.rect[2]).collect();
        let [left, right] = ends.try_into().expect("two strips");
        assert!(left <= width / 2.0 && right > width / 2.0, "{left} {right}");
        assert!(right <= split[0], "{width}: {right} {split:?}");
    }
    press(&mut rt, Key::Command('\\'));
    assert_eq!(rt.state.halves.len(), 1);
    press(&mut rt, Key::Command('\\'));
    assert_eq!(rt.state.halves.len(), 2);
    rt.click_by_role("button", JOIN);
    frames(&mut rt);
    assert_eq!(rt.state.halves.len(), 1);
    choose_look(&mut rt, ENGLISH);
    let name = "Split into two panes";
    assert_eq!(help(&mut rt, name), format!("{name} Ctrl \\"));
}

/// A menu anchored to a tab can open offscreen when the tab strip scrolls.
#[test]
fn the_menus_open_below_their_buttons() {
    let dir = TempDir::new("menu place");
    let files: Vec<Location> = (0..12)
        .map(|i| {
            let path = dir.0.join(format!("문서 이름 {i}.txt"));
            std::fs::write(&path, "가").unwrap();
            Location::Local(path)
        })
        .collect();
    let (mut rt, _rx) = begin(&dir.0.join("session.json"), Vec::new());
    let check = |rt: &mut Runtime<App>, when: &str| {
        for name in ["열기", "보기"] {
            let [x, y, _, h] = rt.find_by_role("button", name).unwrap().rect;
            rt.click_by_role("button", name);
            let shown = rt.core_mut().take_popup().expect("a menu");
            let at = shown.expect("its button").at;
            assert_eq!(at, (x, y + h), "{name}, {when}");
            rt.resolve_popup(None).unwrap();
            rt.frame(0.1);
        }
    };
    check(&mut rt, "without a tab");
    rt.update(|s, tx| s.open(files[..1].to_vec(), tx));
    frames(&mut rt);
    check(&mut rt, "one tab");
    rt.update(|s, tx| s.open(files.clone(), tx));
    (0..8).for_each(|_| frames(&mut rt));
    let first = rt.find_by_role("tab", "문서 이름 0.txt").unwrap().rect;
    assert!(first[0] < 0.0, "the tabs are scrolled: {first:?}");
    check(&mut rt, "many tabs");
    rt.update(|s, tx| s.split(tx));
    (0..8).for_each(|_| frames(&mut rt));
    check(&mut rt, "two panes");
}

#[test]
fn the_open_menu_uses_the_pane_that_was_active() {
    let dir = TempDir::new("open menu");
    let file = |name: String| {
        let path = dir.0.join(name);
        std::fs::write(&path, "가").unwrap();
        path
    };
    let items = |rt: &Runtime<App>| -> Vec<(String, Option<String>)> {
        let menu = rt.popup_menu().expect("a menu");
        let items = menu.entries().iter().map(|e| match e {
            PopupEntry::Item(i) => {
                let hint = i.shortcut_hint_text().map(str::to_owned);
                (i.title().to_owned(), hint)
            }
            _ => panic!("only items"),
        });
        items.collect()
    };
    let (mut rt, _rx) = begin(&dir.0.join("session.json"), Vec::new());
    for (language, open, view, titles) in [
        (
            KOREAN,
            "열기",
            "보기",
            ["파일 열기", "폴더 열기", "서버 폴더 열기"],
        ),
        (
            ENGLISH,
            "Open",
            "View",
            ["Open file", "Open folder", "Open server folder"],
        ),
        (
            KOREAN,
            "열기",
            "보기",
            ["파일 열기", "폴더 열기", "서버 폴더 열기"],
        ),
    ] {
        choose_look(&mut rt, language);
        for name in [open, view] {
            assert!(super::tests::shows(&rt, &format!("{name} ▾")));
        }
        assert!(!super::tests::shows(&rt, "+"));
        rt.click_by_role("button", open);
        rt.frame(0.1);
        let [file, folder, server] = titles.map(str::to_owned);
        let hint = Some("Ctrl+O".to_owned());
        assert_eq!(items(&rt), [(file, hint), (folder, None), (server, None)]);
        rt.resolve_popup(None).unwrap();
        rt.frame(0.1);
    }
    assert!(names(&rt.state).is_empty() && rt.state.folder.is_none());

    let (first, folder) = (file("a.txt".into()), dir.0.join("폴더"));
    std::fs::create_dir(&folder).unwrap();
    rt.update(|s, tx| {
        s.open(vec![Location::Local(folder.clone())], tx);
        s.open(vec![Location::Local(first)], tx);
        s.split(tx);
    });
    frames(&mut rt);
    let tabs = |rt: &Runtime<App>| [0, 1].map(|half| rt.state.halves[half].tabs.len());
    for (i, half) in [0, 1, 0, 1].into_iter().enumerate() {
        // Activate a pane, then click near either edge of the Open button.
        let [_, open, _] = commands(&rt, "하나로 합치기");
        click(&mut rt, [400.0, 800.0][half], 400.0);
        assert_eq!(rt.state.half, half);
        let x = [open[0] + 4.0, open[0] + open[2] - 4.0][i % 2];
        let before = tabs(&rt);
        click(&mut rt, x, open[1] + 14.0);
        assert_eq!(items(&rt).len(), 3);
        rt.resolve_popup(None).unwrap();
        rt.frame(0.1);
        assert_eq!((rt.state.half, tabs(&rt)), (half, before), "cancelled");
        assert_eq!(
            *rt.state.folder.as_ref().unwrap().root(),
            Location::Local(folder.clone())
        );

        click(&mut rt, x, open[1] + 14.0);
        rt.resolve_popup(Some(FILES)).unwrap();
        rt.frame(0.1);
        let chosen = Some(vec![file(format!("메뉴 {i}.txt"))]);
        rt.resolve_file_dialog_files(chosen).unwrap();
        rt.frame(0.1);
        let mut expected = before;
        expected[half] += 1;
        assert_eq!((rt.state.half, tabs(&rt)), (half, expected));

        press(&mut rt, Key::Command('o'));
        let chosen = Some(vec![file(format!("단축키 {i}.txt"))]);
        rt.resolve_file_dialog_files(chosen).unwrap();
        rt.frame(0.1);
        expected[half] += 1;
        assert_eq!(tabs(&rt), expected);
    }
}
