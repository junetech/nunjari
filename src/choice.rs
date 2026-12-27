//! A searchable list for selecting one file or font.

use std::borrow::Cow;

use rune::{El, GrowthSpec, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::Kit;
use rune_kit::search::{Fold, FoldScratch, FoldSearcher};

use crate::app::{App, ROW, field};
use crate::look::{faded, scroll_bar};

pub const FIELD: &str = "what to choose";
const LIST: &str = "choices";

/// Title, search field label, visible row count, and item labels for a picker.
pub struct About {
    pub title: fn() -> &'static str,
    /// What the field asks for.
    pub asks: fn() -> &'static str,
    /// The number of rows that fit on the list.
    pub rows: usize,
    /// Return the primary and secondary labels for an item.
    pub label: fn(&str) -> (String, String),
    /// Whether to draw an item less brightly than the others.
    pub faded: fn(&App, &str) -> bool,
}

pub struct Choice {
    about: &'static About,
    pub query: TextEdit,
    /// The items that match, the best first.
    found: Vec<String>,
    chosen: usize,
    /// How far the list is scrolled down.
    scroll: f32,
    /// Counts the changes of `found`.
    revision: u64,
}

impl Choice {
    pub fn new(about: &'static About) -> Self {
        Choice {
            about,
            query: TextEdit::default(),
            found: Vec::new(),
            chosen: 0,
            scroll: 0.0,
            revision: 0,
        }
    }

    /// Show the matches. Select the requested item if present, or the first match otherwise.
    pub fn show(&mut self, found: Vec<String>, chosen: Option<&str>) {
        let chosen = chosen.and_then(|c| found.iter().position(|f| f == c));
        self.chosen = chosen.unwrap_or(0);
        self.found = found;
        self.revision += 1;
    }

    /// The selected item and its distance from the top of the list, if it is on screen.
    pub fn place(&self) -> Option<(String, f32)> {
        let at = self.chosen as f32 * ROW - self.scroll;
        let height = self.about.rows as f32 * ROW;
        let seen = (0.0..height).contains(&at);
        Some((self.chosen().filter(|_| seen)?.to_owned(), at))
    }

    /// Scroll so that an item is where it was before the list changed. See [`Self::place`].
    pub fn go_back_to(&self, (item, at): (String, f32), tx: &mut Tx) {
        tx.scroll_key_to(row_key(&item), at);
    }

    pub fn chosen(&self) -> Option<&str> {
        self.found.get(self.chosen).map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.found.is_empty()
    }

    pub fn scroll_to_chosen(&self, tx: &mut Tx) {
        if let Some(chosen) = self.chosen() {
            tx.scroll_into_view_in(LIST, row_key(chosen));
        }
    }

    /// Use the up and down arrow keys to move the selection. Let the search field handle other
    /// keys.
    pub fn on_key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        let count = self.found.len();
        let next = match key.key {
            Key::Down => self.chosen + 1,
            Key::Up => self.chosen + count.saturating_sub(1),
            _ => return false,
        };
        if count > 0 {
            self.chosen = next % count;
            self.scroll_to_chosen(tx);
        }
        true
    }

    /// Show the search field and matches. The optional note gives instructions or explains why
    /// the list is empty. `beside` is next to the field, and `offer` below the note.
    pub fn view(
        &self,
        beside: Option<El>,
        note: Option<String>,
        offer: Option<El>,
        k: &Kit,
        dark: bool,
    ) -> El {
        let About { title, asks, .. } = *self.about;
        let query = field(
            k,
            FIELD.to_owned(),
            asks(),
            k.c.bg_deep,
            &self.query,
            |s| s.choice_mut().map(|c| &mut c.query),
            App::take_chosen,
        );
        let query = row()
            .gap(4.0)
            .items_center()
            .child(query.grow(1.0).shrink().min_w(0.0))
            .children(beside);
        let rows = col()
            .key("found")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                self.found.len(),
                ROW,
                |s: &App, i| {
                    let item = s.choice().and_then(|c| c.found.get(i));
                    item.map_or("".into(), |f| row_key(f).into())
                },
                move |s: &App, i| {
                    let choice = s.choice();
                    choice.map_or_else(el, |c| c.line(s, i, &Kit::neutral(dark)))
                },
            )
            .virtual_rows_version((LIST, self.revision, self.chosen, dark));
        let list = col()
            .key(LIST)
            .w_full()
            .h(self.found.len().min(self.about.rows) as f32 * ROW)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset_state(|s: &mut App, at, tx: &mut Tx| {
                if let Some(choice) = s.choice_mut() {
                    choice.scroll = at.offset[1];
                }
                tx.live_only();
            })
            .child(rows);
        let note = note.map(|note| {
            let note = text(note).color(k.c.text_muted);
            col().px(8.0).child(note)
        });
        let panel = col()
            .key("choose one")
            .role("dialog")
            .label(title())
            .w(600.0)
            .max_w_full()
            .padding(8.0)
            .gap(8.0)
            .radius(8.0)
            .fill(k.c.bg_base)
            .modal_tx(true, App::choose_nothing)
            .on_key_preview(App::move_choice)
            .child(query)
            .children((!self.found.is_empty()).then(|| scroll_bar(list, k)))
            .children(note)
            .children(offer.map(|offer| row().px(8.0).child(offer)));
        col()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .items_center()
            .px(12.0)
            .pt(48.0)
            .child(k.elevate(panel, &k.elevation.floating))
    }

    fn line(&self, s: &App, i: usize, k: &Kit) -> El {
        let Some(item) = self.found.get(i) else {
            return el();
        };
        let (name, beside) = (self.about.label)(item);
        let color = if (self.about.faded)(s, item) {
            faded(k)
        } else {
            k.c.text_base
        };
        let line = row()
            .w_full()
            .h(ROW)
            .px(8.0)
            .gap(8.0)
            .items_center()
            .radius(4.0)
            .role("option")
            .label(if item.is_empty() { &name } else { item }.to_owned())
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(choice) = s.choice_mut() {
                    choice.chosen = i;
                    s.take_chosen(tx);
                }
            })
            .child(text(name).nowrap().color(color))
            .child(text(beside).nowrap().color(k.c.text_muted));
        if i == self.chosen {
            line.fill(k.selection())
        } else {
            line
        }
    }
}

