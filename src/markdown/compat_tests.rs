//! Export preview blocks as JSON for `tools/markdown-compat` and reproduce known differences.

use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};

use rune::Align;
use rune_kit::markdown::{Block, Inline, Rendered as Shown, Style, parse_with};

use super::{dialect, html};

/// Separates the documents in the input file.
const SEPARATOR: char = '\u{1e}';

fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c < ' ' => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out + "\""
}

/// Record each block's container path and runs of text with the same style.
#[derive(Default)]
struct Leaves {
    /// Distinct container IDs let the comparison distinguish two lists from one long list.
    containers: usize,
    found: Vec<String>,
}

impl Leaves {
    fn open(&mut self, above: &str, kind: &str) -> String {
        self.containers += 1;
        format!("{above}{kind}#{}/", self.containers)
    }

    fn add(&mut self, path: &str, runs: &[(&str, String, &str)]) {
        let runs = runs.iter().map(|(text, style, link)| {
            format!("[{},{},{}]", quote(text), quote(style), quote(link))
        });
        let runs = runs.collect::<Vec<_>>().join(",");
        self.found.push(format!("[{},[{runs}]]", quote(path)));
    }

    fn add_inline(&mut self, path: &str, t: &Inline) {
        let mut runs: Vec<(usize, usize, String, &str)> = Vec::new();
        for (at, c) in t.text.char_indices() {
            let here = |s: &&(u32, u32, Style)| (s.0 as usize..s.1 as usize).contains(&at);
            let mut styles: Vec<_> = t.spans.iter().filter(here).map(|s| style(s.2)).collect();
            styles.sort_unstable();
            styles.dedup();
            let styles = styles.join(" ");
            let link = t.links.iter().find(|l| (l.0..l.1).contains(&at));
            let link = link.map_or("", |l| &l.2);
            let end = at + c.len_utf8();
            match runs.last_mut() {
                Some(last) if last.2 == styles && last.3 == link => last.1 = end,
                _ => runs.push((at, end, styles, link)),
            }
        }
        let runs = runs.into_iter();
        let runs: Vec<_> = runs.map(|r| (&t.text[r.0..r.1], r.2, r.3)).collect();
        self.add(path, &runs);
    }

    fn read(&mut self, blocks: &[Block], above: &str) {
        if blocks.is_empty() && !above.is_empty() {
            self.add(&format!("{above}empty"), &[]);
        }
        for block in blocks {
            match block {
                Block::Para(t) => self.add_inline(&format!("{above}p"), t),
                Block::Heading(level, t) => self.add_inline(&format!("{above}h{level}"), t),
                Block::Code(t) | Block::Diff(t) | Block::Mermaid(t) => {
                    self.add(&format!("{above}pre"), &[(t, String::new(), "")]);
                }
                Block::Rule => self.add(&format!("{above}hr"), &[]),
                Block::Image { src, alt, title } => {
                    self.add(&format!("{above}img"), &[(alt, title.clone(), src)]);
                }
                Block::Quote(inner) => {
                    let path = self.open(above, "quote");
                    self.read(inner, &path);
                }
                Block::List { start, items } => {
                    let kind = start.map_or("ul".to_owned(), |n| format!("ol{n}"));
                    let list = self.open(above, &kind);
                    for item in items {
                        let path = self.open(&list, "li");
                        self.read(item, &path);
                    }
                }
                Block::Table(t) => {
                    let table = self.open(above, "table");
                    let head = std::iter::once(("h".to_owned(), &t.head));
                    let rows = t.rows.iter().enumerate();
                    for (row, cells) in head.chain(rows.map(|(n, row)| (n.to_string(), row))) {
                        for (n, cell) in cells.iter().enumerate() {
                            let align = match t.align.get(n) {
                                Some(Align::Center) => ":center",
                                Some(Align::End) => ":right",
                                _ => "",
                            };
                            self.add_inline(&format!("{table}{row}/{n}{align}"), cell);
                        }
                    }
                }
            }
        }
    }
}

fn style(style: Style) -> &'static str {
    match style {
        Style::Code => "code",
        // Rune adds these characters around inline code.
        Style::CodePad => "pad",
        Style::Strong => "strong",
        Style::Em => "em",
        Style::Strike => "del",
        Style::Link => "link",
        Style::Math => "math",
    }
}

fn leaves(body: &str) -> String {
    let mut leaves = Leaves::default();
    leaves.read(&parse_with(body, dialect()), "");
    leaves.found.join(",")
}

fn describe(doc: &str, with_places: bool) -> String {
    let preview = html::Preview::new(doc);
    let body = preview.body(doc);
    // Map byte offsets in the preview back to the original file.
    let mut places = Vec::new();
    if with_places {
        let shown = Shown::new_with(body, dialect());
        for (n, text) in shown.texts().enumerate() {
            for (at, c) in text.char_indices().filter(|(_, c)| is_mark(*c)) {
                let source = shown.source_ranges(body, n, at..at + c.len_utf8());
                let start = source.first().map(|r| preview.original(r.start));
                let start = start.map_or("null".to_owned(), |at| at.to_string());
                places.push(format!("[{},{start}]", quote(&c.to_string())));
            }
        }
    }
    format!(
        "{{\"edited\":{},\"app\":[{}],\"rune\":[{}],\"places\":[{}]}}",
        body != doc,
        leaves(body),
        leaves(doc),
        places.join(",")
    )
}

