//! Search bar tests for the PDF and text viewers.

use std::cell::Cell;
use std::sync::mpsc::Receiver;

use rune::{Env, Ime, Key, KeyEvent, Runtime};

use super::tests::{
    PAGE, begin, copied, ctrl_wheel, line_at, loaded, on_page, open_pages, press, read_pages,
    shows, type_text, until,
};
use super::*;
use crate::render::tests::TempDir;
use crate::search::SearchBar;

/// Open a file with 2,000 numbered lines separated by blank lines.
fn open_lines(dir: &TempDir, name: &str) -> (Runtime<App>, Receiver<()>) {
    let path = dir.0.join(name);
    let text: String = (0..2000).map(|i| format!("line {i}\n\n")).collect();
    std::fs::write(&path, text).unwrap();
    let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![Location::Local(path)]);
    until(&mut rt, &rx, loaded);
    (rt, rx)
}

fn is_open(rt: &Runtime<App>) -> bool {
    rt.find_by_role("textbox", "검색").is_ok() || rt.find_by_role("searchbox", "검색").is_ok()
}

/// Return true if the search field has keyboard focus.
fn is_typing(rt: &Runtime<App>) -> bool {
    let mut elements = rt.elements().into_iter();
    elements.any(|e| e.focused && e.key.as_deref().is_some_and(|k| k.starts_with("search")))
}

fn query(rt: &mut Runtime<App>) -> String {
    let id = rt.state.here().shown().unwrap().id;
    rt.state.query(id).unwrap().text.clone()
}

fn with_shift(key: Key) -> KeyEvent {
    let mut event = KeyEvent::from(key);
    event.mods.shift = true;
    event
}

fn frames(rt: &mut Runtime<App>) {
    for _ in 0..4 {
        rt.frame(0.1);
    }
}

