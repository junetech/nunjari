//! Convert HTML images and apply [`super::gfm`] edits to the preview. Rune hides HTML comments.
//! Source view and search use the original file.
use std::fmt::Write;
use std::iter::Peekable;
use std::ops::Range;
use std::rc::Rc;

use rune_markdown::{Event, Options, Parser, Tag, TagEnd};

use super::details::Details;
use super::gfm;

/// Keep attribute values out of Markdown link syntax. The image callback looks up
/// the actual source at draw time, so changing the theme needs no new parse.
const PREFIX: &str = "nunjari-image:";

/// Elements that only place an image or link it. Around an image, their tags are hidden.
const AROUND: [&str; 12] = [
    "a", "center", "div", "figure", "h1", "h2", "h3", "h4", "h5", "h6", "p", "span",
];

#[derive(Default)]
pub(super) struct Preview {
    body: String,
    edits: Vec<Edit>,
    pub images: Rc<[Picture]>,
    pub details: Details,
}

struct Edit {
    original: Range<usize>,
    preview: Range<usize>,
}

impl Preview {
    pub fn new(source: &str) -> Self {
        let has = |names: &[&str]| {
            source.split('<').skip(1).any(|s| {
                let starts = |name: &&str| {
                    s.get(..name.len())
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                };
                names.iter().any(starts)
            })
        };
        let has_details = has(&["details"]);
        // Escape these tags in table cells even when the opening tag is missing.
        let has_tag = has_details || has(&["/details", "summary", "/summary"]);
        // Most documents need neither a second parse nor a copy of the source.
        let mut preview = match has_tag || has(&["img"]) || gfm::is_needed(source) {
            true => Self::changed(source),
            false => Self::default(),
        };
        if has_details {
            preview.details = Details::new(preview.body(source), |range| {
                source.get(preview.original(range.start)..preview.original(range.end))
            });
        }
        preview
    }

    /// Scan the full document for edits. If none apply, the preview uses the original text.
    pub(super) fn changed(source: &str) -> Self {
        let Parts {
            tags,
            blocks,
            edits,
        } = read(source);
        let mut writer = Writer {
            source,
            from: 0,
            preview: Self::default(),
            images: Vec::new(),
        };
        let mut changes = hidden(source, &tags, blocks.len());
        changes.extend(edits.into_iter().map(|(span, t)| (span, Change::Text(t))));
        changes.sort_by_key(|(span, _)| (span.start, span.end));
        let mut changes = changes.into_iter().peekable();
        for block in &blocks {
            while let Some((span, change)) = changes.next_if(|c| c.0.start < block.span.start) {
                writer.copy(span.start);
                writer.change(span.end, change);
            }
            // A picture can end inside this block. Leave any trailing return links outside it.
            let last = block.lines.last().unwrap_or(&block.span);
            let end = last.start + source[last.clone()].trim_end().len();
            if writer.from < block.span.end
                && (writer.from > block.span.start
                    || changes.peek().is_some_and(|c| c.0.start < end))
            {
                writer.block(block, &mut changes);
            }
        }
        for (span, change) in changes {
            writer.copy(span.start);
            writer.change(span.end, change);
        }
        if !writer.preview.edits.is_empty() {
            writer.copy(source.len());
        }
        writer.preview.images = writer.images.into();
        writer.preview
    }

    pub fn body<'a>(&'a self, original: &'a str) -> &'a str {
        if self.edits.is_empty() {
            original
        } else {
            &self.body
        }
    }

    /// Translate Rune's byte offsets back to the file before looking up line numbers.
    pub fn original(&self, byte: usize) -> usize {
        let n = self
            .edits
            .partition_point(|edit| edit.preview.start <= byte);
        let Some(last) = self.edits[..n].last() else {
            return byte;
        };
        if byte < last.preview.end {
            return last.original.start;
        }
        last.original.end + (byte - last.preview.end)
    }
}

/// Replace an empty wrapper with a comment so Rune preserves the block boundary.
const EMPTY_BLOCK: &str = "<!-- -->";

