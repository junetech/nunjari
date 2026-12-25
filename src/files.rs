//! Finds a file of the folder by a part of its name, as `Ctrl+P` does in VS Code.

use rune::{El, GrowthSpec, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::Kit;
use rune_kit::search::{Fold, FoldScratch, FoldSearcher};

use crate::app::{App, ROW, field};
use crate::folder::Folder;
use crate::look::scroll_bar;

pub const NAME: &str = "file name";
const LIST: &str = "found files";
/// The number of rows that fit on the list.
const ROWS: usize = 14;

#[derive(Default)]
pub struct Files {
    query: TextEdit,
    /// The files that match, the best first.
    found: Vec<String>,
    /// The number of files searched.
    count: usize,
    chosen: usize,
    /// Counts the changes of `found`.
    revision: u64,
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

/// How well `path` matches: a part in the name counts more than one in a folder, one at the start
/// of a word more than one inside, and letters that are apart least. `None` when a part is missing.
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

/// The files that match `query`. Of two that match as well, the shorter path comes first.
fn find(files: &[String], query: &str) -> Vec<String> {
    let parts = parts(query);
    let mut scratch = FoldScratch::default();
    let mut found: Vec<(u32, &String)> = files
        .iter()
        .filter_map(|f| Some((rank(f, &parts, &mut scratch)?, f)))
        .collect();
    if !parts.is_empty() {
        // Stable: files that are alike keep the order of the list.
        found.sort_by_key(|(rank, path)| (std::cmp::Reverse(*rank), path.len()));
    }
    found.into_iter().map(|(_, f)| f.clone()).collect()
}

impl Files {
    /// Searches again, after the query or the files have changed.
    pub fn update(&mut self, folder: Option<&Folder>) {
        let files = folder.and_then(Folder::files).unwrap_or_default();
        let chosen = self.found.get(self.chosen).cloned();
        self.count = files.len();
        self.found = find(files, &self.query.text);
        // New files may arrive while the user is choosing.
        let kept = chosen.and_then(|c| self.found.iter().position(|f| *f == c));
        self.chosen = kept.unwrap_or(0);
        self.revision += 1;
    }

    pub fn query(&mut self) -> &mut TextEdit {
        &mut self.query
    }

    /// Searches for a new query, and chooses the best match.
    pub fn query_changed(&mut self, folder: Option<&Folder>) {
        self.found.clear();
        self.update(folder);
    }

    pub fn chosen(&self) -> Option<&str> {
        self.found.get(self.chosen).map(String::as_str)
    }

    fn row(&self, i: usize) -> Option<&str> {
        self.found.get(i).map(String::as_str)
    }

    /// The keys that move the choice. The rest belong to the field.
    pub fn on_key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        let count = self.found.len();
        let next = match key.key {
            Key::Down => self.chosen + 1,
            Key::Up => self.chosen + count.saturating_sub(1),
            _ => return false,
        };
        if count > 0 {
            self.chosen = next % count;
            tx.scroll_into_view_in(LIST, row_key(&self.found[self.chosen]));
        }
        true
    }

    /// Why there is nothing to choose, or not everything.
    fn note(&self, folder: Option<&Folder>) -> Option<String> {
        let Some(folder) = folder else {
            return Some("폴더를 열면 그 안의 파일을 이름으로 찾을 수 있습니다.".to_owned());
        };
        if folder.files().is_none() {
            let message = folder.files_error().unwrap_or("파일 목록을 읽는 중입니다.");
            return Some(message.to_owned());
        }
        if folder.files_cut() {
            let count = self.count;
            return Some(format!("파일이 많아 {count}개까지만 찾습니다."));
        }
        let none = self.found.is_empty();
        none.then(|| "이름이 맞는 파일이 없습니다.".to_owned())
    }

    pub fn view(&self, folder: Option<&Folder>, k: &Kit, dark: bool) -> El {
        let query = field(
            k,
            NAME.to_owned(),
            "파일 이름",
            k.c.bg_deep,
            &self.query,
            |s| s.files().map(Files::query),
            App::open_found,
        );
        let rows = col()
            .key("found")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                self.found.len(),
                ROW,
                |s: &App, i| {
                    let path = s.shown_files().and_then(|f| f.row(i));
                    path.map_or("".into(), |p| row_key(p).into())
                },
                move |s: &App, i| {
                    let files = s.shown_files();
                    files.map_or_else(el, |f| f.line(i, &Kit::neutral(dark)))
                },
            )
            .virtual_rows_version((LIST, self.revision, self.chosen, dark));
        let list = col()
            .key(LIST)
            .w_full()
            .h(self.found.len().min(ROWS) as f32 * ROW)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(rows);
        let note = self.note(folder).map(|note| {
            let note = text(note).color(k.c.text_muted);
            col().px(8.0).child(note)
        });
        let panel = col()
            .key("find a file")
            .role("dialog")
            .label("파일 찾기")
            .w(600.0)
            .max_w_full()
            .padding(8.0)
            .gap(8.0)
            .radius(8.0)
            .fill(k.c.bg_base)
            .modal(true, App::close_files)
            .on_key_preview(|s: &mut App, key, tx| s.files().is_some_and(|f| f.on_key(key, tx)))
            .child(query)
            .children((!self.found.is_empty()).then(|| scroll_bar(list, k)))
            .children(note);
        col()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .items_center()
            .px(12.0)
            .pt(48.0)
            .child(k.elevate(panel, &k.elevation.floating))
    }

    fn line(&self, i: usize, k: &Kit) -> El {
        let Some(path) = self.row(i) else {
            return el();
        };
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let line = row()
            .w_full()
            .h(ROW)
            .px(8.0)
            .gap(8.0)
            .items_center()
            .radius(4.0)
            .role("option")
            .label(path.to_owned())
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(files) = s.files() {
                    files.chosen = i;
                    s.open_found(tx);
                }
            })
            .child(text(name.to_owned()).nowrap().color(k.c.text_base))
            .child(text(folder.to_owned()).nowrap().color(k.c.text_muted));
        if i == self.chosen {
            line.fill(k.selection())
        } else {
            line
        }
    }
}

fn row_key(path: &str) -> String {
    format!("found:{path}")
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
        let first = |query: &str| find(&files, query);
        assert_eq!(first(""), files);
        // The start of the name, then inside it, then letters that are apart: nuMericAl_experImeNts.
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
            let found = find(&files, query).len();
            println!("{query}: {found} in {:?}", start.elapsed());
        }
    }
}
