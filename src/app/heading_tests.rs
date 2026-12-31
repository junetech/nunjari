//! Test links to headings in the same Markdown document.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use rune::Runtime;

use super::tests::{begin, loaded, names, press, prose, until};
use super::*;
use crate::decode::tests::files;
use crate::markdown::Rendered;
use crate::render::tests::TempDir;

/// Each heading, and the link to it.
const HEADINGS: [(&str, &str); 5] = [
    (
        "예제 1. API를 어떻게 쓰는가?",
        "#예제-1-api를-어떻게-쓰는가",
    ),
    ("예제 2. A-1 & b_2, (보기)", "#예제-2-a-1--b_2-보기"),
    (
        "예제 3. 100% 활용",
        "#%EC%98%88%EC%A0%9C-3-100-%ED%99%9C%EC%9A%A9",
    ),
    (
        "예제 4. 한 번에 할까, 나눠서 할까?",
        "#예제-4-한-번에-할까-나눠서-할까",
    ),
    ("끝", "#끝"),
];
/// Blocks in [`document`] besides the filler.
const OTHER_BLOCKS: usize = 3 + 2 * HEADINGS.len();

/// A table of contents, and sections that each start with a heading and a link to the top.
/// The last section is shorter than the view.
fn document(filler: usize) -> String {
    let rows = HEADINGS.iter().enumerate();
    let rows: String = rows
        .map(|(i, (_, link))| format!("| [표 {i}]({link}) | 내용 |\n"))
        .collect();
    let links = HEADINGS.iter().enumerate();
    let links: String = links
        .map(|(i, (_, link))| format!("[본문 {i}]({link}) "))
        .collect();
    let mut text = format!("# 목차\n\n| 범위 | 내용 |\n| --- | --- |\n{rows}\n{links}\n\n");
    for (i, (heading, _)) in HEADINGS.iter().enumerate() {
        // The filler is in front of every heading.
        for _ in 0..filler / HEADINGS.len() + usize::from(i < filler % HEADINGS.len()) {
            text += &format!("{}\n\n", prose(300));
        }
        text += &format!("## {heading}\n\n[위로 {i}](#목차)\n\n");
    }
    text
}

pub(super) fn open(dir: &TempDir, name: &str, text: &str) -> (Runtime<App>, Receiver<()>) {
    let path = dir.0.join(name);
    std::fs::write(&path, text).unwrap();
    let store = dir.0.join(name).with_extension("json");
    let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
    until(&mut rt, &rx, loaded);
    (rt, rx)
}

pub(super) fn rest(rt: &mut Runtime<App>) {
    for _ in 0..20 {
        rt.frame(0.1);
    }
}

/// The key of the rendered document in this pane.
fn key(rt: &Runtime<App>, half: usize) -> String {
    let pane = format!("/half{half}/");
    let mut keys = rt.elements().into_iter().filter(|e| e.path.contains(&pane));
    let key = keys.find_map(|e| e.key.filter(|k| k.ends_with("-rendered")));
    key.expect("a rendered document")
}

fn offset(rt: &Runtime<App>, half: usize) -> f64 {
    rt.scroll_offset_f64(&key(rt, half)).unwrap().1
}

/// Bounds of the document viewport in this pane.
fn area(rt: &Runtime<App>, half: usize) -> [f32; 4] {
    let key = key(rt, half);
    let mut elements = rt.elements().into_iter();
    let area = elements.find(|e| e.key.as_deref() == Some(&key));
    area.expect("a document").rect
}

/// The distance from the top of the document area to the heading, if all of it is visible.
fn heading(rt: &Runtime<App>, half: usize, name: &str) -> Option<f32> {
    let key = key(rt, half);
    let elements = rt.elements();
    let [_, top, _, height] = area(rt, half);
    let is_it = |e: &&rune::ElementInfo| {
        e.role == "heading" && e.path.contains(&key) && e.text.as_deref() == Some(name)
    };
    let found = elements.iter().find(is_it)?.rect;
    let y = found[1] - top;
    // Positions far down in a document are rounded.
    (y > -1.0 && y + found[3] < height + 1.0).then_some(y)
}

pub(super) fn document_in(rt: &mut Runtime<App>, id: u64) -> &mut Rendered {
    rt.state.text_in(id).unwrap().rendered().unwrap()
}

