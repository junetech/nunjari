//! Take screenshots without opening a window. See AGENTS.md for instructions.
use super::tests::{press, type_text};
use super::*;
use crate::render::tests::TempDir;
use rune::tooling::{HeadlessStepper, HeadlessStepperConfig};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

#[path = "capture_fixtures.rs"]
mod fixtures;

// In headless mode, Rune records native menu requests but does not draw the menus.
// For screenshots, use Rune Kit to draw the same menu items inside the window.
thread_local! {
    static MENU: std::cell::RefCell<Option<rune::PopupMenuRequest>> = const { std::cell::RefCell::new(None) };
}

fn capture_view(s: &App, cx: &mut Cx<App>) -> El {
    let kit = Kit::neutral(s.settings.theme.is_dark(cx.system_dark()));
    let mut layer = vec![];
    MENU.with_borrow(|menu| {
        if let Some(req) = menu {
            let _ = rune_kit::Menu::from_popup_menu("capture-menu", req, |_: &mut App, id, tx| {
                MENU.set(None);
                tx.resolve_popup_menu(id);
            })
            .build(&kit, &mut layer);
        }
    });
    rune_kit::root(view(s, cx), layer)
}

const SCENES: &str = include_str!("capture-scenes.txt");

#[test]
#[ignore = "renders documentation screenshots on a GPU"]
fn capture_ui() {
    let out = std::env::var_os("NUNJARI_SHOTS")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("target/captures"), PathBuf::from);
    let filter = std::env::var("NUNJARI_SCENES").unwrap_or_default();
    let names: Vec<_> = filter
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect();
    let scenes: Vec<_> = SCENES
        .lines()
        .filter_map(|line| line.split_once(';'))
        .collect();
    for name in &names {
        assert!(
            scenes.iter().any(|(n, _)| n == name),
            "unknown capture scene: {name}"
        );
    }
    let temp = TempDir::new("offscreen");
    fixtures::prepare(&temp.0);
    for (dark, theme) in [(true, "dark"), (false, "light")] {
        let dir = out.join(theme);
        fs::create_dir_all(&dir).unwrap();
        for &(title, commands) in &scenes {
            if names.is_empty() || names.contains(&title) {
                eprintln!("Capture {theme}/{title}");
                run_scene(&temp.0, &dir, dark, title, commands);
            }
        }
    }
    eprintln!("Saved screenshots to {}", out.display());
}

fn run_scene(examples: &Path, dir: &Path, dark: bool, title: &str, commands: &str) {
    let temp = TempDir::new("capture-settings");
    let store = settings::Store::open(temp.0.join("settings.json"));
    let mut app = App::new(None, Some(store), vec![]);
    app.settings.theme = if dark { Theme::Dark } else { Theme::Light };
    app.settings.language = Language::English;
    app.settings.show_visibility_hint = title == "visibility-hint";
    app.settings.code.now = if title == "prompt" { 9. } else { 12. };
    app.settings.document.now = 11.;
    app.settings.code_font = Some("D2Coding".into());
    app.settings.language.apply();
    let cfg = HeadlessStepperConfig::default()
        .size(1220., 736.)
        .scale(1.5)
        .dark(dark);
    MENU.set(None);
    let mut step = app
        .build_with_view(capture_view)
        .in_window_popup_menus(true)
        .on_popup_menu(|_, req, _| MENU.set(Some(req)))
        .headless_stepper(cfg)
        .unwrap();
    step.step_frame().unwrap();
    let mut base = examples.join("nunjari");
    for cmd in commands.split(';').map(str::trim) {
        let (op, arg) = cmd.split_once(' ').unwrap_or((cmd, ""));
        if op == "save" {
            let f = step.read_rgba_buffer().unwrap();
            let path = dir.join(format!("{arg}.png"));
            rune::render::write_png(&path, f.width, f.height, &f.bytes).unwrap();
            continue;
        }
        if op != "wait" {
            act(step.runtime_mut(), examples, &mut base, op, arg);
        }
        settle(
            &mut step,
            cmd,
            if op == "wait" {
                arg.parse().unwrap()
            } else {
                4
            },
        );
    }
}

// Render at least the requested number of frames and wait for background work to finish.
fn settle(step: &mut HeadlessStepper<App>, cmd: &str, minimum: usize) {
    let start = Instant::now();
    let mut quiet = 0;
    for n in 1.. {
        step.step_frame().unwrap();
        let s = &step.runtime().state;
        let pending = s.folder().is_some_and(Folder::is_busy)
            || s.jump.is_some()
            || s.halves
                .iter()
                .filter_map(Half::shown)
                .any(|tab| match &tab.viewer {
                    Some(Viewer::Pdf(p)) => {
                        p.is_reading() || p.drawn_pages() == 0 || p.waiting_pages() > 0
                    }
                    Some(Viewer::Text(t)) => t.lines() == 0,
                    Some(Viewer::Image(i)) => !i.is_settled(),
                    Some(Viewer::Changes(c)) => c.waiting(),
                    _ => false,
                });
        quiet = if pending { 0 } else { quiet + 1 };
        if n >= minimum && quiet >= 3 {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "timed out after {cmd}"
        );
        std::thread::sleep(Duration::from_millis(16));
    }
}

