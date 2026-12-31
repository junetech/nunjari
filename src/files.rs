//! Find files in the current folder by partial name, as in VS Code's Ctrl+P search.

use rune::{El, Icon, Tx};
use rune_kit::{ButtonSkin, ControlSize, IconButton, IconButtonVariant, Kit};

use crate::app::{App, button};
use crate::choice::{About, Choice, find};
use crate::folder::Folder;
use crate::language;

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
static FILTER_OFF: Icon = Icon {
    name: "filter-off",
    view: 16.0,
    body: r#"<path d="M2 2L14 14M6 3.5H15L10.45 7.64M9.5 9.5V12L6.5 14V8.5L1 3.5H3.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

static ABOUT: About = About {
    title: language::find_file,
    asks: language::file_name,
    rows: 14,
    label: |path| {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        (name.to_owned(), folder.to_owned())
    },
    faded: |s, path| s.folder().is_some_and(|f| f.is_extra(path)),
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
    let active = rune::Color::srgb(if k.dark { 0xffda55 } else { 0x7135c5 });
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
}

impl Files {
    pub fn new(folder: Option<&Folder>) -> Self {
        let mut files = Files {
            list: Choice::new(&ABOUT),
            count: 0,
        };
        files.search(folder, None);
        files
    }

    /// Refresh the matches. Keep the selected file if it still matches, or select the best match.
    pub fn search(&mut self, folder: Option<&Folder>, chosen: Option<&str>) {
        let files = folder.and_then(Folder::files).unwrap_or_default();
        self.count = files.len();
        let found = find(files, &self.list.query.text, |f| f.into());
        self.list.show(found, chosen);
    }

    /// Explain why the file list is empty or incomplete.
    fn note(&self, folder: Option<&Folder>) -> Option<String> {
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
        folder.is_git()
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
