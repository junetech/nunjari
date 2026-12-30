//! Adapt GitHub Flavored Markdown syntax for Rune's preview without changing the source.
use std::collections::HashMap;
use std::ops::Range;

use rune_markdown::{Event, Options, Tag, TagEnd, normalize_label};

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
        Options::FOOTNOTES_AFTER_EXCLAMATION,
        Options::ENABLE_MATH,
    ];
    let options = options.into_iter();
    options.fold(Options::empty(), |all, option| all | option)
}

/// Source byte range and replacement text for the preview.
pub(super) type Edit = (Range<usize>, String);

/// Look for signs that the preview needs Markdown edits.
pub(super) fn is_needed(source: &str) -> bool {
    source.contains("$`")
}

/// Strip indentation and block quote markers from the start of a line.
pub(super) fn without_marks(line: &str) -> &str {
    line.trim_start_matches([' ', '\t', '>'])
}

/// Collect preview edits for math and HTML tags in table cells. Rune handles footnote links.
#[derive(Default)]
pub(super) struct Reader {
    edits: Vec<Edit>,
    is_in_table: bool,
}

impl Reader {
    pub fn read(&mut self, event: &Event, span: &Range<usize>) {
        match event {
            Event::Start(Tag::Table(_)) => self.is_in_table = true,
            Event::End(TagEnd::Table) => self.is_in_table = false,
            // Escape these tags so Rune keeps the rest of the table cell.
            Event::InlineHtml(tag) if self.is_in_table => {
                let name = tag.trim_start_matches(['<', '/']);
                let name = name.split(|c: char| !c.is_ascii_alphanumeric()).next();
                let is_it = |other| name.is_some_and(|n| n.eq_ignore_ascii_case(other));
                if is_it("details") || is_it("summary") {
                    self.edits.push((span.start..span.start, "\\".to_owned()));
                }
            }
            // Rune expects inline math without backticks inside the dollar signs.
            Event::InlineMath(math) => {
                if let Some(math) = math.strip_prefix('`').and_then(|m| m.strip_suffix('`')) {
                    self.edits
                        .push((span.clone(), format!("${}$", math.trim())));
                }
            }
            _ => {}
        }
    }

