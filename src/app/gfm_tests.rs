//! Test the parts of GitHub Flavored Markdown that the rendered view draws or links.

use rune::{ElementInfo, Runtime};

use super::heading_tests::{open, rest};
use super::tests::{prose, until};
use super::*;
use crate::render::tests::TempDir;

/// The height of the area above the document.
const TOP: f32 = 80.0;

/// The elements of the document that are at least partly visible.
fn shown(rt: &Runtime<App>, role: &str) -> Vec<ElementInfo> {
    let is_shown = |e: &ElementInfo| {
        let [_, y, _, h] = e.rect;
        e.path.contains("-rendered/") && y + h > TOP && y < 600.0
    };
    let elements = rt.elements().into_iter();
    elements.filter(|e| e.role == role && is_shown(e)).collect()
}

fn texts(rt: &Runtime<App>, role: &str) -> Vec<String> {
    let texts = shown(rt, role).into_iter().filter_map(|e| e.text);
    texts.collect()
}

#[track_caller]
fn find(rt: &Runtime<App>, role: &str, text: &str) -> ElementInfo {
    let is_it = |e: &ElementInfo| [&e.text, &e.label].into_iter().flatten().any(|t| t == text);
    let found = shown(rt, role).into_iter().find(is_it);
    found.unwrap_or_else(|| panic!("no {role} {text}: {:?}", texts(rt, role)))
}

/// Click the middle of the first visible element with this text.
#[track_caller]
fn click(rt: &mut Runtime<App>, role: &str, text: &str) {
    let [x, y, w, h] = find(rt, role, text).rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rest(rt);
}

#[track_caller]
fn is_at_top(rt: &Runtime<App>, role: &str, text: &str) {
    let y = find(rt, role, text).rect[1];
    // Rune puts a gap above each block of a long document.
    assert!((-1.0..60.0).contains(&(y - TOP)), "{text}: {y}");
}

/// Rune uses a list for more than 32 blocks.
const FILLERS: [usize; 2] = [8, 60];

fn filler(paragraphs: usize) -> String {
    format!("{}\n\n", prose(300)).repeat(paragraphs)
}

#[test]
fn footnotes_link_to_their_references() {
    let dir = TempDir::new("footnotes");
    for paragraphs in FILLERS {
        let filler = filler(paragraphs);
        let text = format!(
            "처음[^b]\n\n{filler}다시[^b]\n\n{filler}- 항목\n\n  안쪽[^a]\n\n{filler}[^a]: 첫 설명\n[^b]: 둘째 설명\n"
        );
        let (mut rt, _rx) = open(&dir, &format!("{paragraphs}.md"), &text);
        click(&mut rt, "link", "¹");
        // The numbers follow the references.
        assert_eq!(texts(&rt, "list-marker"), ["1.", "2."], "{paragraphs}");
        let note = "둘째 설명 ↩ ↩²";
        assert!(find(&rt, "text", note).rect[1] < find(&rt, "text", "첫 설명 ↩").rect[1]);
        click(&mut rt, "link", "↩²");
        is_at_top(&rt, "text", "다시¹");
        click(&mut rt, "link", "¹");
        find(&rt, "text", note);
        // The first one is the link of the first footnote.
        click(&mut rt, "link", "↩");
        find(&rt, "text", "처음¹");
        rt.update(|s, tx| {
            let id = s.here().shown().unwrap().id;
            s.follow(id, "#user-content-fnref-a", tx);
        });
        rest(&mut rt);
        is_at_top(&rt, "text", "안쪽²");
        assert!(rt.state.notice.is_none());
    }
}

const DETAILS: &str = "\
[이동](#숨은-제목)

> 인용

<details open>
<summary>열림</summary>

열린 글

</details>

<details>
<summary>**바깥** `a`</summary>

바깥 글

> <details>
> <summary>안쪽</summary>
>
> ## 숨은 제목
>
> 안쪽 글
>
> </details>

</details>

<details>

## 첫 제목

</details>

";

/// The names of the `<details>` elements, and whether they are open.
fn details(rt: &Runtime<App>) -> Vec<(String, bool)> {
    let buttons = shown(rt, "button").into_iter();
    buttons
        .map(|e| (e.label.unwrap(), e.expanded.unwrap()))
        .collect()
}

