//! References to a part of a document: the path of the file, the place in it, and a short excerpt.
//! With this text, a program such as an AI agent can find the same part in the file.
//!
//! The words in a reference are English in every language of the window.

use std::{ops::Range, sync::LazyLock};

use rune::{El, PopupItem, PopupMenu, Shortcut, Tx};

use crate::app::App;
use crate::document::Text;
use crate::language;
use crate::source::Location;
use crate::words::Area;

/// The menu item that copies a reference, and the one that copies the text, as Rune names it.
pub const REFERENCE: &str = "reference";
pub const COPY: &str = "copy";

/// Selected text up to this many characters is shown whole. Longer text has only its first and its
/// last part, each up to `PART` characters.
const WHOLE: usize = 80;
const PART: usize = 40;
/// The size of a page in the unit of the coordinates: they have four decimal places.
const PAGE: u32 = 10_000;
/// With more ranges or files than this, only the first two and the last are listed.
const LISTED: usize = 3;

pub static SHORTCUT: LazyLock<Shortcut> =
    LazyLock::new(|| "ctrl+shift+c".parse().expect("valid reference shortcut"));

/// A right-click can also refer to a PDF page without a selection. Only the
/// menu knows which page the pointer was over.
pub fn item(for_selection: bool) -> PopupItem {
    let item = PopupItem::new(REFERENCE, language::copy_reference());
    if for_selection {
        item.key_equivalent(SHORTCUT.clone())
    } else {
        item
    }
}

/// Adds the item to the menu that Rune opens on the text of `document`, below "Copy".
pub fn with_menu(document: El) -> El {
    document.selection_menu(
        |s: &App, at, menu: PopupMenu| menu.item(item(true).enabled(s.has_reference(at))),
        |s: &mut App, chosen, at, tx: &mut Tx| {
            if chosen == REFERENCE {
                s.copy_reference(at, tx);
            }
        },
    )
}

/// The path of `file` from the deepest of `roots` that contains it, or else from `folder`. Without
/// either, the path is absolute.
pub fn path<'a>(
    file: &Location,
    roots: impl Iterator<Item = &'a Location>,
    folder: Option<&Location>,
) -> Result<String, String> {
    // The deepest folder leaves the shortest path.
    let inside = roots.filter_map(|r| below(file, r)).min_by_key(String::len);
    let path = inside.or_else(|| below(file, folder?));
    path.or_else(|| written(file))
        .filter(|p| !p.chars().any(char::is_control))
        .ok_or_else(|| language::path_not_written().to_owned())
}

/// The absolute path with `/` between its parts. `None` if it is not valid Unicode.
fn written(at: &Location) -> Option<String> {
    match at {
        Location::Local(path) => path.to_str().map(|p| p.replace('\\', "/")),
        Location::Remote { path, .. } => Some(path.clone()),
    }
}

/// The path of `file` from `folder`, if the folder contains it.
fn below(file: &Location, folder: &Location) -> Option<String> {
    let rest = match (file, folder) {
        (Location::Local(file), Location::Local(folder)) => {
            let mut parts = file.components();
            for part in folder.components() {
                // Without regard to ASCII case, as `Location::same`.
                let same =
                    |p: &std::path::Component| p.as_os_str().eq_ignore_ascii_case(part.as_os_str());
                parts.next().filter(same)?;
            }
            parts.as_path().to_str()?.replace('\\', "/")
        }
        (Location::Remote { host, path }, Location::Remote { host: on, path: at })
            if host == on =>
        {
            let rest = path.strip_prefix(at.trim_end_matches('/'))?;
            rest.strip_prefix('/')?.to_owned()
        }
        _ => return None,
    };
    (!rest.is_empty()).then_some(rest)
}

/// The place and the excerpt, as they follow the path. `label` names the excerpt.
pub fn with_excerpt(place: String, label: &str, selected: &str) -> String {
    match excerpt(selected) {
        Some(excerpt) => format!("{place}\n{label}: {excerpt}"),
        None => place,
    }
}

