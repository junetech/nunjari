//! Test how the preview renders GitHub Flavored Markdown and follows links.

use rune::{ElementInfo, Runtime};

use super::heading_tests::{open, rest};
use super::reference_tests::{absolute, ctrl_shift_c, select};
use super::tests::{prose, until};
use super::*;
use crate::render::tests::TempDir;

/// The height of the area above the document.
const TOP: f32 = 80.0;

/// Return all fully or partially visible document elements with this role.
pub(super) fn shown(rt: &Runtime<App>, role: &str) -> Vec<ElementInfo> {
    let is_shown = |e: &ElementInfo| {
        let [_, y, _, h] = e.rect;
        e.path.contains("-rendered/") && y + h > TOP && y < 600.0
    };
    let elements = rt.elements().into_iter();
    elements.filter(|e| e.role == role && is_shown(e)).collect()
}

pub(super) fn texts(rt: &Runtime<App>, role: &str) -> Vec<String> {
    let texts = shown(rt, role).into_iter().filter_map(|e| e.text);
    texts.collect()
}

#[track_caller]
pub(super) fn find(rt: &Runtime<App>, role: &str, text: &str) -> ElementInfo {
    let is_it = |e: &ElementInfo| [&e.text, &e.label].into_iter().flatten().any(|t| t == text);
    let found = shown(rt, role).into_iter().find(is_it);
    found.unwrap_or_else(|| panic!("No {role} matched {text:?} in {:?}", texts(rt, role)))
}

/// Click the middle of the first visible element with this text.
#[track_caller]
pub(super) fn click(rt: &mut Runtime<App>, role: &str, text: &str) {
    let place = find(rt, role, text).rect;
    click_on(rt, place);
}

pub(super) fn click_on(rt: &mut Runtime<App>, [x, y, w, h]: [f32; 4]) {
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rest(rt);
}

#[track_caller]
pub(super) fn is_at_top(rt: &Runtime<App>, role: &str, text: &str) {
    let y = find(rt, role, text).rect[1];
    // Allow for the gap that Rune adds above each block in long documents.
    assert!((-1.0..60.0).contains(&(y - TOP)), "{text}: {y}");
}

/// Test both sides of Rune's 32-block threshold for virtual lists.
pub(super) const FILLERS: [usize; 2] = [8, 60];

pub(super) fn filler(paragraphs: usize) -> String {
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
        // Footnote numbers follow the order of first reference.
        assert_eq!(texts(&rt, "list-marker"), ["1.", "2."], "{paragraphs}");
        let note = "둘째 설명 ↩ ↩²";
        assert!(find(&rt, "text", note).rect[1] < find(&rt, "text", "첫 설명 ↩").rect[1]);
        click(&mut rt, "link", "↩²");
        is_at_top(&rt, "text", "다시¹");
        click(&mut rt, "link", "¹");
        find(&rt, "text", note);
        // The first return link leads to the first occurrence of `[^b]`.
        click(&mut rt, "link", "↩");
        find(&rt, "text", "처음¹");
        go_back_from(&mut rt, "첫 설명 ↩");
        is_at_top(&rt, "text", "안쪽²");
        assert!(rt.state.notice.is_none());
    }
}

pub(super) fn scroll_to_end(rt: &mut Runtime<App>) {
    // A tall block can change the scroll limit when Rune first measures it.
    for _ in 0..3 {
        rt.wheel(400.0, 300.0, -1e6);
        rest(rt);
    }
}

/// Scroll to the footnotes and click the return link for the specified note.
#[track_caller]
pub(super) fn go_back_from(rt: &mut Runtime<App>, note: &str) {
    scroll_to_end(rt);
    let top = find(rt, "text", note).rect[1];
    let links = shown(rt, "link").into_iter();
    let back = links.filter(|e| e.text.as_deref() == Some("↩") && e.rect[1] > top - 4.0);
    let back = back.min_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    click_on(rt, back.expect("Missing footnote return link").rect);
}