/// Replacement for a source range in the preview.
enum Change<'a> {
    Nothing,
    /// A picture and its alternative text.
    Image(Picture, &'a str),
    Text(String),
}

struct Writer<'a> {
    source: &'a str,
    /// The source before this byte is written or hidden.
    from: usize,
    preview: Preview,
    images: Vec<Picture>,
}

/// Edits can overlap in unfinished documents. Apply each edit after the text already written.
impl Writer<'_> {
    fn copy(&mut self, to: usize) {
        if self.from < to {
            self.preview.body.push_str(&self.source[self.from..to]);
            self.from = to;
        }
    }

    fn replace(&mut self, to: usize, text: &str) {
        let to = to.max(self.from);
        if self.from == to && text.is_empty() {
            return;
        }
        let start = self.preview.body.len();
        self.preview.body.push_str(text);
        self.preview.edits.push(Edit {
            original: self.from..to,
            preview: start..self.preview.body.len(),
        });
        self.from = to;
    }

    fn change(&mut self, to: usize, change: Change) {
        let mut link = String::new();
        if let Change::Text(text) = change {
            link = text;
        } else if let Change::Image(pic, alt) = change {
            link.push_str("![");
            for ch in alt.chars() {
                if ch.is_ascii_punctuation() {
                    link.push('\\');
                }
                link.push(if ch.is_control() { ' ' } else { ch });
            }
            write!(link, "]({PREFIX}{})", self.images.len()).unwrap();
            self.images.push(pic);
        }
        self.replace(to, &link);
    }

    /// Markdown is not read inside an HTML block, so an image needs a paragraph instead.
    /// Escape the rest of the block, because its text is not Markdown.
    fn block<'a>(
        &mut self,
        block: &Block,
        changes: &mut Peekable<impl Iterator<Item = (Range<usize>, Change<'a>)>>,
    ) {
        let source = self.source;
        if self.from < block.span.start {
            self.copy(block.span.start);
        }
        let mut before = Before::Nothing;
        let mut at = self.from;
        let start = self.from;
        for line in &block.lines {
            // A comment or picture can end in a later line.
            at = at.max(line.start);
            while at < line.end {
                if let Some((span, change)) = changes.next_if(|c| c.0.start <= at) {
                    at = span.end;
                    match change {
                        Change::Nothing => {}
                        Change::Image(..) => {
                            let gap = self.gap(block, before, true);
                            self.replace(span.start, &gap);
                            self.change(span.end, change);
                            before = Before::Image;
                        }
                        // Return links for a footnote that ends with this block.
                        Change::Text(_) => self.change(span.end, change),
                    }
                    continue;
                }
                let ch = source[at..].chars().next().unwrap();
                if !ch.is_ascii_whitespace() {
                    let gap = self.gap(block, before, false);
                    // Keep plain spaces, so that they are copied and not changed.
                    if gap == " " && source[self.from..at].bytes().all(|b| b == b' ') {
                        self.copy(at);
                    } else {
                        self.replace(at, &gap);
                    }
                    let end = at + ch.len_utf8();
                    if ch.is_ascii_punctuation() {
                        // Not a backslash, because `\[` and `\(` start a formula.
                        self.replace(end, &format!("&#{};", u32::from(ch)));
                    } else {
                        self.copy(end);
                    }
                    before = Before::Text;
                } else if before == Before::Text || before == Before::Space {
                    before = match ch {
                        '\n' | '\r' => Before::Break,
                        _ => Before::Space,
                    };
                }
                at += ch.len_utf8();
            }
        }
        // Keep the final line break to separate neighboring blocks.
        let end = source[..block.span.end]
            .trim_end_matches(['\r', '\n'])
            .len();
        // Dropping the block can merge lists or extend a footnote into the next line.
        let has_picture_end = start > block.span.start;
        let is_empty = before == Before::Nothing && self.from == start && !has_picture_end;
        if self.from < end {
            self.replace(end, if is_empty { EMPTY_BLOCK } else { "" });
        }
        if has_picture_end || before != Before::Nothing {
            self.end_block(block, changes);
        }
    }

    /// An HTML block ends when its block quote, list item, or footnote ends. Insert a blank
    /// line if the replacement can continue past that boundary.
    fn end_block<'a>(
        &mut self,
        block: &Block,
        changes: &mut Peekable<impl Iterator<Item = (Range<usize>, Change<'a>)>>,
    ) {
        let next = block.span.end;
        let line = self.source[next..].lines().next().unwrap_or_default();
        // Use the parser's offset to distinguish quote markers from literal `>` in code.
        let marks = match &block.next {
            Some(part) if part.start < next + line.len() => {
                // A blank line between items can turn a tight list into a loose list.
                if part.is_next_item {
                    return;
                }
                &line[..part.start.saturating_sub(next)]
            }
            _ => &line[..line.len() - gfm::without_marks(line).len()],
        };
        if marks == line || !self.source[..next].ends_with('\n') {
            return;
        }
        while let Some((span, change)) = changes.next_if(|c| c.0.start < next) {
            self.copy(span.start);
            self.change(span.end, change);
        }
        self.copy(next);
        if self.from == next {
            self.replace(next, &format!("{marks}\n"));
        }
    }

    fn gap(&self, block: &Block, before: Before, is_image: bool) -> String {
        match before {
            Before::Nothing => {
                // An HTML block can follow a paragraph directly. A paragraph needs an empty line.
                let start = self.source[..block.span.start]
                    .rfind('\n')
                    .map_or(0, |i| i + 1);
                let marks = &self.source[start..block.span.start];
                let is_mark = |c: char| c == '>' || c.is_ascii_whitespace();
                let last = self.source[..start].lines().next_back();
                if marks.chars().all(is_mark) && last.is_some_and(|l| !l.chars().all(is_mark)) {
                    format!("\n{marks}")
                } else {
                    String::new()
                }
            }
            // Rune draws an image on a line of its own.
            Before::Break if !is_image => "\\\n".to_owned(),
            Before::Space if !is_image => " ".to_owned(),
            _ => String::new(),
        }
    }
}