thread_local! {
    /// Pane width and match count for the next frame.
    static DRAWN: Cell<(f32, &'static str)> = const { Cell::new((0.0, "")) };
}

#[test]
fn the_buttons_stay_in_place_while_the_count_changes() {
    fn bar(_: &App, _: &mut Cx<App>) -> El {
        let mut bar = SearchBar::default();
        bar.open();
        bar.field().replace_text("makespan");
        let (width, count) = DRAWN.get();
        let bar = bar.view(&Kit::neutral(false), 1, count.to_owned());
        col().child(col().w(width).children(bar))
    }
    let env = Env {
        system_dark: false,
        scale: 1.0,
    };
    let mut rt = Runtime::new(App::new(None, None, Vec::new()), bar, (900.0, 100.0), env);
    let widths = [900.0, 500.0, 420.0].into_iter();
    for (width, chosen) in widths.flat_map(|w| [(w, Language::Korean), (w, Language::English)]) {
        chosen.apply();
        let mut places = Vec::new();
        let counts = [
            language::searching(0),
            language::searching(8888),
            language::matches(8888),
            "3 / 48".to_owned(),
            String::new(),
        ];
        for count in &counts {
            let count: &'static str = count.clone().leak();
            DRAWN.set((width, count));
            rt.invalidate();
            // Let Rune finish animating the layout before measuring the buttons.
            for _ in 0..20 {
                rt.frame(0.1);
            }
            let button = |name| rt.find_by_role("button", name).expect(name).rect;
            let buttons = [
                language::previous_match(),
                language::next_match(),
                language::close_search(),
            ];
            let buttons = buttons.map(button);
            let shown = rt.elements().into_iter();
            let mut shown = shown.filter(|e| e.text.as_deref() == Some(count));
            let count = shown.next().expect("the count").rect;
            let typed = rt.elements().into_iter();
            let mut typed = typed.filter(|e| e.key.as_deref() == Some(&search_key(1)));
            let typed = typed.next().expect("the field").rect;
            // The query, count, and buttons must fit in that order without overlap.
            assert!(typed[2] >= 150.0, "{width}: {typed:?}");
            assert!(typed[0] + typed[2] <= count[0], "{typed:?} {count:?}");
            assert!(count[0] + count[2] <= buttons[0][0], "{count:?}");
            assert!(buttons[2][0] + buttons[2][2] <= width, "{buttons:?}");
            places.push(buttons);
        }
        assert!(places.windows(2).all(|p| p[0] == p[1]), "{places:?}");
    }
}

#[test]
fn a_document_stays_in_place_when_the_bar_opens_or_closes() {
    let dir = TempDir::new("search-place");
    let (mut rt, _rx) = open_lines(&dir, "a.txt");
    let id = rt.state.here().shown().unwrap().id;
    for line in [0, 700, 1999] {
        rt.update(|s, tx| s.text_in(id).unwrap().scroll_to(2 * line, tx));
        frames(&mut rt);
        // Track a line that stays visible when the search bar opens.
        let seen = format!("line {}", (line + 5).min(1995));
        let place = |rt: &Runtime<App>| line_at(rt, &seen).expect("on screen")[1];
        let before = place(&rt);
        press(&mut rt, Key::Command('f'));
        assert!(is_open(&rt) && is_typing(&rt));
        assert!((place(&rt) - before).abs() < 1.0, "opened at line {line}");
        press(&mut rt, Key::Escape);
        assert!(!is_open(&rt) && !is_typing(&rt));
        let after = place(&rt);
        assert!(
            (after - before).abs() < 1.0,
            "closed at line {line}: {before} {after}"
        );
    }

    let dir = TempDir::new("search-place-pdf");
    let (mut rt, _rx) = open_pages(&dir, &[PAGE; 9]);
    for (turn, page) in [(0.0, 1), (-900.0, 3), (-90000.0, 9)] {
        rt.wheel(400.0, 300.0, turn);
        for _ in 0..20 {
            rt.frame(0.1);
        }
        let before = on_page(&rt, page, 0.0, 0.0);
        press(&mut rt, Key::Command('f'));
        assert!(is_open(&rt) && is_typing(&rt));
        assert_eq!(on_page(&rt, page, 0.0, 0.0), before, "opened at {page}");
        press(&mut rt, Key::Escape);
        assert!(!is_open(&rt) && !is_typing(&rt));
        assert_eq!(on_page(&rt, page, 0.0, 0.0), before, "closed at {page}");
    }
}

#[test]
fn a_closed_search_goes_on_with_f3() {
    let dir = TempDir::new("search-again");
    let (mut rt, _rx) = open_lines(&dir, "a.txt");
    // With no previous query, F3 focuses the search field.
    press(&mut rt, Key::Function(3));
    assert!(is_typing(&rt));
    type_text(&mut rt, "line 7");
    assert!(shows(&rt, "111개"));
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Enter);
    assert!(shows(&rt, "2 / 111"));
    press(&mut rt, with_shift(Key::Enter));
    assert!(shows(&rt, "1 / 111"));
    press(&mut rt, with_shift(Key::Function(3)));
    assert!(shows(&rt, "111 / 111"));
    press(&mut rt, Key::Escape);
    assert!(!is_open(&rt));
    assert!(!shows(&rt, "111 / 111"));
    press(&mut rt, Key::Function(3));
    assert!(
        is_open(&rt) && !is_typing(&rt),
        "the keys still go to the text"
    );
    assert!(shows(&rt, "1 / 111"));
    rt.click_by_role("button", "검색 닫기");
    rt.frame(0.1);
    assert!(!is_open(&rt));
    // Like Ctrl+F, the search button selects the previous query so typing replaces it.
    rt.click_by_role("button", "검색");
    rt.frame(0.1);
    rt.frame(0.1);
    assert!(is_typing(&rt));
    assert_eq!(query(&mut rt), "line 7");
    type_text(&mut rt, "x");
    assert_eq!(query(&mut rt), "x");
    assert!(shows(&rt, "0개"));
}

