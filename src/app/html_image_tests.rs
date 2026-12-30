//! Check which HTML images load, where they appear and how they respond to theme changes.

use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use rune::{ElementInfo, Runtime};

use super::gfm_tests::{FILLERS, click, filler, find, shown, texts};
use super::heading_tests::{document_in, open, rest};
use super::reference_tests::{absolute, ctrl_shift_c, select};
use super::tests::{begin, loaded, until};
use super::*;
use crate::decode::tests::files;
use crate::render::tests::TempDir;

/// Each image has a unique size so we can identify the file on screen.
const FILES: [(&str, u32, u32); 5] = [
    ("a.png", 40, 20),
    ("base.png", 50, 30),
    ("dark.png", 60, 40),
    ("later.png", 70, 50),
    ("light.png", 80, 60),
];

const PICTURE: &str = r#"<picture>
  <source media="(prefers-color-scheme: dark)" srcset="dark.png">
  <source media="(prefers-color-scheme: dark)" srcset="later.png">
  <img src="base.png" alt="그림">
</picture>"#;

fn folder(name: &str) -> TempDir {
    let dir = TempDir::new(name);
    for (file, ..) in FILES {
        write(&dir.0, file);
    }
    dir
}

fn write(dir: &Path, file: &str) {
    let (_, w, h) = FILES.into_iter().find(|f| f.0 == file).unwrap();
    std::fs::write(dir.join(file), files::png(w, h)).unwrap();
}

/// Each requested image is ready (`true`), failed (`false`) or still loading (`None`).
fn state(rt: &mut Runtime<App>) -> Vec<Option<bool>> {
    let id = rt.state.here().shown().unwrap().id;
    document_in(rt, id).loaded().1
}

/// Draw the window until every requested image has loaded or failed.
fn settle(rt: &mut Runtime<App>, rx: &Receiver<()>) {
    rest(rt);
    while state(rt).contains(&None) {
        rx.recv_timeout(Duration::from_secs(20)).expect("a wake-up");
        rt.update(|s, tx| {
            poll(s, 0.0, tx);
        });
        rt.frame(0.1);
    }
    // An image can be ready before its wake-up arrives.
    rt.update(|_, _| {});
    rest(rt);
}

/// The file on screen, or the description that takes its place.
fn name(image: &ElementInfo) -> String {
    let [_, _, w, h] = image.rect.map(|x| x.round() as u32);
    let file = FILES.into_iter().find(|f| (f.1, f.2) == (w, h));
    file.map_or_else(
        || format!("({})", image.label.as_deref().unwrap()),
        |f| f.0.to_owned(),
    )
}

/// The keys of the blocks and items around an element, such as `b1/i0/b0`.
fn place(element: &ElementInfo) -> String {
    let is_block = |part: &&str| {
        let number = part.strip_prefix(['b', 'i']);
        number.is_some_and(|n| n.parse::<usize>().is_ok())
    };
    element
        .path
        .split('/')
        .filter(is_block)
        .collect::<Vec<_>>()
        .join("/")
}

