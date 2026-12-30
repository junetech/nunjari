//! Rewrite the parts of GitHub Flavored Markdown that Rune reads differently, for the rendered
//! view only.
use std::collections::HashMap;
use std::ops::Range;

use rune_markdown::{CodeBlockKind, Event, Options, Tag, TagEnd, normalize_label};

/// Each reference to a footnote has a number. These IDs lead from the reference to its footnote
/// and back. The IDs on GitHub are not unique: the second reference to `a` and the first one to
/// `a-2` have the same one. The ID of a heading never has a colon.
pub(super) const NOTE: &str = "nunjari-footnote:";
pub(super) const PLACE: &str = "nunjari-reference:";

/// Options that read a document as GitHub and Rune do. With math, a `~` in a formula is no
/// strikethrough.
pub(super) fn options() -> Options {
    let options = [
        Options::ENABLE_STRIKETHROUGH,
        Options::ENABLE_TABLES,
        Options::TABLES_INTERRUPT_PARAGRAPH,
        Options::ENABLE_TASKLISTS,
        Options::ENABLE_ALERTS,
        Options::ENABLE_FOOTNOTES,
        Options::ENABLE_MATH,
    ];
    let options = options.into_iter();
    options.fold(Options::empty(), |all, option| all | option)
}

/// New text for a part of the source.
pub(super) type Edit = (Range<usize>, String);

/// Whether a document can need any of the edits. Most documents do not.
pub(super) fn is_needed<'a>(source: &'a str) -> bool {
    let bytes = source.as_bytes();
    let has_single_tilde = || {
        let mut tildes = source.match_indices('~');
        tildes.any(|(i, _)| {
            bytes.get(i + 1) != Some(&b'~') && (i == 0 || !matches!(bytes[i - 1], b'~' | b'\\'))
        })
    };
    let has_number = || {
        let parts = |line: &'a str| {
            let text = without_marks(line);
            (&line[..line.len() - text.len()], text)
        };
        let lines = source.lines().map(parts);
        let mut lines = lines.clone().zip(lines.skip(1));
        lines.any(|((marks_above, above), (marks, line))| {
            let is_next_item = number(above).is_some() && marks_above == marks;
            let is_empty = above.is_empty() && marks_above.trim().is_empty();
            number(line).is_some() && !is_empty && !is_next_item
        })
    };
    source.contains("[^") || source.contains("$`") || has_single_tilde() || has_number()
}

/// The line without the marks of the quotes around it.
pub(super) fn without_marks(line: &str) -> &str {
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
    /// The current event is in a code block.
    is_in_code: bool,
    is_in_table: bool,
    references: Vec<Reference>,
    notes: Vec<Note>,
    /// The footnotes around the current event. One can start in another one.
    open: Vec<usize>,
}

struct Reference {
    span: Range<usize>,
    label: String,
    /// Rune reads an image, because an exclamation mark is in front.
    has_mark: bool,
    /// The footnote that contains it.
    note: Option<usize>,
}

struct Note {
    label: String,
    last: Last,
    /// The number of blocks around the current event inside the footnote.
    depth: usize,
    /// The end of the text in the last code block.
    code_end: usize,
    /// The place for the links back to the references, and the text before and after them.
    back: Option<(usize, String, String)>,
}

/// The last block of a footnote.
enum Last {
    /// The end of a paragraph that can have more text.
    Paragraph(usize),
    /// Code without a closing fence, and the fence that it needs.
    Code(String),
    /// HTML that can go on until the end of the footnote.
    Html,
    Other,
}

impl<'a> Reader<'a> {
    pub fn new(source: &'a str) -> Self {
        Reader {
            source,
            edits: Vec::new(),
            is_new_line: false,
            links: 0,
            is_in_code: false,
            is_in_table: false,
            references: Vec::new(),
            notes: Vec::new(),
            open: Vec::new(),
        }
    }

