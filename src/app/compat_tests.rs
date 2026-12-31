//! Exercise links, copying, search and file updates in the Markdown preview.
//! `tools/markdown-compat` compares many more documents without a window.

use std::path::Path;
use std::sync::mpsc::Receiver;

use rune::{Key, KeyEvent, Mods, Runtime};

use super::gfm_tests::{FILLERS, click, filler, find, scroll_to_end, shown, texts};
use super::heading_tests::{open, rest};
use super::reference_tests::{absolute, ctrl_c, ctrl_shift_c, select};
use super::tests::{press, shows, type_text, until};
use super::*;
use crate::render::tests::TempDir;

/// Every word that starts with 글 occurs once and stays visible. Words that start with 숨김 are in
/// comments or in a second definition of a footnote.
const DOCUMENT: &str = "\
글1[^a] 글2[^b] 글3[^a]

- 글4
<!-- 숨김1 -->
- 글5

[^a]: 글6

[^a]: 숨김2
<!-- 숨김3 -->
    글7

> - <img src=\"missing.png\" alt=\"그림\">
2. 글8

<details open>
<summary>글9</summary>
<!-- 숨김4 -->

## 글10

~글11~~ ~~글12~ ~글13~

</details>

<!--
<summary>숨김5</summary>

- 숨김6
-->

| 글14 | ~글15~ |
| --- | --: |
| `글16` | 글17<br>글18 |

<video src=\"a.mp4\">
글19 <b>글20</b>
</video>

글21 $5 글22 \\$ 글23 $ 글24 `$$` 글25

$$
글26

