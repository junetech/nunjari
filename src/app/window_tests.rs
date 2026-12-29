use std::path::{Path, PathBuf};

use rune::{Env, Key, KeyEvent, LaunchArgs, Mods, Runtime};
use rune_kit::diff::DiffMode;

use super::changes_tests::{mode, repository};
use super::tests::{loaded, names, wait_for};
use super::windows::on_open_args;
use super::*;
use crate::language::Language;
use crate::look::Theme;
use crate::render::tests::TempDir;
use crate::session::read;

struct Desk {
    dir: TempDir,
    windows: Windows,
}

/// Start a test window with the same inputs as `main`.
fn show(app: App) -> Runtime<App> {
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut rt = app.build().headless_runtime((900.0, 600.0), env);
    rt.frame(0.0);
    rt
}

impl Desk {
    /// Launch Nunjari and return the windows in opening order.
    fn start(dir: TempDir, start: &[&PathBuf]) -> (Self, Vec<Runtime<App>>) {
        let settings = settings::Store::open(dir.0.join("settings.json"));
        let start = start.iter().map(|p| Location::Local(p.to_path_buf()));
        let store = dir.0.join("session.json");
        let first = App::new(Some(store), Some(settings), start.collect());
        let windows = first.windows.clone();
        let desk = Desk { dir, windows };
        let mut all = vec![show(first)];
        all.extend(desk.opened());
        (desk, all)
    }

    /// Windows opened since the previous call.
    fn opened(&self) -> Vec<Runtime<App>> {
        self.windows.take_shown().into_iter().map(show).collect()
    }

    fn next(&self) -> Runtime<App> {
        let [rt] = self.opened().try_into().ok().expect("one new window");
        rt
    }

    /// Tabs saved for each window.
    fn saved(&self) -> Vec<Vec<String>> {
        let name = |t: &Saved| t.at.name();
        let tabs = |s: Session| s.halves.iter().flat_map(|h| &h.tabs).map(name).collect();
        let all = read(&self.dir.0.join("session.json"));
        all.into_iter().map(tabs).collect()
    }
}

fn files<const N: usize>(dir: &TempDir, names: [&str; N]) -> [PathBuf; N] {
    names.map(|name| {
        let path = dir.0.join(name);
        let lines: String = (0..2000).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&path, lines).unwrap();
        path
    })
}

fn open(rt: &mut Runtime<App>, path: &Path) {
    rt.update(|s, tx| s.open(vec![Location::Local(path.to_owned())], tx));
    rt.frame(0.1);
}

fn press(rt: &mut Runtime<App>, key: char, shift: bool) {
    let mods = Mods {
        ctrl: true,
        shift,
        ..Mods::default()
    };
    let key = Key::Command(key);
    rt.key(KeyEvent { key, mods });
    rt.frame(0.1);
}

/// Focus one window.
fn come_to(all: &mut [Runtime<App>], index: usize) {
    for rt in all.iter_mut() {
        rt.window_focus(false);
        rt.frame(0.1);
    }
    all[index].window_focus(true);
    for rt in all {
        rt.frame(0.1);
    }
}

fn quit(all: &mut [Runtime<App>]) {
    for rt in all {
        rt.update(windows::on_quit);
    }
}

#[test]
fn quitting_brings_every_window_back_with_the_last_used_one_in_front() {
    let dir = TempDir::new("windows quit");
    let [a, b, c, d] = files(&dir, ["a.txt", "b.txt", "c.txt", "d.txt"]);
    let (desk, mut all) = Desk::start(dir, &[&a]);
    assert_eq!(all.len(), 1);
    for path in [&b, &c] {
        press(&mut all[0], 'n', true);
        all.push(desk.next());
        let last = all.len() - 1;
        assert_eq!(names(&all[last].state), [""; 0]);
        come_to(&mut all, last);
        open(&mut all[last], path);
    }
    assert_eq!(desk.saved(), [["c.txt"], ["b.txt"], ["a.txt"]]);
    come_to(&mut all, 1);
    quit(&mut all);
    assert_eq!(desk.saved(), [["b.txt"], ["c.txt"], ["a.txt"]]);
    drop(all);

    // The frontmost window opens last and displays the file specified on the command line.
    let (desk, all) = Desk::start(desk.dir, &[&d]);
    let tabs: Vec<_> = all.iter().map(|rt| names(&rt.state)).collect();
    assert_eq!(tabs, [vec!["a.txt"], vec!["c.txt"], vec!["b.txt", "d.txt"]]);
    assert_eq!(desk.saved()[0], ["b.txt", "d.txt"]);
}