/// Put a numbered paragraph below each of the six heading levels.
fn levels(more: &str) -> String {
    let levels = (1..=6).map(|n| {
        let marks = "#".repeat(n);
        format!("{marks} 제목 Heading {n}{more}\n\n본문 Text 가나다 {n}\n\n")
    });
    levels.collect()
}

/// Return the headings and paragraphs Rune laid out, from top to bottom.
fn lines(rt: &Runtime<App>, half: usize) -> Vec<rune::ElementInfo> {
    let key = format!("{}/", key(rt, half));
    let elements = rt.elements().into_iter().filter(|e| e.path.contains(&key));
    let mut found: Vec<_> = elements
        .filter(|e| ["heading", "text"].contains(&e.role) && e.text.is_some())
        .collect();
    found.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    found
}

/// Click the link in the first pane, and check that the heading reaches the top and stays there.
#[track_caller]
fn follow(rt: &mut Runtime<App>, link: &str, name: &str) {
    follow_in(rt, 0, link, name);
}

#[track_caller]
fn follow_in(rt: &mut Runtime<App>, half: usize, link: &str, name: &str) {
    let key = key(rt, half);
    rt.click_by_role_in(&key, "link", link);
    rt.frame(0.1);
    let first = heading(rt, half, name);
    assert!(first.is_some_and(|y| y < 60.0), "{link}: {first:?}");
    rest(rt);
    assert_eq!(heading(rt, half, name), first, "{link}: later");
}

/// Check the rendered body and heading sizes in logical pixels at each zoom level.
#[test]
fn headings_follow_the_size_of_the_text() {
    let dir = TempDir::new("heading sizes");
    // Rune uses a list for more than 32 blocks.
    for paragraphs in [0, 60] {
        let text = levels("") + &format!("{}\n\n", prose(300)).repeat(paragraphs);
        let (mut rt, _rx) = open(&dir, &format!("{paragraphs}.md"), &text);
        let check = |rt: &Runtime<App>, body: f32, sizes: [f32; 6]| {
            let all = lines(rt, 0);
            for (n, size) in (1..).zip(sizes) {
                for (text, size, line, weight) in [
                    (format!("제목 Heading {n}"), size, size * 1.25, 600.0),
                    // Body text keeps Rune's default line height of 1.6 times the font size.
                    (format!("본문 Text 가나다 {n}"), body, body * 1.6, 400.0),
                ] {
                    let found = all.iter().find(|e| e.text.as_deref() == Some(&text));
                    let found = found.unwrap_or_else(|| panic!("{text} at {body}"));
                    let style = found.text_style.as_ref().unwrap();
                    let is_close = |a: f32, b: f32| (a - b).abs() < 0.01;
                    let is_right = is_close(style.size, size)
                        && is_close(style.line_height, line)
                        && style.weight == weight
                        && is_close(found.rect[3], line);
                    assert!(is_right, "{text} at {body}: {style:?} {:?}", found.rect);
                }
            }
        };
        let normal = [28.0, 21.0, 17.5, 14.0, 12.25, 11.9];
        check(&rt, 14.0, normal);
        for (key, body, sizes) in [
            ('=', 16.0, [32.0, 24.0, 20.0, 16.0, 14.0, 13.6]),
            ('0', 14.0, normal),
            ('-', 12.0, [24.0, 18.0, 15.0, 12.0, 10.5, 10.2]),
            ('0', 14.0, normal),
        ] {
            press(&mut rt, Key::Command(key));
            rest(&mut rt);
            check(&rt, body, sizes);
        }
    }
}

