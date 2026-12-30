//! Match the `<details>` sections Rune parsed across revisions of the same file.
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use rune_kit::markdown::{TextStep, details_sections};

use super::{DETAILS, dialect};

#[derive(Default)]
pub(super) struct Details {
    sections: Vec<Section>,
}

struct Section {
    /// The number that Rune uses for the section in this version of the file.
    number: usize,
    /// Steps from the document to the section.
    place: Vec<TextStep>,
    has_summary: bool,
    /// Summary text with whitespace removed.
    name: String,
    /// Hash of the section's source text, or `None` if its source range is unknown.
    text: Option<u64>,
}

impl Details {
    /// Read sections from Rune's parsed document. `source` maps preview ranges to the original text.
    pub fn new<'a>(body: &str, source: impl Fn(Range<usize>) -> Option<&'a str>) -> Self {
        let sections = details_sections(body, dialect()).into_iter();
        let sections = sections.map(|found| Section {
            number: found.index,
            has_summary: found.summary.is_some(),
            name: found
                .summary
                .unwrap_or_default()
                .split_whitespace()
                .collect(),
            text: source(found.source).map(|text| {
                let mut hasher = DefaultHasher::new();
                text.hash(&mut hasher);
                hasher.finish()
            }),
            place: found.place,
        });
        Details {
            sections: sections.collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    /// Return the path to a block or table row and the sections to open to reveal it.
    pub fn path(&self, place: &[TextStep], row: &str) -> (String, Vec<usize>) {
        let mut path = String::new();
        let mut folds = Vec::new();
        for (n, step) in place.iter().enumerate() {
            let key = match step {
                TextStep::Block(n) => format!("b{n}"),
                TextStep::Item(n) => format!("i{n}"),
                // Rows and cells are inside a block.
                _ => break,
            };
            if !path.is_empty() {
                path.push('/');
            }
            path += &key;
            let (around, inside) = place.split_at(n + 1);
            let section = self.sections.iter().find(|s| s.place == around);
            let Some(section) = section.filter(|_| !inside.is_empty()) else {
                continue;
            };
            // A row needs the full path through the table, even when the table is the
            // first block of a section without a summary.
            let is_first = row.is_empty() && inside == [TextStep::Block(0)];
            // A closed section shows its summary.
            if !(is_first && section.has_summary) {
                folds.push(section.number);
            }
            // Go to the start of the section to show its button too.
            if is_first {
                break;
            }
            path = format!("{path}/{DETAILS}");
        }
        path.push_str(row);
        (path, folds)
    }

    /// Transfer each known state to the matching section's new number. Leave new or ambiguous
    /// sections at the default specified in the file.
    pub fn keep(&self, previous: &Details, old: &HashMap<usize, bool>) -> HashMap<usize, bool> {
        let before = self.before(previous).into_iter();
        let pairs = self.sections.iter().zip(before);
        let states = pairs.filter_map(|(section, before)| {
            let state = old.get(&previous.sections[before?].number)?;
            Some((section.number, *state))
        });
        states.collect()
    }

    /// Return the position of each section in the previous version, or `None` for new or
    /// ambiguous sections.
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

#[cfg(test)]
mod tests {
    use rune_kit::markdown::{Block, parse_cached_with};

    use super::*;

    fn read(source: &str) -> Details {
        Details::new(source, |range| source.get(range))
    }

    /// Return the number of the section for each quote on screen, or `None` for other quotes.
    fn quotes(details: &Details, source: &str) -> Vec<Option<usize>> {
        fn read(blocks: &[Block], place: &mut Vec<TextStep>, found: &mut Vec<Vec<TextStep>>) {
            for (n, block) in blocks.iter().enumerate() {
                place.push(TextStep::Block(n));
                match block {
                    Block::Quote(inner) => {
                        found.push(place.clone());
                        read(inner, place, found);
                    }
                    Block::List { items, .. } => {
                        for (i, item) in items.iter().enumerate() {
                            place.push(TextStep::Item(i));
                            read(item, place, found);
                            place.pop();
                        }
                    }
                    _ => {}
                }
                place.pop();
            }
        }
        let mut found = Vec::new();
        let blocks = parse_cached_with(source, dialect());
        read(&blocks, &mut Vec::new(), &mut found);
        let number = |place| {
            let mut sections = details.sections.iter();
            sections.find(|s| s.place == place).map(|s| s.number)
        };
        found.into_iter().map(number).collect()
    }

    #[test]
    fn numbers_the_elements_among_the_quotes_in_the_order_on_screen() {
        for (doc, expected) in [
            (
                "> a\n\n<details>\n\nb\n\n</details>\n\n> c\n>\n> <DETAILS open>\n>\n> > d",
                vec![None, Some(0), None, Some(1), None],
            ),
            ("`<details>`\n\n    <details>\n\n> a", vec![None]),
            // Rune hides comments before it looks for tags.
            (
                "<!-- a > <details> -->\n\n<!--\n<details>\n\n-->b\n\nc <!-- > <details> -->\n\n\
                 <!-- it's --><details>\n\n> <!-- d\n> --><details>",
                vec![Some(0), None, Some(1)],
            ),
            ("<!-- never closed\n<details>", vec![Some(0)]),
            ("<pre>\n<!-- a > <details> -->\n</pre>", vec![Some(0)]),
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
            assert_eq!(quotes(&read(doc), doc), expected, "{doc}");
        }
    }

    #[test]
    fn a_tag_in_a_footnote_closes_no_element_around_the_footnotes() {
        // The footnote's closing tag precedes the body's opening tag in the source.
        let unfinished = "a[^a]\n\n[^a]: b\n\n    </details>\n\n<details><summary>c</summary>\n\nd";
        let new = read(unfinished);
        assert_eq!(quotes(&new, unfinished), [Some(0)]);
        let finished = format!("{unfinished}\n\n</details>");
        assert_eq!(read(&finished).before(&new), [Some(0)]);
        // A section with an unknown source range cannot match in either direction.
        let unknown = Details::new(unfinished, |_| None);
        assert_eq!(quotes(&unknown, unfinished), [Some(0)]);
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
                vec!["a<b>b</b>", ""],
            ),
            ("a <details><summary>*b* `c`</summary> d", vec!["bc"]),
            ("<summary>a</summary>", vec![]),
            (
                "<details>\n<summary>a<!-- b\n<i> --></summary>\n<!-- c -->",
                vec!["a"],
            ),
        ] {
            let details = read(doc);
            let names: Vec<_> = details.sections.iter().map(|s| s.name.as_str()).collect();
            assert_eq!(names, expected, "{doc}");
        }
    }
}