#[test]
fn a_closed_window_stays_closed_unless_it_was_the_last_one() {
    let dir = TempDir::new("windows close");
    let [a, b] = files(&dir, ["a.txt", "b.txt"]);
    let (desk, mut all) = Desk::start(dir, &[&a]);
    press(&mut all[0], 'n', true);
    let mut second = desk.next();
    open(&mut second, &b);
    let mut first = all.remove(0);
    first.request_close();
    drop(first);
    assert_eq!(desk.saved(), [["b.txt"]]);
    second.request_close();
    drop(second);
    assert_eq!(desk.saved(), [["b.txt"]]);
    let (_desk, all) = Desk::start(desk.dir, &[]);
    assert_eq!(all.len(), 1);
    assert_eq!(names(&all[0].state), ["b.txt"]);
}

#[test]
fn ctrl_q_quits_and_ctrl_shift_q_does_not() {
    let (_desk, mut all) = Desk::start(TempDir::new("windows ctrl q"), &[]);
    press(&mut all[0], 'q', true);
    assert_eq!(all[0].take_shell_request(), None);
    press(&mut all[0], 'q', false);
    assert_eq!(all[0].take_shell_request(), Some(rune::Shell::Quit));
}

#[test]
fn a_tab_moves_to_a_new_window_with_its_place() {
    let dir = TempDir::new("windows move");
    let [a, b] = files(&dir, ["a.txt", "b.txt"]);
    let (desk, mut all) = Desk::start(dir, &[&a]);
    let rt = &mut all[0];
    let menu = |rt: &mut Runtime<App>, chosen| {
        let id = rt.state.here().shown().unwrap().id;
        rt.update(|s, tx| s.tab_menu(id, tx));
        rt.frame(0.1);
        rt.resolve_popup(Some(chosen))
    };
    // Moving the only tab would leave this window empty.
    let id = rt.state.here().shown().unwrap().id;
    assert!(!rt.state.can_leave(id));
    open(rt, &b);
    let wait = |rt: &mut Runtime<App>| {
        for _ in 0..200 {
            if loaded(&rt.state) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            rt.update(|s, tx| {
                poll(s, 0.0, tx);
            });
            rt.frame(0.1);
        }
        panic!("no document");
    };
    wait(rt);
    let id = rt.state.here().shown().unwrap().id;
    rt.update(|s, tx| s.text_in(id).unwrap().scroll_to(1500, tx));
    rt.frame(0.1);
    let place = rt.state.session().halves[0].tabs[1].place.clone();
    assert!(matches!(place, Place::Line(1500)), "{place:?}");
    menu(rt, "leave").unwrap();
    rt.frame(0.1);
    assert_eq!(names(&rt.state), ["a.txt"]);
    let mut new = desk.next();
    wait(&mut new);
    assert_eq!(names(&new.state), ["b.txt"]);
    assert_eq!(new.state.session().halves[0].tabs[0].place, place);
    assert_eq!(desk.saved(), [["b.txt"], ["a.txt"]]);
}

#[test]
fn settings_reach_every_window() {
    let dir = TempDir::new("windows settings");
    let [a] = files(&dir, ["a.txt"]);
    let (desk, mut all) = Desk::start(dir, &[&a]);
    press(&mut all[0], 'n', true);
    all.push(desk.next());
    let light = Theme::Light;
    let [first, second] = &mut all[..] else {
        unreachable!()
    };
    second.update(|s, tx| {
        s.change_look(light.id(), tx);
        s.change_look(&format!("{LANGUAGE}{}", Language::English.id()), tx);
    });
    second.frame(0.1);
    first.frame(0.1);
    let chosen = second.state.settings.clone();
    assert!(chosen.theme == light && chosen.language == Language::English);
    assert_eq!(first.state.settings, chosen);

    // Font previews apply to all windows and end when another window gains focus.
    second.update(|s, tx| {
        s.change_look(TEXT_FONT, tx);
        let Some(Panel::Fonts(_)) = s.panel else {
            panic!("no fonts")
        };
        s.move_choice(&KeyEvent::from(Key::Down), tx);
    });
    first.frame(0.1);
    let preview = second.state.settings.clone();
    assert_ne!(preview, chosen);
    assert_eq!(first.state.settings, preview);
    come_to(&mut all, 0);
    let [first, second] = &all[..] else {
        unreachable!()
    };
    assert!(second.state.panel.is_none());
    assert_eq!(second.state.settings, chosen);
    assert_eq!(first.state.settings, chosen);
}

