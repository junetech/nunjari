//! Rewrite the parts of GitHub Flavored Markdown that Rune reads differently, for the rendered
//! view only.
use std::collections::HashMap;
use std::fmt::Write;
use std::ops::Range;

use rune_markdown::{Event, Options, Tag, TagEnd, normalize_label};

/// IDs that GitHub gives to a footnote and to the places that refer to it.
pub(super) const NOTE: &str = "user-content-fn-";
const PLACE: &str = "user-content-fnref-";

/// Options that read a document as GitHub and Rune do. With math, a `~` in a formula is no
/// strikethrough.
pub(super) const OPTIONS: [Options; 7] = [
    Options::ENABLE_STRIKETHROUGH,
    Options::ENABLE_TABLES,
    Options::TABLES_INTERRUPT_PARAGRAPH,
    Options::ENABLE_TASKLISTS,
    Options::ENABLE_ALERTS,
    Options::ENABLE_FOOTNOTES,
    Options::ENABLE_MATH,
];

/// New text for a part of the source.
pub(super) type Edit = (Range<usize>, String);

/// Whether a document can need any of the edits. Most documents do not.
pub(super) fn is_needed(source: &str) -> bool {
    let bytes = source.as_bytes();
    let has_single_tilde = || {
        let mut tildes = source.match_indices('~');
        tildes.any(|(i, _)| {
            bytes.get(i + 1) != Some(&b'~') && (i == 0 || !matches!(bytes[i - 1], b'~' | b'\\'))
        })
    };
    let has_number = || {
        let mut lines = source.lines().zip(source.lines().skip(1));
        lines.any(|(above, line)| {
            let above = without_marks(above);
            number(without_marks(line)).is_some() && !above.is_empty() && number(above).is_none()
        })
    };
    source.contains("[^") || source.contains("$`") || has_single_tilde() || has_number()
}

fn without_marks(line: &str) -> &str {
    line.trim_start_matches([' ', '\t', '>'])
}

/// The length of the number in front of a list item such as `14. text`.
fn number(line: &str) -> Option<usize> {
    let length = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = line[length..].strip_prefix('.')?;
    let is_item = (1..=9).contains(&length) && rest.starts_with([' ', '\t']);
    is_item.then_some(length)
}

/// Collects the edits while the events of a document pass by.
pub(super) struct Reader<'a> {
    source: &'a str,
    edits: Vec<Edit>,
    /// The last event was a line break.
    is_new_line: bool,
    /// The number of links and images around the current event.
    links: usize,
    references: Vec<Reference>,
    notes: Vec<Note>,
    is_in_note: bool,
}

struct Reference {
    span: Range<usize>,
    label: String,
    /// Rune reads an image, because an exclamation mark is in front.
    has_mark: bool,
    is_in_note: bool,
}

struct Note {
    label: String,
    /// The end of the last paragraph, if the footnote ends with one.
    end: Option<usize>,
}

impl<'a> Reader<'a> {
    pub fn new(source: &'a str) -> Self {
        Reader {
            source,
            edits: Vec::new(),
            is_new_line: false,
            links: 0,
            references: Vec::new(),
            notes: Vec::new(),
            is_in_note: false,
        }
    }

