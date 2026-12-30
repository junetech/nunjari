//! Number `<details>` sections in Rune's display order and match them across file revisions.
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use rune_markdown::{Event, Options, Parser, Tag};

use super::gfm;

#[derive(Default)]
pub(super) struct Details {
    /// Rune treats `<details>` sections as block quotes. In display order, store the section
    /// number for each `<details>` and `None` for each ordinary quote. Empty without a scan.
    pub quotes: Vec<Option<usize>>,
    /// Sections indexed by number.
    sections: Vec<Section>,
}

#[derive(Default)]
struct Section {
    /// The text of the `<summary>` element.
    name: String,
    /// Hash of the section's source text, or `None` if its source range is unknown.
    text: Option<u64>,
}

impl Details {
    /// Parse the same text as Rune. `source` maps a range in the preview to the original text.
    pub fn new<'a>(body: &str, source: impl Fn(Range<usize>) -> Option<&'a str>) -> Self {
        let mut details = Details::default();
        let hash = |range| {
            let mut hasher = DefaultHasher::new();
            source(range)?.hash(&mut hasher);
            Some(hasher.finish())
        };
        // Rune uses different math rules and can recognize tags between dollar signs.
        let options = gfm::options() - Options::ENABLE_MATH;
        let events = Parser::new_ext(body, options).into_offset_iter();
        // Parse the body and each footnote separately, as Rune does. A closing tag in one
        // part cannot close a section in another.
        for part in gfm::parts_in_shown_order(events) {
            // Section number and start offset for each open tag.
            let mut open: Vec<(usize, usize)> = Vec::new();
            let mut end = 0;
            // Section whose `<summary>` we are reading.
            let mut named = None;
            for (event, span) in part {
                end = span.end;
                match event {
                    Event::Start(Tag::BlockQuote(_)) => details.quotes.push(None),
                    Event::Text(text) | Event::Code(text) => details.add_name(named, &text),
                    Event::Html(html) | Event::InlineHtml(html) => {
                        let mut from = 0;
                        for tag in tags(&html) {
                            details.add_name(named, &html[from..tag.start]);
                            from = tag.end;
                            let tag = html[tag.start + 1..tag.end - 1].trim();
                            let name = tag.split_ascii_whitespace().next().unwrap_or_default();
                            match name.to_ascii_lowercase().as_str() {
                                // Rune ignores self-closing tags.
                                _ if tag.ends_with('/') => {}
                                "details" => {
                                    let n = details.sections.len();
                                    details.quotes.push(Some(n));
                                    details.sections.push(Section::default());
                                    open.push((n, span.start));
                                    named = None;
                                }
                                "summary" => named = open.last().map(|(n, _)| *n),
                                "/summary" => named = None,
                                "/details" => {
                                    if let Some((n, start)) = open.pop() {
                                        details.sections[n].text = hash(start..end);
                                    }
                                    named = None;
                                }
                                _ => {}
                            }
                        }
                        details.add_name(named, &html[from..]);
                    }
                    _ => {}
                }
            }
            for (n, start) in open {
                details.sections[n].text = hash(start..end);
            }
        }
        details
    }

    fn add_name(&mut self, section: Option<usize>, text: &str) {
        if let Some(n) = section {
            self.sections[n].name.push_str(text.trim());
        }
    }

    /// Return each section's previous number, or `None` for new or ambiguous sections.
    pub fn before<'a>(&'a self, old: &'a Details) -> Vec<Option<usize>> {
        let mut before = vec![None; self.sections.len()];
        let all = (0..old.sections.len(), 0..self.sections.len());
        let name = |s: &'a Section| s.text.and(Some(s.name.as_str()));
        self.pair(old, all.clone(), 1, name, &mut before);
        self.pair(old, all.clone(), 1, |s| s.text, &mut before);
        // Match repeated summaries in order if their counts agree between matched neighbors.
        let (olds, news) = all;
        let clear = before.clone();
        let (mut old_from, mut from) = (0, 0);
        for n in 0..=news.end {
            let neighbor = match clear.get(n) {
                Some(None) => continue,
                Some(&Some(o)) => o,
                None => olds.end,
            };
            let between = old_from..neighbor;
            if from < n && !between.clone().any(|o| clear.contains(&Some(o))) {
                let between = (between, from..n);
                self.pair(old, between, usize::MAX, name, &mut before);
            }
            (old_from, from) = (neighbor + 1, n + 1);
        }
        before
    }

    /// Pair sections in order if their key occurs equally often in both ranges and at most
    /// `most` times in each. Skip sections without a key.
    fn pair<'a, K: Eq + Hash>(
        &'a self,
        old: &'a Details,
        (olds, news): (Range<usize>, Range<usize>),
        most: usize,
        key: impl Fn(&'a Section) -> Option<K>,
        before: &mut [Option<usize>],
    ) {
        let mut same: HashMap<K, [Vec<usize>; 2]> = HashMap::new();
        let mut add = |side: usize, n: usize, key: Option<K>| {
            if let Some(key) = key {
                same.entry(key).or_default()[side].push(n);
            }
        };
        olds.for_each(|n| add(0, n, key(&old.sections[n])));
        news.for_each(|n| add(1, n, key(&self.sections[n])));
        for [olds, news] in same.into_values() {
            if olds.len() == news.len() && olds.len() <= most {
                for (o, n) in olds.into_iter().zip(news) {
                    before[n] = Some(o);
                }
            }
        }
    }
}