#[test]
fn the_layout_of_the_diff_reaches_every_window() {
    let dir = TempDir::new("windows layout");
    let root = dir.0.join("repo");
    repository(&root);
    let (desk, mut all) = Desk::start(dir, &[&root]);
    press(&mut all[0], 'n', true);
    all.push(desk.next());
    let folder = Location::Local(root.clone());
    all[1].update(|s, tx| s.open(vec![folder], tx));
    for rt in &mut all {
        rt.set_viewport((1200.0, 900.0), 1.0);
        rt.poll = Some(poll);
        rt.update(|s, tx| s.show_changes(tx));
        assert!(wait_for(rt, 10.0, |c| c.diff_files() == 1 && !c.waiting()));
    }
    // The diff of the first window is behind another tab, some way down.
    for _ in 0..5 {
        all[0].click_by_role("button", "다음 변경");
        all[0].frame(0.1);
        all[0].frame(0.1);
    }
    // The first line on screen is an added one, which has another row in two columns.
    let is_added = |rt: &Runtime<App>| {
        let state = rt.state.changes().unwrap().state();
        let row = state.row_meta(state.visible_rows().start).unwrap();
        row.old_line.is_none() && row.new_line.is_some()
    };
    for _ in 0..200 {
        if is_added(&all[0]) {
            break;
        }
        all[0].wheel(700.0, 500.0, -6.0);
        for _ in 0..8 {
            all[0].frame(0.1);
        }
    }
    assert!(is_added(&all[0]));
    let line = |rt: &Runtime<App>| rt.state.changes().unwrap().top_line();
    let before = line(&all[0]);
    assert!(before.as_ref().unwrap().1 > 100, "{before:?}");
    open(&mut all[0], &root.join("a.txt"));
    for (pick, expected) in [
        ("나눠 보기", DiffMode::Split),
        ("합쳐 보기", DiffMode::Unified),
        ("나눠 보기", DiffMode::Split),
    ] {
        all[1].click_by_role("radio", pick);
        for rt in &mut all {
            rt.frame(0.1);
            rt.frame(0.1);
            assert_eq!(mode(rt), expected);
        }
    }
    all[0].click_by_role("tab", "변경 내용");
    for _ in 0..4 {
        all[0].frame(0.1);
    }
    assert_eq!(mode(&all[0]), DiffMode::Split);
    let ((path, at), (old_path, old)) = (line(&all[0]).unwrap(), before.unwrap());
    // Less than a pixel of the line above can be on screen.
    assert!(path == old_path && at.abs_diff(old) <= 1, "{at} {old}");
}

#[test]
fn another_start_opens_files_in_the_last_used_window() {
    let dir = TempDir::new("windows launch");
    let [a, b, c] = files(&dir, ["a.txt", "b.txt", "c.txt"]);
    let (desk, mut all) = Desk::start(dir, &[&a]);
    press(&mut all[0], 'n', true);
    all.push(desk.next());
    // Rune sends launch arguments to the oldest open window.
    let mut launch = |used: usize, name: &PathBuf| {
        come_to(&mut all, used);
        let args = vec![name.file_name().unwrap().to_owned()];
        let launch = LaunchArgs::new(args, Some(desk.dir.0.clone()));
        all[0].update(|s, tx| on_open_args(s, launch, tx));
        for rt in &mut all {
            rt.frame(0.1);
        }
        [names(&all[0].state), names(&all[1].state)]
    };
    assert_eq!(launch(1, &b), [vec!["a.txt"], vec!["b.txt"]]);
    assert_eq!(launch(0, &c), [vec!["a.txt", "c.txt"], vec!["b.txt"]]);
}

#[test]
fn another_start_without_paths_opens_an_empty_window() {
    let dir = TempDir::new("windows start");
    let [a] = files(&dir, ["a.txt"]);
    let (desk, mut all) = Desk::start(dir, &[&a]);
    let launch = LaunchArgs::new(Vec::new(), Some(desk.dir.0.clone()));
    all[0].update(|s, tx| on_open_args(s, launch, tx));
    let new = desk.next();
    assert!(names(&new.state).is_empty() && new.state.folder.is_none());
    assert_eq!(names(&all[0].state), ["a.txt"]);
}