/// What a block has in front of the next text or image.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    Nothing,
    Image,
    Text,
    Space,
    Break,
}

/// Find images and their enclosing tags. If we convert an HTML block to a paragraph,
/// remove its comments too. Otherwise their contents can start new Markdown blocks.
fn hidden<'a>(source: &'a str, tags: &[Tagged], blocks: usize) -> Vec<(Range<usize>, Change<'a>)> {
    let mut found = Vec::new();
    let mut comments = Vec::new();
    let mut is_paragraph = vec![false; blocks];
    let mut change = |tags: &[Tagged]| {
        for block in tags.iter().filter_map(|tag| tag.block) {
            is_paragraph[block] = true;
        }
    };
    // For each element, its open tags and the number of pictures before them.
    let mut open: [Vec<(usize, usize)>; AROUND.len()] = Default::default();
    let mut pictures = 0;
    let mut from = 0;
    for (i, tag) in tags.iter().enumerate() {
        if i < from {
            continue;
        }
        let span = &tag.span;
        let raw = &source[span.clone()];
        if raw.starts_with("<!--") {
            comments.push(tag);
        } else if let Some((pic, alt, count)) = picture(source, &tags[i..]) {
            from = i + count;
            change(&tags[i..from]);
            let end = tags[from - 1].span.end;
            found.push((span.start..end, Change::Image(pic, alt)));
            pictures += 1;
        } else {
            let name = raw.trim_matches(['<', '/', '>']).split_ascii_whitespace();
            let name = name.into_iter().next().unwrap_or_default();
            let Some(n) = AROUND.iter().position(|a| a.eq_ignore_ascii_case(name)) else {
                continue;
            };
            if !raw.starts_with("</") {
                open[n].push((i, pictures));
            } else if let Some((start, before)) = open[n].pop()
                && before < pictures
            {
                for i in [start, i] {
                    change(&tags[i..=i]);
                    found.push((tags[i].span.clone(), Change::Nothing));
                }
            }
        }
    }
    let comments = comments.into_iter();
    let comments = comments.filter(|tag| tag.block.is_some_and(|n| is_paragraph[n]));
    found.extend(comments.map(|tag| (tag.span.clone(), Change::Nothing)));
    found
}

