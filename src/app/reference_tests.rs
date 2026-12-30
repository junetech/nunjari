//! Test how selections become references, from mouse input to clipboard output.

use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use rune::{Key, KeyEvent, Mods, PopupEntry, Runtime};

use super::tests::{
    PAGE, begin, copied, git, loaded, on_page, open_changes, open_pages, press, read_pages, until,
    wait_for,
};
use super::*;
use crate::render::tests::TempDir;

/// File path in a reference when no folder is open.
pub(super) fn absolute(path: &Path) -> String {
    path.to_str().unwrap().replace('\\', "/")
}

fn open(paths: &[&Path], store: &Path) -> (Runtime<App>, Receiver<()>) {
    let paths = paths.iter().map(|p| Location::Local(p.to_path_buf()));
    open_at(paths.collect(), store)
}

fn open_at(places: Vec<Location>, store: &Path) -> (Runtime<App>, Receiver<()>) {
    let (mut rt, rx) = begin(store, places);
    rt.poll = Some(poll);
    until(&mut rt, &rx, loaded);
    (rt, rx)
}

fn frames(rt: &mut Runtime<App>) {
    for _ in 0..4 {
        rt.frame(0.1);
    }
}

#[track_caller]
fn drag(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) {
    // Avoid a double-click and keep the pointer off the line numbers.
    let other = (from.0 + 60.0, from.1 + 100.0);
    rt.pointer_move(other.0, other.1);
    rt.pointer_down(other.0, other.1);
    rt.pointer_up(other.0, other.1);
    rt.frame(2.0);
    rt.pointer_move(from.0, from.1);
    rt.frame(0.1);
    rt.pointer_down(from.0, from.1);
    rt.pointer_move(to.0, to.1);
    rt.frame(0.1);
    rt.pointer_up(to.0, to.1);
    frames(rt);
}

#[track_caller]
fn right_click(rt: &mut Runtime<App>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
}

/// Right-click, choose the menu item, and return the copied text.
#[track_caller]
fn refer(rt: &mut Runtime<App>, at: (f32, f32)) -> Option<String> {
    let _ = copied(rt);
    right_click(rt, at);
    choose(rt)
}

/// Chooses the item in the open menu.
#[track_caller]
fn choose(rt: &mut Runtime<App>) -> Option<String> {
    rt.resolve_popup(Some(REFERENCE)).expect("the item");
    frames(rt);
    copied(rt)
}

#[track_caller]
pub(super) fn ctrl_c(rt: &mut Runtime<App>) -> Option<String> {
    let _ = copied(rt);
    let mut key = KeyEvent::from(Key::Command('c'));
    key.mods = Mods::CTRL;
    press(rt, key);
    copied(rt)
}

pub(super) fn ctrl_shift_c(rt: &mut Runtime<App>) -> Option<String> {
    let _ = copied(rt);
    let mut key = KeyEvent::from(Key::Command('c'));
    key.mods = Mods::CTRL | Mods::CMD | Mods::SHIFT;
    press(rt, key);
    copied(rt)
}

fn notice(rt: &Runtime<App>) -> &str {
    rt.state.notice.as_deref().unwrap_or_default()
}

/// Asserts that nothing is copied, and that the window says why.
#[track_caller]
fn refuses(rt: &mut Runtime<App>, why: &str) {
    assert_eq!(choose(rt), None);
    let start = "참조를 복사하지 않았습니다. ";
    assert!(notice(rt).starts_with(start) && notice(rt).contains(why));
    rt.update(|s, _| s.notice = None);
}

const CHANGED: &str = "메뉴를 연 뒤 문서나 선택한 내용이 바뀌었습니다.";

/// The path of the `nth` text in the documents that is `text`, or starts with it if it has more than
/// one character.
#[track_caller]
fn path_of(rt: &Runtime<App>, text: &str, nth: usize) -> String {
    let is_text = |e: &rune::ElementInfo| {
        let inside = e.path.contains("/document") || e.path.contains("/changes/");
        inside
            && e.text.as_deref().is_some_and(|t| {
                t == text || (text.chars().count() > 1 && t.trim_start().starts_with(text))
            })
    };
    let found = rt.elements().into_iter().filter(is_text).nth(nth);
    found
        .unwrap_or_else(|| {
            let all = rt.elements().into_iter().filter_map(|e| e.text);
            panic!("{text} is not on screen: {:?}", all.collect::<Vec<_>>())
        })
        .path
}

#[track_caller]
fn length_of(rt: &Runtime<App>, path: &str) -> usize {
    let mut elements = rt.elements().into_iter();
    let element = elements.find(|e| e.path == path).expect("the text");
    element.text.map_or(0, |t| t.len())
}

#[track_caller]
pub(super) fn select(rt: &mut Runtime<App>, path: &str, range: std::ops::Range<usize>) {
    rt.update(|_, tx| tx.select_text(path, range.clone()));
    frames(rt);
}

/// Window coordinates of a byte in the visible text.
#[track_caller]
fn point(rt: &mut Runtime<App>, path: &str, byte: usize) -> (f32, f32) {
    let mut elements = rt.elements().into_iter();
    let element = elements.find(|e| e.path == path).expect("the text");
    let [left, top, width, height] = element.rect;
    let lines = (0..).map(|i| top + 4.0 + 4.0 * i as f32);
    for y in lines.take_while(|y| *y < top + height) {
        let xs = (0..(width as usize + 4) * 2).map(|i| left + i as f32 / 2.0);
        let here = |x: &f32| rt.text_offset_at(path, *x, y) == Some(byte);
        let xs: Vec<f32> = xs.filter(here).collect();
        if let (Some(first), Some(last)) = (xs.first(), xs.last()) {
            return ((first + last.min(first + 8.0)) / 2.0, y);
        }
    }
    panic!("byte {byte} of {:?} has no place", element.text);
}

/// Lines with a tab, an emoji, white space at the end, and nothing.
const LINES: &str = "하나 둘 하나\r\n\r\n\t가나 = [1, 2] 😀  \r\n  다라\t마바\r\n끝 줄\r\n";

#[test]
fn a_reference_to_text_has_its_lines_and_an_excerpt() {
    let dir = TempDir::new("참조 text");
    let path = dir.0.join("글 1.txt");
    let more: String = (6..400).map(|i| format!("줄 {i}\r\n")).collect();
    std::fs::write(&path, format!("{LINES}{more}")).unwrap();
    let store = dir.0.join("session.json");
    let (mut rt, _rx) = open(&[&path], &store);
    let name = absolute(&path);
    let first = path_of(&rt, "하나", 0);
    let third = path_of(&rt, "가나", 0);
    let fourth = path_of(&rt, "다라", 0);
    let fifth = path_of(&rt, "끝 줄", 0);
    let long = path_of(&rt, "줄 6", 0);
    for (from, to, place, excerpt) in [
        ((&first, 0), (&first, 6), ":1:1", "하나"),
        ((&first, 7), (&first, 10), ":1", "둘"),
        ((&first, 10), (&first, 17), ":1:6", "하나"),
        ((&first, 7), (&third, 4), ":1-3", "둘 하나 가"),
        // Start just past the last character on the line.
        ((&first, 17), (&third, 7), ":3", "가나"),
        ((&third, 1), (&fourth, 2), ":3", "가나 = [1, 2] 😀"),
        ((&third, 17), (&fifth, 0), ":3-4", "😀 다라 마바"),
        ((&fourth, 2), (&long, 3), ":4-6", "다라 마바 끝 줄 줄"),
    ] {
        let expected = format!("{name}{place}\nText: \"{excerpt}\"");
        let (from, to) = (point(&mut rt, from.0, from.1), point(&mut rt, to.0, to.1));
        drag(&mut rt, from, to);
        let shown = ctrl_c(&mut rt).unwrap();
        let shown: Vec<_> = shown.split_whitespace().collect();
        assert_eq!(shown.join(" "), excerpt);
        assert_eq!(ctrl_shift_c(&mut rt).as_ref(), Some(&expected));
        // The menu opens on the selection, beside it, and on another line.
        for at in [to, (to.0 + 200.0, to.1), (to.0, to.1 + 200.0)] {
            assert_eq!(refer(&mut rt, at).as_ref(), Some(&expected));
        }
        drag(&mut rt, to, from);
        assert_eq!(refer(&mut rt, from).as_ref(), Some(&expected));
        assert_eq!(rt.state.notice, None);
    }
    // Up to the end, far below the window.
    let start = point(&mut rt, &first, 0);
    drag(&mut rt, start, (start.0 + 20.0, start.1));
    let mut all = KeyEvent::from(Key::Command('a'));
    all.mods = Mods::CTRL;
    press(&mut rt, all);
    let copy = refer(&mut rt, start).unwrap();
    assert_eq!(ctrl_shift_c(&mut rt).as_ref(), Some(&copy));
    let (place, excerpt) = copy.split_once('\n').unwrap();
    assert_eq!(place, format!("{name}:1-399"));
    let start = "Text: \"하나 둘 하나 가나 = [1, 2] 😀 다라 마바 끝 줄 줄 6 줄 7\" … \"";
    assert!(excerpt.starts_with(start), "{excerpt}");
    assert!(excerpt.ends_with("줄 397 줄 398 줄 399\""), "{excerpt}");
}