/// The selected text in quotes, with one space for each run of white space. `None` if there is
/// nothing else.
fn excerpt(selected: &str) -> Option<String> {
    // The selection can be the whole file, so only its ends are read.
    let mut start = Vec::new();
    for word in selected.split_whitespace() {
        start.extend((!start.is_empty()).then_some(' '));
        start.extend(word.chars().take(WHOLE + 1));
        if start.len() > WHOLE {
            break;
        }
    }
    if start.len() <= WHOLE {
        let all: String = start.into_iter().collect();
        return (!all.is_empty()).then(|| format!("\"{all}\""));
    }
    // From the last character to the first.
    let mut end = Vec::new();
    for word in selected.split_whitespace().rev() {
        end.extend((!end.is_empty()).then_some(' '));
        end.extend(word.chars().rev().take(PART + 1));
        if end.len() > PART {
            break;
        }
    }
    let start: String = part(&start).iter().collect();
    let end: String = part(&end).iter().rev().collect();
    Some(format!("\"{start}\" … \"{end}\""))
}

/// Up to `PART` characters, without a part of a word if there is a space to cut at.
fn part(text: &[char]) -> &[char] {
    let space = text[..=PART].iter().rposition(|&c| c == ' ');
    &text[..space.unwrap_or(PART)]
}

/// `3`, or `3-5` for more than one line.
pub fn span(first: usize, last: usize) -> String {
    if first == last {
        first.to_string()
    } else {
        format!("{first}-{last}")
    }
}

/// The part of `text` between white space at both ends.
pub fn trimmed(text: &str) -> Range<usize> {
    let start = text.len() - text.trim_start().len();
    start..start + text.trim().len()
}

/// The line numbers of `range` as they follow the path. Empty if other programs can number the
/// lines of this file in another way.
pub fn lines(text: &Text, range: Range<usize>) -> String {
    if text.has_lone_cr {
        return String::new();
    }
    let part = trimmed(&text.body[range.clone()]);
    if part.is_empty() {
        let (first, last) = (text.line_at(range.start), text.line_at(range.end));
        // The selection ends before the first character of the last line.
        let before = last > first && range.end == text.range(last).start;
        return format!(":{}", span(first + 1, last + 1 - usize::from(before)));
    }
    let (start, end) = (range.start + part.start, range.start + part.end);
    let (first, last) = (text.line_at(start), text.line_at(end - 1));
    let place = format!(":{}", span(first + 1, last + 1));
    let line = text.range(first);
    if first == last && is_repeated(text.line(first), start - line.start..end - line.start) {
        let column = text.body[line.start..start].chars().count() + 1;
        return format!("{place}:{column}");
    }
    place
}

/// Whether the text at `part` of `line` is also at another place in it.
fn is_repeated(line: &str, part: Range<usize>) -> bool {
    let text = &line[part.clone()];
    let size = |c: Option<char>| c.map_or(0, char::len_utf8);
    // Another place can overlap this one.
    let after = part.start + size(text.chars().next());
    let before = part.end - size(text.chars().next_back());
    line[after..].contains(text) || line[..before].contains(text)
}

/// Line numbers in rising order as ranges, such as `5-12,37-40`.
pub fn ranges(lines: &[u32]) -> String {
    let next = |a: &u32, b: &u32| *b == a + 1;
    let ranges = lines.chunk_by(next);
    let ranges = ranges.map(|r| span(r[0] as usize, r[r.len() - 1] as usize));
    shortened(ranges.collect(), |_| "…".to_owned()).join(",")
}

/// The first two and the last of many entries. `rest` says how many are left out.
pub fn shortened(mut entries: Vec<String>, rest: impl Fn(usize) -> String) -> Vec<String> {
    let out = entries.len().saturating_sub(LISTED);
    if out > 0 {
        entries.splice(2..2 + out, [rest(out)]);
    }
    entries
}

/// Pages, counted from 0, with a part of each, as they follow the path.
pub fn on_pages(places: &[(usize, Option<Area>)]) -> String {
    let place = |&(page, area): &(usize, Option<Area>)| {
        let page = page + 1;
        let Some(area) = area.map(outward) else {
            return format!("page {page}");
        };
        let decimal = |v: u32| format!("{}.{:04}", v / PAGE, v % PAGE);
        let sides = area.map(decimal).join(",");
        format!("page {page}, {}, bbox=({sides})", zone(area))
    };
    let places: Vec<String> = places.iter().map(place).collect();
    format!(", {}", places.join(" to "))
}