/// A comment or tag.
struct Tagged {
    span: Range<usize>,
    /// Index of the enclosing HTML block, or `None` for inline HTML.
    block: Option<usize>,
}

struct Block {
    span: Range<usize>,
    /// The text of the block without the marks of the quotes and lists around it.
    lines: Vec<Range<usize>>,
    next: Option<Next>,
}

/// What follows an HTML block.
struct Next {
    start: usize,
    /// The next item belongs to a list that already contains the HTML block.
    is_next_item: bool,
}

struct Parts {
    tags: Vec<Tagged>,
    /// HTML blocks that can contain comments and tags.
    blocks: Vec<Block>,
    /// Edits from the Markdown parser.
    edits: Vec<gfm::Edit>,
}

/// Collect HTML tags and Markdown edits for the preview. Rune distinguishes HTML from
/// escaped text, code spans, and fenced code. Parse raw HTML blocks separately to find
/// individual tags.
fn read(source: &str) -> Parts {
    let mut reader = gfm::Reader::new(source);
    let mut tags = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    let mut is_behind_block = false;
    let mut events = Parser::new_ext(source, gfm::options()).into_offset_iter();
    while let Some((event, span)) = events.next() {
        reader.read(&event, &span);
        if is_behind_block && !matches!(event, Event::End(_)) {
            is_behind_block = false;
            if let Some(block) = blocks.last_mut() {
                block.next = Some(Next {
                    start: span.start,
                    // A new list emits a list start event before its first item.
                    is_next_item: matches!(event, Event::Start(Tag::Item)),
                });
            }
        }
        match event {
            Event::InlineHtml(_) => tags.push(Tagged { span, block: None }),
            Event::Start(Tag::HtmlBlock) => {
                let block = &source[span.clone()];
                let name = block
                    .trim_start()
                    .split([' ', '\n', '\t', '>'])
                    .next()
                    .unwrap_or_default();
                if matches!(
                    name.to_ascii_lowercase().as_str(),
                    "<pre" | "<script" | "<style" | "<textarea"
                ) {
                    continue;
                }
                for (part, local) in Parser::new_inline(block, Options::empty()).into_offset_iter()
                {
                    if let Event::InlineHtml(_) = part {
                        tags.push(Tagged {
                            span: span.start + local.start..span.start + local.end,
                            block: Some(blocks.len()),
                        });
                    }
                }
                let lines = events
                    .by_ref()
                    .take_while(|(e, _)| !matches!(e, Event::End(TagEnd::HtmlBlock)))
                    .map(|(_, range)| range)
                    .collect();
                blocks.push(Block {
                    span,
                    lines,
                    next: None,
                });
                is_behind_block = true;
            }
            _ => {}
        }
    }
    Parts {
        tags,
        blocks,
        edits: reader.finish(),
    }
}

/// Accept a standalone img, or a complete picture containing sources and one img. Return the
/// picture, its alternative text, and the number of its tags.
/// Never consume intervening prose or code on a missing or misplaced closing tag.
fn picture<'a>(source: &'a str, tags: &[Tagged]) -> Option<(Picture, &'a str, usize)> {
    let first = &tags[0].span;
    let tag = TagRef::read(&source[first.clone()])?;
    let mut pic = Picture::default();
    match tag.name.as_str() {
        "img" => {
            pic.fallback = tag.src?.to_owned();
            return Some((pic, tag.alt, 1));
        }
        "picture" => {}
        _ => return None,
    }
    let mut end = first.end;
    let mut alt = None;
    for (i, Tagged { span, .. }) in tags.iter().enumerate().skip(1) {
        if !source[end..span.start].trim().is_empty() {
            return None;
        }
        end = span.end;
        let raw = &source[span.clone()];
        if raw.starts_with("<!--") {
            continue;
        }
        let child = TagRef::read(raw)?;
        match child.name.as_str() {
            "source" if alt.is_none() => pic.add(&child),
            "img" if alt.is_none() => {
                pic.fallback = child.src?.to_owned();
                alt = Some(child.alt);
            }
            "/picture" => return Some((pic, alt?, i + 1)),
            _ => return None,
        }
    }
    None
}

