//! Find files by name in the current folder or look up an exact path.

use std::path::{Component, Path, PathBuf, Prefix};
use std::time::Duration;

use rune::{El, Icon, Latest, Tx, Waker};
use rune_kit::{ButtonSkin, ControlSize, IconButton, IconButtonVariant, Kit};

use crate::app::{App, button};
use crate::choice::{About, Choice, find};
use crate::folder::Folder;
use crate::source::Location;
use crate::{language, reference};

/// Match the shape and stroke width of Rune icons. Rune has no filter icon.
static FILTER: Icon = Icon {
    name: "filter",
    view: 16.0,
    body: r#"<path d="M1 3.5H15L9.5 8.5V12L6.5 14V8.5Z" fill="currentColor" stroke="currentColor" stroke-linejoin="round"/>"#,
};
pub static INCLUDED: Icon = Icon {
    name: "included",
    view: 20.0,
    body: r#"<path d="M1 3.5H15L9.5 8.5V12L6.5 14V8.5Z" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path fill="currentColor" fill-rule="evenodd" d="M18.25 13.2A4.25 4.25 0 1 1 9.75 13.2A4.25 4.25 0 1 1 18.25 13.2ZM13.3 10.4H14.7V12.5H16.8V13.9H14.7V16H13.3V13.9H11.2V12.5H13.3Z"/>"#,
};
/// The lowered E is part of the path so the mark does not depend on installed fonts.
pub static TEX_OUTPUT: Icon = Icon {
    name: "tex-output",
    view: 20.0,
    body: r#"<path fill="currentColor" d="M.35 4.15H7.82L7.96 6.69H7.23Q7.02 4.95 5.67 4.95H4.98V11.95Q4.98 12.59 5.88 12.59V13.35H1.83V12.59Q3.14 12.59 3.14 11.95V4.95H2.44Q1.1 4.95 .89 6.69H.16ZM6.04 7.67H12.27L12.44 10.07H11.78Q11.53 8.46 10.36 8.46H8.69V11.58H9.86Q10.71 11.58 10.74 10.44H11.4V13.52H10.74Q10.71 12.38 9.86 12.38H8.69V15.65H10.63Q11.98 15.65 12.26 14.01H12.95L12.64 16.45H6.04V15.73Q7.01 15.7 7.01 15.18V8.95Q7.01 8.39 6.04 8.38ZM11.35 4.15H15.34V4.87Q14.41 4.89 14.74 5.45L16.07 7.55L17.46 5.43Q17.84 4.91 16.91 4.87V4.15H19.88V4.87Q19.12 4.91 18.68 5.53L16.61 8.37L19.03 11.99Q19.38 12.55 19.98 12.61V13.35H16.04V12.61Q17.12 12.59 16.76 12.02L15.38 9.78L13.88 12.01Q13.52 12.53 14.49 12.61V13.35H11.98V12.61Q12.32 12.53 12.75 11.94L14.86 8.97L12.49 5.55Q12.1 4.94 11.35 4.87Z"/>"#,
};

pub fn filter_color(k: &Kit) -> rune::Color {
    rune::Color::srgb(if k.dark { 0xffda55 } else { 0x7135c5 })
}