#[test]
fn footnotes_with_similar_names_lead_to_their_own_references() {
    let dir = TempDir::new("footnote-names");
    for paragraphs in FILLERS {
        let filler = filler(paragraphs);
        // IDs based on labels can collide for the second `[^a]` and the first `[^a-2]`.
        let text = format!(
            "하나[^a] 글자 ¹\n\n{filler}둘[^a]\n\n{filler}셋[^a-2]\n\n{filler}[^a]: 첫 설명\n[^a-2]: 둘째 설명\n"
        );
        let (mut rt, _rx) = open(&dir, &format!("{paragraphs}.md"), &text);
        go_back_from(&mut rt, "둘째 설명 ↩");
        is_at_top(&rt, "text", "셋²");
        click(&mut rt, "link", "²");
        find(&rt, "text", "둘째 설명 ↩");
        go_back_from(&mut rt, "첫 설명 ↩ ↩²");
        is_at_top(&rt, "text", "하나¹ 글자 ¹");
        // The second `¹` is written in the file.
        assert_eq!(texts(&rt, "link"), ["¹"]);
        click(&mut rt, "link", "¹");
        click(&mut rt, "link", "↩²");
        is_at_top(&rt, "text", "둘¹");
    }
}

#[test]
fn return_links_follow_the_whole_footnote() {
    let dir = TempDir::new("footnote-ends");
    for (paragraphs, end) in FILLERS.into_iter().flat_map(|n| [(n, "\n"), (n, "\r\n")]) {
        let filler = filler(paragraphs);
        // Check whether the return link shares the last line or starts a separate paragraph.
        for (n, (note, last, is_paragraph)) in [
            (" 설명\n    둘째 줄", "설명 둘째 줄 ↩", true),
            (
                "\n        >>> 2 + 2\n        4\n        >>>",
                ">>> 2 + 2\n4\n>>>",
                false,
            ),
            // Without a closing fence, the code includes the next blank line.
            (" ~~~\n    내용\n    >", "내용\n>\n", false),
            (" ~~~\n    내용\n    >\n    ~~~", "내용\n>", false),
            (" - 항목\n    - 끝 항목", "끝 항목", false),
            (" > 인용", "인용", false),
            ("\n\n    | 표 |\n    | --- |\n    | 끝 칸 |", "끝 칸", false),
            (" 설명\n\n    <div>태그</div>", "<div>태그</div>", false),
            (
                " one\n\n[^x]: two\n<!-- -->\n    Following text",
                "one ↩",
                true,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let text = format!("본문[^x]\n\n{filler}[^x]:{note}\n\n끝\n").replace('\n', end);
            let name = format!("{n}-{paragraphs}-{}.md", end.len());
            let (mut rt, _rx) = open(&dir, &name, &text);
            click(&mut rt, "link", "¹");
            let [_, y, _, height] = find(&rt, "text", last).rect;
            let back = find(&rt, "link", "↩").rect[1];
            assert_eq!(back < y + height, is_paragraph, "{name}: {note}");
            assert_eq!(texts(&rt, "link"), ["↩"], "{name}: {note}");
            click(&mut rt, "link", "↩");
            is_at_top(&rt, "text", "본문¹");
        }
    }
}

#[test]
fn footnotes_lead_to_references_in_other_footnotes_and_closed_sections() {
    let dir = TempDir::new("footnote-places");
    for paragraphs in FILLERS {
        let filler = filler(paragraphs);
        let marks: String = (1..=10).map(|n| format!("[^{n}]")).collect();
        let notes: String = (1..=10).map(|n| format!("[^{n}]: 글 {n}\n")).collect();
        let text = format!(
            "처음 {marks}\n\n{filler}<details>\n<summary>밖</summary>\n\n> <details>\n> <summary>안</summary>\n>\n> 숨은 글![^b]\n>\n> </details>\n\n</details>\n\n{filler}[^b]: 끝 설명\n[^10]: 열째[^b]\n{notes}"
        );
        let (mut rt, _rx) = open(&dir, &format!("{paragraphs}.md"), &text);
        click(&mut rt, "link", "¹⁰");
        find(&rt, "text", "열째¹¹ ↩");
        // The reference in the body comes first, although the section is closed.
        click(&mut rt, "link", "¹¹");
        find(&rt, "text", "끝 설명 ↩ ↩²");
        click(&mut rt, "link", "↩²");
        find(&rt, "text", "열째¹¹ ↩");
        assert_eq!(details(&rt), []);
        go_back_from(&mut rt, "끝 설명 ↩ ↩²");
        is_at_top(&rt, "text", "숨은 글!¹¹");
        go_back_from(&mut rt, "열째¹¹ ↩");
        is_at_top(&rt, "text", "처음 ¹²³⁴⁵⁶⁷⁸⁹¹⁰");
    }
}

#[test]
fn footnotes_lead_to_their_references_after_the_file_changes() {
    let dir = TempDir::new("footnote-changes");
    for paragraphs in FILLERS {
        let filler = filler(paragraphs);
        let text = |front: &str, note: &str| {
            format!("{front}\n\n{filler}본문[^a]\n\n{filler}[^a]: {note}\n\n{filler}끝\n")
        };
        let name = format!("{paragraphs}.md");
        let (mut rt, rx) = open(&dir, &name, &text("처음", "설명"));
        let id = rt.state.here().shown().unwrap().id;
        go_back_from(&mut rt, "설명 ↩");
        is_at_top(&rt, "text", "본문¹");
        // Change the numbering, add an earlier reference, then save and repair incomplete blocks.
        for (front, note, back) in [
            ("둘째[^b]\n\n[^b]: 새 설명", "설명", "본문²"),
            ("셋째[^a]", "설명", "셋째¹"),
            ("넷째", "```\n    설명", "본문¹"),
            ("다섯째", "<details open>\n\n    설명", "본문¹"),
            ("여섯째", "설명", "본문¹"),
        ] {
            std::fs::write(dir.0.join(&name), text(front, note)).unwrap();
            until(&mut rt, &rx, |s| {
                front.starts_with(s.shown_text(id).unwrap().top_line())
            });
            rest(&mut rt);
            rt.wheel(400.0, 300.0, -1e6);
            rest(&mut rt);
            // The reference in the body points to the last footnote.
            let links = shown(&rt, "link").into_iter();
            let links = links.filter(|e| e.text.as_deref() == Some("↩"));
            let last = links.max_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
            click_on(&mut rt, last.unwrap().rect);
            find(&rt, "text", back);
            let number = back.trim_start_matches(|c: char| c.is_alphabetic());
            click(&mut rt, "link", number);
            assert!(
                texts(&rt, "text").iter().any(|t| t.contains("설명")),
                "{front}"
            );
            assert!(rt.state.notice.is_none());
        }
    }
}

#[test]
fn an_unfinished_table_keeps_its_footnote_links() {
    let dir = TempDir::new("footnote-unfinished-table");
    for (paragraphs, end) in FILLERS.into_iter().flat_map(|n| [(n, "\n"), (n, "\r\n")]) {
        let filler = filler(paragraphs);
        // Make the footnote tall enough to scroll the row out of view.
        let note = format!("    {}\n\n", prose(300)).repeat(8);
        let name = format!("{paragraphs}-{}.md", end.len());
        let path = dir.0.join(&name);
        // The delimiter row is missing, unfinished, complete, deleted, and complete again.
        let steps = [
            ("", "| 끝¹ | 값 |"),
            ("\n| --", "| 끝¹ | 값 | | --"),
            ("\n| --- | --- |\n", "끝¹"),
            ("", "| 끝¹ | 값 |"),
            ("\n| --- | --- |", "끝¹"),
        ];
        let text = |step: usize| {
            let delimiter = steps[step].0;
            let text = format!(
                "{step}단계\n\n[^a]: 첫 설명\n\n{note}    끝 설명\n\n본문[^a]\n\n{filler}| 끝[^a] | 값 |{delimiter}"
            );
            text.replace('\n', end)
        };
        let (mut rt, rx) = open(&dir, &name, &text(0));
        let id = rt.state.here().shown().unwrap().id;
        for (step, (_, row)) in steps.into_iter().enumerate() {
            let text = text(step);
            std::fs::write(&path, &text).unwrap();
            until(&mut rt, &rx, |s| {
                s.shown_text(id).unwrap().top_line() == format!("{step}단계")
            });
            rest(&mut rt);
            go_back_from(&mut rt, "끝 설명 ↩ ↩²");
            is_at_top(&rt, "text", "본문¹");
            click(&mut rt, "link", "¹");
            is_at_top(&rt, "text", "첫 설명");
            scroll_to_end(&mut rt);
            assert!(
                !texts(&rt, "text").iter().any(|t| t == row),
                "{name}: {row}"
            );
            click(&mut rt, "link", "↩²");
            is_at_top(&rt, "text", row);
            // Copy a reference to the row.
            let at = row.find('끝').unwrap();
            let row = find(&rt, "text", row).path;
            select(&mut rt, &row, at..at + '끝'.len_utf8());
            let before = text.split("| 끝[^a]").next().unwrap();
            let line = before.matches('\n').count() + 1;
            let expected = format!("{}:{line}\nRendered text: \"끝\"", absolute(&path));
            assert_eq!(ctrl_shift_c(&mut rt), Some(expected), "{name}: {step}");
            click(&mut rt, "link", "¹");
            is_at_top(&rt, "text", "첫 설명");
        }
    }
}

#[test]
fn a_footnote_leads_back_to_the_row_of_a_table() {
    let dir = TempDir::new("footnote-rows");
    // In tables with more than 32 body rows, Rune creates only the visible rows.
    for (paragraphs, rows) in [(8, 5), (8, 33), (60, 32), (60, 33), (60, 91)] {
        let filler = filler(paragraphs);
        let others: String = (1..rows).map(|n| format!("| {n}행 | 값 |\n")).collect();
        let table = format!("| 이름[^b] | 값 |\n| --- | --- |\n{others}| 끝[^a] | 값 |\n");
        let quoted: String = table.lines().map(|line| format!("> {line}\n")).collect();
        let folded = format!("<details>\n<summary>표</summary>\n\n{table}\n</details>\n");
        // Without a summary the table itself is the first block in the section.
        let first = format!("<details>\n\n{table}\n</details>\n");
        // Add enough columns to exceed the viewport width.
        let wide = |line: &str| format!("{line}{}\n", " --- |".repeat(20));
        let wide: String = table.lines().map(wide).collect();
        for (name, table) in [
            ("table", table),
            ("quote", quoted),
            ("details", folded),
            ("first", first),
            ("wide", wide),
        ] {
            let notes = "[^a]: 끝 설명\n[^b]: 머리글 설명\n";
            let text = format!("{filler}{table}\n{filler}{notes}");
            let name = format!("{name}-{paragraphs}-{rows}.md");
            let (mut rt, _rx) = open(&dir, &name, &text);
            go_back_from(&mut rt, "끝 설명 ↩");
            assert!(!texts(&rt, "text").iter().any(|t| t == "이름¹"), "{name}");
            is_at_top(&rt, "text", "끝²");
            go_back_from(&mut rt, "머리글 설명 ↩");
            find(&rt, "text", "이름¹");
        }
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

/// Return the label and open state of each visible `<details>` section.
pub(super) fn details(rt: &Runtime<App>) -> Vec<(String, bool)> {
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
        // Reloading the file preserves both open and closed states.
        std::fs::write(dir.0.join(&name), format!("새 판\n\n{text}")).unwrap();
        let id = rt.state.here().shown().unwrap().id;
        until(&mut rt, &rx, |s| {
            s.shown_text(id).unwrap().top_line() == "새 판"
        });
        rest(&mut rt);
        assert!(has(&rt, "새 판"));
        assert_eq!(details(&rt), opened);

        // Following a heading link opens every enclosing section.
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

/// Return the path to the text using only block and item keys, such as `b1/i0/b0`.
#[track_caller]
fn place(rt: &Runtime<App>, text: &str) -> String {
    let path = find(rt, "text", text).path;
    let is_block = |part: &&str| {
        let number = part.strip_prefix(['b', 'i']);
        number.is_some_and(|n| n.parse::<usize>().is_ok())
    };
    path.split('/')
        .filter(is_block)
        .collect::<Vec<_>>()
        .join("/")
}

#[test]
fn a_hidden_comment_still_separates_the_blocks_around_it() {
    let dir = TempDir::new("comments");
    for (paragraphs, end) in FILLERS.into_iter().flat_map(|n| [(n, "\n"), (n, "\r\n")]) {
        let filler = filler(paragraphs);
        let show = |name: &str, text: &str| {
            let name = format!("{name}-{paragraphs}-{}.md", end.len());
            let text = format!("{text}\n\n{filler}").replace('\n', end);
            let (rt, _rx) = open(&dir, &name, &text);
            let is_hidden = |t: &String| !t.contains("<!--") && !t.contains("-->");
            assert!(texts(&rt, "text").iter().all(is_hidden), "{name}");
            rt
        };

        // Two lists, with and without a footnote in the document.
        for (name, front, first) in [
            ("lists", "", 0),
            ("lists-note", "글[^x]\n\n[^x]: 주\n\n", 1),
        ] {
            let rt = show(name, &format!("{front}- 앞\n<!-- 숨김 -->\n- 뒤"));
            assert_eq!(place(&rt, "앞"), format!("b{first}/i0/b0"), "{name}");
            assert_eq!(place(&rt, "뒤"), format!("b{}/i0/b0", first + 1), "{name}");
        }

        let details =
            "<details>\n<summary>Hello</summary>\n<!-- comment -->\n\nInside\n\n</details>";
        let mut rt = show("details", details);
        let state = |is_open| [("Hello".to_owned(), is_open)];
        for is_open in [false, true, false] {
            let is_shown = texts(&rt, "text").iter().any(|t| t == "Inside");
            assert_eq!(
                (self::details(&rt), is_shown),
                (state(is_open).to_vec(), is_open)
            );
            click(&mut rt, "button", "Hello");
        }

        // The code belongs to the document body, not to either footnote.
        for (name, other) in [("code", ""), ("code-twice", "\n[^x]: two\n")] {
            let text =
                format!("Start[^x]\n\n[^x]: one\n{other}<!-- -->\n    Following text\n\nEnd");
            let rt = show(name, &text);
            assert_eq!(place(&rt, "Following text"), "b1", "{name}");
            assert_eq!(place(&rt, "End"), "b2", "{name}");
        }

        let rt = show("image", "> - <img src=\"a.png\">\n2. Following text");
        assert_eq!(place(&rt, "Following text"), "b1/i0/b0");
        assert!(texts(&rt, "list-marker").iter().any(|t| t == "2."));
    }
}

#[test]
fn a_return_link_follows_code_that_ends_in_quote_marks() {
    let dir = TempDir::new("footnote-code");
    let text = "Ref[^a]\n\n[^a]:\n        >>> 2 + 2\n        4\n        >>>";
    for (name, text) in [
        ("lf.md", text.to_owned()),
        ("crlf.md", text.replace('\n', "\r\n")),
    ] {
        let (mut rt, _rx) = open(&dir, name, &text);
        let [_, y, _, height] = find(&rt, "text", ">>> 2 + 2\n4\n>>>").rect;
        assert!(find(&rt, "link", "↩").rect[1] >= y + height, "{name}");
        click(&mut rt, "link", "↩");
        find(&rt, "text", "Ref¹");
    }
}

#[test]
fn numbered_lines_and_tildes_look_as_on_github() {
    let dir = TempDir::new("dialect");
    for paragraphs in FILLERS {
        let text = format!(
            "앞\n14. 뒤\n\n둘\n1. 하나\n2. 다음\n\n글\n\n14. 열넷\n15. 열다섯\n\n~물결~ 10\\~20 `~코드~`\n\n- [~] ~~강조~~ 10~20 ~정상~\n- 가~나\n\n{}",
            filler(paragraphs)
        );
        let (rt, _rx) = open(&dir, &format!("{paragraphs}.md"), &text);
        find(&rt, "text", "앞 14. 뒤");
        assert_eq!(texts(&rt, "list-marker"), ["1.", "2.", "14.", "15."]);
        let shown = texts(&rt, "text");
        let plain = |t: &String| t.replace(['\u{200b}', '\u{2066}', '\u{2069}', '\u{202f}'], "");
        // The tilde in the task marker must not start a strikethrough span.
        for text in ["물결 10~20 ~코드~", "강조 10~20 정상", "가~나"] {
            assert!(shown.iter().map(plain).any(|t| t == text), "{shown:?}");
        }
    }
}

/// Use the section name in both the summary and the heading.
fn section(name: &str) -> String {
    format!("<details>\n<summary>{name}</summary>\n\n## 제목 {name}\n\n</details>\n\n")
}

#[test]
fn a_link_opens_the_details_around_its_heading() {
    let dir = TempDir::new("details-order");
    let in_note = |label: &str, section: &str| {
        let lines = section.lines().map(|line| format!("    {line}\n"));
        format!(
            "[^{label}]: 설명 {label}\n\n{}\n",
            lines.collect::<String>()
        )
    };
    for paragraphs in FILLERS {
        // Rune displays footnotes at the end in order of first reference. It ignores
        // duplicate definitions.
        let text = [
            "글[^나]\n\n".to_owned(),
            in_note("다", &section("다")),
            in_note("가", &section("가")),
            in_note("나", &format!("더[^가]\n\n{}", section("나"))),
            in_note("나", &section("버림")),
            section("본문 1"),
            "<details\n>\n\n<details/>\n\n".to_owned(),
            section("본문 2"),
            filler(paragraphs),
        ];
        let names = ["본문 1", "본문 2", "나", "가", "다"];
        for name in names {
            let file = format!("{name}-{paragraphs}.md");
            let (mut rt, rx) = open(&dir, &file, &text.concat());
            let id = rt.state.here().shown().unwrap().id;
            rt.update(|s, tx| s.follow(id, &format!("#제목-{}", name.replace(' ', "-")), tx));
            rest(&mut rt);
            find(&rt, "heading", &format!("제목 {name}"));
            // Fit all sections on one screen to verify that only the target section is open.
            std::fs::write(dir.0.join(&file), names.map(section).concat()).unwrap();
            until(&mut rt, &rx, |s| {
                s.shown_text(id).unwrap().top_line() == "<details>"
            });
            rest(&mut rt);
            let expected = names.map(|other| (other.to_owned(), other == name));
            assert_eq!(details(&rt), expected);
        }
    }
}

#[test]
fn details_stay_open_when_the_file_changes() {
    let dir = TempDir::new("details-changes");
    let part = |name: &str, body: &str| {
        format!("<details>\n<summary>{name}</summary>\n\n{body}\n\n</details>\n\n")
    };
    // Each case lists the sections before and after the edit. `true` marks an open section.
    type Parts<'a> = &'a [(&'a str, &'a str, bool)];
    let cases: &[(&str, Parts, Parts)] = &[
        (
            "section inserted at the start",
            &[("가", "글", false), ("나", "글", true)],
            &[("새", "글", false), ("가", "글", false), ("나", "글", true)],
        ),
        (
            "sections reordered and text updated",
            &[("가", "글", false), ("나", "글", true)],
            &[("나", "새 글", true), ("가", "새 글", false)],
        ),
        (
            "new section with the same summary",
            &[("풀이", "1", false), ("풀이", "2", true)],
            &[
                ("풀이", "0", false),
                ("풀이", "1", false),
                ("풀이", "2", true),
            ],
        ),
        (
            "middle section edited among three with the same summary",
            &[
                ("풀이", "1", false),
                ("풀이", "2", true),
                ("풀이", "3", false),
            ],
            &[
                ("풀이", "1", false),
                ("풀이", "다시", true),
                ("풀이", "3", false),
            ],
        ),
        (
            "two sections match the old summary but neither matches the old text",
            &[("풀이", "1", true), ("끝", "글", true)],
            &[
                ("풀이", "가", false),
                ("풀이", "나", false),
                ("끝", "글", true),
            ],
        ),
        (
            "open section removed",
            &[("풀이", "1", false), ("풀이", "2", true)],
            &[("풀이", "0", false), ("풀이", "1", false)],
        ),
    ];
    for paragraphs in FILLERS {
        for (n, (what, old, new)) in cases.iter().enumerate() {
            let document = |parts: Parts| -> String {
                let parts = parts.iter().map(|(name, body, _)| part(name, body));
                parts.collect::<String>() + &filler(paragraphs)
            };
            let states = |parts: Parts| -> Vec<(String, bool)> {
                let states = parts.iter();
                states
                    .map(|(name, _, is_open)| ((*name).to_owned(), *is_open))
                    .collect()
            };
            let name = format!("{paragraphs}-{n}.md");
            let (mut rt, rx) = open(&dir, &name, &document(old));
            for (i, _) in old.iter().enumerate().filter(|(_, part)| part.2) {
                let place = shown(&rt, "button")[i].rect;
                click_on(&mut rt, place);
            }
            assert_eq!(details(&rt), states(old), "{what}");
            std::fs::write(dir.0.join(&name), format!("새 판\n\n{}", document(new))).unwrap();
            let id = rt.state.here().shown().unwrap().id;
            until(&mut rt, &rx, |s| {
                s.shown_text(id).unwrap().top_line() == "새 판"
            });
            rest(&mut rt);
            assert_eq!(details(&rt), states(new), "{what}");
        }
    }
}

#[test]
fn an_unfinished_version_of_the_file_keeps_the_details() {
    let dir = TempDir::new("details-unfinished");
    for paragraphs in FILLERS {
        let filler = filler(paragraphs);
        let part = |front: &str, body: &str| {
            format!("{front}\n\n글[^a]\n\n[^a]: 설명\n\n{body}\n\n{filler}")
        };
        let open_tag = "<details>\n<summary>본문</summary>\n\n숨은 글";
        let in_note = "    <details>\n    <summary>각주</summary>\n\n    각주 글\n\n";
        let finished = format!("{in_note}    </details>\n\n{open_tag}\n\n</details>");
        let name = format!("{paragraphs}.md");
        let (mut rt, rx) = open(&dir, &name, &part("처음", &finished));
        let id = rt.state.here().shown().unwrap().id;
        click(&mut rt, "button", "본문");
        let is_open = [("본문".to_owned(), true)];
        assert_eq!(details(&rt), is_open);
        // Unmatched tags in the footnote and the document body.
        for (i, unfinished) in [
            format!("    </details>\n\n{open_tag}"),
            format!("{in_note}{open_tag}"),
            format!("{in_note}    </details>\n\n    </details>\n\n{open_tag}"),
            format!("    <details\n\n{open_tag}\n\n</details"),
        ]
        .iter()
        .enumerate()
        {
            for (front, body) in [("미완성", unfinished), ("완성", &finished)] {
                let front = format!("{front} {i}");
                std::fs::write(dir.0.join(&name), part(&front, body)).unwrap();
                until(&mut rt, &rx, |s| {
                    s.shown_text(id).unwrap().top_line() == front
                });
                rest(&mut rt);
                find(&rt, "text", &front);
                assert_eq!(details(&rt), is_open, "{front}");
                find(&rt, "text", "숨은 글");
            }
        }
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