/// Long headings continue on the next line and stay clear of the text below.
#[test]
fn long_headings_wrap_in_a_narrow_pane() {
    let dir = TempDir::new("long headings");
    let plain = "이 길어서 wraps to the next line 다음 줄로 넘어가고 한 번 더 넘어갑니다";
    let code = "이 길어서 `inline_code(값)` 뒤에서 wraps to the next line 다음 줄로 넘어갑니다";
    // Inline code can add a fraction of a pixel to the line height.
    for (name, more, most) in [("plain", plain, 0.02), ("code", code, 1.0)] {
        for paragraphs in [0, 60] {
            let name = format!("{name}-{paragraphs}.md");
            let text = levels(more) + &format!("{}\n\n", prose(300)).repeat(paragraphs);
            let (mut rt, rx) = open(&dir, &name, &text);
            rt.update(|s, tx| s.split(tx));
            until(&mut rt, &rx, loaded);
            let mut places = Vec::new();
            for key in ['0', '=', '=', '0', '-', '0'] {
                press(&mut rt, Key::Command(key));
                rest(&mut rt);
                let area = area(&rt, 1);
                let all = lines(&rt, 1);
                for pair in all.windows(2) {
                    let end = pair[0].rect[1] + pair[0].rect[3];
                    assert!(end <= pair[1].rect[1] + 0.01, "{name}, {key}: {pair:?}");
                }
                let headings: Vec<_> = all.iter().filter(|e| e.role == "heading").collect();
                assert!(headings.len() >= 3, "{name}, {key}: {}", headings.len());
                for e in headings {
                    let line = e.text_style.as_ref().unwrap().line_height;
                    let count = (e.rect[3] / line + 0.01).floor();
                    let extra = e.rect[3] - count * line;
                    let is_right = count > 1.0 && (-0.02..most).contains(&extra);
                    assert!(is_right, "{name}, {key}: {count} lines and {extra}: {e:?}");
                    let [w, h] = e.text_size.unwrap();
                    let is_whole = w <= e.rect[2] + 0.5 && h <= e.rect[3] + 0.5 && !e.text_cut;
                    let is_inside =
                        e.rect[0] >= area[0] && e.rect[0] + e.rect[2] <= area[0] + area[2];
                    assert!(is_whole && is_inside, "{name}, {key}: {e:?}");
                }
                // Zooming can shift the scroll offset by a few pixels in long documents.
                let top = all[0].rect[1];
                let place = |e: &rune::ElementInfo| {
                    let [x, y, w, h] = e.rect;
                    [x, y - top, w, h]
                };
                places.push(all.iter().map(place).collect::<Vec<_>>());
            }
            // Resetting zoom restores each element's position relative to the first heading.
            assert_eq!([&places[0]; 2], [&places[3], &places[5]], "{name}");
            assert!(places[0] != places[1] && places[0] != places[4], "{name}");
        }
    }
}

#[test]
fn links_go_to_headings_and_back() {
    let dir = TempDir::new("heading links");
    // Rune uses a list for more than 32 blocks.
    for blocks in [32, 33, 300] {
        let text = document(blocks - OTHER_BLOCKS);
        let name = format!("{blocks}.md");
        let (mut rt, _rx) = open(&dir, &name, &text);
        let last = HEADINGS.len() - 1;
        for (i, (heading_text, _)) in HEADINGS.iter().enumerate() {
            for from in ["표", "본문"] {
                assert_eq!(heading(&rt, 0, heading_text), None, "off screen");
                let link = format!("{from} {i}");
                if i < last {
                    follow(&mut rt, &link, heading_text);
                } else {
                    // The end of the document is too close to put the heading at the top.
                    rt.click_by_role("link", &link);
                    rest(&mut rt);
                    let y = heading(&rt, 0, heading_text);
                    assert!(y.is_some_and(|y| y > 300.0), "{blocks}, {link}: {y:?}");
                }
                follow(&mut rt, &format!("위로 {i}"), "목차");
                // Only the margin above the first heading can be out of view.
                assert!(offset(&rt, 0) < 30.0, "{blocks}, {link}");
            }
        }
        assert_eq!(names(&rt.state), [name.as_str()]);
        assert!(rt.state.notice.is_none());
    }
}

#[test]
fn links_go_to_headings_in_lists_and_quotes() {
    let dir = TempDir::new("nested headings");
    let nested = "- 하나\n\n  ## 첫째\n\n  글\n\n- 둘\n\n  ## 둘째\n\n  글\n\n> 셋\n>\n> - 넷\n>\n>   ## 셋째\n\n";
    for paragraphs in [8, 60] {
        let filler = format!("{}\n\n", prose(300)).repeat(paragraphs);
        let text =
            format!("# 목차\n\n[하나](#첫째) [둘](#둘째) [셋](#셋째)\n\n{filler}{nested}{filler}");
        let (mut rt, _rx) = open(&dir, &format!("{paragraphs}.md"), &text);
        for (link, name) in [("하나", "첫째"), ("둘", "둘째"), ("셋", "셋째")] {
            follow(&mut rt, link, name);
            let top = key(&rt, 0);
            rt.update(|_, tx| tx.scroll_to_y(top, 0.0));
            rest(&mut rt);
        }
    }
}