static FILTER_OFF: Icon = Icon {
    name: "filter-off",
    view: 16.0,
    body: r#"<path d="M2 2L14 14M6 3.5H15L10.45 7.64M9.5 9.5V12L6.5 14V8.5L1 3.5H3.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

static ABOUT: About = About {
    title: language::find_file,
    asks: language::file_name_or_path,
    rows: 14,
    label: |path| {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        (name.to_owned(), folder.to_owned())
    },
    faded: |s, path| !Path::new(path).is_absolute() && s.folder().is_some_and(|f| f.is_extra(path)),
};

/// Toggle file filtering in both the tree and the finder. Only Git worktrees support filters.
pub fn filter_button(folder: Option<&Folder>, k: &Kit) -> Option<El> {
    let all = folder.filter(|f| f.is_git())?.shows_all();
    // Keep the label fixed because screen readers also announce the button state.
    let (icon, help) = if all {
        (&FILTER_OFF, language::apply_filters())
    } else {
        (&FILTER, language::filter_help())
    };
    let selected = k.selection();
    let active = filter_color(k);
    let button = IconButton::new(icon)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label(language::show_all_files())
        .pressed(all)
        .skin_with(move |skin| ButtonSkin {
            // The fill of a pressed button is hard to see in the dark theme.
            fill: if all { selected } else { skin.fill },
            icon: if all { skin.icon } else { active },
            icon_hover: if all { skin.icon_hover } else { Some(active) },
            ..skin
        })
        .help(help)
        .on_press(|s: &mut App, tx: &mut Tx| {
            let all = s.folder().is_some_and(Folder::shows_all);
            s.show_all_files(!all, tx);
        });
    Some(button.build(k).key("filter"))
}

pub struct Files {
    pub list: Choice,
    /// The number of files searched.
    count: usize,
    /// A drive path can name a file outside the folder or its current file list.
    local: Option<PathBuf>,
    check: Latest<bool>,
    /// Enter may arrive before the file check finishes.
    submitted: bool,
}

impl Files {
    pub fn new(folder: Option<&Folder>, wake: Waker) -> Self {
        let mut files = Files {
            list: Choice::new(&ABOUT),
            count: 0,
            local: None,
            check: Latest::new(wake).debounce(Duration::from_millis(60)),
            submitted: false,
        };
        files.search(folder, None);
        files
    }

    pub fn typed(&mut self, folder: Option<&Folder>) {
        self.submitted = false;
        self.local = drive_path(&self.list.query.text);
        if let Some(path) = &self.local {
            self.list.show(Vec::new(), None);
            self.check.request(path.clone(), |path| path.is_file());
        } else {
            self.check.cancel();
            self.search(folder, None);
        }
    }

    /// When a lookup finishes, report whether the user already pressed Enter.
    pub fn poll(&mut self) -> Option<bool> {
        let exists = self.check.take()?;
        let path = self.local.as_ref()?;
        let found = exists.then(|| path.to_string_lossy().replace('\\', "/"));
        self.list.show(found.into_iter().collect(), None);
        Some(exists && self.submitted)
    }

    /// Remember a submission while the latest check is pending, including an unread reply.
    pub fn submit(&mut self, folder: Option<&Folder>) -> Option<Location> {
        if self.check.is_busy() {
            self.submitted = true;
            return None;
        }
        let item = self.list.chosen()?;
        match &self.local {
            Some(path) => Some(Location::Local(path.clone())),
            None => Some(folder?.full_path(item)),
        }
    }

    /// Refresh the matches. Keep the selected file if it still matches, or select the best match.
    pub fn search(&mut self, folder: Option<&Folder>, chosen: Option<&str>) {
        // A folder refresh must not replace a pending or completed drive lookup.
        if self.local.is_some() {
            return;
        }
        let files = folder.and_then(Folder::files).unwrap_or_default();
        self.count = files.len();
        let query = &self.list.query.text;
        let found = if let Some(root) = folder.map(Folder::root)
            && let Some(file) = network_path(query, root)
        {
            listed_file(&file, root, files).into_iter().collect()
        } else {
            find(files, query, |f| f.into())
        };
        self.list.show(found, chosen);
    }

    /// Explain why the file list is empty or incomplete.
    fn note(&self, folder: Option<&Folder>) -> Option<String> {
        if self.local.is_some() {
            return if self.check.is_busy() {
                Some(language::checking_file().to_owned())
            } else {
                self.list
                    .is_empty()
                    .then(|| language::no_such_file().to_owned())
            };
        }
        let Some(folder) = folder else {
            return Some(language::open_folder_first().to_owned());
        };
        if let Some(error) = folder.files_error() {
            return Some(error.to_owned());
        }
        // Wait for the updated list before reporting no matches.
        if !folder.has_files() || (self.list.is_empty() && folder.is_reading_files()) {
            return Some(language::reading_files().to_owned());
        }
        if folder.files_cut() {
            return Some(language::files_cut(self.count));
        }
        let none = self.list.is_empty();
        none.then(|| {
            if self.list.query.text.trim().is_empty() {
                language::no_files().to_owned()
            } else {
                language::no_such_file().to_owned()
            }
        })
    }

    /// Whether the filter could explain the lack of matches.
    fn could_be_hidden(&self, folder: &Folder) -> bool {
        self.local.is_none()
            && folder.is_git()
            && !folder.shows_all()
            && folder.has_files()
            && folder.files_error().is_none()
            && !folder.is_reading_files()
            && self.list.is_empty()
            && !self.list.query.text.trim().is_empty()
    }

    pub fn view(&self, folder: Option<&Folder>, k: &Kit, dark: bool) -> El {
        let offer = folder.filter(|f| self.could_be_hidden(f)).map(|_| {
            let name = language::search_all_files();
            button(k, name, name)
                .fill(k.c.bg_deep)
                .radius(4.0)
                .on_press(|s: &mut App, tx: &mut Tx| s.show_all_files(true, tx))
        });
        let filter = filter_button(folder, k);
        self.list.view(filter, self.note(folder), offer, k, dark)
    }
}

/// File Explorer's Copy as path wraps the path in double quotes.
fn unquote(query: &str) -> &str {
    let s = query.trim();
    s.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(s)
}

fn drive_path(query: &str) -> Option<PathBuf> {
    let path = Path::new(unquote(query));
    let Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    if !path.is_absolute() || !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
        return None;
    }
    std::path::absolute(path).ok()
}