#[test]
fn reference_shortcut_needs_a_document_selection() {
    let dir = TempDir::new("reference shortcut");
    let path = dir.0.join("a.txt");
    std::fs::write(&path, "선택한 글").unwrap();
    let (mut rt, _rx) = open(&[&path], &dir.0.join("session.json"));
    assert_eq!(ctrl_shift_c(&mut rt), None);
    let at = path_of(&rt, "선택한", 0);
    select(&mut rt, &at, 0..9);
    assert_eq!(ctrl_c(&mut rt).as_deref(), Some("선택한"));
    press(&mut rt, Key::Command('f'));
    assert_eq!(ctrl_shift_c(&mut rt), None);
    press(&mut rt, Key::Escape);
    select(&mut rt, &at, 0..9);
    press(&mut rt, Key::Command('p'));
    assert_eq!(ctrl_shift_c(&mut rt), None);
    assert_eq!(rt.state.notice, None);
}

#[test]
fn the_menu_needs_selected_text() {
    let dir = TempDir::new("reference menu");
    let path = dir.0.join("a.md");
    std::fs::write(&path, "# 제목\n\n[링크](https://example.com)가 있는 문단\n").unwrap();
    let (mut rt, _rx) = open(&[&path], &dir.0.join("session.json"));
    let ids = |rt: &Runtime<App>| -> Vec<(String, bool)> {
        let menu = rt.popup_menu().expect("a menu");
        let items = menu.entries().iter().filter_map(|e| match e {
            PopupEntry::Item(i) => Some((i.id().to_owned(), i.is_enabled())),
            _ => None,
        });
        items.collect()
    };
    let paragraph = path_of(&rt, "링크", 0);
    let link = point(&mut rt, &paragraph, 3);
    let last = point(&mut rt, &paragraph, 20);
    rt.update(|_, tx| tx.clear_text_selection());
    frames(&mut rt);
    right_click(&mut rt, last);
    let menu = ids(&rt);
    assert_eq!(
        menu[..2],
        [("copy".into(), false), (REFERENCE.into(), false)]
    );
    assert!(rt.resolve_popup(Some(REFERENCE)).is_err());
    let _ = rt.resolve_popup(None);
    // Keep the item below "Copy" even when the menu includes link actions.
    select(&mut rt, &paragraph, 0..6);
    right_click(&mut rt, link);
    let menu = ids(&rt);
    let last = &menu[menu.len() - 2..];
    assert_eq!(last, [("copy".into(), true), (REFERENCE.into(), true)]);
    assert!(menu.iter().any(|i| i.0 == "copy-link"), "{menu:?}");
    let title = |rt: &Runtime<App>| {
        let item = rt.popup_menu().unwrap().find(REFERENCE);
        item.unwrap().title().to_owned()
    };
    assert_eq!(title(&rt), "참조 복사");
    let shortcut = rt
        .popup_menu()
        .unwrap()
        .find(REFERENCE)
        .unwrap()
        .key_equivalent_shortcut();
    assert_eq!(shortcut.unwrap().to_string(), "ctrl+shift+c");
    let _ = rt.resolve_popup(None);
    rt.update(|s, tx| s.change_look("language en", tx));
    frames(&mut rt);
    right_click(&mut rt, link);
    assert_eq!(title(&rt), "Copy reference");
}

#[test]
fn a_reference_does_not_depend_on_the_window() {
    let dir = TempDir::new("reference window");
    let body = format!("{}\n{}\n", "가나다라 ".repeat(60), "마바사 ".repeat(60));
    for name in ["a.txt", "a.md"] {
        let path = dir.0.join(name);
        std::fs::write(&path, body.replace('\n', "\n\n")).unwrap();
        let (mut rt, _rx) = open(&[&path], &dir.0.join(format!("{name}.json")));
        let (from, to) = (path_of(&rt, "가나", 0), path_of(&rt, "마바", 0));
        let mut seen = std::collections::HashSet::new();
        for (width, scale, language) in [
            (900.0, 1.0, "language ko"),
            (500.0, 1.0, "language en"),
            (1300.0, 1.25, "language ko"),
        ] {
            rt.set_viewport((width, 700.0), scale);
            rt.update(|s, tx| {
                s.change_look(language, tx);
                let id = s.here().shown().unwrap().id;
                s.step(id, Step::Larger, None, tx);
            });
            frames(&mut rt);
            let from = point(&mut rt, &from, 13);
            let to = point(&mut rt, &to, 9);
            drag(&mut rt, from, to);
            for _ in 0..100 {
                seen.insert(refer(&mut rt, to).expect("a reference"));
            }
        }
        assert_eq!(seen.len(), 1, "{seen:?}");
        let one = seen.into_iter().next().unwrap();
        assert!(one.contains(&format!("{name}:1-3\n")), "{one}");
    }
}

#[test]
fn a_change_while_the_menu_is_open_never_gives_a_wrong_line() {
    let dir = TempDir::new("reference change");
    let path = dir.0.join("a.txt");
    let body = "하나\n둘 셋\n넷\n둘 셋\n다섯\n";
    let above = format!("새 줄\n\n{body}");
    let other = body.replace("둘 셋\n넷", "둘 넷\n넷");
    // The new contents, the lines of the selection, and the line in the reference.
    for (new, last, expected) in [
        (&above, 1, Some(4)),
        (&above, 2, None),
        (&other, 1, None),
        (&other, 2, None),
    ] {
        std::fs::write(&path, body).unwrap();
        let (mut rt, rx) = open(&[&path], &dir.0.join("session.json"));
        let from = path_of(&rt, "둘 셋", 0);
        let to = path_of(&rt, ["", "둘 셋", "넷"][last], 0);
        let (from, to) = (point(&mut rt, &from, 0), point(&mut rt, &to, 3));
        drag(&mut rt, from, to);
        assert!(ctrl_c(&mut rt).is_some());
        right_click(&mut rt, to);
        std::fs::write(&path, new).unwrap();
        let first = new.lines().next().unwrap().to_owned();
        let second = new.lines().nth(1).unwrap().to_owned();
        until(&mut rt, &rx, |s| {
            let text = s.shown_text(s.here().shown().unwrap().id).unwrap();
            text.line_text(0) == Some(&first) && text.line_text(1) == Some(&second)
        });
        match expected {
            Some(line) => {
                let copy = choose(&mut rt).unwrap();
                let place = format!("{}:{line}\nText: \"둘\"", absolute(&path));
                assert_eq!(copy, place);
            }
            None => refuses(&mut rt, CHANGED),
        }
    }
    // Another part of the same document is selected.
    std::fs::write(&path, body).unwrap();
    let (mut rt, _rx) = open(&[&path], &dir.0.join("session.json"));
    let line = path_of(&rt, "둘 셋", 0);
    let at = point(&mut rt, &line, 3);
    select(&mut rt, &line, 0..3);
    right_click(&mut rt, at);
    select(&mut rt, &line, 4..7);
    refuses(&mut rt, CHANGED);
    // The old commit is on screen until the next frame.
    select(&mut rt, &line, 0..3);
    right_click(&mut rt, at);
    rt.update(|s, _| {
        let id = s.here().shown().unwrap().id;
        s.text_in(id).unwrap().replace(&above);
    });
    refuses(&mut rt, CHANGED);
}

