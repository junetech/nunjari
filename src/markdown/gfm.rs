//! Adapt GitHub Flavored Markdown syntax for Rune's preview without changing the source.
use std::collections::HashMap;
use std::ops::Range;

use rune_markdown::{CodeBlockKind, Event, Options, Tag, TagEnd, normalize_label};

/// Each reference has a unique number for links to the footnote and back. IDs based on labels
/// can collide for the second reference to `a` and the first to `a-2`. The colon in each prefix
/// distinguishes these IDs from heading IDs.
pub(super) const NOTE: &str = "nunjari-footnote:";
pub(super) const PLACE: &str = "nunjari-reference:";

/// Parse GitHub syntax before adapting it for Rune. Enable math so tildes in formulas
/// cannot trigger strikethrough.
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

/// Source byte range and replacement text for the preview.
pub(super) type Edit = (Range<usize>, String);

/// Look for signs that the preview needs Markdown edits.
pub(super) fn is_needed(source: &str) -> bool {
    source.contains("[^") || source.contains("$`")
}

/// Strip indentation and block quote markers from the start of a line.
pub(super) fn without_marks(line: &str) -> &str {
    line.trim_start_matches([' ', '\t', '>'])
}

/// Collect preview edits from parser events.
pub(super) struct Reader<'a> {
    source: &'a str,
    edits: Vec<Edit>,
    /// Nesting depth of links and images.
    links: usize,
    /// The current event is in a code block.
    is_in_code: bool,
    is_in_table: bool,
    references: Vec<Reference>,
    notes: Vec<Note>,
    /// Stack of open footnotes, outermost first.
    open: Vec<usize>,
}

struct Reference {
    span: Range<usize>,
    label: String,
    /// A preceding `!` can make Rune parse the reference as an image.
    has_mark: bool,
    /// Index of the enclosing footnote, if any.
    note: Option<usize>,
}

struct Note {
    label: String,
    last: Last,
    /// Block nesting depth within this footnote.
    depth: usize,
    /// Byte offset just past the code, before any closing fence.
    code_end: usize,
    /// Insertion offset, prefix, and suffix for links back to the references.
    back: Option<(usize, String, String)>,
}

/// The last block of a footnote.
enum Last {
    /// End offset of a paragraph that can hold the return links.
    Paragraph(usize),
    /// Closing fence to insert after an unfinished code block.
    Code(String),
    /// An HTML block that can extend to the end of the footnote.
    Html,
    Other,
}

impl<'a> Reader<'a> {
    pub fn new(source: &'a str) -> Self {
        Reader {
            source,
            edits: Vec::new(),
            links: 0,
            is_in_code: false,
            is_in_table: false,
            references: Vec::new(),
            notes: Vec::new(),
            open: Vec::new(),
        }
    }