    pub fn read(&mut self, event: &Event, span: &Range<usize>) {
        let is_new_line = std::mem::take(&mut self.is_new_line);
        let text = &self.source[span.clone()];
        if let Some(&note) = self.open.last() {
            self.notes[note].read(event, text, span.start);
        }
        match event {
            // Rune needs two tildes.
            Event::Start(Tag::Strikethrough) if !text.starts_with("~~") => {
                for at in [span.start, span.end - 1] {
                    self.edits.push((at..at + 1, "~~".to_owned()));
                }
            }
            Event::SoftBreak | Event::HardBreak => self.is_new_line = true,
            Event::Start(Tag::CodeBlock(_)) => self.is_in_code = true,
            Event::End(TagEnd::CodeBlock) => self.is_in_code = false,
            Event::Start(Tag::Table(_)) => self.is_in_table = true,
            Event::End(TagEnd::Table) => self.is_in_table = false,
            // Rune loses the rest of a table cell with `<details>`. Show the tags as text instead.
            Event::InlineHtml(tag) if self.is_in_table => {
                let name = tag.trim_start_matches(['<', '/']);
                let name = name.split(|c: char| !c.is_ascii_alphanumeric()).next();
                let is_it = |other| name.is_some_and(|n| n.eq_ignore_ascii_case(other));
                if is_it("details") || is_it("summary") {
                    // Replace a character, so that this follows the link of a footnote in front.
                    let at = span.start;
                    self.edits.push((at..at + 1, "\\<".to_owned()));
                }
            }
            Event::Text(_) if !self.is_in_code => {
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
                self.open.push(self.notes.len());
                self.notes.push(Note {
                    label: normalize_label(label).unwrap_or_default(),
                    last: Last::Other,
                    depth: 0,
                    code_end: 0,
                    back: None,
                });
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                if let Some(note) = self.open.pop() {
                    self.notes[note].back = self.place_back(&self.notes[note].last, span);
                }
            }
            _ => {}
        }
    }

