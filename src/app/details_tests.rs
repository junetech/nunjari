//! Test which `<details>` sections open and which stay open after the file changes.

use std::sync::mpsc::Receiver;

use rune::Runtime;

use super::gfm_tests::{
    FILLERS, click, click_on, details, filler, find, go_back_from, is_at_top, scroll_to_end, shown,
    texts,
};
use super::heading_tests::{open, rest};
use super::reference_tests::{absolute, ctrl_c, ctrl_shift_c, select};
use super::tests::{loaded, until};
use super::*;
use crate::render::tests::TempDir;

/// The same document with both kinds of line endings.
fn both(text: &str) -> [(&'static str, String); 2] {
    [
        ("lf", text.to_owned()),
        ("crlf", text.replace('\n', "\r\n")),
    ]
}

fn has(rt: &Runtime<App>, text: &str) -> bool {
    texts(rt, "text").iter().any(|t| t == text)
}

fn states(all: &[(&str, bool)]) -> Vec<(String, bool)> {
    let all = all.iter();
    all.map(|(name, is_open)| ((*name).to_owned(), *is_open))
        .collect()
}

/// Save a new version of the open file and wait until the window shows it.
#[track_caller]
fn save(
    rt: &mut Runtime<App>,
    rx: &Receiver<()>,
    dir: &TempDir,
    name: &str,
    front: &str,
    text: &str,
) {
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    std::fs::write(dir.0.join(name), format!("{front}{end}{end}{text}")).unwrap();
    until(rt, rx, |s| {
        let shown = s.halves.iter().filter_map(Half::shown);
        let mut ids = shown.map(|t| t.id);
        ids.all(|id| s.shown_text(id).is_some_and(|t| t.top_line() == front))
    });
    rest(rt);
}

/// A heading link must open the right section even when a footnote definition comes first.
#[test]
fn a_link_opens_only_the_section_of_its_heading() {
    let dir = TempDir::new("details-target");
    let doc = "[이동](#목표) 설명[^n]\n\n> 일반 인용문\n\n> [!NOTE]\n> 알림\n\n[^n]: 각주\n\n    <details>\n    <summary>각주 구역</summary>\n\n    각주 내용\n\n    </details>\n\n<details>\n<summary>본문 구역</summary>\n\n## 목표\n\n본문 내용\n\n</details>\n\n";
    for paragraphs in [0, FILLERS[1]] {
        for (end, text) in both(&(doc.to_owned() + &filler(paragraphs))) {
            let name = format!("{end}-{paragraphs}.md");
            let (mut rt, _rx) = open(&dir, &name, &text);
            assert_eq!(details(&rt)[0], ("본문 구역".to_owned(), false));
            click(&mut rt, "link", "이동");
            find(&rt, "heading", "목표");
            assert!(has(&rt, "본문 내용"));
            rt.wheel(400.0, 300.0, 1e6);
            rest(&mut rt);
            assert_eq!(details(&rt)[0], ("본문 구역".to_owned(), true), "{name}");
            scroll_to_end(&mut rt);
            let last = details(&rt).pop();
            assert_eq!(last, Some(("각주 구역".to_owned(), false)), "{name}");
            assert!(!has(&rt, "각주 내용"));
        }
    }
}

/// The text of a section identifies it if other sections have the same summary.
#[test]
fn sections_with_the_same_summary_keep_their_own_state() {
    let dir = TempDir::new("details-same");
    let part =
        |body: &str| format!("<details>\n<summary>풀이</summary>\n\n{body}\n\n</details>\n\n");
    /// The bodies of the old and new sections, and which of the new ones must be open.
    type Case = (
        &'static str,
        [&'static str; 2],
        &'static [&'static str],
        &'static [bool],
    );
    // The second section of the first version is open.
    let cases: &[Case] = &[
        ("swapped", ["하나", "둘"], &["둘", "하나"], &[true, false]),
        (
            "another in front",
            ["하나", "둘"],
            &["셋", "하나", "둘"],
            &[false, false, true],
        ),
        // Identical sections match in order when their count stays the same.
        ("equal", ["하나", "하나"], &["하나", "하나"], &[false, true]),
        // The new section can be any of the three.
        (
            "equal with another",
            ["하나", "하나"],
            &["하나", "하나", "하나"],
            &[false, false, false],
        ),
        (
            "the open one twice",
            ["하나", "둘"],
            &["둘", "둘", "하나"],
            &[false, false, false],
        ),
    ];
    for paragraphs in [0, FILLERS[1]] {
        for (n, (what, old, new, is_open)) in cases.iter().enumerate() {
            let document = |parts: &[&str]| {
                parts.iter().map(|body| part(body)).collect::<String>() + &filler(paragraphs)
            };
            for ((end, old), (_, text)) in both(&document(old)).iter().zip(both(&document(new))) {
                let name = format!("{end}-{paragraphs}-{n}.md");
                let (mut rt, rx) = open(&dir, &name, old);
                let second = shown(&rt, "button")[1].rect;
                click_on(&mut rt, second);
                assert_eq!(details(&rt), states(&[("풀이", false), ("풀이", true)]));
                save(&mut rt, &rx, &dir, &name, "새 판", &text);
                let expected: Vec<_> = is_open.iter().map(|o| ("풀이", *o)).collect();
                assert_eq!(details(&rt), states(&expected), "{name}: {what}");
                for (body, is_open) in new.iter().zip(*is_open) {
                    assert!(!is_open || has(&rt, body), "{name}: {what}");
                }
            }
        }
    }
}

/// The summary is visible when its section is closed. Only its ancestors need to open.
#[test]
fn a_reference_in_a_summary_opens_only_the_sections_around_it() {
    let dir = TempDir::new("details-summary");
    let doc = |first: &str, body: &str| {
        format!(
            "처음{first}\n\n<details>\n<summary>바깥</summary>\n\n{body} <details><summary>**안쪽** `a`[^a]<!-- 숨김 --></summary>\n\n숨은 글\n\n</details>\n\n</details>\n\n{}[^a]: 설명\n",
            filler(FILLERS[1])
        )
    };
    let (mut rt, rx) = open(&dir, "a.md", &doc("", "글"));
    go_back_from(&mut rt, "설명 ↩");
    let inner = "안쪽 a¹";
    is_at_top(&rt, "button", inner);
    assert_eq!(details(&rt), states(&[(inner, false)]));
    click(&mut rt, "button", inner);
    assert!(has(&rt, "숨은 글"));
    // Another footnote changes the number in the summary, and the text around it changes too.
    let text = doc("[^b]\n\n[^b]: 새 설명", "새 글") + "\n끝\n";
    save(&mut rt, &rx, &dir, "a.md", "새 판", &text);
    rt.wheel(400.0, 300.0, 1e6);
    rest(&mut rt);
    assert_eq!(details(&rt), states(&[("바깥", true), ("안쪽 a²", true)]));
}

/// The user's choice wins over the `open` attribute as long as the section can be identified.
#[test]
fn a_section_closed_by_hand_stays_closed() {
    let dir = TempDir::new("details-closed");
    let part =
        |summary: &str, body: &str| format!("<details open>\n{summary}\n{body}\n\n</details>\n\n");
    let name = |name: &str| format!("<summary>{name}</summary>\n");
    let (a, b, none) = (name("가"), name("나 `b`"), String::new());
    let old = [part(&a, "글 1"), part(&b, "글 2"), part(&none, "글 3")].concat();
    for paragraphs in [0, FILLERS[1]] {
        let filler = filler(paragraphs);
        let file = format!("{paragraphs}.md");
        let (mut rt, rx) = open(&dir, &file, &(old.clone() + &filler));
        let all = |[a, b, none]: [bool; 3]| [("가", a), ("나 b", b), ("Details", none)];
        assert_eq!(details(&rt), states(&all([true; 3])));
        click(&mut rt, "button", "가");
        click(&mut rt, "button", "Details");
        assert_eq!(details(&rt), states(&all([false, true, false])));
        // Insert, reorder and delete sections and write a comment in a summary.
        let comment = name("가<!-- 메모 -->");
        let versions = [
            (
                [part(&name("새"), "글"), old.clone()].concat(),
                vec![
                    ("새", true),
                    ("가", false),
                    ("나 b", true),
                    ("Details", false),
                ],
            ),
            (
                [
                    part(&none, "글 3"),
                    part(&b, "글 2"),
                    part(&comment, "새 글"),
                ]
                .concat(),
                vec![("Details", false), ("나 b", true), ("가", false)],
            ),
            (
                [part(&b, "글 2"), part(&none, "새 글")].concat(),
                vec![("나 b", true), ("Details", false)],
            ),
            // The deleted section is new again.
            (old.clone(), all([true, true, false]).to_vec()),
        ];
        for (n, (text, expected)) in versions.into_iter().enumerate() {
            save(
                &mut rt,
                &rx,
                &dir,
                &file,
                &format!("{n}째 판"),
                &(text + &filler),
            );
            assert_eq!(details(&rt), states(&expected), "{file}: {n}");
        }
    }
}

/// Unmatched tags in a footnote and in the body must not move the state to another section.
#[test]
fn unmatched_tags_open_no_other_section() {
    let dir = TempDir::new("details-unmatched");
    let doc = |in_note: &str, end: &str| {
        format!(
            "글[^a]\n\n[^a]: 설명\n\n    {in_note}\n\n<details>\n<summary>첫째</summary>\n\n글 1\n\n</details>\n\n<details>\n<summary>둘째</summary>\n\n글 2\n{end}"
        )
    };
    for ((end, finished), n) in both(&doc("끝", "\n</details>\n")).iter().zip(0..) {
        let name = format!("{end}.md");
        let (mut rt, rx) = open(&dir, &name, finished);
        click(&mut rt, "button", "둘째");
        let expected = states(&[("첫째", false), ("둘째", true)]);
        assert_eq!(details(&rt), expected);
        for (i, (in_note, end)) in [
            ("</details>", ""),
            ("</details>", "\n</details>\n"),
            ("<details>", ""),
            ("</summary></details></details>", "\n</detail"),
            ("끝", "\n</details>\n"),
        ]
        .into_iter()
        .enumerate()
        {
            let text = &both(&doc(in_note, end))[n].1;
            save(&mut rt, &rx, &dir, &name, &format!("{i}째 판"), text);
            let mut shown = details(&rt);
            shown.truncate(2);
            assert_eq!(shown, expected, "{name}: {in_note} {end}");
            assert!(has(&rt, "글 2") && !has(&rt, "글 1"));
        }
    }
}

/// Check links and copied line numbers on both sides of Rune's thresholds for virtualizing
/// document blocks and table rows.
#[test]
fn links_and_copies_work_around_the_limits_of_rune() {
    let dir = TempDir::new("details-limits");
    // The link, the section, a rule and the footnotes.
    let others = 4;
    for (blocks, rows) in [(32, 32), (32, 33), (33, 32), (33, 33)] {
        let cells: String = (1..rows).map(|n| format!("| {n}행 | 값 |\n")).collect();
        let doc = format!(
            "[이동](#목표)\n\n<details>\n<summary>구역</summary>\n\n| 이름 | 값 |\n| --- | --- |\n{cells}| 끝[^a] | 값 |\n\n## 목표\n\n아래[^b]\n\n</details>\n\n{}[^a]: 표 설명\n[^b]: 글 설명\n",
            filler(blocks - others)
        );
        for (end, text) in both(&doc) {
            let name = format!("{end}-{blocks}-{rows}.md");
            let (mut rt, _rx) = open(&dir, &name, &text);
            let is_in = |rt: &Runtime<App>, key: &str| {
                let key = format!("/{key}/");
                rt.elements().iter().any(|e| e.path.contains(&key))
            };
            assert_eq!(is_in(&rt, "vblocks"), blocks > 32, "{name}");
            go_back_from(&mut rt, "표 설명 ↩");
            is_at_top(&rt, "text", "끝¹");
            assert_eq!(is_in(&rt, "vrows"), rows > 32, "{name}");
            // Each piece of text occurs only once.
            let copies = |rt: &mut Runtime<App>, shown: &str, part: &str| {
                let path = find(rt, "text", shown).path;
                select(rt, &path, 0..part.len());
                assert_eq!(ctrl_c(rt).as_deref().map(str::trim), Some(part), "{name}");
                let line = text[..text.find(part).unwrap()].matches('\n').count() + 1;
                let expected = format!(
                    "{}:{line}\nRendered text: \"{part}\"",
                    absolute(&dir.0.join(&name))
                );
                assert_eq!(ctrl_shift_c(rt), Some(expected), "{name} {path}");
            };
            copies(&mut rt, "끝¹", "끝");
            click(&mut rt, "link", "¹");
            find(&rt, "text", "표 설명 ↩");
            go_back_from(&mut rt, "글 설명 ↩");
            is_at_top(&rt, "text", "아래²");
            copies(&mut rt, "아래²", "아래");
            rt.wheel(400.0, 300.0, 1e6);
            rest(&mut rt);
            copies(&mut rt, "구역", "구역");
            click(&mut rt, "button", "구역");
            assert_eq!(details(&rt), states(&[("구역", false)]));
            click(&mut rt, "link", "이동");
            find(&rt, "heading", "목표");
            rt.wheel(400.0, 300.0, 1e6);
            rest(&mut rt);
            assert_eq!(details(&rt), states(&[("구역", true)]), "{name}");
        }
    }
}

/// Both panes show the same text, but each keeps its own open sections.
#[test]
fn each_pane_keeps_its_own_sections() {
    let dir = TempDir::new("details-panes");
    let part =
        |name: &str| format!("<details>\n<summary>{name}</summary>\n\n글 {name}\n\n</details>\n\n");
    for paragraphs in [0, FILLERS[1]] {
        let filler = filler(paragraphs);
        let name = format!("{paragraphs}.md");
        let (mut rt, rx) = open(
            &dir,
            &name,
            &format!("{}{}{filler}", part("가"), part("나")),
        );
        rt.update(|s, tx| s.split(tx));
        until(&mut rt, &rx, loaded);
        rest(&mut rt);
        let in_pane = |rt: &Runtime<App>, half: usize| {
            let pane = format!("/half{half}/");
            let buttons = shown(rt, "button").into_iter();
            let buttons = buttons.filter(|e| e.path.contains(&pane));
            buttons.collect::<Vec<_>>()
        };
        let open_in = |rt: &Runtime<App>, half: usize| {
            let buttons = in_pane(rt, half).into_iter();
            let open = buttons.filter(|e| e.expanded == Some(true));
            open.map(|e| e.label.unwrap()).collect::<Vec<_>>()
        };
        for (half, button) in [(0, 0), (1, 1)] {
            let rect = in_pane(&rt, half)[button].rect;
            click_on(&mut rt, rect);
        }
        assert_eq!(
            (open_in(&rt, 0), open_in(&rt, 1)),
            (vec!["가".to_owned()], vec!["나".to_owned()])
        );
        let text = format!("{}{}{filler}", part("나"), part("가"));
        save(&mut rt, &rx, &dir, &name, "새 판", &text);
        assert_eq!(
            (open_in(&rt, 0), open_in(&rt, 1)),
            (vec!["가".to_owned()], vec!["나".to_owned()])
        );
    }
}