    pub fn read(&mut self, event: &Event, span: &Range<usize>) {
        let text = &self.source[span.clone()];
        if let Some(&note) = self.open.last() {
            self.notes[note].read(event, text, span.start);
        }
        match event {
            Event::Start(Tag::CodeBlock(_)) => self.is_in_code = true,
            Event::End(TagEnd::CodeBlock) => self.is_in_code = false,
            Event::Start(Tag::Table(_)) => self.is_in_table = true,
            Event::End(TagEnd::Table) => self.is_in_table = false,
            // Escape these tags so Rune keeps the rest of the table cell.
            Event::InlineHtml(tag) if self.is_in_table => {
                let name = tag.trim_start_matches(['<', '/']);
                let name = name.split(|c: char| !c.is_ascii_alphanumeric()).next();
                let is_it = |other| name.is_some_and(|n| n.eq_ignore_ascii_case(other));
                if is_it("details") || is_it("summary") {
                    // Replace `<` so a footnote link ending at this offset closes first.
                    let at = span.start;
                    self.edits.push((at..at + 1, "\\<".to_owned()));
                }
            }
            Event::Text(_) if !self.is_in_code => {
                for (i, mark) in text.match_indices('!') {
                    let at = span.start + i + mark.len();
                    let label = self.source[at..].strip_prefix("[^");
                    if let Some((label, _)) = label.and_then(|l| l.split_once(']')) {
                        self.refer(at..at + label.len() + 3, label, true);
                    }
                }
            }
            // Rune expects inline math without backticks inside the dollar signs.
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

    /// Choose where to put return links, at the end of the last paragraph or on their own.
    /// Return `None` if Rune cannot parse links at that position.
    fn place_back(&self, last: &Last, span: &Range<usize>) -> Option<(usize, String, String)> {
        let end = span.start + self.source[span.clone()].trim_end().len();
        let line = self.source[..span.start].rfind('\n').map_or(0, |i| i + 1);
        let marks = &self.source[line..span.start];
        // Preserve block quote markers and list indentation on each inserted line.
        let is_kept = |c: char| c == '>' || c.is_ascii_whitespace();
        let marks: String = marks
            .chars()
            .map(|c| if is_kept(c) { c } else { ' ' })
            .collect();
        let gap = format!("\n{marks}\n{marks}    ");
        // Keep the next source line out of the paragraph with the return links.
        let after = format!("\n{marks}");
        match last {
            Last::Paragraph(end) => Some((*end, " ".to_owned(), String::new())),
            // A parent footnote starts on the same line.
            _ if self.source[line..span.start].contains('[') => None,
            Last::Code(fence) => Some((end, format!("\n{marks}    {fence}{gap}"), after)),
            Last::Html => None,
            Last::Other => Some((end, gap, after)),
        }
    }

    fn refer(&mut self, span: Range<usize>, label: &str, has_mark: bool) {
        // An escaped `!` can produce a second match for the same reference.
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

    /// Return edits in source order.
    pub fn finish(mut self) -> Vec<Edit> {
        self.link_notes();
        self.edits.sort_by_key(|(span, _)| (span.start, span.end));
        self.edits
    }

    /// Link each reference to its footnote and back.
    fn link_notes(&mut self) {
        // Rune keeps only the first definition of each footnote label.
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
        // If nested footnotes end at the same offset, insert the inner links first.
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
    /// Track the last block in this footnote. Rune displays nested footnotes separately.
    fn read(&mut self, event: &Event, text: &str, at: usize) {
        match event {
            Event::Start(Tag::FootnoteDefinition(_)) | Event::End(TagEnd::FootnoteDefinition) => {}
            // The HTML reader can consume the rest of the block after this event.
            Event::Start(Tag::HtmlBlock) => {
                // Skip trailing lines that contain only whitespace and block quote markers.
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
                // Look for a closing fence only after the last byte the parser read as code.
                let rest = text.get(self.code_end.saturating_sub(at)..);
                let mut lines = rest.unwrap_or_default().lines().map(without_marks);
                if lines.any(|line| !line.is_empty()) {
                    self.last = Last::Other;
                }
            }
            Event::End(tag) => {
                self.depth -= 1;
                let text = text.trim_end();
                // Keep return links out of paragraphs that end in display math.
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

/// Appending a return link after a lone marker can turn the line into a list item.
fn is_item_mark(line: &str) -> bool {
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    match rest.len() < line.len() {
        true => matches!(rest, "." | ")"),
        false => matches!(rest, "-" | "+" | "*"),
    }
}

/// Yield the body first, then footnotes in order of first reference, as Rune displays them.
/// Unreferenced footnotes follow in source order. Keep only the first definition of each label.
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

/// Parse the superscript digits of a footnote reference.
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
        // Close nested styles in reverse order.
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

    /// Describe the rendered blocks in a compact format.
    fn shown(source: &str) -> String {
        let preview = Preview::new(source);
        blocks(&parse_cached_with(preview.body(source), dialect()))
    }

    /// Shorten link IDs and strip the spacing and direction markers around inline code.
    fn simple(source: &str) -> String {
        let shown = shown(source).replace(['\u{2066}', '\u{2069}', '\u{202f}'], "");
        shown.replace(NOTE, "note-").replace(PLACE, "ref-")
    }

    #[track_caller]
    fn check(cases: &[(&str, &str)]) {
        // Report all mismatches in one run.
        let wrong = cases.iter().filter_map(|(source, expected)| {
            let shown = simple(source);
            (shown != *expected)
                .then(|| format!("{source}\n  shown: {shown}\n  expected: {expected}"))
        });
        let wrong: Vec<_> = wrong.collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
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
            // Bare URLs become links.
            (
                "https://a.example/b, www.b.example.",
                "<https://a.example/b|https://a.example/b>, <http://www.b.example|www.b.example>.",
            ),
            ("[가][나]\n\n[나]: /b", "</b|가>"),
            // An ordered list can interrupt a paragraph only if it starts at 1.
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
            // A table needs the same number of cells in its header and delimiter row.
            ("| 가 | 나 |\n| --- |\n| 다 |", "| 가 | 나 | | --- | | 다 |"),
            ("> [!TIP]\n> 가\n>\n> 나", "quote(가 / 나)"),
            ("> [!OTHER]\n> 가", "quote([!OTHER] 가)"),
            (
                "<details>\n<summary>*가*</summary>\n\n**나**\n\n</details>\n\n다",
                "quote(<i>가</i> / <b>나</b>) / 다",
            ),
            // Show the tags as text to preserve the rest of the cell.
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
            // Number footnotes in order of first reference. GitHub omits the unused footnote.
            (
                "가[^b] 나[^a] 다[^b]\n\n[^a]: 하나\n[^b]: 둘\n[^c]: 셋",
                "가<#note-0|¹> 나<#note-1|²> 다<#note-2|¹> / --- / \
                 list(둘 <#ref-0|↩> <#ref-2|↩²>; 하나 <#ref-1|↩>; 셋)",
            ),
            // The return link goes at the end of the last paragraph.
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
            // Ignore duplicate definitions and any references inside them.
            (
                "가[^a]\n\n[^a]: 하나[^b]\n[^a]: 둘[^b]\n[^b]: 셋",
                "가<#note-0|¹> / --- / list(하나<#note-1|²> <#ref-0|↩>; 셋 <#ref-1|↩>)",
            ),
            (
                "```\n![^a]\n```\n\n가[^a]\n\n[^a]: 하나",
                "code(![^a]) / 가<#note-0|¹> / --- / list(하나 <#ref-0|↩>)",
            ),
            // Unclosed HTML comment.
            (
                "가[^a]\n\n> [^a]: <!--\n> ",
                "가<#note-0|¹> / quote() / --- / list(<!--)",
            ),
            // The line after the image belongs to the document body.
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: <img src=a alt=\"나\">\n다",
                "가<#note-0|¹> / 다 / --- / list(하나 <#ref-0|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: <img src=a alt=\"나\">\n14. 다",
                "가<#note-0|¹> / list(다) / --- / list(하나 <#ref-0|↩>)",
            ),
            // A comment can separate a footnote from the code or list that follows.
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
            // Keep the return link outside the collapsible section.
            (
                "가[^a]\n\n[^a]: <details>\n\n    나\n\n    </details>\n\n다",
                "가<#note-0|¹> / 다 / --- / list(quote(나) / <#ref-0|↩>)",
            ),
            (
                "가[^a]\n\n> [^a]: <details>\n>\n>     나\n>\n>     </details>\n>\n\n다",
                "가<#note-0|¹> / quote() / 다 / --- / list(quote(나) / <#ref-0|↩>)",
            ),
            // The last line of code looks like a block quote marker.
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
            // The last line is too deeply indented to close the code block.
            (
                "가[^a]\n\n[^a]: ```\n    나\n        ```",
                "가<#note-0|¹> / --- / list(code(나\n    ```) / <#ref-0|↩>)",
            ),
            // Keep `2)` in the paragraph.
            (
                "가[^a]\n\n[^a]: 나\n    2)",
                "가<#note-0|¹> / --- / list(나 2) / <#ref-0|↩>)",
            ),
            // The next line starts a new list outside the footnote.
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: - <img src=a alt=\"나\">\n2. 다\n\n라",
                "가<#note-0|¹> / list(다) / 라 / --- / list(하나 <#ref-0|↩>)",
            ),
            // Undefined references, escaped references, and references in code stay literal.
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
            // Close the code block before inserting return links.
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
            // The next line stays outside the paragraph with the return link.
            (
                "[^a]:\n    ```\n    하나\n    ```\n가[^a]",
                "가<#note-0|¹> / --- / list(code(하나) / <#ref-0|↩>)",
            ),
            // Both footnotes end at the same offset.
            (
                "가[^a] 나[^b]\n\n[^a]:\n    ```\n    하나\n    ```\n\n    [^b]: 둘\n",
                "가<#note-0|¹> 나<#note-1|²> / --- / \
                 list(code(하나) / <#ref-0|↩>; 둘 <#ref-1|↩>)",
            ),
        ]);
        // Omit return links where Rune cannot parse them.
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

    /// Rune determines block boundaries before it hides comments.
    #[test]
    fn a_hidden_comment_still_separates_the_blocks_around_it() {
        let notes = "가<#note-0|¹> / code(다) / 라 / --- / list(하나 <#ref-0|↩>)";
        let cases = [
            ("- a\n<!-- -->\n- b", "list(a) / list(b)"),
            (
                "가[^x]\n\n- a\n<!-- -->\n- b\n\n[^x]: 하나",
                "가<#note-0|¹> / list(a) / list(b) / --- / list(하나 <#ref-0|↩>)",
            ),
            (
                "<details>\n<summary>Hello</summary>\n<!-- comment -->\n\nInside\n\n</details>",
                "quote(Hello / Inside)",
            ),
            (
                "가[^x]\n\n[^x]: 하나\n\n[^x]: 둘\n<!-- -->\n    다\n\n라",
                notes,
            ),
            ("가[^x]\n\n[^x]: 하나\n<!-- -->\n    다\n\n라", notes),
            (
                "Ref[^a]\n\n[^a]:\n        >>> 2 + 2\n        4\n        >>>",
                "Ref<#note-0|¹> / --- / list(code(>>> 2 + 2\n4\n>>>) / <#ref-0|↩>)",
            ),
            (
                "> - <img src=\"a.png\">\n2. Following text",
                "quote(list(image())) / list(Following text)",
            ),
        ];
        check(&cases);
        // Run the same cases with Windows line endings.
        for (source, expected) in cases {
            assert_eq!(simple(&source.replace('\n', "\r\n")), expected, "{source}");
        }
    }

    #[test]
    fn hides_only_comments() {
        check(&[
            (
                "앞<!--감춤-->뒤 `<!-- 코드 -->`",
                "앞뒤 <code><!-- 코드 --></code>",
            ),
            ("```html\n<!-- 코드 -->\n```", "code(<!-- 코드 -->)"),
            ("    <!-- 코드 -->", "code(<!-- 코드 -->)"),
            (
                "<pre>\n<!-- 예문 -->\n</pre>",
                "<pre>\n<!-- 예문 -->\n</pre>",
            ),
            ("\\<!-- 글 -->", "<!-- 글 -->"),
            // Keep the rest of the HTML block as literal text.
            ("<div>Visible text</div>", "<div>Visible text</div>"),
            (
                "<div>\n<!-- 가\n나 -->\n*다*\n</div>\n\n*라*",
                "<div>\n*다*\n</div> / <i>라</i>",
            ),
            ("<!-- 가 --># 나", "# 나"),
            ("<!-- 가 -->    나", "나"),
            ("<!-- 가\n\n나 -->\n다", "다"),
            ("# <!-- 가 --> 나 <!-- 다 -->", "h1(나)"),
            ("가 <!-- 나 -->\n다", "가 다"),
            ("<!-- 닫지 않은 주석", "<!-- 닫지 않은 주석"),
            // When we convert an image block to a paragraph, we also remove its comments.
            (
                "<p>\n<!-- 가 -->\n<img src=a alt=\"나\">\n<!-- 다 -->\n</p>",
                "image(나)",
            ),
            ("<!-- 가 --><img src=a alt=\"나\"> 다", "image(나) / 다"),
            // A tag in a comment starts no section.
            ("<!-- a > <details> -->\n\n가", "가"),
            ("<!--\n<details>\n-->\n\n가", "가"),
            (
                "<details><summary>가<!-- <b> --></summary>\n\n나\n\n</details>",
                "quote(가 / 나)",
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
            // Rune handles these cases without edits to the source.
            "~가~ <!-- 나 -->\n14. 다\n\n<!-- -->\n\n14. 라\n",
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