#[test]
fn a_deleted_file_is_not_referred_to() {
    let dir = TempDir::new("reference deleted");
    let files = ["a.txt", "a.md", "a.pdf"].map(|n| dir.0.join(n));
    for file in &files[..2] {
        std::fs::write(file, "하나 둘\n").unwrap();
    }
    std::fs::write(&files[2], crate::render::tests::pdf_with(&[PAGE])).unwrap();
    let mut open: Vec<_> = (files.iter().enumerate())
        .map(|(i, file)| open(&[file], &dir.0.join(format!("{i}.json"))))
        .collect();
    for file in &files {
        std::fs::remove_file(file).unwrap();
    }
    // Nunjari tries several times before it gives up.
    let start = std::time::Instant::now();
    let is_old = |rt: &Runtime<App>| {
        let mut texts = rt.elements().into_iter().filter_map(|e| e.text);
        texts.any(|t| t.contains("이전 내용을 표시합니다."))
    };
    while !open.iter().all(|(rt, _)| is_old(rt)) {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(50));
        for (rt, _) in &mut open {
            rt.frame(0.05);
        }
    }
    for (i, (rt, _)) in open.iter_mut().enumerate() {
        let at = if i < 2 {
            let line = path_of(rt, "하나", 0);
            select(rt, &line, 0..6);
            point(rt, &line, 6)
        } else {
            on_page(rt, 1, 0.5, 0.5)
        };
        right_click(rt, at);
        refuses(rt, "파일을 찾을 수 없습니다.");
    }
}

#[test]
fn text_in_the_other_pane_is_referred_to_with_its_own_path() {
    let dir = TempDir::new("reference panes");
    let (a, b) = (dir.0.join("a.txt"), dir.0.join("b.md"));
    std::fs::write(&a, "왼쪽 글\n").unwrap();
    std::fs::write(&b, "# 제목\n\n오른쪽 글\n").unwrap();
    let (mut rt, rx) = open(&[&a, &b], &dir.0.join("session.json"));
    rt.update(|s, tx| {
        let id = s.here().tabs[0].id;
        s.half = 0;
        s.split(tx);
        s.go_to_half(0);
        let index = s.halves[0].tabs.iter().position(|t| t.id == id);
        if let Some(index) = index {
            s.activate(0, index, tx);
        }
    });
    until(&mut rt, &rx, |s| {
        s.halves.len() == 2
            && s.halves
                .iter()
                .filter_map(Half::shown)
                .all(|t| match &t.viewer {
                    Some(Viewer::Text(t)) => t.lines() > 0,
                    _ => false,
                })
    });
    let (left, right) = (path_of(&rt, "왼쪽", 0), path_of(&rt, "오른쪽", 0));
    let (l, r) = (point(&mut rt, &left, 3), point(&mut rt, &right, 3));
    for (path, name, place, label) in [
        (&left, &a, ":1", "Text: \"왼쪽\""),
        (&right, &b, ":3", "Rendered text: \"오른\""),
    ] {
        select(&mut rt, path, 0..6);
        let expected = format!("{}{place}\n{label}", absolute(name));
        assert_eq!(ctrl_shift_c(&mut rt).as_ref(), Some(&expected));
        let active = rt.state.half;
        rt.update(|s, _| s.go_to_half(1 - active));
        assert_eq!(ctrl_shift_c(&mut rt), None);
        rt.update(|s, _| s.go_to_half(active));
        for at in [l, r] {
            assert_eq!(refer(&mut rt, at).as_ref(), Some(&expected));
        }
    }
}

const DOCUMENT: &str = "\
# 제목 `code`