#[test]
fn links_go_to_headings_between_tables() {
    let dir = TempDir::new("headings and tables");
    let table = format!("| 가 | 나 |\n| --- | --- |\n{}", "| 값 | 글 |\n".repeat(30));
    let mut text = "[앞](#절-1) [중간](#절-20) [끝](#절-39) [없음](#절-40)\n\n".to_owned();
    for i in 0..40 {
        text += &format!("## 절 {i}\n\n{table}\n");
    }
    let (mut rt, _rx) = open(&dir, "a.md", &text);
    for (link, name) in [("앞", "절 1"), ("중간", "절 20"), ("끝", "절 39")] {
        follow(&mut rt, link, name);
        let top = key(&rt, 0);
        rt.update(|_, tx| tx.scroll_to_y(top, 0.0));
        rest(&mut rt);
    }
    rt.click_by_role("link", "없음");
    rest(&mut rt);
    assert_eq!(offset(&rt, 0), 0.0);
}

#[test]
fn a_link_without_a_heading_changes_nothing() {
    let dir = TempDir::new("no heading");
    let links = "[빈](#) [없음](#없는-제목) [코드](#코드) [주소]() [파일](#other.md)";
    let filler = format!("{}\n\n", prose(300)).repeat(40);
    let text = format!("{filler}{links}\n\n```\n# 코드\n```\n\n{filler}# 제목\n");
    std::fs::write(dir.0.join("other.md"), "다른 문서").unwrap();
    let (mut rt, _rx) = open(&dir, "a.md", &text);
    let middle = offset_of(&mut rt, "빈");
    for link in ["빈", "없음", "코드", "주소", "파일"] {
        rt.click_by_role("link", link);
        rest(&mut rt);
        assert_eq!(offset(&rt, 0), middle, "{link}");
        assert_eq!(names(&rt.state), ["a.md"], "{link}");
        assert!(rt.state.notice.is_none(), "{link}");
    }
}

/// Scroll down until the link is visible, and return the scroll offset.
fn offset_of(rt: &mut Runtime<App>, link: &str) -> f64 {
    let is_shown = |rt: &Runtime<App>| {
        let found = rt.find_by_role("link", link);
        found.is_ok_and(|e| (150.0..500.0).contains(&e.rect[1]))
    };
    for _ in 0..2000 {
        if is_shown(rt) {
            rest(rt);
            return offset(rt, 0);
        }
        rt.wheel(400.0, 300.0, -100.0);
        rt.frame(0.1);
    }
    panic!("no link {link}");
}

#[test]
fn a_link_leaves_the_other_pane_in_place() {
    let dir = TempDir::new("heading panes");
    for blocks in [32, 300] {
        let text = document(blocks - OTHER_BLOCKS);
        let (mut rt, rx) = open(&dir, &format!("{blocks}.md"), &text);
        rt.update(|s, tx| s.split(tx));
        until(&mut rt, &rx, loaded);
        rest(&mut rt);
        follow_in(&mut rt, 1, "표 0", HEADINGS[0].0);
        assert_eq!((offset(&rt, 0), rt.state.half), (0.0, 1));
        let right = offset(&rt, 1);
        assert!(right > 0.0);
        follow_in(&mut rt, 0, "본문 3", HEADINGS[3].0);
        assert_eq!((offset(&rt, 1), rt.state.half), (right, 0));
        let tabs = rt.state.halves.iter().map(|h| h.tabs.len());
        assert_eq!(tabs.collect::<Vec<_>>(), [1, 1]);
    }
}