fn row_key(item: &str) -> String {
    format!("found:{item}")
}

/// A part of the query. All of them must match.
struct Part {
    whole: FoldSearcher,
    letters: Vec<char>,
}

fn parts(query: &str) -> Vec<Part> {
    let query = query.replace('\\', "/");
    let part = |part: &str| Part {
        whole: FoldSearcher::new(Fold::default(), part),
        letters: part.chars().flat_map(char::to_lowercase).collect(),
    };
    query.split_whitespace().map(part).collect()
}

/// Score each query term. Prefer matches in the file name and at word boundaries. Give
/// nonconsecutive matches the lowest scores. Return `None` if any term fails to match.
fn rank(path: &str, parts: &[Part], scratch: &mut FoldScratch) -> Option<u32> {
    let name = &path[path.rfind('/').map_or(0, |i| i + 1)..];
    let apart = |text: &str, letters: &[char]| {
        let mut rest = text.chars().flat_map(char::to_lowercase);
        letters.iter().all(|l| rest.any(|c| c == *l))
    };
    let mut total = 0;
    for part in parts {
        let at = part.whole.find(name, scratch).first().map(|m| m.start);
        total += match at {
            Some(0) => 10,
            Some(at) if !name[..at].ends_with(char::is_alphanumeric) => 9,
            Some(_) => 8,
            None if part.whole.contains(path, scratch) => 5,
            None if apart(name, &part.letters) => 3,
            None if apart(path, &part.letters) => 1,
            None => return None,
        };
    }
    Some(total)
}

/// For a nonempty query, sort matches by descending score, then by the byte length of the display
/// name.
pub fn find(items: &[String], query: &str, name: fn(&str) -> Cow<'_, str>) -> Vec<String> {
    let parts = parts(query);
    let mut scratch = FoldScratch::default();
    let mut found = Vec::new();
    for item in items {
        let name = name(item);
        if let Some(rank) = rank(&name, &parts, &mut scratch) {
            found.push((std::cmp::Reverse(rank), name.len(), item));
        }
    }
    if !parts.is_empty() {
        // Stable: items that are alike keep the order of the list.
        found.sort_by_key(|&(rank, len, _)| (rank, len));
    }
    found.into_iter().map(|(.., item)| item.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_match_comes_first() {
        let files = [
            "docs/main_plan.md",
            "main_draft.pdf",
            "main_draft.tex",
            "sections/numerical_experiments.tex",
            "sections/domain.tex",
            "sections/intro_sample.tex",
            "절 1/서론 초고.md",
        ]
        .map(str::to_owned);
        let first = |query: &str| find(&files, query, |f| f.into());
        assert_eq!(first(""), files);
        // Prefer a file name prefix (main), then a substring (doMAIN), then a nonconsecutive
        // match (nuMericAl_experImeNts).
        assert_eq!(
            first("MAIN"),
            [
                "main_draft.pdf",
                "main_draft.tex",
                "docs/main_plan.md",
                "sections/domain.tex",
                "sections/numerical_experiments.tex"
            ]
        );
        assert_eq!(first("main pdf"), ["main_draft.pdf"]);
        assert_eq!(first("draft")[0], "main_draft.pdf");
        assert_eq!(first("mdrtex"), ["main_draft.tex"]);
        assert_eq!(first("sections/intro"), ["sections/intro_sample.tex"]);
        assert_eq!(first(r"sections\intro"), ["sections/intro_sample.tex"]);
        assert_eq!(first("sec exp"), ["sections/numerical_experiments.tex"]);
        assert_eq!(first("초고 서론"), ["절 1/서론 초고.md"]);
        assert!(first("absent").is_empty());
    }

    #[test]
    #[ignore = "prints timings"]
    fn times_many_files() {
        let files: Vec<String> = (0..20_000)
            .map(|i| {
                format!(
                    "folder {}/section {}/a longer file name {i}.tex",
                    i % 97,
                    i % 13
                )
            })
            .collect();
        for query in ["f", "name 19", "flnm99", "이름"] {
            let start = std::time::Instant::now();
            let found = find(&files, query, |f| f.into()).len();
            println!("{query}: {found} in {:?}", start.elapsed());
        }
    }
}