첫 문단은 **굵은 글씨**와
`코드 a|b`를 담고
[링크](https://example.com)로 끝난다.

- 같은 말
- 같은 말
  - 안쪽 항목
    둘째 줄

1. [ ] 할 일

```python
x = 1

y = 2
x = 1
```

| 가 | 나 |
| --- | --- |
| 1 | 1 |
| 1 | **2** |

> 인용
> 이어짐

![그림](a.png)

<b>태그</b> &amp; <!-- 주석 --> 끝

반복 하나
반복 둘

같은 말
";

#[test]
fn a_reference_to_rendered_markdown_has_the_lines_of_the_file() {
    let dir = TempDir::new("reference md");
    let path = dir.0.join("a.md");
    let name = absolute(&path);
    // Rune renders only some blocks of a long document.
    let more: String = (0..200).map(|i| format!("\n문단 {i} **글**\n")).collect();
    for body in [DOCUMENT.to_owned(), format!("{DOCUMENT}{more}")] {
        std::fs::write(&path, &body).unwrap();
        let (mut rt, _rx) = open(&[&path], &dir.0.join("session.json"));
        rt.set_viewport((900.0, 1400.0), 1.0);
        frames(&mut rt);
        // The text and its number among equal ones, the selected bytes on screen, the lines, and
        // the excerpt.
        for (text, nth, part, lines, excerpt) in [
            ("제목", 0, 0..35, ":1", "제목 code"),
            ("첫 문단은", 0, 0..13, ":3", "첫 문단은"),
            ("첫 문단은", 0, 14..27, ":3", "굵은 글씨"),
            (
                "첫 문단은",
                0,
                3..99,
                ":3-5",
                "문단은 굵은 글씨와 코드 a|b를 담고 링크로 끝난다.",
            ),
            ("같은 말", 0, 0..10, ":7", "- 같은 말"),
            ("같은 말", 1, 0..10, ":8", "- 같은 말"),
            ("같은 말", 1, 7..10, ":8", "말"),
            ("같은 말", 2, 0..10, ":36", "같은 말"),
            ("안쪽 항목", 0, 0..6, ":9", "안쪽"),
            ("안쪽 항목", 0, 14..24, ":10", "둘째 줄"),
            ("할 일", 0, 0..7, ":12", "- [ ] 할 일"),
            // The same line appears twice in the block.
            ("x = 1", 0, 0..5, ":15", "x = 1"),
            ("x = 1", 0, 13..18, ":18", "x = 1"),
            ("x = 1", 0, 4..5, ":15-18 (containing block)", "1"),
            ("x = 1", 0, 7..12, ":17", "y = 2"),
            ("나", 0, 0..3, ":21", "나"),
            ("1", 0, 0..1, ":23", "1"),
            ("1", 2, 0..1, ":24", "1"),
            ("2", 0, 0..1, ":24", "2"),
            ("인용", 0, 7..16, ":27", "이어짐"),
            ("<b>태그", 0, 3..9, ":31", "태그"),
            ("<b>태그", 0, 14..15, ":31", "&"),
            ("<b>태그", 0, 0..20, ":31", "<b>태그</b> & 끝"),
            ("반복 하나", 0, 0..6, ":33", "반복"),
            ("반복 하나", 0, 0..7, ":33", "반복"),
            ("반복 하나", 0, 3..6, ":33-34 (containing block)", "복"),
        ] {
            let at = path_of(&rt, text, nth);
            select(&mut rt, &at, part.clone());
            let shown = ctrl_c(&mut rt).unwrap();
            let shown: Vec<_> = shown.split_whitespace().collect();
            assert_eq!(shown.join(" "), excerpt, "{text} {part:?}");
            let expected = format!("{name}{lines}\nRendered text: \"{excerpt}\"");
            let point = point(&mut rt, &at, 0);
            assert_eq!(refer(&mut rt, point), Some(expected), "{text} {part:?}");
        }
        // From one text to another, in both directions.
        for (from, to, lines, excerpt) in [
            (
                ("제목", 0, 3),
                ("첫 문단은", 0, 13),
                ":1-3",
                "목 code 첫 문단은",
            ),
            // Select backward from the end of one text element to the start of another.
            (("제목", 0, 35), ("첫 문단은", 0, 3), ":3", "첫"),
            (("같은 말", 1, 0), ("안쪽 항목", 0, 0), ":8", "- 같은 말"),
            (
                ("같은 말", 0, 7),
                ("안쪽 항목", 0, 6),
                ":7-9",
                "말 - 같은 말 - 안쪽",
            ),
            (("1", 1, 0), ("인용", 0, 6), ":23-26", "1 1 2 인용"),
            (("x = 1", 0, 13), ("가", 0, 3), ":18-21", "x = 1 가"),
        ] {
            let ends = [from, to].map(|(text, nth, byte)| {
                let at = path_of(&rt, text, nth);
                point(&mut rt, &at, byte)
            });
            let expected = format!("{name}{lines}\nRendered text: \"{excerpt}\"");
            for (from, to) in [(ends[0], ends[1]), (ends[1], ends[0])] {
                drag(&mut rt, from, to);
                assert_eq!(refer(&mut rt, to).as_ref(), Some(&expected));
            }
        }
        // All of it, also below the window.
        let mut all = KeyEvent::from(Key::Command('a'));
        all.mods = Mods::CTRL;
        press(&mut rt, all);
        let at = path_of(&rt, "제목", 0);
        let at = rt
            .elements()
            .into_iter()
            .find(|e| e.path == at)
            .unwrap()
            .rect;
        let copy = refer(&mut rt, (at[0] + 5.0, at[1] + 8.0)).unwrap();
        let count = body.lines().count();
        assert!(copy.starts_with(&format!("{name}:1-{count}\n")), "{copy}");
    }
}

#[test]
fn a_markdown_reference_keeps_source_lines_after_html() {
    let dir = TempDir::new("reference html");
    let doc = "<!-- first\nhidden -->\n\n<picture>\n<source srcset='icon.png'>\n<img src='base.png'>\n</picture>\n\n# 여기\n\n가<!-- hidden -->나\n\n<div align='center'>\n  <img src='base.png'>\n  <b>*다* \\[라\\] (마)</b>\n  바\n</div>\n";
    for (name, doc) in [
        ("lf.md", doc.to_owned()),
        ("crlf.md", doc.replace('\n', "\r\n")),
    ] {
        let path = dir.0.join(name);
        std::fs::write(&path, doc).unwrap();
        let (mut rt, _rx) = open(&[&path], &dir.0.join("session.json"));
        frames(&mut rt);
        for (text, line) in [("여기", 9), ("가나", 11), ("<b>*다* \\[라\\] (마)</b>", 15)] {
            let path_on_screen = path_of(&rt, text, 0);
            select(&mut rt, &path_on_screen, 0..text.len());
            assert_eq!(ctrl_c(&mut rt).as_deref(), Some(text));
            let at = point(&mut rt, &path_on_screen, 0);
            assert_eq!(
                refer(&mut rt, at),
                Some(format!(
                    "{}:{line}\nRendered text: \"{text}\"",
                    absolute(&path)
                ))
            );
        }
    }
}

#[test]
fn a_markdown_reference_keeps_source_lines_behind_an_image_or_comment() {
    let dir = TempDir::new("reference image");
    let path = dir.0.join("a.md");
    let image = "<img src='base.png'>";
    let doc = format!(
        "가[^a]\n\n> {image}\n나 하나\n나 둘\n\n> > {image}\n> 다\n\n- {image}\n- 라\n\n1. {image}\n\n   {image}\n마\n\n[^a]: 각주\n\n[^a]: {image}\n바 하나\n바 둘\n\n끝\n\n> - {image}\n2. 사\n\n[^a]: 둘\n<!-- -->\n    아\n"
    );
    std::fs::write(&path, &doc).unwrap();
    let (mut rt, _rx) = open(&[&path], &dir.0.join("session.json"));
    rt.set_viewport((900.0, 1400.0), 1.0);
    frames(&mut rt);
    for (text, part, lines, excerpt) in [
        ("나 하나", 0..10, "4", "나 하나"),
        ("나 하나", 0..99, "4-5", "나 하나 나 둘"),
        ("다", 0..3, "8", "다"),
        ("라", 0..3, "11", "라"),
        ("마", 0..3, "16", "마"),
        ("바 하나", 0..10, "21", "바 하나"),
        ("바 하나", 0..99, "21-22", "바 하나 바 둘"),
        ("끝", 0..3, "24", "끝"),
        ("사", 0..3, "27", "사"),
        ("아", 0..3, "31", "아"),
        ("각주", 0..6, "18", "각주"),
    ] {
        let at = path_of(&rt, text, 0);
        select(&mut rt, &at, part);
        let shown = ctrl_c(&mut rt).unwrap();
        let shown: Vec<_> = shown.split_whitespace().collect();
        assert!(shown.join(" ").ends_with(excerpt), "{shown:?}");
        let point = point(&mut rt, &at, 0);
        let copy = refer(&mut rt, point).unwrap();
        let place = format!("{}:{lines}\n", absolute(&path));
        assert!(copy.starts_with(&place) && copy.contains(excerpt), "{copy}");
    }
}

/// Check source lines around multiline comments in the body, quotes, lists and sections.
/// The comment markers inside the quoted attribute are literal text.
#[test]
fn a_markdown_reference_keeps_source_lines_around_hidden_comments() {
    let dir = TempDir::new("reference comments");
    let doc = "<div title=\"<!-- 속성 -->\">\n가\n<!-- 여러\n줄 --> 나\n</div>\n\n> <div>\n> 다<!-- 숨김\n> 숨김 -->라\n> 마\n> </div>\n>\n> 바 <!-- 한 줄 --> 사\n\n- 아 <!-- 첫째\n  둘째 -->\n  자\n<!-- -->\n- 차\n\n<details open>\n<summary>요약</summary>\n<!-- a > <details>\n숨김 -->\n\n카 ~타~\n\n</details>\n\n- [~] ~~파~~ 10~20\n- 하\n";
    for (name, doc) in [
        ("lf.md", doc.to_owned()),
        ("crlf.md", doc.replace('\n', "\r\n")),
    ] {
        let path = dir.0.join(name);
        std::fs::write(&path, &doc).unwrap();
        let (mut rt, _rx) = open(&[&path], &dir.0.join(format!("{name}.json")));
        rt.set_viewport((900.0, 1400.0), 1.0);
        frames(&mut rt);
        for c in "가나다라마바사아자차카타파하".chars() {
            let mut texts = rt.elements().into_iter().filter(|e| {
                e.path.contains("/document") && e.text.as_deref().is_some_and(|t| t.contains(c))
            });
            let found = texts
                .next()
                .unwrap_or_else(|| panic!("{name}: missing character {c}"));
            let at = found.text.unwrap().find(c).unwrap();
            select(&mut rt, &found.path, at..at + c.len_utf8());
            // Selecting a whole item also copies its list marker.
            let copied = match c {
                '차' | '하' => format!("- {c}"),
                _ => c.to_string(),
            };
            assert_eq!(ctrl_c(&mut rt).as_ref(), Some(&copied), "{name}");
            let point = point(&mut rt, &found.path, at);
            // Each test character occurs only once in the source.
            let line = doc[..doc.find(c).unwrap()].matches('\n').count() + 1;
            assert_eq!(
                refer(&mut rt, point),
                Some(format!(
                    "{}:{line}\nRendered text: \"{copied}\"",
                    absolute(&path)
                )),
                "{name}"
            );
        }
        let shown = rt.elements().into_iter().filter_map(|e| e.text);
        let hidden = |t: &String| t.contains("숨김") || t.contains("여러") || t.contains("둘");
        assert!(!shown.map(|t| t.to_string()).any(|t| hidden(&t)), "{name}");
    }
}

#[test]
fn a_markdown_reference_keeps_source_lines_after_github_syntax() {
    let dir = TempDir::new("reference gfm");
    let doc = "~가~ 나[^a]\n14. 다 라[^a]\n\n> [!NOTE]\n> 알림\n\n<details open>\n<summary>요약</summary>\n\n접힘\n\n> ## 제목\n\n</details>\n\n[^a]: 각주\n\n사이\n\n| 표 |\n| --- |\n| 하나<br>둘 |\n";
    for (name, doc) in [
        ("lf.md", doc.to_owned()),
        ("crlf.md", doc.replace('\n', "\r\n")),
    ] {
        let path = dir.0.join(name);
        std::fs::write(&path, doc).unwrap();
        let (mut rt, _rx) = open(&[&path], &dir.0.join("session.json"));
        frames(&mut rt);
        for (text, part, lines, excerpt) in [
            ("가 나¹ 14. 다 라¹", 0..3, "1", "가"),
            ("가 나¹ 14. 다 라¹", 0..99, "1-2", "가 나¹ 14. 다 라¹"),
            ("알림", 0..6, "5", "알림"),
            ("요약", 0..6, "8", "요약"),
            ("접힘", 0..6, "10", "접힘"),
            ("제목", 0..6, "12", "제목"),
            ("각주", 0..6, "16", "각주"),
            ("사이", 0..6, "18", "사이"),
            ("하나\n둘", 0..6, "22", "하나"),
            ("하나\n둘", 7..10, "22", "둘"),
        ] {
            let at = path_of(&rt, text, 0);
            select(&mut rt, &at, part);
            let shown = ctrl_c(&mut rt).unwrap();
            let shown: Vec<_> = shown.split_whitespace().collect();
            assert_eq!(shown.join(" "), excerpt);
            let point = point(&mut rt, &at, 0);
            let expected = format!("{}:{lines}\nRendered text: \"{excerpt}\"", absolute(&path));
            assert_eq!(refer(&mut rt, point), Some(expected));
        }
    }
}

/// Generated return links have no source lines. A literal arrow still has one.
#[test]
fn a_markdown_reference_leaves_out_the_lines_of_return_links() {
    let dir = TempDir::new("reference return links");
    // Find the standalone paragraph. The link itself also has the label `↩`.
    let own_paragraph = |rt: &Runtime<App>| {
        let mut elements = rt.elements().into_iter();
        let found = elements.find(|e| e.role == "text" && e.text.as_deref() == Some("↩"));
        found.expect("a paragraph with only a return link").path
    };
    let doc = "본문[^a] 다시[^a] 코드[^b]\n\n[^b]:\n        >>> 2\n        >>>\n\n[^a]: 첫 줄\n    둘째 줄 ↩\n\n끝\n";
    for (name, doc) in [
        ("lf.md", doc.to_owned()),
        ("crlf.md", doc.replace('\n', "\r\n")),
    ] {
        let path = dir.0.join(name);
        std::fs::write(&path, doc).unwrap();
        let (mut rt, _rx) = open(&[&path], &dir.0.join(format!("{name}.json")));
        frames(&mut rt);
        let note = "첫 줄 둘째 줄 ↩ ↩ ↩²";
        let text = "첫 줄 둘째 줄 ↩".len();
        for (text, part, lines, excerpt) in [
            (note, 0..7, ":7", "첫 줄"),
            (note, 0..text, ":7-8", "첫 줄 둘째 줄 ↩"),
            (note, 8..note.len(), ":8", "둘째 줄 ↩ ↩ ↩²"),
            (note, text..note.len(), ":7-8 (containing block)", "↩ ↩²"),
            (note, 0..note.len(), ":7-8", "1. 첫 줄 둘째 줄 ↩ ↩ ↩²"),
            ("↩", 0..3, "", "↩"),
            (">>> 2", 0..5, ":4", ">>> 2"),
        ] {
            let at = match text {
                "↩" => own_paragraph(&rt),
                _ => path_of(&rt, text, 0),
            };
            select(&mut rt, &at, part.clone());
            let copied = ctrl_c(&mut rt).unwrap();
            assert_eq!(copied.trim(), excerpt, "{name} {part:?}");
            let expected = format!("{}{lines}\nRendered text: \"{excerpt}\"", absolute(&path));
            assert_eq!(ctrl_shift_c(&mut rt), Some(expected), "{name} {part:?}");
        }
        // From the first line to the return link in a paragraph of its own.
        let ends = [path_of(&rt, "본문", 0), own_paragraph(&rt)];
        let ends = [(&ends[0], 0), (&ends[1], 3)].map(|(at, byte)| point(&mut rt, at, byte));
        drag(&mut rt, ends[0], ends[1]);
        let copy = ctrl_shift_c(&mut rt).unwrap();
        assert!(
            copy.starts_with(&format!("{}:1-5\n", absolute(&path))),
            "{copy}"
        );
    }
}

#[test]
fn the_source_of_markdown_is_referred_to_as_text() {
    let dir = TempDir::new("reference source");
    let path = dir.0.join("a.md");
    std::fs::write(&path, "# 제목\n\n[링크](b.md) **굵게**\n").unwrap();
    let (mut rt, _rx) = open(&[&path], &dir.0.join("session.json"));
    press(&mut rt, Key::Command('f'));
    press(&mut rt, Key::Escape);
    let line = path_of(&rt, "[링크]", 0);
    select(&mut rt, &line, 0..17);
    let at = point(&mut rt, &line, 17);
    let expected = format!("{}:3\nText: \"[링크](b.md) **\"", absolute(&path));
    assert_eq!(ctrl_shift_c(&mut rt).as_ref(), Some(&expected));
    assert_eq!(refer(&mut rt, at), Some(expected));
}

#[test]
fn a_reference_to_a_pdf_has_its_page_and_area() {
    let dir = TempDir::new("reference pdf");
    let (mut rt, rx) = open_pages(&dir, &[PAGE, "", PAGE]);
    let name = absolute(&dir.0.join("a.pdf"));
    // Nothing is selected.
    assert_eq!(ctrl_shift_c(&mut rt), None);
    let nearby = on_page(&rt, 1, 0.9, 0.9);
    assert_eq!(refer(&mut rt, nearby), Some(format!("{name}, page 1")));
    let second = on_page(&rt, 2, 0.5, 0.1);
    assert_eq!(refer(&mut rt, second), Some(format!("{name}, page 2")));
    right_click(&mut rt, nearby);
    assert!(!rt.popup_menu().unwrap().find(COPY).unwrap().is_enabled());
    assert!(
        rt.popup_menu()
            .unwrap()
            .find(REFERENCE)
            .unwrap()
            .key_equivalent_shortcut()
            .is_none()
    );
    let _ = rt.resolve_popup(None);

    let (from, to) = (on_page(&rt, 1, 0.1, 0.18), on_page(&rt, 1, 0.9, 0.42));
    drag(&mut rt, from, to);
    let text = ctrl_c(&mut rt).unwrap();
    assert_eq!(text, "Flow shop\nopti-\nmal makespan");
    let shortcut = ctrl_shift_c(&mut rt);
    right_click(&mut rt, nearby);
    let item = rt.popup_menu().unwrap().find(REFERENCE).unwrap();
    assert_eq!(
        item.key_equivalent_shortcut().unwrap().to_string(),
        "ctrl+shift+c"
    );
    let copy = choose(&mut rt).unwrap();
    assert_eq!(shortcut.as_ref(), Some(&copy));
    let (place, excerpt) = copy.split_once('\n').unwrap();
    assert_eq!(excerpt, "Text: \"Flow shop opti- mal makespan\"");
    let area = place.strip_prefix(&format!("{name}, page 1, upper left, bbox=("));
    let area = area
        .unwrap_or_else(|| panic!("{place}"))
        .trim_end_matches(')');
    let area: Vec<f32> = area.split(',').map(|v| v.parse().unwrap()).collect();
    // The baselines are 20, 32 and 44 points below the top of a page of 200 by 100 points.
    let near = |a: f32, b: f32| (a - b).abs() < 0.03;
    assert!(near(area[0], 0.1) && near(area[1], 0.12), "{area:?}");
    assert!(near(area[3], 0.47) && area[2] < 0.5, "{area:?}");
    // In the other direction, and from the menu of another page.
    drag(&mut rt, to, from);
    assert_eq!(refer(&mut rt, second), Some(copy.clone()));
    // "Copy" copies the text, as Ctrl+C does.
    right_click(&mut rt, nearby);
    let _ = copied(&mut rt);
    rt.resolve_popup(Some(COPY)).unwrap();
    frames(&mut rt);
    assert_eq!(copied(&mut rt), Some(text));

    // The text of the last page has not been read.
    assert_eq!(read_pages(&rt.state), 2);
    press(&mut rt, Key::Command('a'));
    right_click(&mut rt, nearby);
    assert_eq!(choose(&mut rt), None);
    until(&mut rt, &rx, |s| read_pages(s) == 3);
    let all = copied(&mut rt).expect("a reference");
    let start = format!("{name}, page 1, upper left, bbox=(");
    let middle = ") to page 3, upper left, bbox=(";
    assert!(all.starts_with(&start) && all.contains(middle), "{all}");
    assert_eq!(rt.state.notice, None);
}

#[test]
fn a_new_version_of_a_pdf_is_not_referred_to_with_the_old_place() {
    let dir = TempDir::new("reference new pdf");
    let (mut rt, rx) = open_pages(&dir, &[PAGE, PAGE]);
    let at = on_page(&rt, 1, 0.5, 0.5);
    let old = |s: &App| match s.viewer() {
        Some(Viewer::Pdf(p)) => p.version(),
        _ => 0,
    };
    let (from, to) = (on_page(&rt, 1, 0.1, 0.18), on_page(&rt, 1, 0.9, 0.42));
    for select in [true, false] {
        if select {
            drag(&mut rt, from, to);
        }
        right_click(&mut rt, at);
        let version = old(&rt.state);
        // Advance the timestamp so Nunjari reads the file again.
        std::thread::sleep(Duration::from_millis(20));
        let pages = [PAGE, "", PAGE];
        let count = if select { 3 } else { 1 };
        let new = crate::render::tests::pdf_with(&pages[..count]);
        std::fs::write(dir.0.join("a.pdf"), new).unwrap();
        until(&mut rt, &rx, |s| old(s) != version);
        refuses(&mut rt, CHANGED);
    }
    // The menu is for another part of the text.
    until(&mut rt, &rx, |s| read_pages(s) > 0);
    drag(&mut rt, from, to);
    right_click(&mut rt, at);
    rt.update(|s, tx| {
        s.pdf().unwrap().on_key(&Key::Escape.into(), tx);
    });
    refuses(&mut rt, CHANGED);
}

/// The examples in the plan, from the sample documents.
#[test]
fn paragraphs_of_the_samples_have_the_places_of_the_plan() {
    let dir = TempDir::new("reference samples");
    for (sample, from, to, expected) in [
        (
            "turned.pdf",
            (0.3, 0.30),
            (0.3, 0.30),
            ", page 1, upper, bbox=(0.1190,0.2877,0.8810,0.3497)\n\
             Text: \"A small workshop makes eight pieces of\" … \
             \"It is wide, so it is printed sideways.\"",
        ),
        (
            "korean.pdf",
            (0.2, 0.90),
            (0.7, 0.23),
            ", page 1, lower left, bbox=(0.0941,0.8719,0.4919,0.9305) \
             to page 1, upper right, bbox=(0.6007,0.2110,0.8133,0.2425)\n\
             Text: \"여기서 C0,k와 Ci,0은 모두 0으로 둔다. 기계를 행으로, 순 서를\" … \
             \"시간이다. Table 1: 작업별 가공 시간 작업 기계 1 기계 2 합계\"",
        ),
    ] {
        let path = dir.0.join(sample);
        std::fs::copy(crate::synctex::tests::sample(sample), &path).unwrap();
        let (mut rt, rx) = open(&[&path], &dir.0.join(format!("{sample}.json")));
        rt.set_viewport((900.0, 1400.0), 1.0);
        frames(&mut rt);
        let (from, to) = (on_page(&rt, 1, from.0, from.1), on_page(&rt, 1, to.0, to.1));
        rt.pointer_move(from.0, from.1);
        rt.frame(0.1);
        until(&mut rt, &rx, |s| read_pages(s) > 0);
        // Triple-click to select a paragraph, then drag into another.
        for _ in 0..2 {
            rt.pointer_down(from.0, from.1);
            rt.pointer_up(from.0, from.1);
            rt.frame(0.01);
        }
        rt.pointer_down(from.0, from.1);
        rt.pointer_move(to.0, to.1);
        rt.frame(0.01);
        rt.pointer_up(to.0, to.1);
        rt.frame(0.1);
        let copy = refer(&mut rt, to).unwrap();
        assert_eq!(copy, absolute(&path) + expected);
    }
}

#[test]
fn a_path_starts_at_the_repository_of_the_open_folder() {
    let dir = TempDir::new("reference 폴더");
    let plain = dir.0.join("plain/절");
    let inner = dir.0.join("repo/절/깊은 곳");
    for folder in [&plain, &inner] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("a.txt"), "하나\n").unwrap();
    }
    git(&dir.0.join("repo"), &["init", "-q"]);
    for (folder, file, expected) in [
        ("plain", plain.join("a.txt"), "절/a.txt".to_owned()),
        ("repo", inner.join("a.txt"), "절/깊은 곳/a.txt".to_owned()),
        // Above the folder, the root is known from its list.
        (
            "repo/절/깊은 곳",
            inner.join("a.txt"),
            "절/깊은 곳/a.txt".to_owned(),
        ),
        (
            "repo/절/깊은 곳",
            plain.join("a.txt"),
            absolute(&plain.join("a.txt")),
        ),
    ] {
        let store = dir.0.join("session.json");
        let _ = std::fs::remove_file(&store);
        let folder = dir.0.join(folder);
        let (mut rt, rx) = open(&[&folder, &file], &store);
        until(&mut rt, &rx, |s| {
            let folder = s.folder.as_ref().unwrap();
            folder.message().is_none()
        });
        let line = path_of(&rt, "하나", 0);
        let at = point(&mut rt, &line, 6);
        select(&mut rt, &line, 0..6);
        let expected = format!("{expected}:1\nText: \"하나\"");
        assert_eq!(refer(&mut rt, at), Some(expected));
    }
}