/// A Hangul syllable identifies a unique position in each generated document.
fn is_mark(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

/// Read documents from `NUNJARI_COMPAT_IN` and write one JSON line per document to
/// `NUNJARI_COMPAT_OUT`.
#[test]
#[ignore = "a tool: see tools/markdown-compat/README.md"]
fn write_what_the_preview_shows() {
    let path = |name| std::env::var_os(name).unwrap_or_else(|| panic!("Set {name}"));
    let docs = std::fs::read_to_string(path("NUNJARI_COMPAT_IN")).unwrap();
    let with_places = std::env::var_os("NUNJARI_COMPAT_PLACES").is_some();
    let lines = docs.split(SEPARATOR).map(|doc| {
        // A panic must not hide the other documents.
        let done = catch_unwind(AssertUnwindSafe(|| describe(doc, with_places)));
        done.unwrap_or_else(|e| {
            let text = e.downcast_ref::<String>().map(String::as_str);
            let text = text.or_else(|| e.downcast_ref::<&str>().copied());
            format!("{{\"panic\":{}}}", quote(text.unwrap_or("unknown")))
        })
    });
    let out = lines.collect::<Vec<_>>().join("\n");
    std::fs::write(path("NUNJARI_COMPAT_OUT"), out).unwrap();
}

/// Show the container path and text of each block, for example `ul#1/li#2/p 가`.
fn shown(doc: &str) -> Vec<String> {
    let mut leaves = Leaves::default();
    let preview = html::Preview::new(doc);
    leaves.read(&parse_with(preview.body(doc), dialect()), "");
    // Drop the quotes and the styles of the JSON form.
    let text = |leaf: &String| {
        let mut parts = leaf[2..].splitn(2, "\",");
        let path = parts.next().unwrap().to_owned();
        let runs = parts.next().unwrap().split("[\"").skip(1);
        let runs = runs.map(|run| run.split_once("\",").unwrap().0);
        format!("{path} {}", runs.collect::<String>())
    };
    leaves.found.iter().map(text).collect()
}

/// Differences that are still open. Each test fails until Rune or Nunjari changes.
mod known {
    use super::*;

    /// The number continues the hidden definition, so its text is not in the preview at all.
    #[test]
    #[ignore = "known: the list becomes part of a hidden footnote"]
    fn a_list_after_a_second_definition_stays_visible() {
        let doc = "가[^a]\n\n[^a]: 하나\n[^a]: 둘\n2. 셋";
        assert!(shown(doc).contains(&"ol2#1/li#2/p 셋".to_owned()), "{doc}");
    }

    #[test]
    #[ignore = "known: the number continues the paragraph in the quote"]
    fn a_number_after_a_quote_starts_a_list() {
        let expected = ["quote#1/p 가", "ol2#2/li#3/p 나"];
        assert_eq!(shown("> 가\n2. 나"), expected);
        // The same line after a list does start one.
        assert_eq!(shown("- 가\n2. 나"), ["ul#1/li#2/p 가", "ol2#3/li#4/p 나"]);
    }

    #[test]
    #[ignore = "known: an image or code right after a table becomes a row"]
    fn a_block_right_after_a_table_ends_the_table() {
        let table = "| 가 |\n| --- |\n| 나 |\n";
        let rows = ["table#1/h/0 가", "table#1/0/0 나"];
        for (after, block) in [
            ("<img src=\"a.png\" alt=\"다\">", "img 다"),
            ("    다", "pre 다"),
        ] {
            let expected = [&rows[..], &[block]].concat();
            assert_eq!(shown(&format!("{table}{after}")), expected);
        }
    }

    /// The preview of PR #5 removed comments first, so the formula was at the start of the item.
    #[test]
    #[ignore = "known: a formula after a comment in a tight item stays text"]
    fn a_formula_follows_a_comment_in_a_tight_item() {
        let formula = "$$\n  가\n  $$";
        for before in ["", "<!-- 숨김 -->\n  "] {
            let doc = format!("- {before}{formula}");
            assert_eq!(shown(&doc), ["ul#1/li#2/pre 가"], "{doc}");
        }
    }

    /// cmark-gfm leaves unmatched runs of tildes in the text.
    #[test]
    #[ignore = "known: tildes pair across tildes of another length"]
    fn tildes_of_another_length_stay_text() {
        for doc in ["가 ~나~~ ~~다~", "가 ~~나~ 다~~"] {
            let blocks = parse_with(doc, dialect());
            let Block::Para(text) = &blocks[0] else {
                panic!("a paragraph");
            };
            assert_eq!((text.text.as_str(), &text.spans[..]), (doc, &[][..]));
        }
    }

    /// Example 583 of GitHub Flavored Markdown 0.29 has this form.
    #[test]
    #[ignore = "known: an image inside a description replaces the outer image"]
    fn an_image_keeps_a_description_with_an_image() {
        let blocks = parse_with("![가 ![나](b.png)](a.png)", dialect());
        let images = blocks.iter().filter_map(|block| match block {
            Block::Image { src, alt, .. } => Some((src.as_str(), alt.as_str())),
            _ => None,
        });
        assert_eq!(images.collect::<Vec<_>>(), [("a.png", "가 나")]);
    }

    /// Example 335 of GitHub Flavored Markdown 0.29 has this form.
    #[test]
    #[ignore = "known: a line feed written as a reference starts a new line"]
    fn a_line_feed_reference_is_a_space() {
        assert_eq!(shown("가&#10;&#10;나"), ["p 가 나"]);
    }

    /// Without `mailto:`, the address names a file next to the document.
    #[test]
    #[ignore = "known: a mail address leads to a file"]
    fn a_mail_address_does_not_name_a_file() {
        use super::super::{Target, target};
        let folder = crate::source::Location::parse("C:/folder".as_ref(), None);
        let blocks = parse_with("<foo@bar.example.com>", dialect());
        let Block::Para(text) = &blocks[0] else {
            panic!("a paragraph");
        };
        assert_eq!(target(&folder, &text.links[0].2), Target::Refused);
    }
}