/// Search the open folder's list without connecting to a host named in the search field.
fn network_path(query: &str, root: &Location) -> Option<Location> {
    let s = unquote(query);
    if Path::new(s).is_absolute() {
        Some(Location::Local(s.into()))
    } else if s.starts_with('/') {
        Location::remote(root.server()?, s)
    } else {
        let (host, path) = s.split_once(':')?;
        Location::remote(host, path)
    }
}

fn listed_file(file: &Location, root: &Location, files: &[String]) -> Option<String> {
    let name = reference::below(file, root)?;
    files
        .iter()
        .find(|item| match root {
            Location::Remote { .. } => *item == &name,
            Location::Local(_) => item.eq_ignore_ascii_case(&name),
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_paths_match_only_files_in_the_open_folder() {
        let files = ["절 1/Draft.md".to_owned()];
        let search = |root: &Location, query: &str| {
            assert!(drive_path(query).is_none());
            let file = network_path(query, root).unwrap();
            listed_file(&file, root, &files)
        };
        let server = Location::remote("host", "/work/").unwrap();
        for query in ["/work/절 1/Draft.md", "host:/work/절 1/Draft.md"] {
            assert_eq!(search(&server, query).as_ref(), files.first());
        }
        for query in [
            "elsewhere:/work/절 1/Draft.md",
            "/work2/절 1/Draft.md",
            "/work/절 1/draft.md",
        ] {
            assert!(search(&server, query).is_none());
        }
        let share = Location::Local(r"\\server\share\work".into());
        assert_eq!(
            search(&share, r"\\server\share\WORK\절 1\draft.md").as_ref(),
            files.first()
        );
        assert!(search(&share, r"\\server\other\work\절 1\Draft.md").is_none());
    }

    #[test]
    fn a_directory_or_missing_file_is_not_a_match() {
        let dir = crate::render::tests::TempDir::new("no match");
        let (tx, rx) = std::sync::mpsc::channel();
        let mut files = Files::new(None, std::sync::Arc::new(move || tx.send(()).unwrap()));
        for path in [&dir.0, &dir.0.join("missing.txt")] {
            files.list.query.text = path.to_string_lossy().into_owned();
            files.typed(None);
            assert!(files.submit(None).is_none());
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(files.poll(), Some(false));
            assert_eq!(files.note(None).as_deref(), Some(language::no_such_file()));
            assert!(files.submit(None).is_none());
        }
    }
}