#[derive(Default)]
pub(super) struct Picture {
    fallback: String,
    light: Option<String>,
    dark: Option<String>,
}

impl Picture {
    fn add(&mut self, tag: &TagRef) {
        let Some(src) = tag.srcset.map(str::trim) else {
            return;
        };
        // Only a single URL, without density or width descriptors.
        if src.is_empty() || src.contains(',') || src.contains(char::is_whitespace) {
            return;
        }
        let media = tag
            .media
            .split_ascii_whitespace()
            .collect::<String>()
            .to_ascii_lowercase();
        if matches!(media.as_str(), "" | "(prefers-color-scheme:dark)") {
            self.dark.get_or_insert_with(|| src.to_owned());
        }
        if matches!(media.as_str(), "" | "(prefers-color-scheme:light)") {
            self.light.get_or_insert_with(|| src.to_owned());
        }
    }

    pub fn source<'a>(images: &'a [Self], link: &'a str, dark: bool) -> &'a str {
        let index = link
            .strip_prefix(PREFIX)
            .and_then(|s| s.parse::<usize>().ok());
        let Some(pic) = index.and_then(|i| images.get(i)) else {
            return link;
        };
        let chosen = if dark { &pic.dark } else { &pic.light };
        chosen.as_deref().unwrap_or(&pic.fallback)
    }
}

/// Rune already matched the complete tag, including any '>' inside quoted attributes.
#[derive(Default)]
struct TagRef<'a> {
    name: String,
    alt: &'a str,
    src: Option<&'a str>,
    media: &'a str,
    srcset: Option<&'a str>,
}

impl<'a> TagRef<'a> {
    fn read(raw: &'a str) -> Option<Self> {
        let inner = raw.strip_prefix('<')?.strip_suffix('>')?.trim_end();
        let end = inner.find(char::is_whitespace).unwrap_or(inner.len());
        let name = inner[..end].trim_end_matches('/').to_ascii_lowercase();
        let mut tag = Self {
            name,
            ..Self::default()
        };
        let mut rest = inner[end..].trim_start();
        while !rest.is_empty() && rest != "/" {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '=')
                .unwrap_or(rest.len());
            let key = &rest[..end];
            if key.is_empty() {
                return None;
            }
            rest = rest[end..].trim_start();
            let Some(value) = rest.strip_prefix('=') else {
                continue;
            };
            rest = value.trim_start();
            let val;
            if let Some(quote @ ('\'' | '"')) = rest.chars().next() {
                (val, rest) = rest[1..].split_once(quote)?;
            } else {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                (val, rest) = rest.split_at(end);
            }
            match key.to_ascii_lowercase().as_str() {
                "src" => tag.src = Some(val.trim()),
                "alt" => tag.alt = val,
                "srcset" => tag.srcset = Some(val),
                "media" => tag.media = val,
                _ => {}
            }
            rest = rest.trim_start();
        }
        Some(tag)
    }
}

#[cfg(test)]
mod tests {
    use rune_kit::markdown::parse_with;

    use super::super::dialect;
    use super::*;