/// Rounded so that everything in the area stays in it.
fn outward([left, top, right, bottom]: Area) -> [u32; 4] {
    let scaled = |v: f32| f64::from(v.clamp(0.0, 1.0)) * f64::from(PAGE);
    let (down, up) = (|v| scaled(v).floor() as u32, |v| scaled(v).ceil() as u32);
    [down(left), down(top), up(right), up(bottom)]
}

/// The third of the page where the middle of the area is, from top to bottom and from left to
/// right. An area of more than two thirds of the page has no name in that direction.
fn zone([left, top, right, bottom]: [u32; 4]) -> String {
    let name = |low: u32, high: u32, names: [&'static str; 3]| {
        // Three times the double of the middle.
        let middle = 3 * (low + high);
        match () {
            _ if 3 * (high - low) > 2 * PAGE => None,
            _ if middle < 2 * PAGE => Some(names[0]),
            _ if middle > 4 * PAGE => Some(names[2]),
            _ => Some(names[1]),
        }
    };
    let down = name(top, bottom, ["upper", "middle", "lower"]);
    let across = name(left, right, ["left", "center", "right"]);
    let names: Vec<&str> = [down, across].into_iter().flatten().collect();
    if names.is_empty() {
        return "full page".to_owned();
    }
    names.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str) -> Location {
        Location::parse(path.as_ref(), None)
    }

    #[test]
    fn a_path_starts_at_the_deepest_known_folder() {
        let find = |file: &str, roots: &[&str], folder: Option<&str>| {
            let roots: Vec<Location> = roots.iter().map(|r| at(r)).collect();
            let folder = folder.map(at);
            path(&at(file), roots.iter(), folder.as_ref()).unwrap()
        };
        let file = r"C:\Users\나\논문 모음\절\서론 (1).tex";
        for (roots, folder, expected) in [
            (vec![], None, "C:/Users/나/논문 모음/절/서론 (1).tex"),
            (vec![], Some(r"C:\Users\나\논문 모음\절"), "서론 (1).tex"),
            // The root of the repository comes before the folder, even if it is above it.
            (
                vec![r"C:\Users\나\논문 모음"],
                Some(r"C:\Users\나\논문 모음\절"),
                "절/서론 (1).tex",
            ),
            (
                vec![r"C:\Users\나", r"c:\users\나\논문 모음\절", r"C:\Users"],
                None,
                "서론 (1).tex",
            ),
            // Folders that do not contain the file.
            (
                vec![
                    r"C:\Users\나\논문",
                    r"D:\Users\나\논문 모음",
                    "server:/Users",
                ],
                Some(r"C:\Users\나\논문 모음\절\서론"),
                "C:/Users/나/논문 모음/절/서론 (1).tex",
            ),
        ] {
            assert_eq!(find(file, &roots, folder), expected, "{roots:?} {folder:?}");
        }
        let file = r"server:/home/me/논문/a\b c.tex";
        for (roots, folder, expected) in [
            (vec![], None, r"/home/me/논문/a\b c.tex"),
            (vec!["server:/home/me/논문/"], None, r"a\b c.tex"),
            (
                vec!["server:/home"],
                Some("server:/home/me"),
                r"me/논문/a\b c.tex",
            ),
            (vec!["other:/home/me"], None, r"/home/me/논문/a\b c.tex"),
            (vec!["server:/home/ME"], None, r"/home/me/논문/a\b c.tex"),
            (vec!["server:/home/m"], None, r"/home/me/논문/a\b c.tex"),
            (vec![], Some("server:/"), r"home/me/논문/a\b c.tex"),
        ] {
            assert_eq!(find(file, &roots, folder), expected, "{roots:?} {folder:?}");
        }
        let share = find(r"\\pc\share\절\a.md", &[], Some(r"C:\Users"));
        assert_eq!(share, "//pc/share/절/a.md");
        let share = find(r"\\pc\share\절\a.md", &[r"\\PC\share"], None);
        assert_eq!(share, "절/a.md");
    }

    #[test]
    fn a_path_with_control_characters_is_refused() {
        for name in ["a\nb.md", "a\tb.md", "a\u{7f}.md"] {
            let file = Location::remote("server", &format!("/home/{name}")).unwrap();
            let folder = at("server:/home");
            assert!(path(&file, [].iter(), Some(&folder)).is_err(), "{name:?}");
        }
        // The folder is not in the reference.
        let file = Location::remote("server", "/a\nb/c.md").unwrap();
        let folder = Location::remote("server", "/a\nb").unwrap();
        assert_eq!(path(&file, [].iter(), Some(&folder)).unwrap(), "c.md");
    }

    #[test]
    fn an_excerpt_has_the_ends_of_the_selected_text() {
        let long = "word ".repeat(16);
        let forty = "가".repeat(40);
        for (selected, expected) in [
            ("", None),
            (" \n\t\u{a0}\u{3000}\u{2028}", None),
            (
                "  a\r\n\t b\u{a0}\u{3000}c \n",
                Some("\"a b c\"".to_owned()),
            ),
            (r#"say "a\b""#, Some(r#""say "a\b"""#.to_owned())),
            // Not white space in Unicode.
            ("a\u{200b} b", Some("\"a\u{200b} b\"".to_owned())),
            // 79 characters, 80, and 81.
            (long.as_str(), Some(format!("\"{}\"", long.trim()))),
            (
                &format!("{}s", long.trim()),
                Some(format!("\"{}s\"", long.trim())),
            ),
            (
                &format!("{long}a"),
                Some(format!("\"{}\" … \"{}a\"", &long[..39], &long[45..])),
            ),
            // The 41st character is a space, so 40 fit.
            (
                &format!("{forty} {forty}"),
                Some(format!("\"{forty}\" … \"{forty}\"")),
            ),
            // No space to cut at.
            (
                &format!("a{}b", "😀".repeat(90)),
                Some(format!("\"a{0}\" … \"{0}b\"", "😀".repeat(39))),
            ),
            (
                &format!("짧은 {} 끝", "가".repeat(90)),
                Some("\"짧은\" … \"끝\"".to_owned()),
            ),
            (
                &format!("{long}{long}"),
                Some(format!("\"{0}\" … \"{0}\"", long[..39].trim())),
            ),
        ] {
            assert_eq!(excerpt(selected), expected, "{selected:?}");
        }
    }

    #[test]
    fn an_excerpt_never_leaves_the_selected_text() {
        // Every part of a text with words and gaps of many lengths.
        let mut text = String::new();
        for i in 0..40 {
            text += &"가a😀".repeat(i * 7 % 13);
            text += [" ", "\n\n", "\t ", "\r\n"][i % 4];
        }
        let places: Vec<usize> = text.char_indices().map(|c| c.0).step_by(3).collect();
        for (i, &from) in places.iter().enumerate() {
            for &to in &places[i..] {
                let selected = &text[from..to];
                let flat = selected.split_whitespace().collect::<Vec<_>>().join(" ");
                let count = flat.chars().count();
                let Some(excerpt) = excerpt(selected) else {
                    assert_eq!(count, 0);
                    continue;
                };
                let inner = &excerpt[1..excerpt.len() - 1];
                if count <= WHOLE {
                    assert_eq!(inner, flat);
                    continue;
                }
                let (start, end) = inner.split_once("\" … \"").unwrap();
                assert!(flat.starts_with(start) && flat.ends_with(end));
                for part in [start, end] {
                    assert!((1..=PART).contains(&part.chars().count()));
                    assert_eq!(part, part.trim());
                }
            }
        }
    }

    #[test]
    fn lines_are_those_of_the_first_and_the_last_character() {
        let body = "가나 가나\n\n\tx = aaa😀\n  \n끝 줄\n";
        let text = Text::new(body.to_owned());
        let find = |part: &str| {
            let start = body.find(part).unwrap();
            start..start + part.len()
        };
        let all = body.len();
        for (range, expected) in [
            (find("나 가"), ":1"),
            // White space at both ends is left out.
            (find("나\n\n\tx"), ":1-3"),
            (find("\n\n\tx"), ":3"),
            (find("aaa😀\n  \n"), ":3"),
            (find("aaa😀\n  \n끝"), ":3-5"),
            (0..all, ":1-5"),
            // Only white space.
            (find("\n\n\t"), ":1-3"),
            (find("\n\n"), ":1-2"),
            (find("  \n"), ":4"),
            (all - 1..all, ":5"),
            // Twice in the line, from the left and from the right.
            (0.."가나".len(), ":1:1"),
            ("가나 ".len().."가나 가나".len(), ":1:4"),
            ("가나 ".len().."가나 가나\n".len(), ":1:4"),
            ("가나".len().."가나 가나".len(), ":1:4"),
            (find("aa"), ":3:6"),
            (find("aa").start + 1..find("aa").end + 1, ":3:7"),
            (find("aaa"), ":3"),
            (find("😀"), ":3"),
        ] {
            assert_eq!(lines(&text, range.clone()), expected, "{:?}", &body[range]);
        }
    }

    #[test]
    fn a_file_with_a_lone_carriage_return_has_no_line_numbers() {
        let range = 0..1;
        for (body, expected) in [
            ("a\r\nb\r\n", ":1"),
            ("a\nb\n", ":1"),
            ("a\rb\n", ""),
            ("a\r\r\nb", ""),
            ("a\r\nb\r", ""),
        ] {
            let text = Text::new(body.to_owned());
            assert_eq!(lines(&text, range.clone()), expected, "{body:?}");
        }
    }

    #[test]
    fn many_ranges_and_files_are_shortened() {
        assert_eq!(ranges(&[7]), "7");
        assert_eq!(ranges(&[5, 6, 7, 37, 40, 41]), "5-7,37,40-41");
        assert_eq!(ranges(&[1, 3, 5, 7, 9, 10]), "1,3,…,9-10");
        let files = |n: usize| (0..n).map(|i| i.to_string()).collect::<Vec<_>>();
        let rest = |n: usize| format!("… {n}");
        assert_eq!(shortened(files(3), rest), ["0", "1", "2"]);
        assert_eq!(shortened(files(4), rest), ["0", "1", "… 1", "3"]);
        assert_eq!(shortened(files(9), rest), ["0", "1", "… 6", "8"]);
    }

    #[test]
    fn zones_follow_from_the_written_coordinates() {
        for (area, expected) in [
            ([0, 0, 1000, 1000], "upper left"),
            // The middle is at 3,333 and 3,333.5, then at 6,666.5 and 6,667 parts of 10,000.
            ([3000, 6000, 3666, 7333], "middle left"),
            ([3000, 6000, 3667, 7333], "middle center"),
            ([6000, 3000, 7333, 3667], "middle center"),
            ([6000, 6000, 7334, 7334], "lower right"),
            // As wide as two thirds, and wider.
            ([0, 0, 6666, 100], "upper left"),
            ([0, 0, 6667, 100], "upper"),
            ([9000, 0, 9100, 6667], "right"),
            ([0, 0, 10000, 10000], "full page"),
        ] {
            assert_eq!(zone(area), expected, "{area:?}");
        }
    }

    #[test]
    fn coordinates_are_rounded_outward() {
        let area = [0.119_04, 0.287_41, 0.880_91, 0.349_31];
        let place = ", page 1, upper, bbox=(0.1190,0.2874,0.8810,0.3494)";
        assert_eq!(on_pages(&[(0, Some(area))]), place);
        assert_eq!(on_pages(&[(4, None)]), ", page 5");
        let all = [-0.1, 0.0, 1.0, 1.2];
        assert_eq!(
            on_pages(&[(0, Some(all)), (1, Some([0.5, 0.5, 0.5, 0.5]))]),
            ", page 1, full page, bbox=(0.0000,0.0000,1.0000,1.0000) \
             to page 2, middle center, bbox=(0.5000,0.5000,0.5000,0.5000)"
        );
    }
}