#[test]
fn a_closed_bar_stops_the_search_of_a_pdf() {
    let dir = TempDir::new("search-stop");
    let (mut rt, rx) = open_pages(&dir, &[PAGE; 30]);
    let waiting = |rt: &mut Runtime<App>| rt.state.pdf().unwrap().waiting_pages();
    press(&mut rt, Key::Command('f'));
    type_text(&mut rt, "shop");
    assert!(waiting(&mut rt) > 20);
    press(&mut rt, Key::Escape);
    assert!(waiting(&mut rt) <= 2, "only those under the pointer");
    press(&mut rt, Key::Function(3));
    assert!(waiting(&mut rt) > 20);
    until(&mut rt, &rx, |s| read_pages(s) == 30);
    press(&mut rt, Key::Function(3));
    let place = |rt: &Runtime<App>, count: &str| shows(rt, &format!("{count} / 30"));
    assert!(place(&rt, "1") || place(&rt, "2"));
    let next = if place(&rt, "1") { "2" } else { "3" };
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.pdf().unwrap().matches(), 0, "no highlights");
    press(&mut rt, Key::Function(3));
    assert_eq!(rt.state.pdf().unwrap().matches(), 30);
    assert!(place(&rt, next), "the result after the last one");
}

/// The input method handles Enter and Escape during Korean text composition.
#[test]
fn keys_that_end_a_composition_do_nothing_else() {
    let dir = TempDir::new("search-korean");
    let path = dir.0.join("a.txt");
    std::fs::write(&path, "작업\n기계\n작업\n").unwrap();
    let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![Location::Local(path)]);
    until(&mut rt, &rx, loaded);
    press(&mut rt, Key::Command('f'));
    let ime = |rt: &mut Runtime<App>, event| {
        rt.ime(event);
        frames(rt);
    };
    ime(&mut rt, Ime::Commit("작".to_owned()));
    ime(&mut rt, Ime::Preedit("업".to_owned(), None, Vec::new()));
    press(&mut rt, Key::Enter);
    assert!(shows(&rt, "2개"), "no result has been chosen");
    press(&mut rt, Key::Escape);
    assert!(is_open(&rt) && is_typing(&rt));
    ime(&mut rt, Ime::Commit("업".to_owned()));
    assert_eq!(query(&mut rt), "작업");
    press(&mut rt, Key::Enter);
    assert!(shows(&rt, "1 / 2"));
    press(&mut rt, Key::Escape);
    assert!(!is_open(&rt));
}

#[test]
fn a_selection_within_a_line_becomes_the_query() {
    let dir = TempDir::new("search-selected");
    let (mut rt, _rx) = open_lines(&dir, "a.txt");
    let select = |rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)| {
        rt.pointer_move(from.0, from.1);
        rt.frame(0.1);
        rt.pointer_down(from.0, from.1);
        for i in 1..=10 {
            let at = |a: f32, b: f32| a + (b - a) * i as f32 / 10.0;
            rt.pointer_move(at(from.0, to.0), at(from.1, to.1));
            rt.frame(0.02);
        }
        rt.pointer_up(to.0, to.1);
        rt.frame(1.0);
    };
    let [x, y, _, h] = line_at(&rt, "line 5").unwrap();
    select(&mut rt, (x + 1.0, y + h / 2.0), (x + 600.0, y + h / 2.0));
    press(&mut rt, Key::Command('f'));
    assert_eq!(query(&mut rt), "line 5");
    press(&mut rt, Key::Escape);
    // A multiline selection leaves the previous query intact.
    let [x, y, _, h] = line_at(&rt, "line 7").unwrap();
    select(&mut rt, (x + 1.0, y + h / 2.0), (x + 600.0, y + 5.0 * h));
    press(&mut rt, Key::Command('f'));
    assert_eq!(query(&mut rt), "line 5");

    let dir = TempDir::new("search-selected-pdf");
    let (mut rt, _rx) = open_pages(&dir, &[PAGE, PAGE]);
    let (from, to) = (on_page(&rt, 1, 0.12, 0.18), on_page(&rt, 1, 0.9, 0.18));
    select(&mut rt, from, to);
    press(&mut rt, Key::Command('c'));
    let selected = copied(&mut rt).expect("a selection");
    press(&mut rt, Key::Command('f'));
    assert_eq!(query(&mut rt), selected);
}