    #[test]
    fn comments_and_images_do_not_change_examples_or_source_locations() {
        let doc = "<!-- remove\n\nthis -->\n\n그림 <IMG ALT='a ](x)' src=\"a b.png\">\n\n앞<!--감춤-->뒤\n\n`<!-- stay -->`\n\n```html\n<img src=x>\n<!-- keep -->\n```\n";
        let preview = Preview::new(doc);
        let body = preview.body(doc);
        // The preview keeps the comments until Rune renders it.
        assert!(body.contains("<!-- remove\n\nthis -->\n"), "{body}");
        assert!(body.contains("앞<!--감춤-->뒤"), "{body}");
        let shown = format!("{:?}", parse_with(body, dialect()));
        assert!(!shown.contains("remove"), "{shown}");
        assert!(shown.contains("앞뒤"), "{shown}");
        assert!(shown.contains("<!-- stay -->"), "{shown}");
        assert!(shown.contains("<!-- keep -->"), "{shown}");
        assert!(body.contains("`<!-- stay -->`"));
        assert!(body.contains("<img src=x>\n<!-- keep -->"));
        assert_eq!(preview.images.len(), 1);
        assert_eq!(preview.images[0].fallback, "a b.png");
        for word in ["그림", "앞", "뒤", "stay", "keep"] {
            assert_eq!(
                preview.original(body.find(word).unwrap()),
                doc.find(word).unwrap()
            );
        }
    }

    #[test]
    fn selects_the_first_matching_source_or_the_fallback() {
        let doc = "<picture>\n <source media='(prefers-color-scheme: dark)' srcset='dark.png'>\n<source media='(prefers-color-scheme:dark)' srcset='later.png'>\n<img src=base.png alt=icon>\n</picture>\n\n# title";
        let preview = Preview::new(doc);
        assert_eq!(preview.body(doc), "![icon](nunjari-image:0)\n\n# title");
        assert_eq!(
            Picture::source(&preview.images, "nunjari-image:0", true),
            "dark.png"
        );
        assert_eq!(
            Picture::source(&preview.images, "nunjari-image:0", false),
            "base.png"
        );
        assert_eq!(
            Picture::source(&preview.images, "normal.png", false),
            "normal.png"
        );
    }

    #[test]
    fn hides_the_tags_around_an_image() {
        let image = "![logo](nunjari-image:0)";
        for (doc, expected) in [
            (
                "<p align=\"center\">\n    <img src=a alt=logo width=200>\n</p>\n\nEnd",
                "IMAGE\n\nEnd",
            ),
            (
                "<div><a href=\"https://example.org\">\n<picture>\n<img src=a alt=logo>\n</picture>\n</a></div>",
                "IMAGE",
            ),
            ("<H1><img src=a alt=logo> Name</H1>\n", "IMAGEName\n"),
            (
                "See <a href=x><img src=a alt=logo></a> end",
                "See IMAGE end",
            ),
            (
                "<div>\n\n<img src=a alt=logo>\n\n# Title\n\n</div>",
                "<!-- -->\n\nIMAGE\n\n# Title\n\n<!-- -->",
            ),
            // The image does not join the paragraph above it or leave the quote or list.
            ("text\n<p><img src=a alt=logo></p>", "text\n\nIMAGE"),
            (
                "> text\n> <p>\n> <img src=a alt=logo>\n> </p>\n",
                "> text\n> \n> IMAGE\n",
            ),
            (
                "- a\n\n  <p>\n  <img src=a alt=logo>\n  </p>\n- b",
                "- a\n\n  IMAGE\n- b",
            ),
            // End the quote before the next line. Keep adjacent list items together.
            ("> <img src=a alt=logo>\nnext", "> IMAGE\n\nnext"),
            ("> > <img src=a alt=logo>\n> next", "> > IMAGE\n> \n> next"),
            (
                "> <p>text<!-- c --><img src=a alt=logo>\nnext",
                "> <p>textIMAGE\n\nnext",
            ),
            ("> <p>text<!-- c -->\nnext", "> <p>text<!-- c -->\nnext"),
            ("- <img src=a alt=logo>\n- next", "- IMAGE\n- next"),
            ("1. <img src=a alt=logo>\n2. next", "1. IMAGE\n2. next"),
            // Other tags, and tags that are not a pair around the image.
            (
                "<details>\n<img src=a alt=logo>\n</details>",
                "<details>IMAGE</details>",
            ),
            ("<p>one</p> <img src=a alt=logo>", "<p>one</p>IMAGE"),
            ("Use <p>. <img src=a alt=logo>", "Use <p>. IMAGE"),
        ] {
            let preview = Preview::new(doc);
            let body = decoded(preview.body(doc));
            assert_eq!(body, expected.replace("IMAGE", image), "{doc}");
        }
    }