/// A repository with changed, deleted, renamed, and new files, some of them staged.
fn repository(name: &str) -> (TempDir, Runtime<App>, Receiver<()>) {
    let dir = TempDir::new(name);
    let root = &dir.0;
    git(root, &["init", "-q"]);
    let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
    let body: String = (1..60).map(|i| format!("줄 {i}\n")).collect();
    // A line without text.
    let body = body.replace("줄 10\n", "\n");
    let one = body
        .replace("줄 7\n", "")
        .replace("줄 8\n", "행 8\n\t행 8.5\n");
    write("a.txt", &body);
    write("지움.txt", "가\n나\n");
    write("옛 이름.txt", &body);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "a"]);
    write("a.txt", &one);
    git(root, &["rm", "-q", "지움.txt"]);
    git(root, &["mv", "옛 이름.txt", "새 이름.txt"]);
    write("새 이름.txt", &body.replace("줄 40\n", "행 40\n"));
    write("새.txt", "다\n라\n");
    for i in 1..4 {
        write(&format!("파일 {i}.txt"), &format!("마 {i}\n"));
    }
    git(root, &["add", "-A"]);
    write("a.txt", &one.replace("줄 40\n", "행 40\n"));
    let (mut rt, rx) = open_changes(root);
    rt.set_viewport((1200.0, 2600.0), 1.0);
    frames(&mut rt);
    (dir, rt, rx)
}

