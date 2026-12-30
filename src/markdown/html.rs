//! Transform HTML comments and images only for the rendered view, and make the edits of
//! [`super::gfm`]. Source view and search use the original file.
use std::fmt::Write;
use std::iter::Peekable;
use std::ops::Range;
use std::rc::Rc;

use rune_markdown::{Event, Options, Parser, Tag, TagEnd};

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
    /// Rune also reads `<details>` as a quote. For each quote in document order, the number of
    /// its `<details>` element, if it is one. Empty if the document has no such elements.
    pub quotes: Vec<Option<usize>>,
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
        // Most documents need neither a second parse nor a copy of the source.
        let mut preview = match has(&["!--", "img"]) || gfm::is_needed(source) {
            true => Self::changed(source),
            false => Self::default(),
        };
        if has(&["details"]) {
            preview.quotes = quotes(preview.body(source));
        }
        preview
    }

    fn changed(source: &str) -> Self {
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
        let mut changes = hidden(source, &tags);
        changes.extend(edits.into_iter().map(|(span, t)| (span, Change::Text(t))));
        changes.sort_by_key(|(span, _)| (span.start, span.end));
        let mut changes = changes.into_iter().peekable();
        for block in &blocks {
            while let Some((span, change)) = changes.next_if(|c| c.0.start < block.span.start) {
                writer.copy(span.start);
                writer.change(span.end, change);
            }
            // The last picture can end in this block.
            if writer.from < block.span.end
                && (writer.from > block.span.start
                    || changes.peek().is_some_and(|c| c.0.start < block.span.end))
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

/// What the rendered view shows instead of a part of the source.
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

impl Writer<'_> {
    fn copy(&mut self, to: usize) {
        self.preview.body.push_str(&self.source[self.from..to]);
        self.from = to;
    }

    fn replace(&mut self, to: usize, text: &str) {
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
        for line in &block.lines {
            // A comment or picture can end in a later line.
            at = at.max(line.start);
            while at < line.end {
                if let Some((span, change)) = changes.next_if(|c| c.0.start <= at) {
                    at = span.end;
                    if let Change::Image(..) = change {
                        let gap = self.gap(block, before, true);
                        self.replace(span.start, &gap);
                        self.change(span.end, change);
                        before = Before::Image;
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
        if self.from < end {
            self.replace(end, "");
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

/// Comments, pictures, and the tags around pictures.
fn hidden<'a>(source: &'a str, tags: &[Range<usize>]) -> Vec<(Range<usize>, Change<'a>)> {
    let mut found = Vec::new();
    // For each element, its open tags and the number of pictures before them.
    let mut open: [Vec<(Range<usize>, usize)>; AROUND.len()] = Default::default();
    let mut pictures = 0;
    let mut from = 0;
    for (i, span) in tags.iter().enumerate() {
        if span.start < from {
            continue;
        }
        let raw = &source[span.clone()];
        if raw.starts_with("<!--") {
            found.push((span.clone(), Change::Nothing));
        } else if let Some((pic, alt, end)) = picture(source, &tags[i..]) {
            found.push((span.start..end, Change::Image(pic, alt)));
            pictures += 1;
            from = end;
        } else {
            let name = raw.trim_matches(['<', '/', '>']).split_ascii_whitespace();
            let name = name.into_iter().next().unwrap_or_default();
            let Some(n) = AROUND.iter().position(|a| a.eq_ignore_ascii_case(name)) else {
                continue;
            };
            if !raw.starts_with("</") {
                open[n].push((span.clone(), pictures));
            } else if let Some((start, before)) = open[n].pop()
                && before < pictures
            {
                found.push((start, Change::Nothing));
                found.push((span.clone(), Change::Nothing));
            }
        }
    }
    found
}

struct Block {
    span: Range<usize>,
    /// The text of the block without the marks of the quotes and lists around it.
    lines: Vec<Range<usize>>,
}

/// For each quote in the text that Rune reads, the number of its `<details>` element, if it is one.
fn quotes(body: &str) -> Vec<Option<usize>> {
    let mut quotes = Vec::new();
    let mut details = 0;
    let mut is_in_note = false;
    for event in Parser::new_ext(body, options()) {
        match event {
            Event::Start(Tag::FootnoteDefinition(_)) => is_in_note = true,
            Event::End(TagEnd::FootnoteDefinition) => is_in_note = false,
            // Rune moves the footnotes behind the other blocks.
            Event::Start(Tag::BlockQuote(_)) if !is_in_note => quotes.push(None),
            Event::Html(html) | Event::InlineHtml(html) => {
                for tag in html.split('<').skip(1) {
                    let name = tag.split(['>', ' ', '\t', '\r', '\n']).next();
                    if name.is_some_and(|n| n.eq_ignore_ascii_case("details")) {
                        if !is_in_note {
                            quotes.push(Some(details));
                        }
                        details += 1;
                    }
                }
            }
            _ => {}
        }
    }
    quotes
}

struct Parts {
    /// Comments and tags.
    tags: Vec<Range<usize>>,
    /// The HTML blocks they can be in.
    blocks: Vec<Block>,
    /// The edits outside HTML.
    edits: Vec<gfm::Edit>,
}

fn options() -> Options {
    let options = gfm::OPTIONS.into_iter();
    options.fold(Options::empty(), |all, option| all | option)
}

/// Finds the parts of a document that the rendered view changes. Rune distinguishes HTML from
/// escaped text, code spans and fenced code. It emits whole blocks for raw HTML, so tokenize
/// their contents separately.
fn read(source: &str) -> Parts {
    let mut reader = gfm::Reader::new(source);
    let mut tags = Vec::new();
    let mut blocks = Vec::new();
    let mut events = Parser::new_ext(source, options()).into_offset_iter();
    while let Some((event, span)) = events.next() {
        reader.read(&event, &span);
        match event {
            Event::InlineHtml(_) => tags.push(span),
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
                        tags.push(span.start + local.start..span.start + local.end);
                    }
                }
                let lines = events
                    .by_ref()
                    .take_while(|(e, _)| !matches!(e, Event::End(TagEnd::HtmlBlock)))
                    .map(|(_, range)| range)
                    .collect();
                blocks.push(Block { span, lines });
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

/// Accept a standalone img, or a complete picture containing sources and one img.
/// Never consume intervening prose or code on a missing or misplaced closing tag.
fn picture<'a>(source: &'a str, tags: &[Range<usize>]) -> Option<(Picture, &'a str, usize)> {
    let first = &tags[0];
    let tag = TagRef::read(&source[first.clone()])?;
    let mut pic = Picture::default();
    match tag.name.as_str() {
        "img" => {
            pic.fallback = tag.src?.to_owned();
            return Some((pic, tag.alt, first.end));
        }
        "picture" => {}
        _ => return None,
    }
    let mut end = first.end;
    let mut alt = None;
    for span in &tags[1..] {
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
            "/picture" => return Some((pic, alt?, end)),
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
    use super::*;

    #[test]
    fn comments_and_images_do_not_change_examples_or_source_locations() {
        let doc = "<!-- remove\n\nthis -->\n\n그림 <IMG ALT='a ](x)' src=\"a b.png\">\n\n앞<!--감춤-->뒤\n\n`<!-- stay -->`\n\n```html\n<img src=x>\n<!-- keep -->\n```\n";
        let preview = Preview::new(doc);
        let body = preview.body(doc);
        assert!(!body.contains("remove"), "{body}");
        assert!(body.contains("앞뒤"), "{body}");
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
                "\n\nIMAGE\n\n# Title\n\n",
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
            ("<!-- c --># Title", "# Title"),
            ("<!-- c -->    text", "text"),
            ("<!-- a\n\n`b` [c](d)\n\ne --> f\n\ng", "f\n\ng"),
            (
                "<div>\n<!-- c\nd -->\n    *a*  <b>b</b>\n1. [e](f)\n</div>\n\n*g*",
                "<div>\\\n*a*  <b>b</b>\\\n1. [e](f)\\\n</div>\n\n*g*",
            ),
        ] {
            let preview = Preview::new(doc);
            let body = preview.body(doc);
            assert_eq!(decoded(body), expected, "{doc}");
            // HTML text contains no Markdown formatting.
            let html = body.split("\n\n").next().unwrap();
            assert!(!html.contains(['*', '[', '<', '`']), "{body}");
            // Every letter leads back to itself in the file.
            for (i, c) in body.char_indices().filter(|c| c.1.is_alphabetic()) {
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
        ] {
            assert_eq!(Preview::new(doc).body(doc), doc);
        }
        let doc = "<picture>\n\nDo not hide this.\n\n<img src=a>\n</picture>";
        assert!(Preview::new(doc).body(doc).contains("Do not hide this."));
    }

    #[test]
    fn numbers_the_details_elements_among_the_quotes() {
        for (doc, expected) in [
            ("> a\n\ntext <b>b</b>", vec![]),
            (
                "> a\n\n<details>\n\nb\n\n</details>\n\n> c\n>\n> <DETAILS open>\n>\n> > d",
                vec![None, Some(0), None, Some(1), None],
            ),
            ("`<details>`\n\n    <details>\n\n> a", vec![None]),
            // The rendered view shows the tags of the first block as text.
            (
                "<details><img src=a></details>\n\n<details>\n\nb\n\n</details>",
                vec![Some(0)],
            ),
            // The footnote is behind the last quote.
            (
                "a[^a]\n\n[^a]: b\n\n    > c\n\n    <details>\n\nd\n\n<details>\n\ne",
                vec![Some(1)],
            ),
        ] {
            assert_eq!(Preview::new(doc).quotes, expected, "{doc}");
        }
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