    /// The text without the character references for punctuation.
    fn decoded(body: &str) -> String {
        let mut text = body.to_owned();
        for c in (0..128u8)
            .map(char::from)
            .filter(char::is_ascii_punctuation)
        {
            text = text.replace(&format!("&#{};", u32::from(c)), &c.to_string());
        }
        text
    }

    #[test]
    fn does_not_read_the_rest_of_an_html_block_as_markdown() {
        for (doc, expected) in [
            ("<!-- c --><img src=a># Title", "IMAGE# Title"),
            ("<!-- c -->    text<img src=a>", "textIMAGE"),
            (
                "<!-- a\n\n`b` [c](d)\n\ne --> f <img src=a>\n\ng",
                "fIMAGE\n\ng",
            ),
            (
                "<section>\n<!-- c\nd -->\n    *a*  <b>b</b>\n1. [e](f)\n<img src=a></section>\n\n*g*",
                "<section>\\\n*a*  <b>b</b>\\\n1. [e](f)IMAGE</section>\n\n*g*",
            ),
        ] {
            let image = "![](nunjari-image:0)";
            let preview = Preview::new(doc);
            let body = preview.body(doc);
            assert_eq!(decoded(body), expected.replace("IMAGE", image), "{doc}");
            // HTML text contains no Markdown formatting.
            let html = body.split("\n\n").next().unwrap().replace(image, "");
            assert!(!html.contains(['*', '[', '<', '`']), "{body}");
            // Every letter leads back to itself in the file.
            let link = body.find(image).unwrap();
            let link = link..link + image.len();
            let letters = body.char_indices().filter(|c| c.1.is_alphabetic());
            for (i, c) in letters.filter(|c| !link.contains(&c.0)) {
                assert!(doc[preview.original(i)..].starts_with(c), "{doc}: {i}");
            }
        }
    }

    #[test]
    fn leaves_unrelated_text_and_code_alone() {
        for doc in [
            "<pre>\n<!-- example -->\n<img src=sample>\n</pre>",
            "<script>const s = '<img src=x>';</script>",
            r"\<img src=x> and \<!-- comment -->",
            "    <img src=image.png>\n    <!-- not a comment -->",
            "<!-- no closing delimiter",
            "<details>text</details>",
            // Rune hides these comments and preserves block boundaries.
            "- a\n<!-- -->\n- b\n\n<div>\n<!-- c\nd -->\n    *a*\n</div>",
        ] {
            assert_eq!(Preview::new(doc).body(doc), doc);
        }
        let doc = "<picture>\n\nDo not hide this.\n\n<img src=a>\n</picture>";
        assert!(Preview::new(doc).body(doc).contains("Do not hide this."));
    }

    #[test]
    fn keeps_the_same_image_policy_for_html_and_markdown() {
        use super::super::{Target, target};
        use crate::source::Location;

        let doc = r#"<picture>
<source media="(prefers-color-scheme: light)" srcset="https://example.org/a.png">
<source media="(prefers-color-scheme: dark)" srcset="//other/share/a.png">
<img alt="x" src="x.png">
</picture>"#;
        let preview = Preview::new(doc);
        let folder = Location::parse("server:/project".as_ref(), None);
        let image = |dark| {
            target(
                &folder,
                Picture::source(&preview.images, "nunjari-image:0", dark),
            )
        };
        assert_eq!(image(true), Target::Refused);
        assert_eq!(image(false), Target::Web);
    }
}