/// Selects from the start of the first line to the end of the last one.
#[track_caller]
pub(super) fn select_lines(
    rt: &mut Runtime<App>,
    from: (&str, usize),
    to: (&str, usize),
) -> (f32, f32) {
    let (first, last) = (path_of(rt, from.0, from.1), path_of(rt, to.0, to.1));
    let end = length_of(rt, &last);
    let (from, to) = (point(rt, &first, 0), point(rt, &last, end));
    drag(rt, from, to);
    to
}

/// The reference to these lines.
#[track_caller]
fn refer_lines(rt: &mut Runtime<App>, from: (&str, usize), to: (&str, usize)) -> String {
    let end = select_lines(rt, from, to);
    let shortcut = ctrl_shift_c(rt);
    let menu = refer(rt, end).unwrap_or_else(|| panic!("{}", notice(rt)));
    assert_eq!(shortcut.as_ref(), Some(&menu));
    menu
}

#[track_caller]
fn starts(text: &str, start: &str) {
    assert!(text.starts_with(start), "{text}");
}

/// Compares with the index or the last commit: 1 for the staged changes, 2 for the others.
fn compare_with(rt: &mut Runtime<App>, rx: &Receiver<()>, scope: usize) {
    let name = ["전체", "스테이징함", "스테이징 안 함"][scope];
    let mut elements = rt.elements().into_iter();
    let button = elements.find(|e| e.text.as_deref() == Some(name));
    let [x, y, w, h] = button.unwrap().rect;
    // Rune lets the pointer leave the line before the line is gone.
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.frame(0.1);
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.1);
    super::tests::compare(rt, rx);
    // The rows move to their places.
    rt.frame(2.0);
    frames(rt);
}