글27 \\( 글28

[^b]:
        >>> 글29
        >>>

- [x] 글30
- [ ] 글31

  글32 $x$ 글33

<!-- <summary>글34

글35
";

/// The same document with both kinds of line endings.
fn both(text: &str) -> [(&'static str, String); 2] {
    [
        ("lf", text.to_owned()),
        ("crlf", text.replace('\n', "\r\n")),
    ]
}

/// Return each numbered marker and its one-based source line.
fn words(source: &str) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    for (n, line) in source.lines().enumerate() {
        for part in line.split('글').skip(1) {
            let digits = part.chars().take_while(char::is_ascii_digit);
            let digits: String = digits.collect();
            if !digits.is_empty() {
                found.push((format!("글{digits}"), n + 1));
            }
        }
    }
    found
}

/// Match the whole marker so `글1` cannot match the start of `글10`.
fn range(text: &str, word: &str) -> Option<std::ops::Range<usize>> {
    let mut found = text.match_indices(word).map(|(at, _)| at..at + word.len());
    found.find(|r| !text[r.end..].starts_with(|c: char| c.is_ascii_digit()))
}

/// Add short paragraphs until the document has this many blocks at the top level. They come before
/// the unfinished comment, which takes in the rest of the file.
fn with_blocks(blocks: usize) -> String {
    /// The blocks of [`DOCUMENT`] on screen, including the list of footnotes and the rule above it.
    const OWN: usize = 16;
    let more: String = (OWN..blocks).map(|n| format!("채움 {n}\n\n")).collect();
    let (before, after) = DOCUMENT.split_once("<!-- <summary>").unwrap();
    format!("{before}{more}<!-- <summary>{after}")
}

#[test]
fn each_text_leads_to_its_line() {
    let dir = TempDir::new("compat-lines");
    // Rune uses a virtual list for more than 32 blocks.
    for blocks in [32, 33, 60] {
        for (end, text) in both(&with_blocks(blocks)) {
            let name = format!("{end}-{blocks}.md");
            let (mut rt, _rx) = open(&dir, &name, &text);
            let mut left = words(&text);
            assert_eq!(left.len(), 35);
            let file = absolute(&dir.0.join(&name));
            for _ in 0..12 {
                assert!(!texts(&rt, "text").iter().any(|t| t.contains("숨김")));
                for role in ["text", "heading"] {
                    for element in shown(&rt, role) {
                        let text = element.text.clone().unwrap_or_default();
                        let mut here = left.clone();
                        here.retain(|(word, _)| range(&text, word).is_some());
                        for (word, line) in here {
                            select(&mut rt, &element.path, range(&text, &word).unwrap());
                            // The first text of a list item is copied with its marker.
                            let copied = ctrl_c(&mut rt).unwrap();
                            let marker = copied.strip_suffix(word.as_str()).unwrap();
                            let is_marker = |c: char| " -.[]x".contains(c) || c.is_ascii_digit();
                            assert!(marker.chars().all(is_marker), "{name}: {copied}");
                            let expected = format!("{file}:{line}\nRendered text: \"{copied}\"");
                            assert_eq!(ctrl_shift_c(&mut rt), Some(expected), "{name}: {text}");
                            left.retain(|(w, _)| *w != word);
                        }
                    }
                }
                rt.wheel(400.0, 300.0, -250.0);
                rest(&mut rt);
            }
            assert!(left.is_empty(), "{name}: {left:?}");
            // The last block has the footnotes.
            let last = shown(&rt, "link").pop().unwrap().path;
            let last = last.split_once("-rendered/").unwrap().1;
            assert!(last.contains(&format!("/b{}/", blocks - 1)), "{last}");
        }
    }
}

#[test]
fn everything_is_copied_and_searched_in_order() {
    let dir = TempDir::new("compat-copy");
    let with_control = |c| {
        let mut key = KeyEvent::from(Key::Command(c));
        key.mods = Mods::CTRL;
        key
    };
    for (end, text) in both(DOCUMENT) {
        let (mut rt, _rx) = open(&dir, &format!("{end}.md"), &text);
        let first = find(&rt, "text", "글1¹ 글2² 글3¹").path;
        select(&mut rt, &first, 0..3);
        press(&mut rt, with_control('a'));
        let copied = ctrl_c(&mut rt).unwrap();
        assert!(!copied.contains("숨김"), "{end}: {copied}");
        let places = words(&text).into_iter().map(|(word, _)| {
            let place = range(&copied, &word);
            (
                place
                    .unwrap_or_else(|| panic!("{end}: {word} in {copied}"))
                    .start,
                word,
            )
        });
        let mut places: Vec<_> = places.collect();
        places.sort();
        let order: Vec<_> = places.iter().map(|(_, word)| word.as_str()).collect();
        // The footnotes come last.
        let mut expected: Vec<_> = (1..=35).filter(|n| ![6, 29].contains(n)).collect();
        expected.extend([6, 29]);
        let expected: Vec<_> = expected.into_iter().map(|n| format!("글{n}")).collect();
        assert_eq!(order, expected, "{end}");
        // The search reads the file, so it also finds hidden text.
        press(&mut rt, Key::Command('f'));
        for word in ["글35", "숨김6"] {
            press(&mut rt, with_control('a'));
            type_text(&mut rt, word);
            assert!(shows(&rt, "1 / 1") || shows(&rt, "1개"), "{end}: {word}");
        }
    }
}

/// Capture visible elements and their positions for comparison after a reload.
fn screen(rt: &Runtime<App>) -> Vec<String> {
    let mut all = Vec::new();
    for role in [
        "text",
        "heading",
        "link",
        "image",
        "button",
        "checkbox",
        "list-marker",
    ] {
        for e in shown(rt, role) {
            let path = e.path.split_once("-rendered/").unwrap().1;
            let place = e.rect.map(|x| x.round());
            all.push(format!(
                "{role} {path} {:?} {:?} {place:?}",
                e.text, e.label
            ));
        }
    }
    all
}

#[track_caller]
fn save(rt: &mut Runtime<App>, rx: &Receiver<()>, path: &Path, front: &str, text: &str) {
    std::fs::write(path, text).unwrap();
    let id = rt.state.here().shown().unwrap().id;
    until(rt, rx, |s| s.shown_text(id).unwrap().top_line() == front);
    rest(rt);
}

#[test]
fn a_repaired_file_looks_like_a_new_one() {
    let dir = TempDir::new("compat-repair");
    // Each unfinished block could take in the text after it.
    let unfinished = [
        "<!-- 열린 주석",
        "```\n열린 코드",
        "<details>\n<summary>열린 구역",
        "<picture>\n<source srcset='a.png'>",
        "$$\n열린 수식",
        "[^a]: 다른 설명\n    ~~~",
        "| 표 | 둘 |\n| --",
    ];
    for paragraphs in [0, FILLERS[1]] {
        let document = DOCUMENT.to_owned() + "\n" + &filler(paragraphs);
        for (end, last) in both(&format!("끝\n\n{document}")) {
            let name = format!("{end}-{paragraphs}.md");
            let path = dir.0.join(&name);
            let (mut rt, rx) = open(&dir, &name, &format!("처음\n\n{document}"));
            for (n, block) in unfinished.iter().enumerate() {
                let front = format!("{n}단계");
                let text = format!("{front}\n\n{block}\n\n{document}");
                let text = if end == "lf" {
                    text
                } else {
                    text.replace('\n', "\r\n")
                };
                save(&mut rt, &rx, &path, &front, &text);
            }
            save(&mut rt, &rx, &path, "끝", &last);
            let (mut new, _rx) = open(&dir, &format!("new-{name}"), &last);
            for rt in [&mut rt, &mut new] {
                rt.wheel(400.0, 300.0, 1e6);
                rest(rt);
            }
            assert_eq!(screen(&rt), screen(&new), "{name}: top");
            for rt in [&mut rt, &mut new] {
                scroll_to_end(rt);
            }
            assert_eq!(screen(&rt), screen(&new), "{name}: end");
        }
    }
}

/// Examples 279 and 280 of GitHub Flavored Markdown 0.29. Block values do not hold the state.
#[test]
fn task_examples_show_their_boxes() {
    let dir = TempDir::new("compat-tasks");
    let boxes = |rt: &Runtime<App>| {
        let tree = rt.accessibility_json().to_string();
        let parts: Vec<_> = tree.split(r#"","role":"check-box""#).collect();
        let pairs = parts.windows(2).map(|w| {
            let name = w[0].rsplit(r#""name":""#).next().unwrap().to_owned();
            let states = w[1].split_once(r#""states":["#).unwrap().1;
            let states = states.split_once(']').unwrap().0;
            (name, states.contains(r#""checked""#))
        });
        pairs.collect::<Vec<_>>()
    };
    let expect = |all: &[(&str, bool)]| {
        let all = all
            .iter()
            .map(|(name, is_done)| ((*name).to_owned(), *is_done));
        all.collect::<Vec<_>>()
    };
    let (rt, _rx) = open(&dir, "279.md", "- [ ] foo\n- [x] bar\n");
    assert_eq!(boxes(&rt), expect(&[("foo", false), ("bar", true)]));
    let (rt, _rx) = open(
        &dir,
        "280.md",
        "- [x] foo\n  - [ ] bar\n  - [x] baz\n- [ ] bim\n",
    );
    let all = [("foo", true), ("bar", false), ("baz", true), ("bim", false)];
    assert_eq!(boxes(&rt), expect(&all));
    // The inner items are further to the right.
    let left = |text| find(&rt, "text", text).rect[0];
    assert_eq!(left("foo"), left("bim"));
    assert_eq!(left("bar"), left("baz"));
    assert!(left("bar") > left("foo"));
}

#[test]
fn footnotes_work_next_to_math_with_one_delimiter() {
    let dir = TempDir::new("compat-math");
    for paragraphs in FILLERS {
        let filler = filler(paragraphs);
        for (n, math) in [
            "$$\n수식",
            "\\[\n수식",
            "글 $",
            "글 \\(",
            "$$\n수식\n$$",
            "$x$",
        ]
        .into_iter()
        .enumerate()
        {
            let text = format!(
                "앞[^a]\n\n{math}\n\n<!-- 숨김 -->\n\n| 표 |\n| --- |\n| 칸[^a] |\n\n{filler}{math}\n\n\
                 [^a]: 설명\n\n{math}\n\n<details open>\n<summary>구역</summary>\n\n안[^a]\n\n\
                 </details>\n\n끝\n"
            );
            for (end, text) in both(&text) {
                let name = format!("{end}-{paragraphs}-{n}.md");
                let (mut rt, _rx) = open(&dir, &name, &text);
                click(&mut rt, "link", "¹");
                find(&rt, "text", "설명 ↩ ↩² ↩³");
                for (link, place) in [("↩²", "칸¹"), ("↩³", "안¹"), ("↩", "앞¹")] {
                    click(&mut rt, "link", link);
                    find(&rt, "text", place);
                    scroll_to_end(&mut rt);
                    find(&rt, "text", "설명 ↩ ↩² ↩³");
                }
            }
        }
    }
}

/// Without `mailto:`, the preview treats an email address as a relative file path.
#[test]
#[ignore = "known: a mail address opens a tab for a file of that name"]
fn a_mail_address_opens_no_file() {
    let dir = TempDir::new("compat-mail");
    let (mut rt, _rx) = open(&dir, "a.md", "<foo@bar.example.com>\n");
    click(&mut rt, "link", "foo@bar.example.com");
    let tabs = rt.state.halves[0].tabs.iter().map(|t| t.path.clone());
    let own = Location::Local(dir.0.join("a.md"));
    assert_eq!(tabs.collect::<Vec<_>>(), [own]);
}