#[test]
fn links_follow_headings_that_an_edit_changes() {
    let dir = TempDir::new("edited headings");
    for blocks in [32, 300] {
        let text = document(blocks - OTHER_BLOCKS);
        let name = format!("{blocks}.md");
        let (mut rt, rx) = open(&dir, &name, &text);
        follow(&mut rt, "표 3", HEADINGS[3].0);
        follow(&mut rt, "위로 3", "목차");
        // Rename a heading, and add another one with the same text as the last heading above it.
        let new = format!("## 새 제목\n\n{}\n\n## 끝\n\n글\n\n", prose(900));
        let text = text.replace("## 예제 3. 100% 활용\n", &format!("{new}## 바뀐 제목\n"));
        let links = "처음\n\n[새](#새-제목) [앞](#끝) [뒤](#끝-1) [이름](#바뀐-제목) [전](#예제-3-100-활용)\n\n";
        std::fs::write(dir.0.join(&name), format!("{links}{text}")).unwrap();
        let id = rt.state.here().shown().unwrap().id;
        until(&mut rt, &rx, |s| {
            s.shown_text(id).unwrap().top_line() == "처음"
        });
        let top = |rt: &mut Runtime<App>| {
            let key = key(rt, 0);
            rt.update(|_, tx| tx.scroll_to_y(key, 0.0));
            rest(rt);
        };
        top(&mut rt);
        for (link, name) in [
            ("새", "새 제목"),
            ("이름", "바뀐 제목"),
            ("표 3", HEADINGS[3].0),
        ] {
            follow(&mut rt, link, name);
            top(&mut rt);
        }
        rt.click_by_role("link", "전");
        rest(&mut rt);
        assert_eq!(offset(&rt, 0), 0.0, "the old name leads nowhere");
        // The link that led to the last heading now leads to the first one with this text.
        rt.click_by_role("link", "앞");
        rest(&mut rt);
        let first = offset(&rt, 0);
        top(&mut rt);
        rt.click_by_role("link", "뒤");
        rest(&mut rt);
        assert!(offset(&rt, 0) > first + 1000.0);
        assert!(heading(&rt, 0, "끝").is_some());
    }
}

/// A tab remembers its place and returns to it when it is shown again.
#[test]
fn a_restored_place_does_not_undo_a_link() {
    let dir = TempDir::new("restored heading");
    for blocks in [32, 300] {
        let text = document(blocks - OTHER_BLOCKS);
        let name = format!("{blocks}.md");
        let other = dir.0.join("other.md");
        std::fs::write(&other, "다른 문서").unwrap();
        let (mut rt, rx) = open(&dir, &name, &text);
        rt.wheel(400.0, 300.0, -600.0);
        rest(&mut rt);
        let id = rt.state.here().shown().unwrap().id;
        rt.update(|s, tx| s.open_file(Location::Local(other.clone()), tx));
        until(&mut rt, &rx, loaded);
        // Follow the link before the next frame restores the place.
        rt.update(|s, tx| {
            s.activate(0, 0, tx);
            s.follow(id, HEADINGS[1].1, tx);
        });
        rest(&mut rt);
        let place = heading(&rt, 0, HEADINGS[1].0);
        assert!(place.is_some_and(|y| y < 60.0), "{blocks}: {place:?}");

        // The tab keeps the new place.
        rt.update(|s, tx| s.activate(0, 1, tx));
        rest(&mut rt);
        rt.update(|s, tx| s.activate(0, 0, tx));
        rest(&mut rt);
        let after = heading(&rt, 0, HEADINGS[1].0);
        assert!((after.unwrap() - place.unwrap()).abs() < 1.0);
        follow(&mut rt, "위로 1", "목차");
    }
}