/// Like Rune, recognize only tags that start and end in the same HTML fragment.
fn tags(html: &str) -> impl Iterator<Item = Range<usize>> {
    let mut from = 0;
    std::iter::from_fn(move || {
        let start = from + html[from..].find('<')?;
        let mut quote = None;
        let end = html[start..].bytes().position(|b| {
            match quote {
                Some(q) if q == b => quote = None,
                None if matches!(b, b'"' | b'\'') => quote = Some(b),
                _ => {}
            }
            b == b'>' && quote.is_none()
        })?;
        from = start + end + 1;
        Some(start..from)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(source: &str) -> Details {
        Details::new(source, |range| source.get(range))
    }

    #[test]
    fn numbers_the_elements_among_the_quotes_in_the_order_on_screen() {
        for (doc, expected) in [
            (
                "> a\n\n<details>\n\nb\n\n</details>\n\n> c\n>\n> <DETAILS open>\n>\n> > d",
                vec![None, Some(0), None, Some(1), None],
            ),
            ("`<details>`\n\n    <details>\n\n> a", vec![None]),
            // Only the final tag opens a section.
            (
                "<details/>\n\n<details\nopen>\n\n<b a='<details>'>\n\n<details a='>'>",
                vec![Some(0)],
            ),
            // Rune moves footnotes to the end in order of first reference.
            (
                "<details>\n\na[^c]\n\n[^a]: > a\n\n[^b]:\n    <details>\n\n    > b[^a]\n\n\
                 [^c]: > c[^b]\n\n    <details>\n\n[^c]: > d\n\n[^e]: > e\n\n<details>",
                vec![Some(0), Some(1), None, Some(2), Some(3), None, None, None],
            ),
        ] {
            assert_eq!(read(doc).quotes, expected, "{doc}");
        }
    }

    #[test]
    fn a_tag_in_a_footnote_closes_no_element_around_the_footnotes() {
        // The footnote's closing tag precedes the body's opening tag in the source.
        let unfinished = "a[^a]\n\n[^a]: b\n\n    </details>\n\n<details><summary>c</summary>\n\nd";
        let new = read(unfinished);
        assert_eq!(new.quotes, [Some(0)]);
        let finished = format!("{unfinished}\n\n</details>");
        assert_eq!(read(&finished).before(&new), [Some(0)]);
        // A section with an unknown source range cannot match in either direction.
        let unknown = Details::new(unfinished, |_| None);
        assert_eq!(unknown.quotes, [Some(0)]);
        assert_eq!(unknown.before(&new), [None]);
        assert_eq!(new.before(&unknown), [None]);
    }

    #[test]
    fn finds_the_elements_of_the_old_version() {
        let document = |parts: &[(&str, &str)]| {
            let part = |(name, body): &(&str, &str)| {
                format!("<details><summary>{name}</summary>\n\n{body}\n\n</details>\n\n")
            };
            parts.iter().map(part).collect::<String>()
        };
        let long = [("a", "1"), ("b", "1"), ("b", "2"), ("c", "1"), ("b", "3")];
        for (old, new, expected) in [
            (&long[..], &long[..], &[0, 1, 2, 3, 4].map(Some)[..]),
            (&[], &long[..1], &[None]),
            (&long[..1], &[], &[]),
            // Either a unique summary or unique source text identifies a section.
            (
                &long[..],
                &[("b", "3"), ("c", "2"), ("a", "2"), ("b", "0")],
                &[Some(4), Some(3), Some(0), None],
            ),
            // Both versions have two sections named `b` between `a` and `c`.
            (
                &long[..],
                &[("a", "1"), ("b", "4"), ("b", "5"), ("c", "1")],
                &[Some(0), Some(1), Some(2), Some(3)],
            ),
            (
                &long[..],
                &[("a", "1"), ("b", "4"), ("c", "1"), ("b", "5"), ("b", "6")],
                &[Some(0), None, Some(3), None, None],
            ),
            // The neighbors changed places.
            (
                &long[..],
                &[("c", "1"), ("b", "4"), ("b", "5"), ("a", "1")],
                &[Some(3), None, None, Some(0)],
            ),
            // Identical sections match in order only if the count stays the same.
            (
                &[("b", "1"), ("b", "1")],
                &[("b", "1"), ("b", "1")],
                &[Some(0), Some(1)],
            ),
            (&[("b", "1"), ("b", "1")], &[("b", "1")], &[None]),
        ] {
            let (old, new) = (document(old), document(new));
            assert_eq!(read(&new).before(&read(&old)), expected, "{old}{new}");
        }
    }

    #[test]
    fn reads_the_names() {
        for (doc, expected) in [
            ("<details><summary>a</summary>b</details>", vec!["a"]),
            (
                "<details>\n<summary>\na <b>b</b>\n</summary>\n\nc\n<details>\n\nd",
                vec!["ab", ""],
            ),
            ("a <details><summary>*b* `c`</summary> d", vec!["bc"]),
            ("<summary>a</summary>", vec![]),
        ] {
            let details = read(doc);
            let names: Vec<_> = details.sections.iter().map(|s| s.name.as_str()).collect();
            assert_eq!(names, expected, "{doc}");
        }
    }
}