    pub fn read(&mut self, event: &Event, span: &Range<usize>) {
        let is_new_line = std::mem::take(&mut self.is_new_line);
        let text = &self.source[span.clone()];
        if self.is_in_note
            && matches!(event, Event::Start(_) | Event::Rule)
            && let Some(note) = self.notes.last_mut()
        {
            note.end = None;
        }
        match event {
            // Rune needs two tildes.
            Event::Start(Tag::Strikethrough) if !text.starts_with("~~") => {
                for at in [span.start, span.end - 1] {
                    self.edits.push((at..at + 1, "~~".to_owned()));
                }
            }
            Event::SoftBreak | Event::HardBreak => self.is_new_line = true,
            Event::Text(_) => {
                // Rune starts a list here. GitHub does so only for the number 1.
                if is_new_line && let Some(length) = number(&self.source[span.start..]) {
                    let dot = span.start + length;
                    self.edits.push((dot..dot, "\\".to_owned()));
                }
                for (i, mark) in text.match_indices('!') {
                    let at = span.start + i + mark.len();
                    let label = self.source[at..].strip_prefix("[^");
                    if let Some((label, _)) = label.and_then(|l| l.split_once(']')) {
                        self.refer(at..at + label.len() + 3, label, true);
                    }
                }
            }
            // Rune does not know the form with backticks inside the dollar signs.
            Event::InlineMath(math) => {
                if let Some(math) = math.strip_prefix('`').and_then(|m| m.strip_suffix('`')) {
                    self.edits
                        .push((span.clone(), format!("${}$", math.trim())));
                }
            }
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => self.links += 1,
            Event::End(TagEnd::Link | TagEnd::Image) => self.links -= 1,
            Event::FootnoteReference(label) => self.refer(span.clone(), label, false),
            Event::Start(Tag::FootnoteDefinition(label)) => {
                self.is_in_note = true;
                self.notes.push(Note {
                    label: normalize_label(label).unwrap_or_default(),
                    end: None,
                });
            }
            Event::End(TagEnd::FootnoteDefinition) => self.is_in_note = false,
            Event::End(TagEnd::Paragraph) if self.is_in_note => {
                let text = text.trim_end();
                // A formula of its own must stay alone in its paragraph.
                let is_formula = text.ends_with("$$") || text.ends_with("\\]");
                if let Some(note) = self.notes.last_mut() {
                    note.end = (!is_formula).then_some(span.start + text.len());
                }
            }
            _ => {}
        }
    }

    fn refer(&mut self, span: Range<usize>, label: &str, has_mark: bool) {
        // Rune finds a reference after an escaped mark.
        self.references.pop_if(|r| r.span.start == span.start);
        // A link cannot contain another link.
        if self.links == 0
            && let Some(label) = normalize_label(label)
        {
            self.references.push(Reference {
                span,
                label,
                has_mark,
                is_in_note: self.is_in_note,
            });
        }
    }

    /// Return the edits in the order of the source.
    pub fn finish(mut self) -> Vec<Edit> {
        self.link_notes();
        self.edits.sort_by_key(|(span, _)| (span.start, span.end));
        self.edits
    }

    /// Link each reference to its footnote, and the footnote back to each reference.
    fn link_notes(&mut self) {
        let mut links: HashMap<&str, String> = HashMap::new();
        for note in &self.notes {
            links.entry(&note.label).or_default();
        }
        // Rune moves the footnotes to the end of the document.
        self.references.sort_by_key(|r| r.is_in_note);
        let mut counts = HashMap::new();
        for reference in &self.references {
            let Reference { span, label, .. } = reference;
            let Some(back) = links.get_mut(label.as_str()) else {
                continue;
            };
            let count = counts.entry(label).or_insert(0);
            *count += 1;
            write!(back, " [↩").unwrap();
            if *count > 1 {
                back.extend(count.to_string().chars().map(superscript));
            }
            write!(back, "](#{})", encoded(&place(label, *count))).unwrap();
            let link = format!("](#{NOTE}{})", encoded(label));
            if reference.has_mark {
                let mark = span.start - 1;
                self.edits.push((mark..mark, "\\".to_owned()));
            }
            self.edits.push((span.start..span.start, "[".to_owned()));
            self.edits.push((span.end..span.end, link));
        }
        for note in &self.notes {
            // The first footnote with a label counts.
            if let Some(back) = links.remove(note.label.as_str())
                && let Some(end) = note.end
                && !back.is_empty()
            {
                self.edits.push((end..end, back));
            }
        }
    }
}

/// The ID of the `count`th reference to the footnote with this label.
pub(super) fn place(label: &str, count: usize) -> String {
    match count {
        1 => format!("{PLACE}{label}"),
        _ => format!("{PLACE}{label}-{count}"),
    }
}

const SUPERSCRIPTS: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];

fn superscript(digit: char) -> char {
    digit
        .to_digit(10)
        .map_or(digit, |d| SUPERSCRIPTS[d as usize])
}

/// Read the number that Rune shows for a footnote.
pub(super) fn note_number(text: &str) -> Option<usize> {
    let digit = |c| SUPERSCRIPTS.iter().position(|&s| s == c);
    let mut digits = text.chars().map(digit).peekable();
    digits.peek()?;
    digits.try_fold(0usize, |n, d| n.checked_mul(10)?.checked_add(d?))
}