/// List visible images and short text in screen order, with their block paths.
/// Skip bullets, arrows and filler.
fn contents(rt: &Runtime<App>) -> Vec<String> {
    let mut all: Vec<(f32, String)> = Vec::new();
    for image in shown(rt, "image") {
        all.push((image.rect[1], format!("{} {}", place(&image), name(&image))));
    }
    for role in ["text", "heading"] {
        for element in shown(rt, role) {
            // Rune isolates code from right-to-left text and pads it.
            let is_mark = |c: char| matches!(c, '\u{2066}'..='\u{2069}' | '\u{202f}');
            let text = element
                .text
                .clone()
                .unwrap_or_default()
                .replace(is_mark, "");
            let is_other = text.len() > 200 || matches!(text.as_str(), "•" | "▾");
            // The description that takes the place of an image is part of the image.
            let is_inside = shown(rt, "image")
                .iter()
                .any(|i| element.path.starts_with(&i.path));
            if !is_other && !is_inside {
                all.push((element.rect[1], format!("{} {text}", place(&element))));
            }
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.into_iter().map(|(_, what)| what).collect()
}

/// Run the check on short and long documents with LF and CRLF line endings.
fn in_each_form(dir: &TempDir, text: &str, check: impl Fn(&str, Runtime<App>, Receiver<()>)) {
    for (n, end) in FILLERS.into_iter().flat_map(|n| [(n, "\n"), (n, "\r\n")]) {
        let name = format!("{n}-{}.md", end.len());
        let text = format!("{text}\n\n{}", filler(n)).replace('\n', end);
        let (mut rt, rx) = open(dir, &name, &text);
        settle(&mut rt, &rx);
        check(&name, rt, rx);
    }
}

#[test]
fn a_picture_follows_the_theme() {
    let dir = folder("html theme");
    in_each_form(&dir, PICTURE, |form, mut rt, rx| {
        for round in 0..3 {
            for (theme, file) in [(Theme::Dark, "dark.png"), (Theme::Light, "base.png")] {
                rt.update(|s, _| s.settings.theme = theme);
                settle(&mut rt, &rx);
                let images: Vec<_> = shown(&rt, "image").iter().map(name).collect();
                assert_eq!(images, [file], "{form}: {round}");
                assert_eq!(find(&rt, "image", "그림").label.as_deref(), Some("그림"));
            }
        }
        // Only the two matching files should be in the cache.
        assert_eq!(state(&mut rt), [Some(true); 2], "{form}");
    });
}

#[test]
#[ignore = "needs a server"]
fn a_server_picture_uses_the_remote_document_folder_in_both_themes() {
    let server = crate::server_tests::Server::alone();
    server.run("mkdir notes");
    server.write("notes/dark.png", &files::png(60, 40));
    server.write("notes/base.png", &files::png(50, 30));
    server.write("notes/page.md", PICTURE.as_bytes());
    let dir = TempDir::new("server picture");
    let paths = vec![server.at("notes/page.md")];
    let (mut rt, rx) = begin(&dir.0.join("session.json"), paths);
    until(&mut rt, &rx, loaded);
    for (theme, file) in [(Theme::Dark, "dark.png"), (Theme::Light, "base.png")] {
        rt.update(|s, _| s.settings.theme = theme);
        settle(&mut rt, &rx);
        assert_eq!(name(&find(&rt, "image", "그림")), file);
    }
    assert_eq!(state(&mut rt), [Some(true); 2]);
}

#[test]
fn an_image_stays_in_its_block() {
    let dir = folder("html blocks");
    let image = "<img src=\"a.png\">";
    let marked = |note: &str| format!("Start[^x]\n\n[^x]: one\n\n[^x]: {note}\n\nNext paragraph");
    let cases: Vec<(String, &[&str], &[&str])> = vec![
        // The list starts outside the quote.
        (
            format!("> - {image}\n2. Following text"),
            &["b0/b0/i0/b0 a.png", "b1/i0/b0 Following text"],
            &["2."],
        ),
        (
            format!("1. {image}\n2. Following text"),
            &["b0/i0/b0 a.png", "b0/i1/b0 Following text"],
            &["1.", "2."],
        ),
        // Only the first definition of a footnote is shown.
        (
            marked(&format!("- {image}\n2. Following text")),
            &["b0 Start¹", "b1/i0/b0 Following text", "b2 Next paragraph"],
            &["2."],
        ),
        (
            format!("앞\n\n<div align=\"center\">\n  {image} 뒤\n  <b>끝</b>\n</div>\n\n다음"),
            &["b0 앞", "b1 a.png", "b2 뒤\n<b>끝</b>", "b3 다음"],
            &[],
        ),
        (
            format!("앞 {image} 뒤\n둘째 줄"),
            &["b0 앞", "b1 a.png", "b2  뒤 둘째 줄"],
            &[],
        ),
        // Comments can separate the parts of a picture. A `>` in quotes does not end a tag.
        (
            "<!-- 1 -->\n<picture><!-- 2 -->\n<source srcset='a.png' title='>'>\n<!--\n3 -->\n<img src='base.png' alt='a > b'>\n</picture>\n\n다음".to_owned(),
            &["b0 a.png", "b1 다음"],
            &[],
        ),
        // An unfinished picture does not hide what follows.
        (
            format!("<picture>\n<source srcset='base.png'>\n{image}\n\n다음"),
            &[
                "b0 <picture>\n<source srcset='base.png'>",
                "b1 a.png",
                "b2 다음",
            ],
            &[],
        ),
        (
            "<picture>\n<img src='a.png\n\n다음".to_owned(),
            &["b0 <picture>\n<img src='a.png", "b1 다음"],
            &[],
        ),
        // Code examples stay literal. Markdown syntax has no effect inside HTML blocks.
        (
            format!("<pre>\n{image}\n</pre>\n\n`{image}` \\{image}\n\n<b>*가*</b>"),
            &[
                "b0 <pre>\n<img src=\"a.png\">\n</pre>",
                "b1 <img src=\"a.png\"> <img src=\"a.png\">",
                "b2 <b>가</b>",
            ],
            &[],
        ),
        (
            format!("```html\n{PICTURE}\n```\n\n<div>\n*가*\n</div>"),
            &["b1 <div>\n*가*\n</div>"],
            &[],
        ),
    ];
    for (text, want, markers) in cases {
        in_each_form(&dir, &text, |form, rt, _| {
            let found: Vec<_> = contents(&rt)
                .into_iter()
                .map(|t| t.replace("\r\n", "\n"))
                .filter(|t| !t.contains("prefers-color-scheme") && !t.contains("one ↩"))
                .collect();
            assert_eq!(found, want, "{form}: {text}");
            // Footnote numbers follow the list markers.
            let numbers = texts(&rt, "list-marker");
            assert_eq!(numbers[..markers.len()], *markers, "{form}: {text}");
        });
    }
}

#[test]
fn an_image_in_details_loads_when_the_section_opens() {
    let dir = folder("html details");
    // Without blank lines, the section is a single HTML block.
    for gap in ["\n\n", "\n"] {
        let text = format!(
            "<details>\n<summary>요약 <img src='a.png' alt='*설명*'></summary>{gap}<p align='center'>\n{PICTURE}\n</p>{gap}안쪽{gap}</details>\n\n다음"
        );
        in_each_form(&dir, &text, |form, mut rt, rx| {
            assert_eq!(state(&mut rt), [], "{form}");
            assert!(shown(&rt, "image").is_empty());
            // The summary shows the description of its image.
            click(&mut rt, "button", "요약 *설명*");
            settle(&mut rt, &rx);
            assert_eq!(state(&mut rt), [Some(true)], "{form}");
            assert_eq!(
                contents(&rt),
                [
                    "b0/b0 요약 *설명*",
                    "b0/b1 dark.png",
                    "b0/b2 안쪽",
                    "b1 다음"
                ],
                "{form}"
            );
        });
    }
}

#[test]
fn an_unclosed_section_can_still_be_expanded() {
    let dir = folder("html open section");
    for image in ["", "<img src='a.png' alt='그림'>\n"] {
        let text = format!("<details>\n<summary>요약</summary>\n{image}본문\n\n다음");
        in_each_form(&dir, &text, |form, mut rt, rx| {
            for step in 0..3 {
                if step != 0 {
                    click(&mut rt, "button", "요약");
                    settle(&mut rt, &rx);
                }
                let opened = step == 1;
                let body = texts(&rt, "text");
                for word in ["본문", "다음"] {
                    assert_eq!(body.iter().any(|t| t == word), opened, "{form}: {text}");
                }
                let images: Vec<_> = shown(&rt, "image").iter().map(name).collect();
                if opened && !image.is_empty() {
                    assert_eq!(images, ["a.png"], "{form}");
                } else {
                    assert!(images.is_empty(), "{form}");
                }
            }
        });
    }
}

#[test]
fn a_missing_or_broken_image_shows_its_description_until_the_file_changes() {
    let dir = folder("html missing");
    let bad = dir.0.join("light.png");
    in_each_form(
        &dir,
        "<img src='new/a.png' alt='없는 그림'>\n\n<img src='light.png' alt='깨진 그림'>\n\n<img src='https://example.org/a.png' alt='웹 그림'>\n\n다음",
        |form, _, _| {
            // Open the document again without the files.
            let _ = std::fs::remove_dir_all(dir.0.join("new"));
            std::fs::write(&bad, "그림이 아님").unwrap();
            let path = dir.0.join(form);
            let store = dir.0.join(format!("again-{form}.json"));
            let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
            until(&mut rt, &rx, loaded);
            settle(&mut rt, &rx);
            let images = |rt: &Runtime<App>| -> Vec<String> {
                shown(rt, "image").iter().map(name).collect()
            };
            let failed = ["(없는 그림)", "(깨진 그림)", "(웹 그림)"];
            assert_eq!(images(&rt), failed, "{form}");
            // Images from the web are not requested.
            assert_eq!(state(&mut rt), [Some(false); 2], "{form}");
            find(&rt, "text", "다음");

            std::fs::create_dir(dir.0.join("new")).unwrap();
            write(&dir.0.join("new"), "a.png");
            write(&dir.0, "light.png");
            rt.update(|_, _| {});
            settle(&mut rt, &rx);
            assert_eq!(images(&rt), ["a.png", "light.png", "(웹 그림)"], "{form}");
        },
    );
}

#[test]
fn an_unfinished_picture_hides_nothing_while_the_file_changes() {
    let dir = folder("html unfinished");
    for paragraphs in FILLERS {
        let name = format!("{paragraphs}.md");
        let version = |front: &str, body: &str| {
            format!(
                "{front}\n\n> 인용\n> {body}\n\n1. 다음\n\n{}",
                filler(paragraphs)
            )
        };
        let whole = PICTURE.replace('\n', "\n> ");
        let (mut rt, rx) = open(&dir, &name, &version("처음", &whole));
        let id = rt.state.here().shown().unwrap().id;
        let cuts = [
            "</picture>",
            "</pict",
            "alt=",
            "base",
            "<img",
            "later",
            "<source",
            "ture>",
        ];
        for (n, cut) in cuts.into_iter().enumerate() {
            let part = &whole[..whole.find(cut).unwrap()];
            for (what, body) in [("미완성", part), ("완성", whole.as_str())] {
                let front = format!("{what} {n}");
                std::fs::write(dir.0.join(&name), version(&front, body)).unwrap();
                until(&mut rt, &rx, |s| {
                    s.shown_text(id).unwrap().top_line() == front
                });
                settle(&mut rt, &rx);
                let next = find(&rt, "text", "다음");
                assert_eq!(place(&next), "b2/i0/b0", "{paragraphs}: {front}");
                assert!(
                    texts(&rt, "text").iter().any(|t| t.starts_with("인용")),
                    "{front}"
                );
                if body == whole {
                    let image = find(&rt, "image", "그림");
                    assert_eq!(
                        (place(&image), self::name(&image)),
                        ("b1/b1".into(), "dark.png".into()),
                        "{front}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_hidden_tab_releases_its_html_images() {
    let dir = folder("html tabs");
    let (note, other) = (dir.0.join("a.md"), dir.0.join("b.txt"));
    std::fs::write(&note, PICTURE).unwrap();
    std::fs::write(&other, "b").unwrap();
    let paths = [&note, &other].map(|p| Location::Local(p.clone()));
    let (mut rt, rx) = begin(&dir.0.join("session.json"), paths.to_vec());
    let id = rt.state.halves[0].tabs[0].id;
    for _ in 0..2 {
        rt.update(|s, tx| s.activate(0, 0, tx));
        until(&mut rt, &rx, loaded);
        settle(&mut rt, &rx);
        assert_eq!(name(&find(&rt, "image", "그림")), "dark.png");
        rt.update(|s, tx| s.activate(0, 1, tx));
        until(&mut rt, &rx, loaded);
        rest(&mut rt);
        assert_eq!(document_in(&mut rt, id).loaded().1, []);
    }
}

#[test]
fn a_reference_has_the_lines_of_the_text_around_an_html_image() {
    let dir = folder("html reference");
    let text = format!(
        "가 <img src='a.png'>\n나\n\n<p align='center'>\n{PICTURE}\n  다\n  <b>라</b>\n</p>\n\n> - <img src='a.png'>\n2. 마\n\n<details open>\n<summary><img src='a.png' alt='바'> 사</summary>\n\n<img src='a.png'> 아\n\n</details>\n\n| 표 |\n| --- |\n| <img src='a.png' alt='자'> 차 |\n\n카[^x]\n\n[^x]: <img src='a.png'> 타\n    파\n"
    );
    for (name, end) in [("lf.md", "\n"), ("crlf.md", "\r\n")] {
        let text = text.replace('\n', end);
        let (mut rt, rx) = open(&dir, name, &text);
        rt.set_viewport((900.0, 1400.0), 1.0);
        settle(&mut rt, &rx);
        for c in "가나다라마바사아자차카타파".chars() {
            copies_its_line(&mut rt, &dir.0.join(name), &text, c);
        }
    }
}

/// Select a character that occurs only once in `text` and copy a reference to it.
fn copies_its_line(rt: &mut Runtime<App>, path: &Path, text: &str, c: char) {
    let has = |e: &ElementInfo| {
        e.text
            .as_deref()
            .is_some_and(|t| t.contains(c) && t.len() < 60)
    };
    let found = shown_at(rt).into_iter().find(has);
    let found = found.unwrap_or_else(|| panic!("missing {c} in {text:.200}"));
    let at = found.text.unwrap().find(c).unwrap();
    select(rt, &found.path, at..at + c.len_utf8());
    let line = text[..text.find(c).unwrap()].matches('\n').count() + 1;
    let copied = ctrl_shift_c(rt).unwrap_or_else(|| panic!("no copy of {c} in {text:.200}"));
    let start = format!("{}:{line}\n", absolute(path));
    assert!(
        copied.starts_with(&start) && copied.contains(c),
        "{c}: {copied}"
    );
}

/// Save an incomplete section, then restore it. Text next to an unmatched tag must remain visible.
#[test]
fn text_beside_an_unmatched_tag_stays_while_the_file_changes() {
    let dir = folder("html unmatched");
    let image = "<img src=\"a.png\">";
    let whole =
        format!("<details open>\n<summary>가</summary>나\n<b>다</b>{image}라</details>마\n\n바");
    let shown_whole = [
        "b1/b0 가",
        "b1/b1 나\n<b>다</b>",
        "b1/b2 a.png",
        "b1/b3 라",
        "b2 마",
        "b3 바",
    ];
    let broken: [(String, &[&str]); 8] = [
        (
            format!("<div>가{image}나</details>다</div>\n\n라"),
            &["b1 가", "b2 a.png", "b3 나", "b4 다", "b5 라"],
        ),
        (
            format!("<div>가</details>나{image}다</div>\n\n라"),
            &["b1 가", "b2 나", "b3 a.png", "b4 다", "b5 라"],
        ),
        (
            format!("<div>가{image}나</summary>다</div>\n\n라"),
            &["b1 가", "b2 a.png", "b3 나다", "b4 라"],
        ),
        // Hiding a tag on a line of its own must not leave a blank line.
        (
            format!("<div>가\n  </summary>  \n나{image}다</div>\n\n라"),
            &["b1 가\n나", "b2 a.png", "b3 다", "b4 라"],
        ),
        (
            format!("<div>가<summary>나{image}다</div>\n\n라"),
            &["b1 가나", "b2 a.png", "b3 다", "b4 라"],
        ),
        (
            format!("<div>\n가\n<summary>나</summary>\n{image}\n다</details>라\n</div>\n\n마"),
            &["b1 가\n나", "b2 a.png", "b3 다", "b4 라", "b5 마"],
        ),
        (
            format!("> 가{image}나</details>다\n\n- 라{image}마</summary>바\n- 사"),
            &[
                "b1/b0 가",
                "b1/b1 a.png",
                "b1/b2 나",
                "b1/b3 다",
                "b2/i0/b0 라",
                "b2/i0/b1 a.png",
                "b2/i0/b2 마바",
                "b2/i1/b0 사",
            ],
        ),
        // Without an image.
        (
            "<div>가</details>나</div>\n\n다".to_owned(),
            &["b1 <div>가", "b2 나</div>", "b3 다"],
        ),
    ];
    for (paragraphs, end) in FILLERS.into_iter().flat_map(|n| [(n, "\n"), (n, "\r\n")]) {
        let name = format!("{paragraphs}-{}.md", end.len());
        let path = dir.0.join(&name);
        let version = |front: &str, body: &str| {
            format!("{front}\n\n{body}\n\n{}", filler(paragraphs)).replace('\n', end)
        };
        let (mut rt, rx) = open(&dir, &name, &version("start", &whole));
        rt.set_viewport((900.0, 1400.0), 1.0);
        let id = rt.state.here().shown().unwrap().id;
        for (n, (body, want)) in broken.iter().enumerate() {
            for (what, body, want) in [("broken", body, *want), ("whole", &whole, &shown_whole[..])]
            {
                let front = format!("{what} {n}");
                let text = version(&front, body);
                std::fs::write(&path, &text).unwrap();
                until(&mut rt, &rx, |s| {
                    s.shown_text(id).unwrap().top_line() == front
                });
                settle(&mut rt, &rx);
                let found: Vec<_> = contents(&rt)
                    .into_iter()
                    .map(|t| t.replace("\r\n", "\n"))
                    .collect();
                assert_eq!(found[0], format!("b0 {front}"), "{name}");
                assert_eq!(found[1..], *want, "{name}: {body}");
                // The whole section is the same each time.
                let checked = if what == "whole" && n > 0 { "" } else { body };
                for c in checked.chars().filter(|c| ('가'..='힣').contains(c)) {
                    copies_its_line(&mut rt, &path, &text, c);
                }
            }
        }
    }
}

/// All text elements in the document.
fn shown_at(rt: &Runtime<App>) -> Vec<ElementInfo> {
    let is_text = |e: &ElementInfo| e.path.contains("-rendered/") && e.text.is_some();
    rt.elements().into_iter().filter(is_text).collect()
}