#[test]
fn details_open_and_close() {
    let dir = TempDir::new("details");
    for paragraphs in FILLERS {
        let name = format!("{paragraphs}.md");
        let text = format!("{DETAILS}{}", filler(paragraphs));
        let (mut rt, rx) = open(&dir, &name, &text);
        let state = |name: &str, is_open| (name.to_owned(), is_open);
        let has = |rt: &Runtime<App>, text: &str| texts(rt, "text").iter().any(|t| t == text);
        let outer = "바깥 a";
        let without = "Details";
        assert_eq!(
            details(&rt),
            [
                state("열림", true),
                state(outer, false),
                state(without, false)
            ]
        );
        assert!(has(&rt, "열린 글") && !has(&rt, "바깥 글"));

        click(&mut rt, "button", "열림");
        click(&mut rt, "button", outer);
        let opened = [
            state("열림", false),
            state(outer, true),
            state("안쪽", false),
            state(without, false),
        ];
        assert_eq!(details(&rt), opened);
        assert!(!has(&rt, "열린 글") && has(&rt, "바깥 글") && !has(&rt, "안쪽 글"));
        // A new version of the file does not close them.
        std::fs::write(dir.0.join(&name), format!("새 판\n\n{text}")).unwrap();
        let id = rt.state.here().shown().unwrap().id;
        until(&mut rt, &rx, |s| {
            s.shown_text(id).unwrap().top_line() == "새 판"
        });
        rest(&mut rt);
        assert!(has(&rt, "새 판"));
        assert_eq!(details(&rt), opened);

        // A link to a heading opens everything around it.
        click(&mut rt, "button", outer);
        assert_eq!(details(&rt)[1], state(outer, false));
        click(&mut rt, "link", "이동");
        is_at_top(&rt, "heading", "숨은 제목");
        assert!(has(&rt, "안쪽 글"));
        rt.update(|s, tx| s.follow(id, "#첫-제목", tx));
        rest(&mut rt);
        is_at_top(&rt, "button", without);
        find(&rt, "heading", "첫 제목");
    }
}

#[test]
fn alerts_have_a_title_in_a_color_of_the_theme() {
    let dir = TempDir::new("alerts");
    let names = ["Note", "Tip", "Important", "Warning", "Caution"];
    let alerts = names.map(|name| format!("> [!{}]\n> 글 {name}\n\n", name.to_uppercase()));
    let text = format!("{}> 인용\n", alerts.concat());
    let (mut rt, _rx) = open(&dir, "a.md", &text);
    let mut before = Vec::new();
    for theme in [Theme::Light, Theme::Dark] {
        rt.update(|s, _| s.settings.theme = theme);
        rest(&mut rt);
        let mut colors = Vec::new();
        for name in names {
            assert_eq!(find(&rt, "note", name).label.as_deref(), Some(name));
            colors.push(find(&rt, "text", name).text_color);
            let body = find(&rt, "text", &format!("글 {name}")).text_color;
            assert_eq!(body, find(&rt, "text", "인용").text_color, "{name}");
            assert!(!colors.contains(&body), "{name}");
        }
        assert_ne!(colors, before);
        before = colors;
    }
}

#[test]
fn tasks_show_their_state_but_do_not_change() {
    let dir = TempDir::new("tasks");
    let text = "- [x] 끝낸 일\n- [ ] 남은 일\n\n| 가 |\n| --- |\n| 첫 줄<br>둘째 줄 |\n";
    let (mut rt, _rx) = open(&dir, "a.md", text);
    let state = |rt: &Runtime<App>, name: &str| {
        let tree = rt.accessibility_json().to_string();
        let start = tree.find(&format!(r#""name":"{name}","role":"check-box""#));
        let states = tree[start.unwrap()..]
            .split_once(r#""states":["#)
            .unwrap()
            .1;
        states.split_once(']').unwrap().0.to_owned()
    };
    for _ in 0..2 {
        assert_eq!(state(&rt, "끝낸 일"), r#""read-only","checked""#);
        assert_eq!(state(&rt, "남은 일"), r#""read-only","unchecked""#);
        click(&mut rt, "checkbox", "남은 일");
    }
    assert_eq!(std::fs::read_to_string(dir.0.join("a.md")).unwrap(), text);
    let [_, _, _, one] = find(&rt, "text", "남은 일").rect;
    let [_, _, _, two] = find(&rt, "text", "첫 줄\n둘째 줄").rect;
    assert!((two / one - 2.0).abs() < 0.1, "{one} {two}");
}