#[test]
fn each_pane_has_its_own_bar() {
    let dir = TempDir::new("search-panes");
    let (mut rt, rx) = open_lines(&dir, "a.txt");
    press(&mut rt, Key::Command('\\'));
    until(&mut rt, &rx, loaded);
    frames(&mut rt);
    let bars = |s: &App| {
        let open = |half: &Half| match &half.shown().unwrap().viewer {
            Some(Viewer::Text(t)) => t.is_searching(),
            _ => panic!("a text"),
        };
        [open(&s.halves[0]), open(&s.halves[1])]
    };
    assert_eq!(bars(&rt.state), [false, false]);
    press(&mut rt, Key::Command('1'));
    press(&mut rt, Key::Command('f'));
    type_text(&mut rt, "line 7");
    assert_eq!(bars(&rt.state), [true, false]);
    press(&mut rt, Key::Command('2'));
    press(&mut rt, Key::Command('f'));
    assert_eq!(bars(&rt.state), [true, true]);
    assert_eq!(query(&mut rt), "");
    press(&mut rt, Key::Escape);
    assert_eq!(bars(&rt.state), [true, false]);
    // Only the pane containing the selection can use it as a search query.
    let [x, y, _, h] = line_at(&rt, "line 5").unwrap();
    assert!(x < 450.0, "in the left pane");
    for (pane, expected) in [('2', ""), ('1', "line")] {
        for _ in 0..2 {
            rt.pointer_down(x + 2.0, y + h / 2.0);
            rt.pointer_up(x + 2.0, y + h / 2.0);
            rt.frame(0.01);
        }
        // The double-click also selects the space after the word.
        let selected = rt.selection().expect("a selection").text().to_owned();
        assert_eq!(selected, "line ");
        press(&mut rt, Key::Command(pane));
        press(&mut rt, Key::Command('f'));
        assert_eq!(query(&mut rt), expected);
        press(&mut rt, Key::Escape);
        rt.frame(1.0);
    }
}

#[test]
fn a_rendered_document_is_searched_in_its_source() {
    let is_rendered = |s: &App| s.viewer().and_then(Viewer::is_document) == Some(true);
    let dir = TempDir::new("search-rendered");
    let (mut rt, _rx) = open_lines(&dir, "a.md");
    assert!(is_rendered(&rt.state));
    press(&mut rt, Key::Command('f'));
    assert!(!is_rendered(&rt.state) && is_typing(&rt));
    type_text(&mut rt, "line 7");
    assert!(shows(&rt, "111개"));
    // Switching back to the Markdown source restores the search bar.
    rt.click_by_role("button", "렌더링한 문서 보기");
    frames(&mut rt);
    assert!(is_rendered(&rt.state) && !is_open(&rt));
    press(&mut rt, Key::Function(3));
    assert!(!is_rendered(&rt.state) && is_open(&rt));
    assert!(shows(&rt, "1 / 111"));
}

#[test]
fn the_wheel_zooms_around_the_pointer_below_the_bar() {
    let dir = TempDir::new("search-zoom");
    let (mut rt, _rx) = open_pages(&dir, &[PAGE; 9]);
    rt.wheel(400.0, 300.0, -900.0);
    for _ in 0..20 {
        rt.frame(0.1);
    }
    press(&mut rt, Key::Command('f'));
    frames(&mut rt);
    let y = 420.0;
    let under = |rt: &Runtime<App>| {
        (1..=9).find_map(|page| {
            let name = format!("페이지 {page}");
            let [_, top, _, height] = rt.find_by_role("img", &name).ok()?.rect;
            let part = (y - top) / height;
            (0.0..1.0).contains(&part).then_some((page, part * height))
        })
    };
    let height = |rt: &Runtime<App>| rt.find_by_role("img", "페이지 1").unwrap().rect[3];
    let (before, was) = (under(&rt).expect("a page"), height(&rt));
    for _ in 0..4 {
        ctrl_wheel(&mut rt, 450.0, y, 1.0);
    }
    let after = under(&rt).expect("a page");
    let grown = height(&rt) / was;
    assert!(grown > 1.3);
    assert_eq!(after.0, before.0);
    assert!(
        (after.1 - before.1 * grown).abs() < 3.0,
        "{before:?} {after:?}"
    );
}
