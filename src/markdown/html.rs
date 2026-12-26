//! Translate only comments and images in the rendered view. Source view and search
//! continue to use the file as read.
use std::fmt::Write;
use std::ops::Range;
use std::rc::Rc;

use rune_markdown::{Event, Options, Parser, Tag};

/// Keep attribute values out of Markdown link syntax. The image callback looks up
/// the actual source at draw time, so changing the theme needs no new parse.
const PREFIX: &str = "nunjari-image:";

#[derive(Default)]
pub(super) struct Preview {
    body: String,
    edits: Vec<Edit>,
    pub images: Rc<[Picture]>,
}

struct Edit {
    original: Range<usize>,
    preview: Range<usize>,
}

impl Preview {
    pub fn new(source: &str) -> Self {
        let mut result = Self::default();
        // Most documents need neither a second parse nor a copy of the source.
        if !source.split('<').skip(1).any(|s| {
            s.starts_with("!--") || s.get(..3).is_some_and(|n| n.eq_ignore_ascii_case("img"))
        }) {
            return result;
        }
        let mut images = Vec::new();
        let mut from = 0;
        let tags = html_ranges(source);
        for (i, span) in tags.iter().enumerate() {
            if span.start < from {
                continue;
            }
            let mut original = span.clone();
            let raw = &source[span.clone()];
            let image = if raw.starts_with("<!--") {
                None
            } else if let Some((pic, alt, end)) = picture(source, &tags[i..]) {
                original.end = end;
                Some((pic, alt))
            } else {
                continue;
            };
            result.body.push_str(&source[from..original.start]);
            let start = result.body.len();
            if let Some((pic, alt)) = image {
                result.body.push_str("![");
                for ch in alt.chars() {
                    if ch.is_ascii_punctuation() {
                        result.body.push('\\');
                    }
                    result.body.push(if ch.is_control() { ' ' } else { ch });
                }
                write!(result.body, "]({PREFIX}{})", images.len()).unwrap();
                images.push(pic);
            }
            from = original.end;
            result.edits.push(Edit {
                original,
                preview: start..result.body.len(),
            });
        }
        if !result.edits.is_empty() {
            result.body.push_str(&source[from..]);
        }
        result.images = images.into();
        result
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

/// Rune distinguishes HTML from escaped text, code spans and fenced code. It
/// emits whole blocks for raw HTML, so tokenize their contents separately.
fn html_ranges(source: &str) -> Vec<Range<usize>> {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut tags = Vec::new();
    for (event, span) in Parser::new_ext(source, options).into_offset_iter() {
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
            }
            _ => {}
        }
    }
    tags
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