#[test]
fn crossing_the_diff_keeps_the_selected_text_and_its_reference() {
    use rune_kit::diff::DiffMode;

    let (dir, mut rt, _rx) = repository("diff selection");
    rt.set_viewport((2200.0, 2600.0), 1.0);
    rt.update(|s, tx| {
        s.add(Location::Local(dir.0.join("a.txt")));
        s.split(tx);
        assert_eq!(s.half, 1);
    });
    for mode in [DiffMode::Unified, DiffMode::Split] {
        rt.update(|s, _| s.diff_mut().set_mode(mode));
        rt.frame(2.0);
        frames(&mut rt);
        for (first, last, other, text, version) in [
            (
                "줄 7",
                "줄 8",
                "행 8",
                "줄 7\n줄 8",
                "HEAD (removed lines, uncommitted changes)",
            ),
            (
                "행 8",
                "행 8.",
                "줄 7",
                "행 8\n\t행 8.5",
                "worktree (uncommitted changes)",
            ),
        ] {
            let end = select_lines(&mut rt, (first, 0), (last, 0));
            let path = path_of(&rt, other, 0);
            let (x, y) = point(&mut rt, &path, 3);
            rt.pointer_move(x, y);
            frames(&mut rt);
            assert_eq!(ctrl_c(&mut rt).as_deref(), Some(text));
            let reference = ctrl_shift_c(&mut rt).expect("a reference");
            starts(&reference, &format!("a.txt:7-8 in {version}\n"));
            assert_eq!(refer(&mut rt, end).as_ref(), Some(&reference));
        }
    }
}

#[test]
fn a_reference_to_a_diff_names_the_version_of_the_lines() {
    let (_dir, mut rt, _rx) = repository("reference diff");
    let rt = &mut rt;
    // The files are in the order of their paths.
    let new = refer_lines(rt, ("행 8", 0), ("행 8.", 0));
    let expected = "a.txt:7-8 in worktree (uncommitted changes)\nText: \"행 8 행 8.5\"";
    assert_eq!(new, expected);
    let old = refer_lines(rt, ("줄 7", 0), ("줄 8", 0));
    let expected = "a.txt:7-8 in HEAD (removed lines, uncommitted changes)\nText: \"줄 7 줄 8\"";
    assert_eq!(old, expected);
    // Skip the removed lines between the selected lines. One selected line is empty.
    let new = refer_lines(rt, ("줄 6", 0), ("줄 11", 0));
    let expected = "a.txt:6-11 in worktree (uncommitted changes)\n\
                    Text: \"줄 6 행 8 행 8.5 줄 9 줄 11\"";
    assert_eq!(new, expected);
    assert_eq!(ctrl_c(rt).unwrap(), "줄 6\n행 8\n\t행 8.5\n줄 9\n\n줄 11");
    let same = refer_lines(rt, ("줄 5", 0), ("줄 6", 0));
    let expected = "a.txt:5-6 in worktree (uncommitted changes)\nText: \"줄 5 줄 6\"";
    assert_eq!(same, expected);
    // From or to the edge of a line, with the line without text between.
    let (nine, eleven) = (path_of(rt, "줄 9", 0), path_of(rt, "줄 11", 0));
    let end = length_of(rt, &nine);
    let (from, to) = (point(rt, &nine, 0), point(rt, &eleven, 0));
    drag(rt, from, to);
    let expected = "a.txt:9 in worktree (uncommitted changes)\nText: \"줄 9\"";
    assert_eq!(refer(rt, to).as_deref(), Some(expected));
    let (from, to) = (point(rt, &nine, end), point(rt, &eleven, 3));
    drag(rt, from, to);
    let expected = "a.txt:11 in worktree (uncommitted changes)\nText: \"줄\"";
    assert_eq!(refer(rt, to).as_deref(), Some(expected));
    // Hidden lines between the two parts.
    let both = refer_lines(rt, ("줄 6", 0), ("행 40", 0));
    starts(
        &both,
        "a.txt:6-11,37-40 in worktree (uncommitted changes)\n",
    );
}

#[test]
fn a_reference_to_a_diff_has_a_line_for_each_file() {
    let (_dir, mut rt, _rx) = repository("reference diff files");
    let rt = &mut rt;
    // The deleted file has no lines on this side.
    let three = refer_lines(rt, ("행 40", 0), ("라", 0));
    let expected = "a.txt:40-43 in worktree (uncommitted changes)\n\
                    새 이름.txt:37-43 in worktree (uncommitted changes)\n\
                    새.txt:1-2 in worktree (uncommitted changes)\n\
                    Text: \"행 40 줄 41 줄 42 줄 43 줄 37 줄 38 줄 39 행 40 줄 41 줄 42 줄 43 다 라\"";
    assert_eq!(three, expected);
    let many = refer_lines(rt, ("행 40", 0), ("마 3", 0));
    let expected = "a.txt:40-43 in worktree (uncommitted changes)\n\
                    새 이름.txt:37-43 in worktree (uncommitted changes)\n\
                    … 3 more files\n\
                    파일 3.txt:1 in worktree (uncommitted changes)\nText: ";
    starts(&many, expected);
}

#[test]
fn a_reference_to_a_diff_names_the_index() {
    let (_dir, mut rt, rx) = repository("reference diff index");
    let rt = &mut rt;
    compare_with(rt, &rx, 1);
    let new = refer_lines(rt, ("행 8", 0), ("행 8.", 0));
    starts(&new, "a.txt:7-8 in index (staged changes)\n");
    let old = refer_lines(rt, ("줄 7", 0), ("줄 8", 0));
    starts(&old, "a.txt:7-8 in HEAD (removed lines, staged changes)\n");
    let gone = refer_lines(rt, ("가", 0), ("나", 0));
    let expected = "지움.txt:1-2 in HEAD (removed lines, staged changes)\nText: \"가 나\"";
    assert_eq!(gone, expected);
    let new = refer_lines(rt, ("다", 0), ("라", 0));
    assert_eq!(new, "새.txt:1-2 in index (staged changes)\nText: \"다 라\"");
    let new = refer_lines(rt, ("행 40", 0), ("행 40", 0));
    let expected = "새 이름.txt:40 in index (staged changes)\nText: \"행 40\"";
    assert_eq!(new, expected);
    let old = refer_lines(rt, ("줄 40", 0), ("줄 40", 0));
    let expected = "옛 이름.txt:40 in HEAD (removed lines, staged changes)\nText: \"줄 40\"";
    assert_eq!(old, expected);

    compare_with(rt, &rx, 2);
    let new = refer_lines(rt, ("행 40", 0), ("행 40", 0));
    let expected = "a.txt:40 in worktree (unstaged changes)\nText: \"행 40\"";
    assert_eq!(new, expected);
    let old = refer_lines(rt, ("줄 40", 0), ("줄 40", 0));
    let expected = "a.txt:40 in index (removed lines, unstaged changes)\nText: \"줄 40\"";
    assert_eq!(old, expected);

    // Side by side: the left column has the old lines.
    rt.update(|s, _| {
        let changes = s.changes_mut().unwrap();
        changes
            .state_mut()
            .set_mode(rune_kit::diff::DiffMode::Split);
    });
    frames(rt);
    let left = refer_lines(rt, ("줄 38", 0), ("줄 39", 0));
    starts(&left, "a.txt:38-39 in index (unstaged changes)\n");
    let right = refer_lines(rt, ("줄 38", 1), ("줄 39", 1));
    starts(&right, "a.txt:38-39 in worktree (unstaged changes)\n");
    let left = refer_lines(rt, ("줄 39", 0), ("줄 40", 0));
    let expected = "a.txt:39-40 in index (removed lines, unstaged changes)\n";
    starts(&left, expected);
}