    /// Find the place for the links back in the footnote at `span`: behind the last paragraph, or
    /// in a paragraph of their own. `None` if Rune would not read them as links there.
    fn place_back(&self, last: &Last, span: &Range<usize>) -> Option<(usize, String, String)> {
        let end = span.start + self.source[span.clone()].trim_end().len();
        let line = self.source[..span.start].rfind('\n').map_or(0, |i| i + 1);
        let marks = &self.source[line..span.start];
        // Repeat the marks of the quotes around the footnote, and stay in the lists around it.
        let is_kept = |c: char| c == '>' || c.is_ascii_whitespace();
        let marks: String = marks
            .chars()
            .map(|c| if is_kept(c) { c } else { ' ' })
            .collect();
        let gap = format!("\n{marks}\n{marks}    ");
        // The next line of the file must not continue the new paragraph.
        let after = format!("\n{marks}");
        match last {
            Last::Paragraph(end) => Some((*end, " ".to_owned(), String::new())),
            // Another footnote starts in front of this one.
            _ if self.source[line..span.start].contains('[') => None,
            Last::Code(fence) => Some((end, format!("\n{marks}    {fence}{gap}"), after)),
            Last::Html => None,
            Last::Other => Some((end, gap, after)),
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
                note: self.open.last().copied(),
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
        // The first footnote with a label counts. Rune leaves out the others.
        let mut shown: HashMap<&str, usize> = HashMap::new();
        for (n, note) in self.notes.iter().enumerate() {
            shown.entry(&note.label).or_insert(n);
        }
        let is_shown = |n: usize| shown[self.notes[n].label.as_str()] == n;
        // Rune moves the footnotes to the end of the document.
        self.references.sort_by_key(|r| r.note.is_some());
        let mut back: Vec<Vec<String>> = vec![Vec::new(); self.notes.len()];
        for (n, reference) in self.references.iter().enumerate() {
            let Reference { span, label, .. } = reference;
            let Some(&note) = shown.get(label.as_str()) else {
                continue;
            };
            if !reference.note.is_none_or(is_shown) {
                continue;
            }
            let mut mark = "↩".to_owned();
            if let count @ 2.. = back[note].len() + 1 {
                mark.extend(count.to_string().chars().map(superscript));
            }
            back[note].push(format!("[{mark}](#{PLACE}{n})"));
            if reference.has_mark {
                let mark = span.start - 1;
                self.edits.push((mark..mark, "\\".to_owned()));
            }
            self.edits.push((span.start..span.start, "[".to_owned()));
            self.edits
                .push((span.end..span.end, format!("](#{NOTE}{n})")));
        }
        // A footnote inside another one can end at the same place. Its links come first.
        for (note, back) in self.notes.iter().zip(back).rev() {
            if let Some((end, before, after)) = &note.back
                && !back.is_empty()
            {
                let links = format!("{before}{}{after}", back.join(" "));
                self.edits.push((*end..*end, links));
            }
        }
    }
}

impl Note {
    /// Follow the blocks of the footnote. A footnote inside it is not one of them, because Rune
    /// moves it away.
    fn read(&mut self, event: &Event, text: &str, at: usize) {
        match event {
            Event::Start(Tag::FootnoteDefinition(_)) | Event::End(TagEnd::FootnoteDefinition) => {}
            // Only the start arrives here for some of these blocks.
            Event::Start(Tag::HtmlBlock) => {
                // The last lines can have only the marks of the quotes around the footnote.
                let mut lines = text.lines().rev().map(without_marks);
                let last = lines.find(|line| !line.is_empty());
                self.last = match last.is_some_and(|line| line.trim_end().ends_with('>')) {
                    true => Last::Other,
                    false => Last::Html,
                };
            }
            Event::End(TagEnd::HtmlBlock) => {}
            Event::Start(tag) => {
                let is_fenced = matches!(tag, Tag::CodeBlock(CodeBlockKind::Fenced(_)));
                self.last = Last::Other;
                if is_fenced && self.depth == 0 {
                    let mark = text.chars().next();
                    let fence = text.chars().take_while(|&c| Some(c) == mark).collect();
                    self.last = Last::Code(fence);
                    self.code_end = at + text.lines().next().unwrap_or_default().len();
                }
                self.depth += 1;
            }
            Event::Text(_) if matches!(self.last, Last::Code(_)) => {
                self.code_end = at + text.len();
            }
            Event::End(TagEnd::CodeBlock) => {
                self.depth -= 1;
                // Only a closing fence can follow the text.
                let rest = text.get(self.code_end.saturating_sub(at)..);
                let mut lines = rest.unwrap_or_default().lines().map(without_marks);
                if lines.any(|line| !line.is_empty()) {
                    self.last = Last::Other;
                }
            }
            Event::End(tag) => {
                self.depth -= 1;
                let text = text.trim_end();
                // A formula of its own must stay alone in its paragraph.
                let is_formula = text.ends_with("$$") || text.ends_with("\\]");
                let last = without_marks(text.lines().last().unwrap_or_default());
                let can_go_on = !is_formula && !is_item_mark(last);
                self.last = match *tag == TagEnd::Paragraph && self.depth == 0 && can_go_on {
                    true => Last::Paragraph(at + text.len()),
                    false => Last::Other,
                };
            }
            Event::Rule => self.last = Last::Other,
            _ => {}
        }
    }
}

/// Whether a line has only the mark of a list item. More text behind it would start the item.
fn is_item_mark(line: &str) -> bool {
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    match rest.len() < line.len() {
        true => matches!(rest, "." | ")"),
        false => matches!(rest, "-" | "+" | "*"),
    }
}

/// The events of a document in the order in which Rune shows them: first the text outside the
/// footnotes, then each footnote. The footnotes are in the order of the first references to them,
/// and the others follow. If a label has more than one footnote, only the first one is shown.
pub(super) fn parts_in_shown_order<'a>(
    events: impl Iterator<Item = (Event<'a>, Range<usize>)>,
) -> impl Iterator<Item = Vec<(Event<'a>, Range<usize>)>> {
    let mut parts = vec![Vec::new()];
    let mut notes: HashMap<String, usize> = HashMap::new();
    let mut open = vec![0];
    for (event, span) in events {
        match event {
            Event::Start(Tag::FootnoteDefinition(label)) => {
                let label = normalize_label(&label).unwrap_or_default();
                notes.entry(label).or_insert(parts.len());
                open.push(parts.len());
                parts.push(Vec::new());
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                open.pop();
            }
            event => parts[open[open.len() - 1]].push((event, span)),
        }
    }
    let mut order = vec![0];
    let mut at = 0;
    while at < order.len() {
        for (event, _) in &parts[order[at]] {
            if let Event::FootnoteReference(label) = event
                && let Some(label) = normalize_label(label)
                && let Some(note) = notes.remove(&label)
            {
                order.push(note);
            }
        }
        at += 1;
    }
    let mut others: Vec<usize> = notes.into_values().collect();
    others.sort_unstable();
    order.append(&mut others);
    let shown = order.into_iter();
    shown.map(move |part| std::mem::take(&mut parts[part]))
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

    /// Without the spaces and marks that Rune puts around code, and with short IDs.
    fn simple(source: &str) -> String {
        let shown = shown(source).replace(['\u{2066}', '\u{2069}', '\u{202f}'], "");
        shown.replace(NOTE, "note-").replace(PLACE, "ref-")
    }

    #[track_caller]
    fn check(cases: &[(&str, &str)]) {
        for (source, expected) in cases {
            assert_eq!(simple(source), *expected, "{source}");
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
            // Rune shows no `<details>` in a table cell, so the tags are text.
            (
                "| 가 |\n| --- |\n| 나 <details><summary>다</summary>라</details> `<details>` |",
                "table(가; 나 <details><summary>다</summary>라</details> <code><details></code>)",
            ),
            (
                "| 가 |\n| --- |\n| 나 </details> 다 |\n| 라 <summary> 마 |\n| 바 </SUMMARY> 사 |",
                "table(가; 나 </details> 다; 라 <summary> 마; 바 </SUMMARY> 사)",
            ),
            (
                "| 가 |\n| --- |\n| 나 </details> 다 |",
                "table(가; 나 </details> 다)",
            ),
            (
                "| 가 |\n| --- |\n| 나 <summary> 다 |",
                "table(가; 나 <summary> 다)",
            ),
            (
                "| 가 |\n| --- |\n| 나 </summary> 다 |",
                "table(가; 나 </summary> 다)",
            ),
            (
                "| 가 |\n| --- |\n| 나[^a]<details>다</details> |\n\n[^a]: 라",
                "table(가; 나<#note-0|¹><details>다</details>) / --- / list(라 <#ref-0|↩>)",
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
                "가<#note-0|¹> 나<#note-1|²> 다<#note-2|¹> / --- / \
                 list(둘 <#ref-0|↩> <#ref-2|↩²>; 하나 <#ref-1|↩>; 셋)",
            ),
            // The link back is behind the last paragraph.
            (
                "가[^1]\n\n[^1]: 하나\n\n    둘\n",
                "가<#note-0|¹> / --- / list(하나 / 둘 <#ref-0|↩>)",
            ),
            (
                "가![^a] 나\\![^a]\n\n[^A]: 하나",
                "가!<#note-0|¹> 나!<#note-1|¹> / --- / list(하나 <#ref-0|↩> <#ref-1|↩²>)",
            ),
            (
                "가[^한글.1]\n\n[^한글.1]: 하나",
                "가<#note-0|¹> / --- / list(하나 <#ref-0|↩>)",
            ),
            // The second footnote with a name is not shown.
            (
                "가[^a]\n\n[^a]: 하나[^b]\n[^a]: 둘[^b]\n[^b]: 셋",
                "가<#note-0|¹> / --- / list(하나<#note-1|²> <#ref-0|↩>; 셋 <#ref-1|↩>)",
            ),
            (
                "```\n![^a]\n```\n\n가[^a]\n\n[^a]: 하나",
                "code(![^a]) / 가<#note-0|¹> / --- / list(하나 <#ref-0|↩>)",
            ),
            // A comment that is not finished.
            (
                "가[^a]\n\n> [^a]: <!--\n> ",
                "가<#note-0|¹> / quote() / --- / list(<!--)",
            ),
            // The text behind a footnote with an image is not a part of it.
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: <img src=a alt=\"나\">\n다",
                "가<#note-0|¹> / 다 / --- / list(하나 <#ref-0|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: <img src=a alt=\"나\">\n14. 다",
                "가<#note-0|¹> / list(다) / --- / list(하나 <#ref-0|↩>)",
            ),
            // A comment ends a footnote too.
            (
                "가[^a]\n\n[^a]: 하나\n<!-- -->\n    나\n\n다",
                "가<#note-0|¹> / code(나) / 다 / --- / list(하나 <#ref-0|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: 둘\n<!-- -->\n    나\n\n다",
                "가<#note-0|¹> / code(나) / 다 / --- / list(하나 <#ref-0|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: 하나\n- <!-- -->\n\n  나",
                "가<#note-0|¹> / list(나) / --- / list(하나 <#ref-0|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: 하나\n\n- 나\n<!-- -->\n    [^a]: 다",
                "가<#note-0|¹> / list(나) / code([^a]: 다) / --- / list(하나 <#ref-0|↩>)",
            ),
            // The end of `<details>` is not text.
            (
                "가[^a]\n\n[^a]: <details>\n\n    나\n\n    </details>\n\n다",
                "가<#note-0|¹> / 다 / --- / list(quote(나) / <#ref-0|↩>)",
            ),
            (
                "가[^a]\n\n> [^a]: <details>\n>\n>     나\n>\n>     </details>\n>\n\n다",
                "가<#note-0|¹> / quote() / 다 / --- / list(quote(나) / <#ref-0|↩>)",
            ),
            // The last line of the code looks like the marks of a quote.
            (
                "가[^a]\n\n[^a]:\n        >>> 2 + 2\n        4\n        >>>",
                "가<#note-0|¹> / --- / list(code(>>> 2 + 2\n4\n>>>) / <#ref-0|↩>)",
            ),
            (
                "가[^a]\n\n> [^a]:\n>         >>> 2\n>         >\n>\n\n나",
                "가<#note-0|¹> / quote() / 나 / --- / list(code(>>> 2\n>) / <#ref-0|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: ```\n    >>> 2\n    >",
                "가<#note-0|¹> / --- / list(code(>>> 2\n>) / <#ref-0|↩>)",
            ),
            // The last line has too many spaces for a closing fence.
            (
                "가[^a]\n\n[^a]: ```\n    나\n        ```",
                "가<#note-0|¹> / --- / list(code(나\n    ```) / <#ref-0|↩>)",
            ),
            // The last line is text, and not a list item.
            (
                "가[^a]\n\n[^a]: 나\n    2)",
                "가<#note-0|¹> / --- / list(나 2) / <#ref-0|↩>)",
            ),
            // The next line is another list, and not the next item.
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: - <img src=a alt=\"나\">\n2. 다\n\n라",
                "가<#note-0|¹> / list(다) / 라 / --- / list(하나 <#ref-0|↩>)",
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
    fn a_footnote_without_a_last_paragraph_has_the_links_back_on_a_line_of_their_own() {
        for (note, shown) in [
            ("```\n둘\n```", "code(둘)"),
            ("~~~~ a\n둘\n~~~\n~~~~~", "code(둘\n~~~)"),
            // Without the fence at the end, all that follows would be code.
            ("```\n둘", "code(둘)"),
            ("하나\n\n    둘", "하나 / code(둘)"),
            ("- 둘\n- 셋", "list(둘; 셋)"),
            ("- 둘\n\n  셋", "list(둘 / 셋)"),
            ("- ```\n  둘", "list(code(둘))"),
            ("> 둘", "quote(둘)"),
            ("> ```\n> 둘", "quote(code(둘))"),
            ("| 둘 |\n| --- |\n| 셋 |", "table(둘; 셋)"),
            ("## 둘", "h2(둘)"),
            ("하나\n\n---", "하나 / ---"),
            ("$$a$$", "code(a)"),
            ("<div>둘</div>", "<div>둘</div>"),
            ("<!-- 숨김 -->\n<div>둘</div>", "<div>둘</div>"),
            ("<div>둘</div> <!-- 숨김 -->", "<div>둘</div>"),
            ("", ""),
        ] {
            let notes = "list(".to_owned() + shown + if shown.is_empty() { "" } else { " / " };
            for (first, mark) in [("", ""), ("", "> "), ("- ", "  "), ("> - ", ">   ")] {
                let lines = note.lines().map(|line| format!("{mark}    {line}\n"));
                let lines: String = lines.collect();
                let mut source = format!("{mark}[^1]:\n{lines}");
                source.replace_range(..mark.len(), if first.is_empty() { mark } else { first });
                for (before, after) in [("", ""), ("", "\n\n끝\n"), ("앞[^1]\n\n", "")] {
                    let source = format!("{before}{source}{after}\n가[^1]");
                    let shown = simple(&source);
                    let back = match before {
                        "" => "<#ref-0|↩>)",
                        _ => "<#ref-0|↩> <#ref-1|↩²>)",
                    };
                    let expected = format!("{notes}{back}");
                    assert!(
                        shown.ends_with(&expected),
                        "{source}\n\n{shown}\n{expected}"
                    );
                }
            }
        }
        check(&[
            // The next line is not a part of the new paragraph.
            (
                "[^a]:\n    ```\n    하나\n    ```\n가[^a]",
                "가<#note-0|¹> / --- / list(code(하나) / <#ref-0|↩>)",
            ),
            // The end of the first footnote is also the end of the one inside it.
            (
                "가[^a] 나[^b]\n\n[^a]:\n    ```\n    하나\n    ```\n\n    [^b]: 둘\n",
                "가<#note-0|¹> 나<#note-1|²> / --- / \
                 list(code(하나) / <#ref-0|↩>; 둘 <#ref-1|↩>)",
            ),
        ]);
        // The links would not be read as links here, so there are none.
        check(&[
            (
                "가[^a] 나[^b]\n\n[^a]: [^b]: ```\n    하나",
                "가<#note-0|¹> 나<#note-1|²> / --- / list(하나 <#ref-0|↩>; code())",
            ),
            (
                "가[^a]\n\n[^a]:\n    <pre>\n    하나",
                "가<#note-0|¹> / --- / list(<pre>\n하나)",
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
