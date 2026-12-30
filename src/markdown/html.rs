//! Apply [`super::gfm`] edits to the preview and choose images for the current theme.
//! Rune hides HTML comments and parses image tags. Source view and search use the original file.
use std::borrow::Cow;
use std::ops::Range;

use rune_kit::markdown::HtmlPicture;
use rune_markdown::Parser;

use super::details::Details;
use super::gfm;

#[derive(Default)]
pub(super) struct Preview {
    body: String,
    edits: Vec<Edit>,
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
        let mut preview = match has_tag || gfm::is_needed(source) {
            true => Self::changed(source),
            false => Self::default(),
        };
        // Skip the metadata lookup unless the source contains a possible opening tag.
        if has_details {
            preview.details = Details::new(preview.body(source), |range| {
                source.get(preview.original(range.start)..preview.original(range.end))
            });
        }
        preview
    }

    /// Scan the full document for edits. If none apply, the preview uses the original text.
    pub(super) fn changed(source: &str) -> Self {
        let mut reader = gfm::Reader::default();
        for (event, span) in Parser::new_ext(source, gfm::options()).into_offset_iter() {
            reader.read(&event, &span);
        }
        let mut preview = Self::default();
        let mut from = 0;
        for (original, text) in reader.finish() {
            preview.body.push_str(&source[from..original.start]);
            from = original.end;
            let start = preview.body.len();
            preview.body.push_str(&text);
            preview.edits.push(Edit {
                original,
                preview: start..preview.body.len(),
            });
        }
        if !preview.edits.is_empty() {
            preview.body.push_str(&source[from..]);
        }
        preview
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

/// Choose the first matching `<source>` in a `<picture>`. Use the `<img>` as a fallback.
/// Other image URLs pass through unchanged.
pub(super) fn image_source(source: &str, dark: bool) -> Cow<'_, str> {
    let Some(picture) = HtmlPicture::parse(source) else {
        return Cow::Borrowed(source);
    };
    let theme = match dark {
        true => "(prefers-color-scheme:dark)",
        false => "(prefers-color-scheme:light)",
    };
    let found = picture.sources.iter().find_map(|source| {
        let media: String = source.media.split_ascii_whitespace().collect();
        let is_for_theme = media.is_empty() || media.eq_ignore_ascii_case(theme);
        // Only a single URL, without density or width descriptors.
        let src = source.srcset.trim();
        let is_single = !src.is_empty() && !src.contains(',') && !src.contains(char::is_whitespace);
        (is_for_theme && is_single).then(|| src.to_owned())
    });
    Cow::Owned(found.unwrap_or(picture.src))
}

#[cfg(test)]
mod tests {
    use rune_kit::markdown::{Block, parse_with};

    use super::super::{Target, dialect, target};
    use super::*;
    use crate::source::Location;

    /// Return the dark and light image paths and the alt text for each image.
    fn images(doc: &str) -> Vec<(String, String, String)> {
        fn read(blocks: &[Block], found: &mut Vec<(String, String, String)>) {
            for block in blocks {
                match block {
                    Block::Image { src, alt, .. } => {
                        let file = |dark| image_source(src, dark).into_owned();
                        found.push((file(true), file(false), alt.clone()));
                    }
                    Block::Quote(inner) => read(inner, found),
                    Block::List { items, .. } => items.iter().for_each(|item| read(item, found)),
                    _ => {}
                }
            }
        }
        let mut found = Vec::new();
        read(
            &parse_with(Preview::new(doc).body(doc), dialect()),
            &mut found,
        );
        found
    }

    #[test]
    fn selects_the_first_matching_source_or_the_fallback() {
        for (sources, dark, light) in [
            (
                "<source media='(prefers-color-scheme: dark)' srcset='dark.png'>\n\
                 <source media='(prefers-color-scheme:dark)' srcset='later.png'>",
                "dark.png",
                "base.png",
            ),
            (
                "<source media='( PREFERS-color-scheme : light )' srcset=' light.png '>\
                 <source srcset=other.png>",
                "other.png",
                "light.png",
            ),
            // Skip sources with several candidates, without a URL or for another condition.
            (
                "<source srcset='a.png, b.png 2x'><source srcset='a.png 2x'><source srcset=''>\n\
                 <source media=print srcset=c.png><source media='(prefers-color-scheme: dark)'>",
                "base.png",
                "base.png",
            ),
        ] {
            let doc =
                format!("<picture>\n{sources}\n<img src=base.png alt=그림>\n</picture>\n\n가");
            let expected = (dark.to_owned(), light.to_owned(), "그림".to_owned());
            assert_eq!(images(&doc), [expected], "{doc}");
        }
        // A URL written in the document must never select a `<picture>` source.
        let written = "rune-picture:a.png||b.png";
        assert_eq!(image_source(written, true), "b.png");
        for doc in [
            format!("![]({written})"),
            format!("<img src='{written}'>"),
            format!("<picture><img src='{written}'></picture>"),
        ] {
            let found = images(&doc);
            assert_eq!(found[0].0, "rune-picture%3Aa.png||b.png", "{doc}");
            for folder in ["server:/project", "C:/project"] {
                let folder = Location::parse(folder.as_ref(), None);
                assert_eq!(target(&folder, &found[0].0), Target::Refused);
            }
        }
    }

    #[test]
    fn images_need_no_edits() {
        for doc in [
            "<!-- 가 -->\n<p>나 <img src=a.png> 다</p>\n\n<picture>\n<img src=b.png>\n</picture>",
            "<details>\n<summary>가</summary>\n<img src=a.png>\n</details>",
            "<pre>\n<img src=a.png>\n</pre>",
        ] {
            assert_eq!(Preview::new(doc).body(doc), doc);
        }
        // An edit before an image preserves the source offsets of later text.
        let doc = "$`a`$\n\n<img src=a.png alt=가>\n\n나";
        let preview = Preview::new(doc);
        let body = preview.body(doc);
        assert_eq!(body, "$a$\n\n<img src=a.png alt=가>\n\n나");
        for word in ["가", "나"] {
            let at = preview.original(body.find(word).unwrap());
            assert_eq!(at, doc.find(word).unwrap());
        }
    }

    #[test]
    fn keeps_the_same_image_policy_for_html_and_markdown() {
        let doc = r#"<picture>
<source media="(prefers-color-scheme: light)" srcset="https://example.org/a.png">
<source media="(prefers-color-scheme: dark)" srcset="//other/share/a.png">
<img alt="x" src="x.png">
</picture>"#;
        let folder = Location::parse("server:/project".as_ref(), None);
        let (dark, light, _) = images(doc).remove(0);
        assert_eq!(target(&folder, &dark), Target::Refused);
        assert_eq!(target(&folder, &light), Target::Web);
    }
}