/// Encode an ID for a link destination.
fn encoded(id: &str) -> String {
    let mut out = String::new();
    for c in id.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii() {
            out.push(c);
        } else {
            write!(out, "%{:02X}", u32::from(c)).unwrap();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use rune_kit::markdown::{Block, Inline, Style, parse_cached_with};

    use super::super::{dialect, html::Preview};
    use super::*;

    fn text(t: &Inline) -> String {
        let mut starts = Vec::new();
        let mut ends = Vec::new();
        for &(start, end, style) in &t.spans {
            let (start, end) = (start as usize, end as usize);
            let name = match style {
                Style::Strong => "b",
                Style::Em => "i",
                Style::Strike => "s",
                Style::Code => "code",
                Style::Math => "math",
                Style::Link => {
                    let link = t.links.iter().find(|link| link.0 == start);
                    starts.push((start, format!("<{}|", link.map_or("", |link| &link.2))));
                    ends.push((end, ">".to_owned()));
                    continue;
                }
                Style::CodePad => continue,
            };
            starts.push((start, format!("<{name}>")));
            ends.push((end, format!("</{name}>")));
        }
        // The last style to start is the first one to end.
        ends.reverse();
        let mut marks = ends;
        marks.append(&mut starts);
        marks.sort_by_key(|mark| mark.0);
        let mut out = String::new();
        let mut from = 0;
        for (at, mark) in marks {
            out += &t.text[from..at];
            out += &mark;
            from = at;
        }
        out + &t.text[from..]
    }

    fn blocks(all: &[Block]) -> String {
        let all = all.iter().map(|block| match block {
            Block::Para(t) => text(t),
            Block::Heading(level, t) => format!("h{level}({})", text(t)),
            Block::Code(t) => format!("code({})", t.trim_end()),
            Block::Image { alt, .. } => format!("image({alt})"),
            Block::Quote(inner) => format!("quote({})", blocks(inner)),
            Block::List { items, .. } => {
                let items = items.iter().map(|item| blocks(item));
                format!("list({})", items.collect::<Vec<_>>().join("; "))
            }
            Block::Table(table) => {
                let rows = std::iter::once(&table.head).chain(&table.rows);
                let rows = rows.map(|row| row.iter().map(text).collect::<Vec<_>>().join(" | "));
                format!("table({})", rows.collect::<Vec<_>>().join("; "))
            }
            Block::Rule => "---".to_owned(),
            _ => "other".to_owned(),
        });
        all.collect::<Vec<_>>().join(" / ")
    }

    /// The blocks that the rendered view shows, in a short notation.
    fn shown(source: &str) -> String {
        let preview = Preview::new(source);
        blocks(&parse_cached_with(preview.body(source), dialect()))
    }

    #[track_caller]
    fn check(cases: &[(&str, &str)]) {
        for (source, expected) in cases {
            // Without the spaces and marks that Rune puts around code.
            let shown = shown(source).replace(['\u{2066}', '\u{2069}', '\u{202f}'], "");
            assert_eq!(shown, *expected, "{source}");
        }
    }

    #[test]
    fn shows_text_as_github_does() {
        check(&[
            ("# 가 #\n나\n***\n다", "h1(가) / 나 / --- / 다"),
            (
                "**가** *나* ***다***",
                "<b>가</b> <i>나</i> <b><i>다</i></b>",
            ),
            // One or two tildes, but not three.
            ("~가~ ~~나~~ 다~~~라~~~", "<s>가</s> <s>나</s> 다~~~라~~~"),
            ("가~나~다, ~~라~", "가<s>나</s>다, ~~라~"),
            ("10~20, 30~40", "10<s>20, 30</s>40"),
            (r"10\~20, 30\~40", "10~20, 30~40"),
            ("~~~\n~가~\n~~~", "code(~가~)"),
            ("$x~y~z$", "<math>$x~y~z$</math>"),
            // A web address is a link without any marks.
            (
                "https://a.example/b, www.b.example.",
                "<https://a.example/b|https://a.example/b>, <http://www.b.example|www.b.example>.",
            ),
            ("[가][나]\n\n[나]: /b", "</b|가>"),
            // A list can follow a paragraph directly only if it starts with 1.
            ("앞\n14. 뒤\n15. 끝", "앞 14. 뒤 15. 끝"),
            ("앞\n1. 하나\n2. 둘", "앞 / list(하나; 둘)"),
            ("앞\n\n14. 하나\n15. 둘", "앞 / list(하나; 둘)"),
            ("> 앞\n> 2. 뒤", "quote(앞 2. 뒤)"),
            ("- 앞\n  2. 뒤\n- 끝", "list(앞 2. 뒤; 끝)"),
            ("- [x] 가\n- [ ] 나\n  - [ ] 다", "list(가; 나 / list(다))"),
        ]);
    }

    #[test]
    fn shows_blocks_as_github_does() {
        check(&[
            (
                "| 가 | 나 |\n| :-: | --: |\n| a\\|b | ~c~<br>d |\n| e |",
                "table(가 | 나; a|b | <s>c</s>\nd; e)",
            ),
            ("앞\n| 가 |\n| --- |\n| 나 |", "앞 / table(가; 나)"),
            // With another number of cells in the second line, it is no table.
            ("| 가 | 나 |\n| --- |\n| 다 |", "| 가 | 나 | | --- | | 다 |"),
            ("> [!TIP]\n> 가\n>\n> 나", "quote(가 / 나)"),
            ("> [!OTHER]\n> 가", "quote([!OTHER] 가)"),
            (
                "<details>\n<summary>*가*</summary>\n\n**나**\n\n</details>\n\n다",
                "quote(<i>가</i> / <b>나</b>) / 다",
            ),
            ("$`a_1 + b`$ $c$", "<math>$a_1 + b$</math> <math>$c$</math>"),
            ("```math\na^2\n```", "code(a^2)"),
            ("`` $`a`$ ``", "<code>$`a`$</code>"),
        ]);
    }

    #[test]
    fn links_footnotes_as_github_does() {
        check(&[
            // The numbers follow the references. GitHub does not show the unused footnote.
            (
                "가[^b] 나[^a] 다[^b]\n\n[^a]: 하나\n[^b]: 둘\n[^c]: 셋",
                "가<#user-content-fn-b|¹> 나<#user-content-fn-a|²> 다<#user-content-fn-b|¹> / --- / \
                 list(둘 <#user-content-fnref-b|↩> <#user-content-fnref-b-2|↩²>; \
                 하나 <#user-content-fnref-a|↩>; 셋)",
            ),
            // The link back is behind the last paragraph.
            (
                "가[^1]\n\n[^1]: 하나\n\n    둘\n",
                "가<#user-content-fn-1|¹> / --- / list(하나 / 둘 <#user-content-fnref-1|↩>)",
            ),
            (
                "가[^1]\n\n[^1]:\n    ```\n    둘\n    ```\n",
                "가<#user-content-fn-1|¹> / --- / list(code(둘))",
            ),
            (
                "가![^a] 나\\![^a]\n\n[^A]: 하나",
                "가!<#user-content-fn-a|¹> 나!<#user-content-fn-a|¹> / --- / \
                 list(하나 <#user-content-fnref-a|↩> <#user-content-fnref-a-2|↩²>)",
            ),
            (
                "가[^한글.1]\n\n[^한글.1]: 하나",
                "가<#user-content-fn-한글%2E1|¹> / --- / \
                 list(하나 <#user-content-fnref-한글%2E1|↩>)",
            ),
            // No footnotes.
            ("가[^없음] 나", "가[^없음] 나"),
            (
                "`[^a]` \\[^a]\n\n[^a]: 하나",
                "<code>[^a]</code> [^a] / --- / list(하나)",
            ),
        ]);
    }

    #[test]
    fn most_documents_need_no_edits() {
        for source in [
            "# 가\n\n글 `code` $x$ ~~나~~\n",
            "1. 하나\n2. 둘\n\n> 3. 셋\n> 4. 넷\n",
            r"10\~20",
            "2026. 1.",
        ] {
            assert!(!is_needed(source), "{source}");
            assert_eq!(Preview::new(source).body(source), source);
        }
    }

    #[test]
    fn the_edits_keep_the_places_in_the_file() {
        let source = "가 ~나~ 다[^a]\n14. 라 $`x`$ 마![^a]\n\n[^a]: 바\n\n사\n";
        let preview = Preview::new(source);
        let body = preview.body(source);
        for c in "가나다라마바사".chars() {
            let at = body.find(c).unwrap();
            assert_eq!(preview.original(at), source.find(c).unwrap(), "{c}: {body}");
        }
    }
}