#[test]
fn a_heading_stays_in_place_while_images_above_load() {
    const HEIGHT: f64 = 300.0;
    let dir = TempDir::new("heading images");
    let image = files::png(20, HEIGHT as u32);
    for i in 0..3 {
        std::fs::write(dir.0.join(format!("{i}.png")), &image).unwrap();
    }
    let images = (0..3).map(|i| format!("글 {i}\n\n![그림]({i}.png)\n\n"));
    let start = format!("[제목](#제목)\n\n{}## 제목\n\n", images.collect::<String>());
    // Open one document at a time. All tests share Rune's four image workers, and up to three of
    // them wait here.
    for paragraphs in [5, 60] {
        let text = start.clone() + &format!("{}\n\n", prose(300)).repeat(paragraphs);
        let path = dir.0.join(format!("{paragraphs}.md"));
        std::fs::write(&path, text).unwrap();
        let store = path.with_extension("json");
        let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
        let id = rt.state.here().shown().unwrap().id;
        let images = |rt: &mut Runtime<App>| document_in(rt, id).loaded().1;
        // The text has not arrived, so the document has not requested any image.
        let hold = document_in(&mut rt, id).hold_images();
        until(&mut rt, &rx, loaded);
        assert_eq!(images(&mut rt), [None; 3], "{paragraphs}: requested");

        follow(&mut rt, "제목", "제목");
        let first = heading(&rt, 0, "제목").unwrap();
        let above = offset(&rt, 0);
        assert_eq!(images(&mut rt), [None; 3], "{paragraphs}: still loading");

        drop(hold);
        while images(&mut rt).contains(&None) {
            rx.recv_timeout(Duration::from_secs(20)).expect("a wake-up");
            rt.update(|s, tx| {
                poll(s, 0.0, tx);
            });
            rt.frame(0.1);
        }
        assert_eq!(images(&mut rt), [Some(true); 3], "{paragraphs}: loaded");
        // An image can be ready before its wake-up arrives.
        rt.update(|_, _| {});
        rest(&mut rt);
        let last = heading(&rt, 0, "제목");
        let is_same = last.is_some_and(|y| (y - first).abs() < 1.0);
        assert!(is_same, "{paragraphs}: {first} -> {last:?}");
        let heights = |rt: &Runtime<App>| {
            rt.elements()
                .into_iter()
                .filter(|e| e.role == "image" && e.label.as_deref() == Some("그림"))
                .map(|e| e.rect[3])
                .collect::<Vec<_>>()
        };
        let mounted = heights(&rt);
        assert!(!mounted.is_empty());
        assert!(mounted.iter().all(|&h| h == HEIGHT as f32), "{mounted:?}");

        // In a long document, a lower image can push the first one out of the virtual list's
        // mounted rows before it loads. Visit the top so Rune measures all three images.
        let top = key(&rt, 0);
        rt.update(|_, tx| tx.scroll_to_y(top, 0.0));
        rest(&mut rt);
        assert_eq!(heights(&rt), [HEIGHT as f32; 3], "{paragraphs}");
        follow(&mut rt, "제목", "제목");
        let again = heading(&rt, 0, "제목").unwrap();
        assert!(
            (again - first).abs() < 1.0,
            "{paragraphs}: {first} -> {again}"
        );
        // Each image takes the place of a line of text, which is less than 30 points high.
        let grown = offset(&rt, 0) - above;
        assert!(grown > 3.0 * (HEIGHT - 30.0), "{paragraphs}: {grown}");
    }
}

#[test]
fn a_heading_stays_in_place_while_the_text_above_grows() {
    let dir = TempDir::new("growing heading");
    for blocks in [32, 300] {
        let text = format!("처음\n\n{}", document(blocks - OTHER_BLOCKS - 1));
        let name = format!("{blocks}.md");
        let (mut rt, rx) = open(&dir, &name, &text);
        follow(&mut rt, "표 1", HEADINGS[1].0);
        let place = heading(&rt, 0, HEADINGS[1].0).unwrap();
        let more = format!("바뀐 처음 {}", prose(900));
        std::fs::write(dir.0.join(&name), text.replacen("처음", &more, 1)).unwrap();
        let id = rt.state.here().shown().unwrap().id;
        until(&mut rt, &rx, |s| {
            s.shown_text(id).unwrap().top_line().starts_with("바뀐")
        });
        rest(&mut rt);
        let after = heading(&rt, 0, HEADINGS[1].0);
        let is_same = after.is_some_and(|y| (y - place).abs() < 1.0);
        assert!(is_same, "{blocks}: {place} -> {after:?}");
    }
}

#[test]
#[ignore = "needs a server"]
fn server_headings_need_no_connection() {
    let server = crate::server_tests::Server::new();
    let text = document(300 - OTHER_BLOCKS);
    let dir = TempDir::new("server headings");
    // The text is too long for the command line of `write`.
    let script = "cat > \"$1\"";
    let path = format!("{}/a.md", server.folder);
    std::fs::write(dir.0.join("a.md"), &text).unwrap();
    let file = std::fs::File::open(dir.0.join("a.md")).unwrap();
    let mut command = crate::ssh::command(&server.host, script, &[&path]);
    assert!(command.stdin(file).status().unwrap().success());
    let paths = vec![server.at("a.md")];
    let (mut rt, rx) = begin(&dir.0.join("session.json"), paths);
    until(&mut rt, &rx, loaded);
    let started = || {
        let started = crate::ssh::STARTED.lock().unwrap();
        started
            .iter()
            .filter(|c| c.contains(&server.folder))
            .count()
    };
    // The watch connection can start after the text arrives.
    while rx.recv_timeout(Duration::from_secs(3)).is_ok() {
        rt.update(|s, tx| {
            poll(s, 0.0, tx);
        });
    }
    let before = started();
    for (i, (name, _)) in HEADINGS.iter().enumerate().take(4) {
        follow(&mut rt, &format!("표 {i}"), name);
        follow(&mut rt, &format!("위로 {i}"), "목차");
    }
    assert_eq!(started(), before);
    assert_eq!(rt.state.halves[0].tabs.len(), 1);
}