    /// Return edits in source order.
    pub fn finish(self) -> Vec<Edit> {
        self.edits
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

#[cfg(test)]
mod tests {
    use rune_kit::markdown::{Block, FootnoteLink, Inline, Style, parse_cached_with};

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
                    let address = link.map_or("", |link| &link.2);
                    let name = match FootnoteLink::parse(address) {
                        Some(FootnoteLink::Note { note, reference }) => {
                            format!("#note-{note}.{reference}")
                        }
                        Some(FootnoteLink::Reference { note, reference }) => {
                            format!("#ref-{note}.{reference}")
                        }
                        None => address.to_owned(),
                    };
                    starts.push((start, format!("<{name}|")));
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

    /// Strip the spacing and direction markers around inline code.
    fn simple(source: &str) -> String {
        shown(source).replace(['\u{2066}', '\u{2069}', '\u{202f}'], "")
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
                "table(가; 나<#note-1.1|¹><details>다</details>) / --- / list(라 <#ref-1.1|↩>)",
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
                "가<#note-1.1|¹> 나<#note-2.1|²> 다<#note-1.2|¹> / --- / \
                 list(둘 <#ref-1.1|↩> <#ref-1.2|↩²>; 하나 <#ref-2.1|↩>; 셋)",
            ),
            // The return link goes at the end of the last paragraph.
            (
                "가[^1]\n\n[^1]: 하나\n\n    둘\n",
                "가<#note-1.1|¹> / --- / list(하나 / 둘 <#ref-1.1|↩>)",
            ),
            (
                "가![^a] 나\\![^a]\n\n[^A]: 하나",
                "가!<#note-1.1|¹> 나!<#note-1.2|¹> / --- / list(하나 <#ref-1.1|↩> <#ref-1.2|↩²>)",
            ),
            (
                "가[^한글.1]\n\n[^한글.1]: 하나",
                "가<#note-1.1|¹> / --- / list(하나 <#ref-1.1|↩>)",
            ),
            // Ignore duplicate definitions and any references inside them.
            (
                "가[^a]\n\n[^a]: 하나[^b]\n[^a]: 둘[^b]\n[^b]: 셋",
                "가<#note-1.1|¹> / --- / list(하나<#note-2.1|²> <#ref-1.1|↩>; 셋 <#ref-2.1|↩>)",
            ),
            (
                "```\n![^a]\n```\n\n가[^a]\n\n[^a]: 하나",
                "code(![^a]) / 가<#note-1.1|¹> / --- / list(하나 <#ref-1.1|↩>)",
            ),
            // Unclosed HTML comment.
            (
                "가[^a]\n\n> [^a]: <!--\n> ",
                "가<#note-1.1|¹> / quote() / --- / list(<!-- / <#ref-1.1|↩>)",
            ),
            // The line after the image belongs to the document body.
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: <img src=a alt=\"나\">\n다",
                "가<#note-1.1|¹> / 다 / --- / list(하나 <#ref-1.1|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: <img src=a alt=\"나\">\n14. 다",
                "가<#note-1.1|¹> / list(다) / --- / list(하나 <#ref-1.1|↩>)",
            ),
            // A comment can separate a footnote from the code or list that follows.
            (
                "가[^a]\n\n[^a]: 하나\n<!-- -->\n    나\n\n다",
                "가<#note-1.1|¹> / code(나) / 다 / --- / list(하나 <#ref-1.1|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: 둘\n<!-- -->\n    나\n\n다",
                "가<#note-1.1|¹> / code(나) / 다 / --- / list(하나 <#ref-1.1|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: 하나\n- <!-- -->\n\n  나",
                "가<#note-1.1|¹> / list(나) / --- / list(하나 <#ref-1.1|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: 하나\n\n- 나\n<!-- -->\n    [^a]: 다",
                "가<#note-1.1|¹> / list(나) / code([^a]: 다) / --- / list(하나 <#ref-1.1|↩>)",
            ),
            // Keep the return link outside the collapsible section.
            (
                "가[^a]\n\n[^a]: <details>\n\n    나\n\n    </details>\n\n다",
                "가<#note-1.1|¹> / 다 / --- / list(quote(나) / <#ref-1.1|↩>)",
            ),
            (
                "가[^a]\n\n> [^a]: <details>\n>\n>     나\n>\n>     </details>\n>\n\n다",
                "가<#note-1.1|¹> / quote() / 다 / --- / list(quote(나) / <#ref-1.1|↩>)",
            ),
            // The last line of code looks like a block quote marker.
            (
                "가[^a]\n\n[^a]:\n        >>> 2 + 2\n        4\n        >>>",
                "가<#note-1.1|¹> / --- / list(code(>>> 2 + 2\n4\n>>>) / <#ref-1.1|↩>)",
            ),
            (
                "가[^a]\n\n> [^a]:\n>         >>> 2\n>         >\n>\n\n나",
                "가<#note-1.1|¹> / quote() / 나 / --- / list(code(>>> 2\n>) / <#ref-1.1|↩>)",
            ),
            (
                "가[^a]\n\n[^a]: ```\n    >>> 2\n    >",
                "가<#note-1.1|¹> / --- / list(code(>>> 2\n>) / <#ref-1.1|↩>)",
            ),
            // The last line is too deeply indented to close the code block.
            (
                "가[^a]\n\n[^a]: ```\n    나\n        ```",
                "가<#note-1.1|¹> / --- / list(code(나\n    ```) / <#ref-1.1|↩>)",
            ),
            // `2)` stays in the paragraph, and so does the return link.
            (
                "가[^a]\n\n[^a]: 나\n    2)",
                "가<#note-1.1|¹> / --- / list(나 2) <#ref-1.1|↩>)",
            ),
            // Keep the reference in a paragraph until the table has a delimiter row.
            (
                "[^a]: 하나\n\n가[^a]\n\n| 나[^a] | 다 |",
                "가<#note-1.1|¹> / | 나<#note-1.2|¹> | 다 | / --- / \
                 list(하나 <#ref-1.1|↩> <#ref-1.2|↩²>)",
            ),
            (
                "[^a]: 하나\n\n가[^a]\n\n| 나[^a] | 다 |\n| --- | --",
                "가<#note-1.1|¹> / table(나<#note-1.2|¹> | 다) / --- / \
                 list(하나 <#ref-1.1|↩> <#ref-1.2|↩²>)",
            ),
            // The next line starts a new list outside the footnote.
            (
                "가[^a]\n\n[^a]: 하나\n\n[^a]: - <img src=a alt=\"나\">\n2. 다\n\n라",
                "가<#note-1.1|¹> / list(다) / 라 / --- / list(하나 <#ref-1.1|↩>)",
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
            // The file has no closing fence.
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
                        "" => "<#ref-1.1|↩>)",
                        _ => "<#ref-1.1|↩> <#ref-1.2|↩²>)",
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
                "가<#note-1.1|¹> / --- / list(code(하나) / <#ref-1.1|↩>)",
            ),
            // Both footnotes end at the same offset.
            (
                "가[^a] 나[^b]\n\n[^a]:\n    ```\n    하나\n    ```\n\n    [^b]: 둘\n",
                "가<#note-1.1|¹> 나<#note-2.1|²> / --- / \
                 list(code(하나) / <#ref-1.1|↩>; 둘 <#ref-2.1|↩>)",
            ),
        ]);
        // The return link follows the block even if the source leaves it open.
        check(&[
            (
                "가[^a] 나[^b]\n\n[^a]: [^b]: ```\n    하나",
                "가<#note-1.1|¹> 나<#note-2.1|²> / --- / list(하나 <#ref-1.1|↩>; code() / <#ref-2.1|↩>)",
            ),
            (
                "가[^a]\n\n[^a]:\n    <pre>\n    하나",
                "가<#note-1.1|¹> / --- / list(<pre>\n하나 / <#ref-1.1|↩>)",
            ),
        ]);
    }

    /// Rune determines block boundaries before it hides comments.
    #[test]
    fn a_hidden_comment_still_separates_the_blocks_around_it() {
        let notes = "가<#note-1.1|¹> / code(다) / 라 / --- / list(하나 <#ref-1.1|↩>)";
        let cases = [
            ("- a\n<!-- -->\n- b", "list(a) / list(b)"),
            (
                "가[^x]\n\n- a\n<!-- -->\n- b\n\n[^x]: 하나",
                "가<#note-1.1|¹> / list(a) / list(b) / --- / list(하나 <#ref-1.1|↩>)",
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
                "Ref<#note-1.1|¹> / --- / list(code(>>> 2 + 2\n4\n>>>) / <#ref-1.1|↩>)",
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
            "가[^a] ![^b]\n\n[^a]:\n        >>> 나\n        >>>\n[^b]: ~~~\n    다\n    >\n",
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