#[test]
fn a_new_diff_while_the_menu_is_open_never_gives_a_wrong_line() {
    let body: String = (1..30).map(|i| format!("줄 {i}\n")).collect();
    let changed = body.replace("줄 9\n", "행 9\n");
    let above = format!("영\n{changed}");
    let itself = changed.replace("줄 10\n", "행 10\n");
    // The first and the last selected line, the file that changes, and the lines in the
    // reference, if any.
    let cases = [
        ("행 9", "행 9", "b.txt", &above, Some("10")),
        ("줄 10", "줄 11", "b.txt", &above, Some("11-12")),
        ("행 9", "행 9", "a.txt", &above, Some("9")),
        // Rune drops these selections: their rows have other keys now.
        ("행 9", "줄 10", "b.txt", &above, None),
        ("줄 10", "줄 11", "a.txt", &above, None),
        ("행 9", "줄 10", "b.txt", &itself, None),
        ("행 9", "행 9", "b.txt", &body, None),
    ];
    std::thread::scope(|threads| {
        for (i, (first, last, name, text, lines)) in cases.into_iter().enumerate() {
            let (body, changed) = (&body, &changed);
            threads.spawn(move || {
                let dir = TempDir::new(&format!("reference live diff {i}"));
                let write =
                    |name: &str, text: &str| std::fs::write(dir.0.join(name), text).unwrap();
                git(&dir.0, &["init", "-q"]);
                write("a.txt", body);
                write("b.txt", body);
                git(&dir.0, &["add", "-A"]);
                git(&dir.0, &["commit", "-qm", "a"]);
                write("b.txt", changed);
                let (mut rt, _rx) = open_changes(&dir.0);
                rt.poll = Some(poll);
                assert!(wait_for(&mut rt, 20.0, |c| c.is_watched() && !c.waiting()));
                let end = select_lines(&mut rt, (first, 0), (last, 0));
                let _ = copied(&mut rt);
                right_click(&mut rt, end);
                let mut shown = 0;
                rt.update(|s, _| shown = s.changes().unwrap().revision());
                write(name, text);
                assert!(wait_for(&mut rt, 20.0, |c| c.revision() != shown));
                match lines {
                    Some(lines) => {
                        let start = format!("b.txt:{lines} in worktree (uncommitted changes)\n");
                        let reference = choose(&mut rt);
                        let problem = || panic!("{first} {last} {name}: {}", notice(&rt));
                        starts(&reference.unwrap_or_else(problem), &start);
                    }
                    None => refuses(&mut rt, CHANGED),
                }
            });
        }
    });
}

#[test]
fn a_reference_to_a_diff_has_only_the_lines_that_were_copied() {
    let dir = TempDir::new("reference long diff");
    git(&dir.0, &["init", "-q"]);
    std::fs::write(dir.0.join("a.txt"), "가\r\n나\r\n다\r\n").unwrap();
    git(&dir.0, &["add", "-A"]);
    git(&dir.0, &["commit", "-qm", "a"]);
    std::fs::write(dir.0.join("a.txt"), "가\r\n마바\r\n다\r\n").unwrap();
    let long: String = (1..=12_000).map(|i| format!("줄 {i}\n")).collect();
    std::fs::write(dir.0.join("b.txt"), long).unwrap();
    git(&dir.0, &["add", "-A"]);
    let (mut rt, _rx) = open_changes(&dir.0);
    let rt = &mut rt;
    let new = refer_lines(rt, ("마바", 0), ("다", 0));
    let expected = "a.txt:2-3 in worktree (uncommitted changes)\nText: \"마바 다\"";
    assert_eq!(new, expected);

    // Everything, by the keyboard.
    let mut key = KeyEvent::from(Key::Command('a'));
    key.mods = Mods::CTRL;
    press(rt, key);
    frames(rt);
    let text = ctrl_c(rt).expect("the text");
    let (x, y) = point(rt, &path_of(rt, "마바", 0), 0);
    let all = refer(rt, (x + 2.0, y)).unwrap_or_else(|| panic!("{}", notice(rt)));
    let lines = text.lines().count() - 3;
    assert!(
        all.contains(&format!("\nb.txt:1-{lines} in worktree")),
        "{all}"
    );
}

#[test]
#[ignore = "needs a server"]
fn server_references_start_no_ssh_and_do_not_name_the_server() {
    let server = crate::server_tests::Server::alone();
    server.run(
        "git init -q -b main .; git config user.name t; git config user.email t@example.com
        git config commit.gpgsign false; mkdir '절 1'
        printf '하나\\n둘\\n셋\\n' > '절 1/a.txt'; printf '# 제목\\n\\n**굵게** 끝\\n' > a.md
        git add -A; git commit -qm a; printf '하나\\n넷\\n셋\\n' > '절 1/a.txt'",
    );
    server.send("turned.pdf", "a.pdf");
    let dir = TempDir::new("reference server");
    let started = || {
        let all = crate::ssh::STARTED.lock().unwrap();
        let ours = all.iter().filter(|line| line.contains(&server.folder));
        ours.cloned().collect::<Vec<String>>()
    };
    // Those that have started, once the window starts no other one for two seconds.
    let settled = |rt: &mut Runtime<App>| {
        let mut all = started();
        let mut since = std::time::Instant::now();
        while since.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(50));
            rt.frame(0.05);
            if started() != all {
                all = started();
                since = std::time::Instant::now();
            }
        }
        all
    };
    // The folder is a subdirectory of the repository.
    let folder = server.at("절 1/");
    for (file, text, expected) in [
        ("절 1/a.txt", "넷", "절 1/a.txt:2\nText: \"넷\""),
        ("a.md", "굵게", "a.md:3\nRendered text: \"굵게 끝\""),
        ("a.pdf", "", "a.pdf, page 1, upper, bbox=("),
    ] {
        let store = dir.0.join("session.json");
        let _ = std::fs::remove_file(&store);
        let (mut rt, rx) = open_at(vec![folder.clone(), server.at(file)], &store);
        until(&mut rt, &rx, |s| s.folder.as_ref().unwrap().top().is_some());
        let at = if text.is_empty() {
            let (from, to) = (on_page(&rt, 1, 0.1, 0.05), on_page(&rt, 1, 0.9, 0.5));
            // Read the page text when the pointer first enters the page.
            drag(&mut rt, from, to);
            settled(&mut rt);
            assert_eq!(read_pages(&rt.state), 1);
            drag(&mut rt, from, to);
            to
        } else {
            let path = path_of(&rt, text, 0);
            let end = length_of(&rt, &path);
            select(&mut rt, &path, 0..end);
            point(&mut rt, &path, 0)
        };
        let before = settled(&mut rt).len();
        let copy = refer(&mut rt, at).unwrap_or_else(|| panic!("{}", notice(&rt)));
        starts(&copy, expected);
        assert!(!copy.contains(&server.host) && !copy.contains(&server.folder));
        assert_eq!(settled(&mut rt)[before..], [""; 0]);
        if file.ends_with(".txt") {
            rt.set_viewport((1200.0, 900.0), 1.0);
            rt.update(|s, tx| s.show_changes(tx));
            super::tests::compare(&mut rt, &rx);
            frames(&mut rt);
            select_lines(&mut rt, ("넷", 0), ("셋", 0));
            let before = settled(&mut rt).len();
            let copy = refer_lines(&mut rt, ("넷", 0), ("셋", 0));
            let expected = "절 1/a.txt:2-3 in worktree (uncommitted changes)\nText: \"넷 셋\"";
            assert_eq!(copy, expected);
            assert_eq!(settled(&mut rt)[before..], [""; 0]);
        }
    }
}