fn act(rt: &mut rune::Runtime<App>, examples: &Path, base: &mut PathBuf, op: &str, arg: &str) {
    let coords = || {
        arg.split_whitespace()
            .map(|s| s.parse::<f32>().unwrap())
            .collect::<Vec<_>>()
    };
    match op {
        "repo" => {
            *base = examples.join(arg);
            assert!(base.is_dir(), "missing example {arg}");
            rt.update(|s, tx| s.open_folder(Location::Local(base.clone()), tx));
        }
        "open" => {
            let path = base.join(arg);
            assert!(path.is_file(), "missing sample {arg}");
            rt.update(|s, tx| s.open_file(Location::Local(path), tx));
        }
        "reference" => rt.update(|s, tx| {
            let c = s.changes_mut().unwrap();
            let index = (0..c.len())
                .find(
                    |&i| matches!(c.item(i), Some(Item::File(f, _)) if f.path() == "src/reference.rs"),
                )
                .expect("reference diff");
            c.go_to_file(index, tx)
        }),
        "click" if arg == "View" => rt.click_by_role("button", language::view()),
        "click" => rt.click_by_role("button", arg),
        "radio" => rt.click_by_role("radio", arg),
        "move" => rt.update(|s, tx| s.move_tab(s.here().shown().unwrap().id, 1, tx)),
        "wheel" => {
            let v = coords();
            rt.pointer_move(v[0], v[1]);
            rt.wheel(v[0], v[1], v[2]);
        }
        "servers" => rt.update(|s, tx| {
            if s.servers().is_none() {
                s.choose(SERVER, tx);
            }
            s.servers().unwrap().example(arg == "browse");
        }),
        "zoom" => rt.update(|s, tx| s.pdf().unwrap().choose(arg, tx)),
        "jump" => {
            rt.update(|s, tx| s.go_to_page(s.here().shown().unwrap().id, arg.parse().unwrap(), tx))
        }
        "math" => rt.update(|s, tx| s.open_file(Location::Local(examples.join("Workshop.md")), tx)),
        "prompt" => {
            let path = examples.join("Prompt.txt");
            let request = "Show build/paper.pdf in the default file list.\nKeep the other files in build hidden.";
            std::fs::write(&path, format!("{}{request}", language::update_visibility_prompt())).unwrap();
            rt.update(|s, tx| s.open_file(Location::Local(path), tx));
        }
        "line" => rt.update(|s, tx| {
            let Some(Viewer::Text(t)) = s.viewer_mut() else {
                panic!("expected source view")
            };
            t.scroll_to(arg.parse().unwrap(), tx);
        }),
        "look" => rt.update(|s, tx| s.change_look(arg, tx)),
        "key" => press(
            rt,
            match arg {
                "esc" => Key::Escape,
                "enter" => Key::Enter,
                _ => Key::Command(arg.chars().next().unwrap()),
            },
        ),
        "type" => type_text(rt, arg),
        "constants" => {
            let (x, y) =
                super::reference_tests::select_lines(rt, ("const WHOLE:", 0), ("const PART:", 0));
            if arg == "menu" {
                rt.secondary_down(x - 2., y);
                rt.secondary_up(x - 2., y);
            }
        }
        "drag" => {
            let v = coords();
            rt.pointer_move(v[0], v[1]);
            rt.frame(0.1);
            rt.pointer_down(v[0], v[1]);
            rt.pointer_move(v[2], v[3]);
            rt.frame(0.1);
            rt.pointer_up(v[2], v[3]);
        }
        "triple" => {
            let v = coords();
            rt.pointer_move(v[0], v[1]);
            rt.frame(0.1);
            for _ in 0..3 {
                rt.pointer_down(v[0], v[1]);
                rt.pointer_up(v[0], v[1]);
                rt.frame(0.01);
            }
        }
        "right" => {
            let v = coords();
            rt.pointer_move(v[0], v[1]);
            rt.secondary_down(v[0], v[1]);
            rt.secondary_up(v[0], v[1]);
        }
        "hover" => {
            let v = coords();
            rt.pointer_move(v[0], v[1]);
        }
        "filter" => {
            let [x, y, w, h] = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("filter"))
                .unwrap()
                .rect;
            let (x, y) = (x + w / 2., y + h / 2.);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }

        _ => panic!("unknown capture action {op}"),
    }
}
