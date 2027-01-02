//! File visibility in the tree, the finder and the View menu.

use std::path::Path;
use std::sync::mpsc::Receiver;

use rune::{ElementInfo, Key, Runtime};

use super::tests::{begin, choose_look, loaded, names, press, shows, type_text, until};
use super::*;
use crate::folder::tests::project;
use crate::render::tests::TempDir;

#[test]
fn copy_the_visibility_prompt_without_opening_a_folder() {
    let dir = TempDir::new("visibility prompt");
    let (mut rt, _rx) = begin(&dir.0.join("session.json"), Vec::new());
    for (language, title, end) in [
        (
            "language en",
            "Copy file visibility prompt",
            "My request:\n\n",
        ),
        (
            "language ko",
            "파일 표시 설정 프롬프트 복사",
            "요청 사항:\n\n",
        ),
    ] {
        choose_look(&mut rt, language);
        rt.click_by_role("button", language::view());
        rt.frame(0.1);
        let menu = rt.popup_menu().unwrap();
        assert!(menu.entries().windows(2).any(|pair| matches!(pair,
            [rune::PopupEntry::Item(prompt), rune::PopupEntry::Item(edit)]
            if prompt.id() == COPY_VISIBILITY_PROMPT && prompt.title() == title
                && prompt.is_enabled() && edit.id() == EDIT
        )));
        rt.resolve_popup(Some(COPY_VISIBILITY_PROMPT)).unwrap();
        rt.frame(0.1);
        let write = rt.take_copy_request().unwrap();
        let text = write.content().text();
        assert!(text.ends_with(end));
        assert!(text.contains(".nunjari.jsonc") && text.contains(".gitignore"));
        assert!(text.contains("```jsonc") && text.contains("output/**/*.sol"));
        assert!(text.contains(r#""fileScanInclusions": []"#));
        assert!(rt.state.notice.is_none());
        assert!(rt.complete_copy(write.id().unwrap(), Ok(())));
        rt.frame(0.1);
        assert!(shows(&rt, language::prompt_copied()));
        press(&mut rt, Key::Escape);
        assert!(rt.state.notice.is_none());
    }
}

#[test]
fn check_the_repository_root_at_copy_time_without_refreshing() {
    let dir = TempDir::new("visibility prompt in subfolder");
    let root = dir.0.join("repo");
    std::fs::create_dir(&root).unwrap();
    project(&root);
    let config = root.join(".nunjari.jsonc");
    let legacy = root.join(".nunjari.json");
    let (mut rt, rx) = begin(
        &dir.0.join("session.json"),
        vec![Location::Local(root.join("build"))],
    );
    until(&mut rt, &rx, is_git);
    for lang in ["language en", "language ko"] {
        choose_look(&mut rt, lang);
        for exists in [true, false] {
            if !exists {
                std::fs::rename(&config, &legacy).unwrap();
            }
            choose_look(&mut rt, COPY_VISIBILITY_PROMPT);
            until(&mut rt, &rx, |s| s.visibility_check.is_none());
            let prompt = super::tests::copied(&mut rt).unwrap();
            let expected = if exists {
                language::update_visibility_prompt()
            } else {
                language::create_visibility_prompt()
            };
            assert_eq!(prompt, expected);
            assert_eq!(prompt.contains("```jsonc"), !exists);
            assert_eq!(config.exists(), exists);
            if !exists {
                std::fs::rename(&legacy, &config).unwrap();
            }
        }
    }
}

#[test]
fn report_a_failed_visibility_prompt_copy() {
    let dir = TempDir::new("clipboard error");
    let (mut rt, _rx) = begin(&dir.0.join("session.json"), Vec::new());
    choose_look(&mut rt, COPY_VISIBILITY_PROMPT);
    let id = rt.take_copy_request().unwrap().id().unwrap();
    assert!(rt.complete_copy(id, Err(rune::CopyError::Failed("busy".into()))));
    rt.frame(0.1);
    assert!(shows(&rt, language::prompt_not_copied()));
}

/// Open the sample repository.
fn open(dir: &TempDir) -> (Runtime<App>, Receiver<()>) {
    let root = dir.0.join("repo");
    std::fs::create_dir_all(&root).unwrap();
    project(&root);
    let store = dir.0.join("session.json");
    let (mut rt, rx) = begin(&store, vec![Location::Local(root)]);
    until(&mut rt, &rx, is_git);
    (rt, rx)
}

#[test]
fn dismiss_the_visibility_hint_and_keep_the_inclusion_marker() {
    let dir = TempDir::new("visibility hint");
    let (mut rt, rx) = open(&dir);
    let hint = language::dismiss_visibility_hint();
    assert!(!has(&rt, hint));
    rt.click_by_role("button", "build");
    rt.frame(0.1);
    let marked = |rt: &Runtime<App>| {
        rt.elements()
            .iter()
            .any(|e| e.help == Some(language::inclusion_help("build/*.pdf")))
    };
    assert!(marked(&rt));
    press_filter(&mut rt, 0);
    until(&mut rt, &rx, all_read);
    assert!(has(&rt, hint) && marked(&rt));
    rt.click_by_role("button", hint);
    rt.frame(0.1);
    assert!(!has(&rt, hint));
    let mut saved = settings::Store::open(dir.0.join("settings.json"));
    assert!(!saved.read().unwrap().settings.unwrap().show_visibility_hint);
    press_filter(&mut rt, 0);
    press_filter(&mut rt, 0);
    assert!(!has(&rt, hint));
}

#[test]
fn visibility_menu_copies_a_ready_to_send_request() {
    let dir = TempDir::new("visibility menu");
    let (mut rt, rx) = open(&dir);
    choose_look(&mut rt, "language en");
    press_filter(&mut rt, 0);
    until(&mut rt, &rx, all_read);
    let [x, y, w, h] = rt.find_by_role("button", "main.pdf").unwrap().rect;
    let (x, y) = (x + w / 2., y + h / 2.);
    rt.focus_by_role("button", "main.pdf");
    rt.frame(0.1);
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    for _ in 0..5 {
        rt.frame(0.1);
    }
    assert!(rt.state.visibility_menu.is_some());
    // The file behind the menu must not handle the copy-path shortcut.
    assert_eq!(super::reference_tests::ctrl_shift_c(&mut rt), None);
    assert!(rt.state.visibility_menu.is_some());
    rt.click_by_role("menuitem", language::visibility_submenu());
    for _ in 0..6 {
        rt.frame(0.1);
    }
    rt.click_by_role("menuitem", "This file");
    for _ in 0..4 {
        rt.frame(0.1);
    }
    assert!(rt.state.visibility_menu.is_none());
    until(&mut rt, &rx, |s| s.visibility_check.is_none());
    let write = rt.take_copy_request().unwrap();
    let text = write.content().text();
    assert!(
        text.starts_with(language::update_visibility_prompt()),
        "{text}"
    );
    assert!(text.ends_with(r#""main.pdf""#), "{text}");
    rt.complete_copy(write.id().unwrap(), Ok(()));
    rt.frame(0.1);
    assert!(shows(&rt, language::visibility_request_copied()));
}

#[test]
fn touch_a_hidden_folder_to_create_a_rule_in_the_repository_root() {
    use rune::TouchPhase;
    let dir = TempDir::new("folder visibility prompt");
    let root = dir.0.join("repo");
    let sub = root.join("sub");
    std::fs::create_dir_all(sub.join("out [1]")).unwrap();
    super::tests::git(&root, &["init", "-q"]);
    std::fs::write(root.join(".gitignore"), "sub/out*/\n").unwrap();
    std::fs::write(sub.join("out [1]/run.log"), "done").unwrap();
    std::fs::write(sub.join("readme"), "").unwrap();
    let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![Location::Local(sub)]);
    until(&mut rt, &rx, is_git);
    choose_look(&mut rt, "language en");
    press_filter(&mut rt, 0);
    until(&mut rt, &rx, all_read);
    let [x, y, w, h] = rt.find_by_role("button", "out [1]").unwrap().rect;
    let (x, y) = (x + w / 2., y + h / 2.);
    rt.touch(1, TouchPhase::Started, x, y, 0.);
    rt.frame(0.8);
    rt.touch(1, TouchPhase::Ended, x, y, 0.81);
    for _ in 0..6 {
        rt.frame(0.1);
    }
    assert!(rt.state.visibility_menu.is_some());
    for (id, label) in [
        (2, language::visibility_submenu()),
        (3, "All files in out [1] and its subfolders"),
    ] {
        let [x, y, w, h] = rt.find_by_role("menuitem", label).unwrap().rect;
        let (x, y) = (x + w / 2., y + h / 2.);
        rt.touch(id, TouchPhase::Started, x, y, id as f64);
        rt.touch(id, TouchPhase::Ended, x, y, id as f64 + 0.04);
        for _ in 0..6 {
            rt.frame(0.1);
        }
    }
    until(&mut rt, &rx, |s| s.visibility_check.is_none());
    let prompt = super::tests::copied(&mut rt).unwrap();
    assert!(prompt.starts_with(language::create_visibility_prompt()));
    assert!(prompt.ends_with(r#""sub/out [[]1]/**""#), "{prompt}");
    assert!(!root.join(".nunjari.jsonc").exists());
}

#[test]
fn toggle_tex_outputs_in_the_tree_and_finder() {
    let dir = TempDir::new("tex view");
    let root = dir.0.join("repo");
    std::fs::create_dir(&root).unwrap();
    project(&root);
    std::fs::write(root.join(".latexmkrc"), "$out_dir = 'build';").unwrap();
    std::fs::write(root.join("build/main.pdf"), "").unwrap();
    let rules = r#"{"fileScanInclusions":["build/paper.pdf"]}"#;
    std::fs::write(root.join(".nunjari.jsonc"), rules).unwrap();
    let store = dir.0.join("session.json");
    let (mut rt, rx) = begin(&store, vec![Location::Local(root.clone())]);
    let ready = |s: &App| s.folder().is_some_and(|f| f.is_git() && !f.is_busy());
    until(&mut rt, &rx, ready);
    rt.click_by_role("button", "build");
    rt.frame(0.1);
    for on in [true, false, true] {
        if rt.state.settings.show_tex_output_pdfs != on {
            choose_look(&mut rt, TEX_PDFS);
        }
        until(&mut rt, &rx, ready);
        assert_eq!(has(&rt, "build/main.pdf"), on);
        assert!(has(&rt, "build/paper.pdf"));
        let folder = rt.state.folder().unwrap();
        assert_eq!(
            folder.tex_output("build/main.pdf"),
            on.then_some(".latexmkrc")
        );
        assert_eq!(folder.inclusion("build/paper.pdf"), Some("build/paper.pdf"));
        press(&mut rt, Key::Command('p'));
        type_text(&mut rt, "main.pdf");
        until(&mut rt, &rx, ready);
        assert_eq!(found(&rt, "build/main.pdf"), on);
        press(&mut rt, Key::Escape);
    }
    assert_eq!(
        std::fs::read_to_string(root.join(".nunjari.jsonc")).unwrap(),
        rules
    );
}

fn is_git(s: &App) -> bool {
    s.folder().is_some_and(Folder::is_git)
}

fn has(rt: &Runtime<App>, path: &str) -> bool {
    rt.find_by_role("button", path).is_ok()
}

fn found(rt: &Runtime<App>, path: &str) -> bool {
    rt.find_by_role("option", path).is_ok()
}

/// The filter buttons on screen: first that of the tree, then that of the finder.
fn filters(rt: &Runtime<App>) -> Vec<ElementInfo> {
    let elements = rt.elements().into_iter();
    let is_filter = |e: &ElementInfo| e.key.as_deref() == Some("filter");
    elements.filter(is_filter).collect()
}

/// Press a filter button with the pointer.
fn press_filter(rt: &mut Runtime<App>, n: usize) {
    let [x, y, w, h] = filters(rt)[n].rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    rt.frame(0.1);
}

fn all_read(s: &App) -> bool {
    let folder = s.folder().unwrap();
    folder.shows_all() && folder.rows().iter().any(|r| r.extra)
}

fn all_searched(s: &App) -> bool {
    s.folder().is_some_and(|f| f.shows_all() && f.has_files())
}

fn query(rt: &Runtime<App>) -> String {
    rt.state.choice().unwrap().query.text.clone()
}

fn paste_path(rt: &mut Runtime<App>, path: String) {
    rt.paste(path.clone());
    rt.frame(0.1);
    rt.frame(0.1);
    assert_eq!(query(rt), path);
}

#[test]
fn paste_a_full_path_without_opening_a_folder() {
    let dir = TempDir::new("full path");
    let file = dir.0.join("초안 1.txt");
    std::fs::write(&file, "first").unwrap();
    let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![]);
    press(&mut rt, Key::Command('p'));
    // Paste and submit in the same frame, before the background check replies.
    rt.paste(format!("\"{}\"", file.display()));
    press(&mut rt, Key::Enter);
    until(&mut rt, &rx, |s| s.panel.is_none());
    assert_eq!(names(&rt.state), ["초안 1.txt"]);
    assert!(rt.state.folder().is_none());

    // Forward slashes and uppercase letters must not create a second tab.
    press(&mut rt, Key::Command('p'));
    let path = file.to_str().unwrap().replace('\\', "/");
    paste_path(&mut rt, path.to_ascii_uppercase());
    until(&mut rt, &rx, |s| s.choice().unwrap().chosen().is_some());
    let item = rt.state.choice().unwrap().chosen().unwrap().to_owned();
    assert!(item.eq_ignore_ascii_case(&path));
    rt.click_by_role("option", &item);
    rt.frame(0.1);
    assert!(rt.state.panel.is_none());
    assert_eq!(names(&rt.state), ["초안 1.txt"]);
}

#[test]
fn a_full_path_can_open_a_hidden_file_or_one_outside_the_folder() {
    let dir = TempDir::new("direct");
    let (mut rt, rx) = open(&dir);
    let root = dir.0.join("repo");
    let other = dir.0.join("main.tex");
    std::fs::write(&other, "outside").unwrap();
    for file in [root.join(r"output\run 01\debug.log"), other] {
        press(&mut rt, Key::Command('p'));
        paste_path(&mut rt, file.to_string_lossy().into_owned());
        until(&mut rt, &rx, |s| {
            s.choice().unwrap().chosen().is_some() && !s.folder().unwrap().is_reading_files()
        });
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.here().shown().unwrap().path, Location::Local(file));
        let folder = rt.state.folder().unwrap();
        assert_eq!(folder.root(), &Location::Local(root.clone()));
        assert!(!folder.shows_all());
    }
}

#[test]
fn editing_a_submitted_full_path_cancels_the_open() {
    let dir = TempDir::new("replace path");
    let (mut rt, rx) = open(&dir);
    let file = dir.0.join(r"repo\main.tex");
    let longer = file.with_extension("text");
    std::fs::write(&longer, "second").unwrap();
    press(&mut rt, Key::Command('p'));
    paste_path(&mut rt, file.to_string_lossy().into_owned());
    press(&mut rt, Key::Enter);
    type_text(&mut rt, "t");
    until(&mut rt, &rx, |s| s.choice().unwrap().chosen().is_some());
    assert!(
        rt.state
            .choice()
            .unwrap()
            .chosen()
            .unwrap()
            .ends_with("/main.text")
    );
    assert!(names(&rt.state).is_empty());
    press(&mut rt, Key::Escape);
    press(&mut rt, Key::Command('p'));
    type_text(&mut rt, "main");
    until(&mut rt, &rx, |s| s.choice().unwrap().chosen().is_some());
    assert!(found(&rt, "main.tex"));
}

#[test]
fn the_tree_and_the_finder_share_the_choice() {
    let dir = TempDir::new("filter");
    let (mut rt, rx) = open(&dir);
    assert!(has(&rt, "main.tex") && has(&rt, "build") && !has(&rt, "main.pdf"));
    assert_eq!(filters(&rt).len(), 1);
    press_filter(&mut rt, 0);
    until(&mut rt, &rx, all_read);
    assert!(has(&rt, "main.pdf") && has(&rt, "target") && has(&rt, ".github"));
    assert!(!has(&rt, ".git"));

    // The finder starts with the same choice, and changes it for both.
    press(&mut rt, Key::Command('p'));
    until(&mut rt, &rx, all_searched);
    type_text(&mut rt, "log");
    assert!(found(&rt, "output/run 01/debug.log"));
    press_filter(&mut rt, 1);
    assert!(!rt.state.folder().unwrap().shows_all());
    assert!(!has(&rt, "main.pdf") && !found(&rt, "output/run 01/debug.log"));
    assert_eq!(query(&rt), "log");
    // The field still has the keyboard, and the cursor is where it was.
    type_text(&mut rt, "x");
    assert_eq!(query(&rt), "logx");
    press(&mut rt, Key::Escape);
    assert!(rt.state.panel.is_none() && !rt.state.folder().unwrap().shows_all());
    press_filter(&mut rt, 0);
    press(&mut rt, Key::Command('p'));
    press(&mut rt, Key::Escape);
    assert!(rt.state.folder().unwrap().shows_all());
}

#[test]
fn a_search_without_a_match_can_go_on_in_all_files() {
    let dir = TempDir::new("offer");
    let (mut rt, rx) = open(&dir);
    press(&mut rt, Key::Command('p'));
    // Wait for the file list before reporting no matches.
    type_text(&mut rt, "debug");
    assert!(shows(&rt, language::reading_files()));
    assert!(!has(&rt, language::search_all_files()));
    let read = |s: &App| !s.folder().unwrap().is_reading_files();
    until(&mut rt, &rx, read);
    assert!(shows(&rt, language::no_such_file()));
    rt.click_by_role("button", language::search_all_files());
    rt.frame(0.1);
    assert!(shows(&rt, language::reading_files()));
    until(&mut rt, &rx, all_searched);
    assert_eq!(query(&rt), "debug");
    assert!(found(&rt, "output/run 01/debug.log"));
    // The search covered all files, so there is no wider search to offer.
    type_text(&mut rt, "zzz");
    assert!(shows(&rt, language::no_such_file()));
    assert!(!has(&rt, language::search_all_files()));
    for _ in 0..3 {
        press(&mut rt, Key::Backspace);
    }
    press(&mut rt, Key::Enter);
    until(&mut rt, &rx, loaded);
    assert_eq!(names(&rt.state), ["debug.log"]);

    // Reapplying the filters keeps the tab open. Only the tab persists.
    press_filter(&mut rt, 0);
    assert!(!rt.state.folder().unwrap().shows_all());
    assert_eq!(names(&rt.state), ["debug.log"]);
    press_filter(&mut rt, 0);
    rt.update(windows::on_quit);
    let store = dir.0.join("session.json");
    let stored = std::fs::read_to_string(&store).unwrap();
    assert!(stored.contains("debug.log") && !stored.contains("all"));
    drop(rt);
    let (mut rt, rx) = begin(&store, Vec::new());
    until(&mut rt, &rx, is_git);
    assert!(!rt.state.folder().unwrap().shows_all());
    assert_eq!(names(&rt.state), ["debug.log"]);
}

#[test]
fn the_selected_match_stays_selected() {
    let dir = TempDir::new("selected");
    let (mut rt, rx) = open(&dir);
    press(&mut rt, Key::Command('p'));
    let read = |s: &App| !s.folder().unwrap().is_reading_files();
    until(&mut rt, &rx, read);
    type_text(&mut rt, "result");
    press(&mut rt, Key::Down);
    let chosen = |rt: &Runtime<App>| rt.state.choice().unwrap().chosen().unwrap().to_owned();
    let before = chosen(&rt);
    assert_eq!(before, "output/run 01/result.sol");
    for _ in 0..2 {
        press_filter(&mut rt, 1);
        until(&mut rt, &rx, read);
        assert_eq!(chosen(&rt), before);
    }
}

#[test]
fn the_choice_lasts_until_another_folder_is_opened() {
    let dir = TempDir::new("lasts");
    let (mut rt, rx) = open(&dir);
    let all = |rt: &Runtime<App>| rt.state.folder().unwrap().shows_all();
    press_filter(&mut rt, 0);
    until(&mut rt, &rx, all_read);
    // The changes view has no file filter button.
    rt.click_by_role("button", language::changed_files());
    for _ in 0..4 {
        rt.frame(0.1);
    }
    assert!(filters(&rt).is_empty() && all(&rt));
    rt.click_by_role("button", language::file_list());
    rt.frame(0.1);
    assert!(filters(&rt).len() == 1 && all(&rt) && has(&rt, "main.pdf"));
    rt.click_by_role("button", language::refresh_list());
    let refreshed = |s: &App| !s.folder().unwrap().is_busy();
    until(&mut rt, &rx, refreshed);
    assert!(all(&rt) && has(&rt, "main.pdf"));
    let repo = Location::Local(dir.0.join("repo/build"));
    rt.update(|s, tx| s.open_folder(repo, tx));
    until(&mut rt, &rx, is_git);
    assert!(!all(&rt) && has(&rt, "paper.pdf") && !has(&rt, "paper.aux"));
    // Outside Git, neither the tree nor the finder has a filter button.
    let plain = Location::Local(dir.0.clone());
    rt.update(|s, tx| s.open_folder(plain, tx));
    until(&mut rt, &rx, |s| !s.folder().unwrap().rows().is_empty());
    press(&mut rt, Key::Command('p'));
    let read = |s: &App| !s.folder().unwrap().is_reading_files();
    until(&mut rt, &rx, read);
    type_text(&mut rt, "nothing");
    assert!(shows(&rt, language::no_such_file()));
    assert!(filters(&rt).is_empty() && !has(&rt, language::search_all_files()));
    press(&mut rt, Key::Escape);
    // The font picker shares the finder code but has no filter button.
    choose_look(&mut rt, TEXT_FONT);
    assert!(rt.state.choice().is_some() && filters(&rt).is_empty());
}

#[test]
fn the_button_tells_its_state_and_what_it_does() {
    let dir = TempDir::new("button");
    let (mut rt, _rx) = open(&dir);
    for (language, name, back) in [
        ("language ko", "모든 파일 표시", "파일 표시 규칙 적용"),
        ("language en", "Show all files", "Apply file filters"),
    ] {
        choose_look(&mut rt, language);
        for (selected, help) in [(false, language::filter_help()), (true, back)] {
            let button = filters(&rt).remove(0);
            assert_eq!(button.role, "button");
            assert_eq!(button.label.as_deref(), Some(name));
            assert_eq!(button.help.as_deref(), Some(help));
            // Elements do not tell whether a button is pressed. Its fill does.
            assert_eq!(button.fill.a > 0.0, selected);
            press_filter(&mut rt, 0);
        }
    }
}

/// The buttons above the tree must fit beside each other in both languages.
#[test]
fn the_buttons_above_the_tree_fit() {
    let dir = TempDir::new("fit");
    let (mut rt, _rx) = open(&dir);
    for language in ["language ko", "language en"] {
        choose_look(&mut rt, language);
        for _ in 0..2 {
            press_filter(&mut rt, 0);
            let button = |name| rt.find_by_role("button", name).expect(name).rect;
            let buttons = [
                button(language::file_list()),
                button(language::changed_files()),
                button(language::find_file()),
                button(language::refresh_list()),
                filters(&rt)[0].rect,
                button(language::close_folder()),
            ];
            println!("{buttons:?}");
            for pair in buttons.windows(2) {
                assert!(
                    pair[0][0] + pair[0][2] <= pair[1][0],
                    "{language}: {pair:?}"
                );
            }
            let [x, _, w, _] = buttons[5];
            assert!(x + w <= SIDE, "{language}: {buttons:?}");
        }
    }
}

/// Rows that come in above the first row on screen must not move it.
#[test]
fn the_tree_stays_in_place_when_rows_come_and_go() {
    let dir = TempDir::new("place");
    let root = dir.0.join("repo");
    std::fs::create_dir_all(&root).unwrap();
    project(&root);
    for i in 0..60 {
        std::fs::write(root.join(format!("a{i:02}.tex")), "").unwrap();
        std::fs::write(root.join(format!("a{i:02}.pdf")), "").unwrap();
    }
    let store = dir.0.join("session.json");
    let (mut rt, rx) = begin(&store, vec![Location::Local(root)]);
    until(&mut rt, &rx, is_git);
    // Exercise scroll anchoring with a constant viewport height.
    rt.state.settings.show_visibility_hint = false;
    let place = |rt: &mut Runtime<App>, name: &str| {
        for _ in 0..10 {
            rt.frame(0.1);
        }
        rt.find_by_role("button", name).expect(name).rect[1]
    };
    rt.update(|_, tx| tx.scroll_to_y(TREE, 30.0 * ROW + 5.0));
    // Four rows are above a00.tex.
    let before = place(&mut rt, "a26.tex");
    assert_eq!(before, BAR - 5.0);
    for _ in 0..2 {
        press_filter(&mut rt, 0);
        until(&mut rt, &rx, all_read);
        assert!(has(&rt, "a27.pdf"));
        assert_eq!(place(&mut rt, "a26.tex"), before);
        press_filter(&mut rt, 0);
        assert!(!has(&rt, "a27.pdf"));
        assert_eq!(place(&mut rt, "a26.tex"), before);
    }
    // If the first row disappears, the next surviving row stays in place.
    press_filter(&mut rt, 0);
    until(&mut rt, &rx, all_read);
    rt.update(|_, tx| tx.scroll_to_y(TREE, 61.0 * ROW));
    let below = place(&mut rt, "a27.tex");
    assert_eq!(place(&mut rt, "a27.pdf"), BAR);
    press_filter(&mut rt, 0);
    assert_eq!(place(&mut rt, "a27.tex"), below);
    // At the top, the first rows come into sight.
    rt.update(|_, tx| tx.scroll_to_y(TREE, 0.0));
    place(&mut rt, "build");
    press_filter(&mut rt, 0);
    assert_eq!(place(&mut rt, ".github"), BAR);
}

/// The selected match also stays in place when new rows appear above it.
#[test]
fn the_selected_match_stays_in_place() {
    let dir = TempDir::new("match place");
    let root = dir.0.join("repo");
    std::fs::create_dir_all(&root).unwrap();
    project(&root);
    for i in 0..40 {
        std::fs::write(root.join(format!("a{i:02}.tex")), "").unwrap();
        std::fs::write(root.join(format!("a{i:02}.pdf")), "").unwrap();
    }
    let store = dir.0.join("session.json");
    let (mut rt, rx) = begin(&store, vec![Location::Local(root)]);
    press(&mut rt, Key::Command('p'));
    let read = |s: &App| !s.folder().unwrap().is_reading_files();
    until(&mut rt, &rx, read);
    type_text(&mut rt, "a");
    for _ in 0..25 {
        press(&mut rt, Key::Down);
    }
    let place = |rt: &mut Runtime<App>| {
        for _ in 0..10 {
            rt.frame(0.1);
        }
        let chosen = rt.state.choice().unwrap().chosen().unwrap().to_owned();
        let at = rt.find_by_role("option", &chosen).expect("in sight").rect[1];
        (chosen, at)
    };
    let before = place(&mut rt);
    assert_eq!(before.0, "a25.tex");
    for _ in 0..2 {
        press_filter(&mut rt, 1);
        until(&mut rt, &rx, read);
        assert_eq!(place(&mut rt), before);
    }
    // The rules hide the selected file, so the best match is selected and must be on screen.
    press_filter(&mut rt, 1);
    until(&mut rt, &rx, read);
    press(&mut rt, Key::Down);
    assert_eq!(place(&mut rt).0, "a26.pdf");
    press_filter(&mut rt, 1);
    until(&mut rt, &rx, read);
    assert_eq!(place(&mut rt).0, "a00.tex");
}

/// Typing selects the best match, which must be on screen wherever the previous matches went.
#[test]
fn the_best_match_is_on_screen_after_typing() {
    let dir = TempDir::new("best match");
    let root = dir.0.join("repo");
    std::fs::create_dir_all(root.join("lx")).unwrap();
    project(&root);
    // The top match for "l" ranks lower for "lo".
    std::fs::write(root.join("l_o"), "").unwrap();
    for i in 0..60 {
        std::fs::write(root.join(format!("lx/x{i:02}lo")), "").unwrap();
    }
    let store = dir.0.join("session.json");
    let (mut rt, rx) = begin(&store, vec![Location::Local(root)]);
    press(&mut rt, Key::Command('p'));
    until(&mut rt, &rx, |s| !s.folder().unwrap().is_reading_files());
    for text in ["l", "o"] {
        type_text(&mut rt, text);
        for _ in 0..10 {
            rt.frame(0.1);
        }
        let choice = rt.state.choice().unwrap();
        let chosen = choice.chosen().unwrap().to_owned();
        assert!(found(&rt, &chosen), "{chosen} is not on screen");
    }
}

/// Defer the recursive search until the finder needs it.
#[test]
fn showing_all_files_reads_one_folder() {
    let dir = TempDir::new("many");
    let (mut rt, rx) = open(&dir);
    let deep = dir.0.join("repo/target/many");
    for i in 0..40 {
        let folder = deep.join(format!("{i}"));
        std::fs::create_dir_all(&folder).unwrap();
        for j in 0..25 {
            std::fs::write(folder.join(format!("{j}.o")), "").unwrap();
        }
    }
    press_filter(&mut rt, 0);
    until(&mut rt, &rx, all_read);
    let folder = rt.state.folder().unwrap();
    assert!(!folder.has_files() && !folder.is_busy());
    assert!(folder.rows().iter().all(|r| r.depth == 0));
    press(&mut rt, Key::Command('p'));
    until(&mut rt, &rx, all_searched);
    assert_eq!(rt.state.folder().unwrap().files().unwrap().len(), 1012);
}

#[test]
fn f5_reads_the_list_on_the_left_again() {
    let dir = TempDir::new("f5");
    let (mut rt, rx) = open(&dir);
    let root = rt.state.folder().unwrap().root().path();
    std::fs::write(Path::new(&root).join("new.txt"), "").unwrap();
    assert!(!has(&rt, "new.txt"));
    press(&mut rt, Key::Function(5));
    until(&mut rt, &rx, |s| !s.folder().unwrap().is_busy());
    assert!(has(&rt, "new.txt"));

    rt.click_by_role("button", language::changed_files());
    until(&mut rt, &rx, |s| !s.changes().unwrap().waiting());
    let requests = |rt: &Runtime<App>| rt.state.changes().unwrap().requests();
    let before = requests(&rt);
    press(&mut rt, Key::Function(5));
    assert_eq!(requests(&rt), before + 1);
    until(&mut rt, &rx, |s| !s.changes().unwrap().waiting());

    // F8 no longer triggers an action.
    let mut is_used = true;
    rt.update(|s, tx| is_used = on_key(s, &Key::Function(8).into(), tx));
    assert!(!is_used);
}
