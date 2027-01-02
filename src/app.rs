//! A window contains a file list and one or two tabbed panes.

#[cfg(all(test, feature = "capture-ui"))]
mod capture;
#[cfg(test)]
mod changes_tests;
#[cfg(test)]
mod compat_tests;
#[cfg(test)]
mod details_tests;
mod download;
#[cfg(test)]
mod drag_tests;
mod external;
#[cfg(test)]
mod external_tests;
mod file_actions;
#[cfg(test)]
mod file_actions_tests;
#[cfg(test)]
mod filter_tests;
mod forward;
#[cfg(test)]
mod gfm_tests;
mod halves;
#[cfg(test)]
mod heading_tests;
#[cfg(test)]
mod html_image_tests;
#[cfg(test)]
mod image_tests;
#[cfg(test)]
mod reference_tests;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod window_tests;
mod windows;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use rune::{
    Color, Cx, El, FileDialogOptions, GrowthSpec, Icon, Key, KeyEvent, PointerPress, PopupItem,
    PopupMenu, ScrollSpec, SelectionMenuContext, TextEdit, TextSelection, Tx, Waker, WheelEvent,
    col, el, icon, row, text, text_input,
};
use rune_kit::diff::DiffState;
use rune_kit::{Kit, math};

use crate::about;
use crate::changes::{Changes, Item};
use crate::choice::{self, Choice};
use crate::editor;
use crate::files::{Files, filter_button};
use crate::folder::Folder;
use crate::fonts::{self, Fonts};
use crate::image::{self, ImageView};
use crate::language::{self, Language};
use crate::look::{Break, SIZES, Size, Step, Theme, faded, scroll_bar};
use crate::markdown::Target;
use crate::pdf::Pdf;
use crate::reference::{self, COPY, REFERENCE};
use crate::servers::Servers;
use crate::session::{Place, Saved, Session, Tabs};
use crate::settings::{self, Settings};
use crate::source::Location;
use crate::synctex::{Around, Links};
use crate::text::TextView;
use crate::watch;
use external::{External, Opener};
use halves::{Dragged, Half, beside, takes_tabs};
use windows::Windows;

pub type Wake = Arc<dyn Fn() + Send + Sync>;

const SIZE: (f32, f32) = (900.0, 1000.0);

pub const BAR: f32 = 40.0;
const SIDE: f32 = 260.0;
pub const ROW: f32 = 26.0;
/// Width of the icon and status column in the list of changed files.
pub const MARK: f32 = 16.0;

/// Rune has no split or join icons. Align strokes with pixel centers for sharp edges at 100% scale.
static SPLIT: Icon = Icon {
    name: "split",
    view: 19.0,
    body: r#"<path d="M1.5 3.5H17.5V15.5H1.5V3.5ZM9.5 3.5V15.5M6.5 7.5L4.5 9.5L6.5 11.5M12.5 7.5L14.5 9.5L12.5 11.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static JOIN: Icon = Icon {
    name: "join",
    view: 19.0,
    body: r#"<path d="M1.5 3.5H17.5V15.5H1.5V3.5ZM5.5 7.5L7.5 9.5L5.5 11.5M13.5 7.5L11.5 9.5L13.5 11.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// The list of files on the left.
const TREE: &str = "side";
/// What the user can open.
const FILES: &str = "files";
const FOLDER: &str = "folder";
const SERVER: &str = "server";
/// Items of the view menu. The languages are named after this one.
const LANGUAGE: &str = "language ";
const TEXT_FONT: &str = "text font";
const CODE_FONT: &str = "code font";
const WRAP: &str = "wrap";
const TEX_PDFS: &str = "tex-pdfs";
const COPY_VISIBILITY_PROMPT: &str = "copy file visibility prompt";
const EDIT: &str = "edit settings";
const ABOUT: &str = "about";
const NEW_WINDOW: &str = "new window";
const QUIT: &str = "quit";
/// The menu item that saves the current font size as the default.
const AS_DEFAULT: &str = "default";

enum Viewer {
    Pdf(Box<Pdf>),
    Text(Box<TextView>),
    Changes(Box<Changes>),
    Image(Box<ImageView>),
    Servers(Box<Servers>),
}

impl Viewer {
    /// Return `Some(true)` for rendered Markdown and `Some(false)` for source text and diffs.
    /// Views without a font size return `None`.
    fn is_document(&self) -> Option<bool> {
        match self {
            Viewer::Text(t) if t.is_picture() => None,
            Viewer::Text(t) => Some(t.is_rendered()),
            Viewer::Changes(_) => Some(false),
            Viewer::Pdf(_) | Viewer::Image(_) | Viewer::Servers(_) => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    File,
    /// Uncommitted changes in the current Git worktree.
    Changes,
    /// The server folder picker. Only one can be open at a time. The session excludes this tab.
    Servers,
}

struct Tab {
    id: u64,
    kind: Kind,
    path: Location,
    /// Initial reading position when the tab first becomes visible.
    place: Place,
    /// Create the viewer the first time the tab becomes visible.
    viewer: Option<Viewer>,
}

impl Tab {
    /// Current reading position.
    fn place(&self) -> Place {
        match &self.viewer {
            Some(Viewer::Pdf(p)) => p.place(),
            Some(Viewer::Text(t)) => t.place(),
            Some(Viewer::Image(i)) => i.place(),
            Some(Viewer::Changes(_) | Viewer::Servers(_)) => Place::Start,
            None => self.place.clone(),
        }
    }

    fn saved(&self) -> Saved {
        Saved {
            at: self.path.clone(),
            changes: self.kind == Kind::Changes,
            place: self.place(),
        }
    }
}

/// A pending SyncTeX jump between a PDF and its source.
struct Jump {
    /// Tab that initiated the jump.
    from: u64,
    to: Aim,
    search: Option<crate::synctex::discover::Search>,
}

enum Aim {
    /// Find the source for a PDF location. The coordinates are in PDF points. The nearby words
    /// help identify the source line.
    Source {
        page: usize,
        at: (f32, f32),
        words: Around,
    },
    /// Find the PDF location for a zero-based source line. The pdf field holds the target tab ID
    /// once available.
    Page { line: usize, pdf: Option<u64> },
}

/// A picker, the About dialog or a link confirmation dialog over the document.
enum Panel {
    Files(Files),
    Pdfs(forward::Pdfs),
    Fonts(Fonts),
    About,
    External(External),
}

/// The state of one window.
pub struct App {
    /// Window ID in `windows`.
    window: u64,
    windows: Windows,
    /// Report this window's visibility to the file watcher.
    screen: watch::Window,
    /// Session to restore when this window opens.
    first: Session,
    /// Command-line paths to open when the window is ready.
    start: Vec<Location>,
    /// Remaining windows to restore once the event loop starts.
    others: Vec<App>,
    settings: Settings,
    /// Settings store. `None` disables persistence.
    kept: Option<settings::Store>,
    /// Accumulated fraction of a Ctrl+wheel zoom step.
    turned: f32,
    wake: Option<Wake>,
    folder: Option<Folder>,
    /// Only the latest copy command for this folder can update the clipboard.
    visibility_check: Option<Receiver<Result<bool, ()>>>,
    visibility_request: String,
    visibility_menu: Option<file_actions::VisibilityMenu>,
    /// How far the list of files is scrolled down.
    scrolled: f32,
    /// The dialog currently open over the document area.
    panel: Option<Panel>,
    /// The list on the left shows the changed files.
    list_changes: bool,
    /// Fallback diff state when the changes tab is closed.
    no_diff: DiffState,
    /// One pane, or two side by side. A single pane can have no tabs.
    halves: Vec<Half>,
    /// Index of the pane that receives keyboard input.
    half: usize,
    /// Fraction of the available width assigned to the left pane.
    ratio: f32,
    /// Bounds of the toolbar in window coordinates.
    commands: [f32; 4],
    /// Target pane for the current tab drag.
    over: Option<usize>,
    /// Current window title.
    title: String,
    /// Unique ID for the next tab or link confirmation dialog in this window.
    next_id: u64,
    /// The last server and folder the user viewed.
    server: Option<(String, String)>,
    links: Links,
    jump: Option<Jump>,
    /// Status or error message for a SyncTeX jump or a settings operation.
    notice: Option<String>,
    /// Tells when formulas have been drawn.
    math: math::Client,
    /// Receiver for errors from the external editor launcher.
    opening: Option<Receiver<String>>,
    downloads: Vec<Receiver<String>>,
}

/// The name of something that the user can open.
fn action(what: &str) -> &'static str {
    match what {
        FILES => language::open_file(),
        FOLDER => language::open_folder(),
        _ => language::open_server_folder(),
    }
}

impl App {
    /// Restore the session and return the first window to open. Open the most recently used window
    /// last so that it appears in front and receives `start`.
    pub fn new(
        store: Option<PathBuf>,
        mut kept: Option<settings::Store>,
        start: Vec<Location>,
    ) -> Self {
        let read = kept.as_mut().and_then(settings::Store::read);
        let (settings, problem) = read.map_or((None, None), |r| (r.settings, r.problem));
        let settings = settings.unwrap_or_default();
        settings.language.apply();
        if let Some(kept) = &kept {
            kept.write_schema();
        }
        let (windows, sessions) = Windows::read(store);
        let window = |(id, session): (u64, Session)| {
            let session = session.without_missing();
            let place = (windows.clone(), id);
            App::window(place, session, settings.clone(), kept.clone())
        };
        // There is always at least one window.
        let mut all: Vec<App> = sessions.into_iter().map(window).collect();
        all[0].start = start;
        all[0].notice = problem.map(|p| p.text());
        all.reverse();
        let mut first = all.remove(0);
        first.others = all;
        first
    }

    fn window(
        (windows, window): (Windows, u64),
        first: Session,
        settings: Settings,
        kept: Option<settings::Store>,
    ) -> Self {
        App {
            window,
            windows,
            screen: watch::Window::default(),
            first,
            start: Vec::new(),
            others: Vec::new(),
            settings,
            kept,
            turned: 0.0,
            wake: None,
            folder: None,
            visibility_check: None,
            visibility_request: String::new(),
            visibility_menu: None,
            scrolled: 0.0,
            panel: None,
            list_changes: false,
            no_diff: DiffState::new(Vec::new()),
            halves: vec![Half::default()],
            half: 0,
            ratio: 0.5,
            commands: [0.0; 4],
            over: None,
            title: String::new(),
            next_id: 0,
            server: None,
            links: Links::default(),
            jump: None,
            notice: None,
            math: math::Client::default(),
            opening: None,
            downloads: Vec::new(),
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    fn write_settings(&mut self) {
        if let Some(Err(e)) = self.kept.as_mut().map(|k| k.write(&self.settings)) {
            // Keep the new settings in memory even if the save fails.
            self.notice = Some(language::settings_not_saved(&e.to_string()));
        }
    }

    /// Apply external changes to `settings.json` when the window regains focus.
    fn read_settings(&mut self, tx: &mut Tx) {
        let Some(read) = self.kept.as_mut().and_then(settings::Store::read) else {
            return;
        };
        if let Some(Panel::Fonts(_)) = self.panel {
            self.choose_nothing(tx);
        }
        if let Some(settings) = read.settings {
            self.change(|s| *s = settings, tx);
        }
        self.notice = read.problem.map(|p| p.text());
    }

    /// Change the settings in every window. Return `true` if any setting changed.
    fn change(&mut self, change: impl FnOnce(&mut Settings), tx: &mut Tx) -> bool {
        let changed = self.apply(change, tx);
        if changed {
            self.share_settings();
        }
        changed
    }

    /// Apply the settings to this window and preserve the reading position. Return `true` if any
    /// setting changed.
    fn apply(&mut self, change: impl FnOnce(&mut Settings), tx: &mut Tx) -> bool {
        let mut old = self.settings.clone();
        change(&mut self.settings);
        let mut new = self.settings.clone();
        if new.theme != old.theme {
            tx.set_color_scheme(new.theme.scheme());
        }
        let fonts = new.families();
        let mut other = fonts != old.families();
        if other {
            tx.set_font_families(fonts.0, fonts.1);
        }
        if new.language != old.language {
            new.language.apply();
            if let Some(kept) = &self.kept {
                kept.write_schema();
            }
        }
        if new.line_break() != old.line_break() {
            other = true;
        }
        if new.show_tex_output_pdfs != old.show_tex_output_pdfs
            && let Some(folder) = &mut self.folder
        {
            folder.show_tex(new.show_tex_output_pdfs);
        }
        if new.word_wrap != old.word_wrap {
            if let Some(changes) = self.changes_mut() {
                changes.set_wrap(new.word_wrap);
            }
            other = true;
        }
        if new.split_diff != old.split_diff
            && let Some(changes) = self.changes_mut()
        {
            changes.set_split(new.split_diff, tx);
        }
        for viewer in self.viewers() {
            let Some(document) = viewer.is_document() else {
                continue;
            };
            let ratio = new.size(document).now / old.size(document).now;
            match viewer {
                _ if ratio == 1.0 && !other => {}
                Viewer::Text(t) => t.resized(ratio, tx),
                Viewer::Changes(c) => c.resized(tx),
                Viewer::Pdf(_) | Viewer::Image(_) | Viewer::Servers(_) => {}
            }
        }
        new != old
    }

    fn change_and_write(&mut self, change: impl FnOnce(&mut Settings), tx: &mut Tx) {
        if self.change(change, tx) {
            self.write_settings();
        }
    }

    /// Apply the diff layout to all windows and save the preference.
    pub fn split_diff(&mut self, split: bool, tx: &mut Tx) {
        self.change_and_write(|s| s.split_diff = split, tx);
    }

    fn look_menu(&self) -> PopupMenu {
        let font = |id, what: &str, font: &Option<String>| {
            PopupItem::new(id, format!("{what}: {}", fonts::shown(font.as_deref())))
        };
        let chosen = self.settings.language;
        let languages = Language::ALL.map(|l| (format!("{LANGUAGE}{}", l.id()), l.label()));
        let languages = PopupMenu::picker(languages, &format!("{LANGUAGE}{}", chosen.id()));
        let theme = self.settings.theme;
        let themes = PopupMenu::picker(Theme::ALL.map(|t| (t.id(), t.label())), theme.id());
        let at = self.settings.korean_break;
        let breaks = PopupMenu::picker(Break::ALL.map(|b| (b.id(), b.label())), at.id());
        let (body, code) = (language::text_font(), language::code_font());
        let wrap = PopupItem::new(WRAP, language::word_wrap());
        let edit = PopupItem::new(EDIT, language::edit_settings());
        let menu = PopupMenu::new()
            .submenu(language::language(chosen.label()), languages)
            .submenu(language::theme(theme.label()), themes)
            .item(font(TEXT_FONT, body, &self.settings.text_font))
            .item(font(CODE_FONT, code, &self.settings.code_font))
            .separator()
            .item(wrap.checked(self.settings.word_wrap));
        let menu = match language::is_korean() {
            true => menu.submenu(language::korean_break(at.label()), breaks),
            false => menu,
        };
        menu.separator()
            .item(
                PopupItem::new(TEX_PDFS, language::show_tex_pdfs())
                    .checked(self.settings.show_tex_output_pdfs),
            )
            .item(PopupItem::new(
                COPY_VISIBILITY_PROMPT,
                language::copy_visibility_prompt(),
            ))
            .item(edit.enabled(self.kept.is_some()))
            .item(PopupItem::new(ABOUT, language::about()))
            .separator()
            .item(PopupItem::new(NEW_WINDOW, language::new_window()).shortcut_hint("Ctrl+Shift+N"))
            .item(PopupItem::new(QUIT, language::quit()).shortcut_hint("Ctrl+Q"))
    }

    fn change_look(&mut self, chosen: &str, tx: &mut Tx) {
        match chosen {
            TEXT_FONT | CODE_FONT => {
                let code = chosen == CODE_FONT;
                let fonts = Fonts::new(code, self.settings.font(code).clone());
                fonts.list.scroll_to_chosen(tx);
                self.panel = Some(Panel::Fonts(fonts));
            }
            WRAP => self.change_and_write(|s| s.word_wrap = !s.word_wrap, tx),
            TEX_PDFS => {
                self.change_and_write(|s| s.show_tex_output_pdfs = !s.show_tex_output_pdfs, tx)
            }
            COPY_VISIBILITY_PROMPT => self.copy_visibility_prompt(String::new(), tx),
            EDIT => self.edit_settings(),
            ABOUT => self.panel = Some(Panel::About),
            NEW_WINDOW => self.open_empty_window(),
            QUIT => tx.quit(),
            chosen => {
                if let Some(id) = chosen.strip_prefix(LANGUAGE) {
                    if let Some(language) = Language::from_id(id) {
                        self.change_and_write(|s| s.language = language, tx);
                    }
                } else if let Some(theme) = Theme::from_id(chosen) {
                    self.change_and_write(|s| s.theme = theme, tx);
                } else if let Some(at) = Break::from_id(chosen) {
                    self.change_and_write(|s| s.korean_break = at, tx);
                }
            }
        }
    }

    /// Show the licenses of Nunjari and of the works in it, in a tab.
    pub fn show_licenses(&mut self, tx: &mut Tx) {
        self.close_panel();
        let folder = self.windows.data_folder();
        let folder = folder.ok_or_else(|| std::io::Error::other("LOCALAPPDATA"));
        match folder.and_then(|f| about::write_licenses(&f)) {
            Ok(file) => self.open_file(Location::Local(file), tx),
            Err(e) => self.notice = Some(language::licenses_not_written(&e.to_string())),
        }
    }

    /// Open the settings file in an editor. Nunjari rereads it when the window regains focus.
    fn edit_settings(&mut self) {
        let (Some(kept), Some(wake)) = (&mut self.kept, &self.wake) else {
            return;
        };
        let started = (kept.file_to_edit(&self.settings))
            .and_then(|file| editor::start(file, wake.clone()))
            .map(|opening| self.opening = Some(opening));
        if let Err(e) = started {
            self.notice = Some(language::settings_not_opened(&e.to_string()));
        }
    }

    /// Check the open repository off the UI thread, including over SSH.
    fn copy_visibility_prompt(&mut self, request: String, tx: &mut Tx) {
        self.visibility_request = request;
        let Some(folder) = self.folder() else {
            self.write_visibility_prompt(false, tx);
            return;
        };
        let root = folder.root().clone();
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let (send, recv) = std::sync::mpsc::channel();
        self.visibility_check = None;
        match std::thread::Builder::new()
            .name("visibility prompt".into())
            .spawn(move || {
                if send
                    .send(crate::folder::has_visibility_config(&root))
                    .is_ok()
                {
                    wake();
                }
            }) {
            Ok(_) => self.visibility_check = Some(recv),
            Err(_) => self.notice = Some(language::prompt_check_failed().into()),
        }
    }

    fn poll_visibility_prompt(&mut self, tx: &mut Tx) -> bool {
        let Some(result) = self
            .visibility_check
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
        else {
            return false;
        };
        self.visibility_check = None;
        match result {
            Ok(exists) => self.write_visibility_prompt(exists, tx),
            Err(()) => self.notice = Some(language::prompt_check_failed().into()),
        }
        true
    }

    fn write_visibility_prompt(&mut self, exists: bool, tx: &mut Tx) {
        let prompt = if exists {
            language::update_visibility_prompt()
        } else {
            language::create_visibility_prompt()
        };
        let complete = !self.visibility_request.is_empty();
        let text = format!("{prompt}{}", std::mem::take(&mut self.visibility_request));
        tx.copy_then(text, move |s: &mut App, result, _| {
            let message = match result {
                Ok(()) if complete => language::visibility_request_copied(),
                Ok(()) => language::prompt_copied(),
                Err(_) => language::prompt_not_copied(),
            };
            s.notice = Some(message.to_owned());
        });
    }

    /// Display any error from the editor launcher. Return `true` if a new message appears.
    fn poll_editor(&mut self) -> bool {
        let Some(problem) = self.opening.as_ref().and_then(|o| o.try_recv().ok()) else {
            return false;
        };
        self.opening = None;
        self.notice = Some(language::settings_not_opened(&problem));
        true
    }

    /// Change the font size or zoom level. For PDFs and images, keep the point under the
    /// specified position fixed.
    pub fn step(&mut self, id: u64, by: Step, at: Option<(f32, f32)>, tx: &mut Tx) {
        if let Some(image) = self.image_in(id) {
            return image.step(by, at, tx);
        }
        match self.pdf_in(id) {
            Some(pdf) => pdf.step(by, at, tx),
            None => self.resize(id, |size| size.step(by), tx),
        }
    }

    /// Apply the new font size to all tabs in the same text category.
    fn resize(&mut self, id: u64, change: impl FnOnce(&mut Size), tx: &mut Tx) {
        let viewer = self.tab(id).and_then(|t| t.viewer.as_ref());
        let Some(document) = viewer.and_then(Viewer::is_document) else {
            return;
        };
        self.change_and_write(|s| change(s.size(document)), tx);
    }

    fn size_menu(&mut self, id: u64) -> Option<PopupMenu> {
        if let Some(pdf) = self.pdf_in(id) {
            return Some(pdf.menu());
        }
        if let Some(image) = self.image_in(id) {
            return Some(image.menu());
        }
        let document = self.tab(id)?.viewer.as_ref()?.is_document()?;
        let Size { now, default } = *self.settings.size(document);
        let sizes = SIZES.map(|s| {
            let note = if s == default {
                language::default_size()
            } else {
                ""
            };
            (s.to_string(), format!("{s} pt{note}"))
        });
        let keep = PopupItem::new(AS_DEFAULT, language::keep_size());
        let menu = PopupMenu::picker(sizes, &now.to_string());
        Some(menu.separator().item(keep.enabled(now != default)))
    }

    fn choose_size(&mut self, id: u64, chosen: &str, tx: &mut Tx) {
        if let Some(pdf) = self.pdf_in(id) {
            pdf.choose(chosen, tx);
        } else if let Some(image) = self.image_in(id) {
            image.choose(chosen, tx);
        } else if chosen == AS_DEFAULT {
            self.resize(id, |size| size.default = size.now, tx);
        } else if let Ok(points) = chosen.parse() {
            self.resize(id, |size| size.now = points, tx);
        }
    }

    /// With Ctrl held, each wheel notch changes the size by one step. Accumulate partial steps
    /// from touchpads.
    fn wheel(&mut self, id: u64, turn: WheelEvent, tx: &mut Tx) -> bool {
        if !turn.mods.ctrl {
            return false;
        }
        let notches = turn.ticks.unwrap_or(turn.dy / 40.0);
        if notches * self.turned < 0.0 {
            self.turned = 0.0;
        }
        self.turned += notches;
        let steps = self.turned.trunc();
        self.turned -= steps;
        let by = if steps > 0.0 {
            Step::Larger
        } else {
            Step::Smaller
        };
        // Subtract the height of the bars to convert the pointer position to document coordinates.
        let bars = BAR + self.pdf_in(id).map_or(0.0, |pdf| pdf.search_height());
        let at = (turn.x, (turn.y - bars).max(0.0));
        for _ in 0..steps.abs() as usize {
            self.step(id, by, Some(at), tx);
        }
        tx.instant();
        true
    }

    /// Format the file path for a reference using only known folders.
    fn path_in_reference(&self, file: &Location) -> Result<String, String> {
        let folder = self.folder.as_ref();
        let roots = [
            folder.and_then(Folder::top),
            self.changes().and_then(Changes::top),
        ];
        reference::path(file, roots.into_iter().flatten(), folder.map(Folder::root))
    }

    /// Find the tab with the selection, even in the other pane.
    fn tab_with(&self, selected: &TextSelection) -> Option<&Tab> {
        self.tabs().find(|t| match &t.viewer {
            Some(Viewer::Text(t)) => t.has(selected),
            Some(Viewer::Changes(_)) => Changes::has(selected),
            Some(Viewer::Pdf(_) | Viewer::Image(_) | Viewer::Servers(_)) | None => false,
        })
    }

    /// Whether a menu was opened while text of a document is selected.
    pub fn has_reference(&self, menu: &SelectionMenuContext) -> bool {
        let selected = menu.selection().filter(|_| !menu.text().is_empty());
        selected.is_some_and(|s| self.tab_with(s).is_some())
    }

    /// Copy a reference to the text selected when the menu opened.
    pub fn copy_reference(&mut self, menu: &SelectionMenuContext, tx: &mut Tx) {
        let reference = tx
            .text_selection()
            .filter(|s| s.text() == menu.text())
            .and_then(|s| self.tab_with(s).map(|tab| (tab, s)))
            .ok_or_else(|| language::selection_changed().to_owned())
            .and_then(|(tab, selected)| self.reference(tab, selected, tx));
        self.put_reference(reference, tx);
    }

    fn put_reference(&mut self, reference: Result<String, String>, tx: &mut Tx) {
        self.notice = match reference {
            Ok(reference) => {
                tx.copy(reference);
                None
            }
            Err(problem) => Some(language::reference_not_copied(&problem)),
        };
    }

    fn reference(&self, tab: &Tab, selected: &TextSelection, tx: &Tx) -> Result<String, String> {
        match &tab.viewer {
            Some(Viewer::Text(t)) => {
                Ok(self.path_in_reference(&tab.path)? + &t.reference(selected, tx)?)
            }
            Some(Viewer::Changes(c)) => c.reference(selected, |file| self.path_in_reference(file)),
            Some(Viewer::Pdf(_) | Viewer::Image(_) | Viewer::Servers(_)) | None => {
                Err(language::selection_changed().to_owned())
            }
        }
    }

    /// A keyboard command belongs to the active pane, even if the other pane
    /// still has a selection.
    fn copy_selected_reference(&mut self, tx: &mut Tx) {
        let Some(tab) = self.here().shown() else {
            return;
        };
        if let Some(Viewer::Pdf(pdf)) = &tab.viewer {
            if let Some(part) = pdf.selected_part() {
                self.copy_pdf_reference(tab.id, part, tx);
            }
        } else if let Some(selected) = tx.text_selection().filter(|s| !s.text().is_empty())
            && self.tab_with(selected).is_some_and(|t| t.id == tab.id)
        {
            let reference = self.reference(tab, selected, tx);
            self.put_reference(reference, tx);
        }
    }

    fn copy_pdf_reference(&mut self, id: u64, part: crate::pdf::Part, tx: &mut Tx) {
        let path = self.tab(id).map(|t| self.path_in_reference(&t.path));
        let Some((path, pdf)) = path.zip(self.pdf_in(id)) else {
            return;
        };
        let copied = path.and_then(|path| pdf.copy_reference(part, path, tx));
        self.notice = copied.err().map(|p| language::reference_not_copied(&p));
    }

    /// Opens the menu of a PDF at a point of its pages. Rune does not know the selection there.
    pub fn page_menu(&mut self, id: u64, (x, y): (f32, f32), at: PointerPress, tx: &mut Tx) {
        let Some(pdf) = self.pdf_in(id) else { return };
        let Some(part) = pdf.part(x, y) else { return };
        tx.popup_menu(
            pdf.menu_of_part(),
            at,
            move |s: &mut App, chosen, tx| match chosen {
                Some(COPY) => {
                    if let Some(pdf) = s.pdf_in(id) {
                        pdf.copy_text(tx);
                    }
                }
                Some(REFERENCE) => s.copy_pdf_reference(id, part, tx),
                _ => {}
            },
        );
    }

    fn tab(&self, id: u64) -> Option<&Tab> {
        self.tabs().find(|t| t.id == id)
    }

    fn viewer(&self) -> Option<&Viewer> {
        self.here().shown()?.viewer.as_ref()
    }

    fn viewer_mut(&mut self) -> Option<&mut Viewer> {
        self.halves[self.half].shown_mut()?.viewer.as_mut()
    }

    fn viewer_in(&mut self, id: u64) -> Option<&mut Viewer> {
        self.tabs_mut().find(|t| t.id == id)?.viewer.as_mut()
    }

    /// The PDF in a tab.
    pub fn pdf_in(&mut self, id: u64) -> Option<&mut Pdf> {
        match self.viewer_in(id) {
            Some(Viewer::Pdf(p)) => Some(p),
            _ => None,
        }
    }

    pub fn text_in(&mut self, id: u64) -> Option<&mut TextView> {
        match self.viewer_in(id) {
            Some(Viewer::Text(t)) => Some(t),
            _ => None,
        }
    }

    /// Return the tab's image or its visible SVG preview.
    pub fn image_in(&mut self, id: u64) -> Option<&mut ImageView> {
        match self.viewer_in(id) {
            Some(Viewer::Image(i)) => Some(i),
            Some(Viewer::Text(t)) => t.picture(),
            _ => None,
        }
    }

    pub fn shown_text(&self, id: u64) -> Option<&TextView> {
        match self.tab(id)?.viewer.as_ref() {
            Some(Viewer::Text(t)) => Some(t),
            _ => None,
        }
    }

    /// The search query for this tab.
    pub fn query(&mut self, id: u64) -> Option<&mut TextEdit> {
        match self.viewer_in(id)? {
            Viewer::Pdf(p) => Some(p.query()),
            Viewer::Text(t) => Some(t.query()),
            Viewer::Changes(_) | Viewer::Image(_) | Viewer::Servers(_) => None,
        }
    }

    pub fn open_search(&mut self, id: u64, tx: &mut Tx) {
        match self.viewer_in(id) {
            Some(Viewer::Pdf(p)) => p.open_search(tx),
            Some(Viewer::Text(t)) => t.open_search(tx),
            Some(Viewer::Changes(_) | Viewer::Image(_) | Viewer::Servers(_)) | None => {}
        }
    }

    pub fn close_search(&mut self, id: u64, tx: &mut Tx) {
        match self.viewer_in(id) {
            Some(Viewer::Pdf(p)) => p.close_search(tx),
            Some(Viewer::Text(t)) => t.close_search(tx),
            Some(Viewer::Changes(_) | Viewer::Image(_) | Viewer::Servers(_)) | None => {}
        }
    }

    /// The text of a field has changed.
    fn typed(&mut self, tx: &mut Tx) {
        match &mut self.panel {
            Some(Panel::Files(files)) => {
                files.typed(self.folder.as_ref());
                return files.list.scroll_to_chosen(tx);
            }
            Some(Panel::Pdfs(pdfs)) => {
                pdfs.search();
                return pdfs.list.scroll_to_chosen(tx);
            }
            Some(Panel::Fonts(fonts)) => {
                fonts.search();
                fonts.list.scroll_to_chosen(tx);
                return self.try_font(tx);
            }
            Some(Panel::About | Panel::External(_)) | None => {}
        }
        for viewer in self.viewers() {
            if let Viewer::Pdf(p) = viewer {
                p.typed();
            }
        }
    }

    /// Show the next or previous match in this tab.
    pub fn find(&mut self, id: u64, forward: bool, tx: &mut Tx) {
        tx.instant();
        match self.viewer_in(id) {
            Some(Viewer::Pdf(p)) => p.find(forward, tx),
            Some(Viewer::Text(t)) => t.find(forward, tx),
            Some(Viewer::Changes(_) | Viewer::Image(_) | Viewer::Servers(_)) | None => {}
        }
    }

    pub fn servers(&mut self) -> Option<&mut Servers> {
        self.tabs_mut().find_map(|t| match &mut t.viewer {
            Some(Viewer::Servers(s)) => Some(&mut **s),
            _ => None,
        })
    }

    pub fn shown_servers(&self) -> Option<&Servers> {
        self.tabs().find_map(|t| match &t.viewer {
            Some(Viewer::Servers(s)) => Some(&**s),
            _ => None,
        })
    }

    /// Return the current file or font picker, if any.
    pub fn choice(&self) -> Option<&Choice> {
        match self.panel.as_ref()? {
            Panel::Files(files) => Some(&files.list),
            Panel::Pdfs(pdfs) => Some(&pdfs.list),
            Panel::Fonts(fonts) => Some(&fonts.list),
            Panel::About | Panel::External(_) => None,
        }
    }

    pub fn choice_mut(&mut self) -> Option<&mut Choice> {
        match self.panel.as_mut()? {
            Panel::Files(files) => Some(&mut files.list),
            Panel::Pdfs(pdfs) => Some(&mut pdfs.list),
            Panel::Fonts(fonts) => Some(&mut fonts.list),
            Panel::About | Panel::External(_) => None,
        }
    }

    /// Move the selection with the arrow keys and update the font preview if applicable.
    pub fn move_choice(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        let moved = self.choice_mut().is_some_and(|c| c.on_key(key, tx));
        if moved {
            self.try_font(tx);
        }
        moved
    }

    /// Preview the selected font without saving it.
    fn try_font(&mut self, tx: &mut Tx) {
        if let Some(Panel::Fonts(fonts)) = &self.panel {
            let (code, font) = (fonts.code, fonts.chosen());
            self.change(|s| *s.font(code) = font, tx);
        }
    }

    /// Open the selected file or save the selected font.
    pub fn take_chosen(&mut self, tx: &mut Tx) {
        self.try_font(tx);
        match &mut self.panel {
            Some(Panel::Files(files)) => {
                if let Some(path) = files.submit(self.folder.as_ref()) {
                    self.close_panel();
                    self.open_file(path, tx);
                }
            }
            Some(Panel::Pdfs(pdfs)) => {
                if let Some((from, line, path)) = pdfs.chosen() {
                    self.links.choose(&path);
                    self.close_panel();
                    if self.tab(from).is_some() {
                        self.open_beside(from, path, tx);
                        let pdf = self.here().shown().map(|t| t.id);
                        self.start_jump(from, Aim::Page { line, pdf }, tx);
                    }
                }
            }
            Some(Panel::Fonts(fonts)) if !fonts.list.is_empty() => {
                self.close_panel();
                self.write_settings();
            }
            Some(Panel::Fonts(_) | Panel::About | Panel::External(_)) | None => {}
        }
    }

    /// Close the dialog and restore the previous font if the user was previewing fonts.
    pub fn choose_nothing(&mut self, tx: &mut Tx) {
        if let Some(Panel::Fonts(fonts)) = &mut self.panel {
            let (code, was) = (fonts.code, fonts.was.take());
            self.change(|s| *s.font(code) = was, tx);
        }
        self.close_panel();
    }

    fn close_panel(&mut self) {
        self.panel = None;
        if let Some(folder) = &mut self.folder {
            folder.stop_finding();
        }
    }

    pub fn folder(&self) -> Option<&Folder> {
        self.folder.as_ref()
    }

    /// Show all files of the Git work tree in the tree and the finder, or apply the rules again.
    pub fn show_all_files(&mut self, all: bool, tx: &mut Tx) {
        if let Some(folder) = &mut self.folder {
            folder.show_all(all);
        }
        self.keep_top(tx);
        if let Some(Panel::Files(_)) = self.panel {
            self.update_finder(tx);
            // The user goes on typing.
            tx.focus(choice::FIELD, false);
        }
    }

    /// Keep the selected file if it still appears in the updated list.
    fn update_finder(&mut self, tx: &mut Tx) {
        if let Some(Panel::Files(files)) = &mut self.panel {
            let chosen = files.list.chosen().map(str::to_owned);
            let place = files.list.place();
            files.search(self.folder.as_ref(), chosen.as_deref());
            let kept = files.list.chosen() == chosen.as_deref();
            match place {
                Some(place) if kept => files.list.go_back_to(place, tx),
                // The user has scrolled away from it.
                None if kept => {}
                _ => files.list.scroll_to_chosen(tx),
            }
        }
    }

    /// Rune anchors the first visible row when new rows appear above it.
    /// At the top of the tree, show the new rows instead.
    fn keep_top(&self, tx: &mut Tx) {
        if self.scrolled == 0.0 {
            tx.scroll_to_y(TREE, 0.0);
        }
    }

    /// Refresh the sidebar file list or Git changes.
    fn refresh(&mut self) {
        if self.list_changes {
            if let Some(changes) = self.changes_mut() {
                changes.refresh();
            }
        } else if let Some(folder) = &mut self.folder {
            folder.refresh();
        }
    }

    /// Open the file picker with the paths available so far.
    fn find_file(&mut self) {
        if self.panel.is_some() {
            return;
        }
        let Some(wake) = self.wake.clone() else {
            return;
        };
        if let Some(folder) = &mut self.folder {
            folder.find_files();
        }
        self.panel = Some(Panel::Files(Files::new(self.folder.as_ref(), wake)));
    }

    /// Access the Git diff even when another tab is active.
    pub fn changes(&self) -> Option<&Changes> {
        self.tabs().find_map(|t| match &t.viewer {
            Some(Viewer::Changes(c)) => Some(&**c),
            _ => None,
        })
    }

    pub fn changes_mut(&mut self) -> Option<&mut Changes> {
        self.tabs_mut().find_map(|t| match &mut t.viewer {
            Some(Viewer::Changes(c)) => Some(&mut **c),
            _ => None,
        })
    }

    pub fn diff(&self) -> &DiffState {
        self.changes().map_or(&self.no_diff, Changes::state)
    }

    pub fn diff_mut(&mut self) -> &mut DiffState {
        let tabs = self.halves.iter_mut().flat_map(|h| &mut h.tabs);
        let changes = tabs.into_iter().find_map(|t| match &mut t.viewer {
            Some(Viewer::Changes(c)) => Some(c),
            _ => None,
        });
        match changes {
            Some(c) => c.state_mut(),
            None => &mut self.no_diff,
        }
    }

    /// Whether the diff or the list of changed files is visible.
    fn shows_changes(&self) -> bool {
        let mut shown = self.halves.iter().filter_map(Half::shown);
        self.list_changes || shown.any(|t| t.kind == Kind::Changes)
    }

    /// Return the pane index and tab index for the specified tab kind.
    fn tab_of(&self, kind: Kind) -> Option<(usize, usize)> {
        self.find_tab(|t| t.kind == kind)
    }

    fn show_changes(&mut self, tx: &mut Tx) {
        let (half, index) = match (self.tab_of(Kind::Changes), &self.folder) {
            (Some(at), _) => at,
            (None, Some(folder)) => {
                let path = folder.root().to_owned();
                (self.half, self.push(Kind::Changes, path, Place::Start))
            }
            _ => return,
        };
        self.activate(half, index, tx);
        self.list_changes = true;
        self.save();
    }

    /// Find or open the file in the focused pane and return its tab index.
    fn add(&mut self, path: Location) -> usize {
        match self.here().find(&path) {
            Some(i) => i,
            None => self.push(Kind::File, path, Place::Start),
        }
    }

    fn push(&mut self, kind: Kind, path: Location, place: Place) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let tabs = &mut self.halves[self.half].tabs;
        tabs.push(Tab {
            id,
            kind,
            path,
            place,
            viewer: None,
        });
        tabs.len() - 1
    }

    /// Initialize the active viewer for this pane if necessary.
    fn start_viewer(&mut self, half: usize) {
        let (Some(tab), Some(wake)) = (self.halves[half].shown_mut(), &self.wake) else {
            return;
        };
        if tab.viewer.is_some() {
            return;
        }
        let (id, path, wake) = (tab.id, tab.path.clone(), wake.clone());
        tab.viewer = Some(match tab.kind {
            Kind::Changes => Viewer::Changes(Box::new(Changes::open(path, wake, &self.settings))),
            Kind::Servers => Viewer::Servers(Box::new(Servers::open(self.server.clone(), wake))),
            Kind::File if path.has_extension(&["pdf"]) => {
                Viewer::Pdf(Box::new(Pdf::open(path, id, wake, &tab.place)))
            }
            Kind::File if path.has_extension(&image::EXTENSIONS) => {
                Viewer::Image(Box::new(ImageView::open(path, id, wake, &tab.place)))
            }
            Kind::File => Viewer::Text(Box::new(TextView::open(path, id, wake, &tab.place))),
        });
    }

    /// Open files in tabs and show the last file. Display folders in the sidebar.
    pub fn open(&mut self, paths: Vec<Location>, tx: &mut Tx) {
        let mut last = None;
        for path in paths {
            if path.is_folder() {
                self.open_folder(path, tx);
            } else {
                last = Some(self.add(path));
            }
        }
        if let Some(i) = last {
            self.activate(self.half, i, tx);
        }
        self.save();
    }

    /// Open a known file from the list, even if its name has no extension.
    pub fn open_file(&mut self, path: Location, tx: &mut Tx) {
        let i = self.add(path);
        self.activate(self.half, i, tx);
        self.save();
    }

    /// Open the related file in the other pane if possible. Stay here if only this pane has the
    /// file open.
    fn open_beside(&mut self, from: u64, path: Location, tx: &mut Tx) {
        if let Some((half, _)) = self.find_tab(|t| t.id == from) {
            let has = |h: usize| self.halves.get(h).is_some_and(|h| h.find(&path).is_some());
            let here = has(half) && !has(1 - half);
            self.go_to_half(if here { half } else { 1 - half });
        }
        self.open_file(path, tx);
    }

    fn open_folder(&mut self, path: Location, tx: &mut Tx) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        // Close the changes tab if it belongs to a different folder.
        if let Some((half, i)) = self.tab_of(Kind::Changes)
            && self.halves[half].tabs[i].path != path
        {
            self.close(half, i, tx);
        }
        self.visibility_menu = None;
        self.visibility_check = None;
        self.folder = Some(Folder::with_tex(
            path,
            wake,
            self.settings.show_tex_output_pdfs,
        ));
        self.save();
    }

    fn close_folder(&mut self, tx: &mut Tx) {
        self.visibility_menu = None;
        self.visibility_check = None;
        self.folder = None;
        if let Some((half, i)) = self.tab_of(Kind::Changes) {
            self.close(half, i, tx);
        }
        self.save();
    }

    /// Open the selected server folder and close the folder picker.
    pub fn open_server_folder(&mut self, path: Location, tx: &mut Tx) {
        self.server = self.servers().and_then(|s| s.place());
        self.open_folder(path, tx);
        if let Some((half, i)) = self.tab_of(Kind::Servers) {
            self.close(half, i, tx);
        }
    }

    /// Jump within this document or open a relative link in a tab.
    /// Ask before opening a link in the browser or mail app.
    pub fn follow(&mut self, id: u64, link: &str, tx: &mut Tx) {
        let Some(text) = self.text_in(id) else {
            return;
        };
        let Some(document) = text.rendered() else {
            return;
        };
        match document.target(link) {
            Target::Anchor(anchor) => text.go_to_anchor(&anchor, tx),
            Target::Web(address) => self.ask_external(Opener::Browser, address, tx),
            Target::Mail(address) => self.ask_external(Opener::Mail, address, tx),
            Target::UnsupportedMail => {
                self.notice = Some(language::mail_not_supported().to_owned());
            }
            Target::File(path) if !matches!(&path, Location::Local(p) if p.is_dir()) => {
                self.open_file(path, tx);
            }
            Target::File(_) | Target::Refused => {}
        }
    }

    /// Jump from a PDF position to the corresponding source line.
    pub fn go_to_source(&mut self, id: u64, (x, y): (f32, f32), tx: &mut Tx) {
        if let Some((page, at, words)) = self.pdf_in(id).and_then(|p| p.point(x, y)) {
            self.start_jump(id, Aim::Source { page, at, words }, tx);
        }
    }

    /// Jump from a zero-based source line to the corresponding PDF location.
    pub fn go_to_page(&mut self, id: u64, line: usize, tx: &mut Tx) {
        // Invalidate cached SyncTeX data for PDFs that may have changed in hidden tabs.
        for tab in self.halves.iter().flat_map(|h| &h.tabs) {
            if matches!(&tab.viewer, Some(Viewer::Pdf(p)) if p.may_have_changed()) {
                self.links.invalidate(&tab.path);
            }
        }
        self.start_jump(id, Aim::Page { line, pdf: None }, tx);
    }

    fn start_jump(&mut self, from: u64, to: Aim, tx: &mut Tx) {
        self.links.forget_errors();
        // Show the loading message only for remote SyncTeX files.
        let slow = self.tab(from).is_some_and(|t| t.path.server().is_some());
        self.notice = slow.then(|| language::reading_synctex().to_owned());
        self.jump = Some(Jump {
            from,
            to,
            search: None,
        });
        self.go_on(tx);
    }

    /// Advance the jump with the available data. Return true when it finishes.
    fn go_on(&mut self, tx: &mut Tx) -> bool {
        let Some(mut jump) = self.jump.take() else {
            return false;
        };
        let Some(path) = self.tab(jump.from).map(|t| t.path.clone()) else {
            self.notice = None;
            return true;
        };
        // Match both Windows separators in the source, without changing PDF cache keys.
        let path = if matches!(jump.to, Aim::Page { .. }) {
            path.normal()
        } else {
            path
        };
        if let Aim::Page { line, pdf } = &mut jump.to
            && pdf.is_none()
        {
            if self.panel.is_some()
                || !self
                    .halves
                    .iter()
                    .filter_map(Half::shown)
                    .any(|t| t.id == jump.from)
            {
                self.notice = None;
                return true;
            }
            match self.pdfs_for_line(&path, *line, &mut jump.search) {
                Some(Ok(mut found)) => {
                    if found.len() > 1 {
                        self.notice = None;
                        self.panel = Some(Panel::Pdfs(forward::Pdfs::new(jump.from, *line, found)));
                        return true;
                    }
                    let Some(target) = found.pop() else {
                        self.notice = Some(language::no_pdf().to_owned());
                        return true;
                    };
                    self.open_beside(jump.from, target, tx);
                    *pdf = self.here().shown().map(|t| t.id);
                }
                Some(Err(e)) => {
                    self.notice = Some(e);
                    return true;
                }
                None => {
                    self.jump = Some(jump);
                    return false;
                }
            }
        }
        let ended = match &jump.to {
            Aim::Source { page, at, words } => {
                let around = (*at, words.clone());
                self.reach_source(jump.from, &path, *page, around, tx)
            }
            Aim::Page { line, pdf } => pdf.and_then(|pdf| self.reach_page(&path, *line, pdf, tx)),
        };
        match ended {
            Some(result) => self.notice = result.err(),
            None => self.jump = Some(jump),
        }
        self.jump.is_none()
    }

    /// Return None while the SyncTeX file loads.
    fn reach_source(
        &mut self,
        from: u64,
        pdf: &Location,
        page: usize,
        (at, words): ((f32, f32), Around),
        tx: &mut Tx,
    ) -> Option<Result<(), String>> {
        let origin = match self.links.get(pdf, self.wake.as_ref()?)? {
            Ok(sync) => sync.origin(page, at, words),
            Err(e) => return Some(Err(e.clone())),
        };
        let Some(origin) = origin else {
            return Some(Err(language::no_source_line().to_owned()));
        };
        self.open_beside(from, origin.file.clone(), tx);
        if let Some(Viewer::Text(text)) = self.viewer_mut() {
            text.go_to(origin, tx);
        }
        Some(Ok(()))
    }

    /// Return None while the PDF in tab `id` or its SyncTeX file loads.
    fn reach_page(
        &mut self,
        source: &Location,
        line: usize,
        id: u64,
        tx: &mut Tx,
    ) -> Option<Result<(), String>> {
        let mut shown = self.halves.iter().filter_map(Half::shown);
        let Some(pdf) = shown.find(|t| t.id == id).map(|t| t.path.clone()) else {
            // The user navigated away while the jump was pending.
            return Some(Ok(()));
        };
        if self.pdf_in(id)?.is_reading() {
            return None;
        }
        let areas = match self.links.get(&pdf, self.wake.as_ref()?)? {
            Ok(sync) => sync.areas(source, line),
            Err(e) => return Some(Err(e.clone())),
        };
        if areas.is_empty() {
            return Some(Err(language::no_place_in_pdf().to_owned()));
        }
        self.pdf_in(id)?.mark(areas, tx);
        if let Some(folder) = &mut self.folder {
            folder.mapped_pdf(source, &pdf);
        }
        Some(Ok(()))
    }

    /// Show the tab and focus its pane.
    fn activate(&mut self, half: usize, index: usize, tx: &mut Tx) {
        self.go_to_half(half);
        let here = self.here();
        if index == here.active && here.shown().is_some_and(|t| t.viewer.is_some()) {
            return;
        }
        self.notice = None;
        self.hide(half, tx);
        self.halves[half].active = index;
        self.show(half, tx);
        self.list_changes |= matches!(self.viewer(), Some(Viewer::Changes(_)));
    }

    /// Prepare the active document in this pane for hiding.
    fn hide(&mut self, half: usize, tx: &mut Tx) {
        let shown = self.halves[half].shown_mut();
        match shown.and_then(|t| t.viewer.as_mut()) {
            Some(Viewer::Pdf(p)) => p.hide(),
            Some(Viewer::Text(t)) => t.hide(tx),
            Some(Viewer::Image(i)) => i.hide(),
            Some(Viewer::Changes(_) | Viewer::Servers(_)) | None => {}
        }
    }

    fn show(&mut self, half: usize, tx: &mut Tx) {
        self.start_viewer(half);
        let Some(tab) = self.halves[half].shown_mut() else {
            return;
        };
        tx.scroll_into_view(format!("tab{}", tab.id));
        match &mut tab.viewer {
            Some(Viewer::Pdf(p)) => {
                p.show(tx);
                p.poll(tx);
            }
            Some(Viewer::Text(t)) => {
                t.show(tx);
                t.poll(tx);
            }
            Some(Viewer::Image(i)) => {
                i.show(tx);
                i.poll(tx);
            }
            Some(Viewer::Changes(c)) => c.show(tx),
            // Process pending server responses on the next poll.
            Some(Viewer::Servers(_)) => tx.request_poll(),
            None => {}
        }
    }

    fn close_tab(&mut self, id: u64, tx: &mut Tx) {
        if let Some((half, index)) = self.find_tab(|t| t.id == id) {
            self.close(half, index, tx);
        }
    }

    /// Close the tab. If that leaves one of two panes empty, remove the empty pane.
    fn close(&mut self, half: usize, index: usize, tx: &mut Tx) {
        let here = &mut self.halves[half];
        if index >= here.tabs.len() {
            return;
        }
        let shown = index == here.active;
        let closed = here.take(index);
        let empty = here.tabs.is_empty();
        if let Some(Viewer::Servers(s)) = &closed.viewer {
            self.server = s.place().or(self.server.take());
        }
        self.links.forget(&closed.path);
        self.list_changes &= self.tab_of(Kind::Changes).is_some();
        if empty && self.halves.len() == 2 {
            self.halves.remove(half);
            self.half = 0;
            self.rearranged(tx);
        } else if shown {
            self.show(half, tx);
            let shown = self.halves[half].shown();
            self.list_changes |= shown.is_some_and(|t| t.kind == Kind::Changes);
        }
        self.save();
    }

    /// Open a Windows file or folder dialog, or show the server list.
    fn choose(&mut self, what: &str, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: action(what).to_owned(),
            ..FileDialogOptions::default()
        };
        let local = |paths: Vec<PathBuf>| paths.into_iter().map(Location::Local).collect();
        // If the dialog fails to open, handle it like a cancellation.
        match what {
            FILES => tx.open_files(options, move |s: &mut App, chosen, tx| {
                if let Ok(Some(paths)) = chosen {
                    s.open(local(paths), tx);
                }
            }),
            FOLDER => tx.open_folder(options, move |s: &mut App, chosen, tx| {
                if let Ok(Some(path)) = chosen {
                    s.open(local(vec![path]), tx);
                }
            }),
            SERVER => {
                let (half, i) = self.tab_of(Kind::Servers).unwrap_or_else(|| {
                    let none = Location::Local(PathBuf::new());
                    (self.half, self.push(Kind::Servers, none, Place::Start))
                });
                self.activate(half, i, tx);
            }
            _ => {}
        }
    }

    fn session(&self) -> Session {
        let mut session = Session {
            folder: self.folder.as_ref().map(|f| f.root().to_owned()),
            halves: Vec::new(),
            half: 0,
            ratio: self.ratio,
        };
        for (n, half) in self.halves.iter().enumerate() {
            let mut saved = Tabs::default();
            for (i, tab) in half.tabs.iter().enumerate() {
                if tab.kind == Kind::Servers {
                    continue;
                }
                if i <= half.active {
                    saved.active = saved.tabs.len();
                }
                saved.tabs.push(tab.saved());
            }
            if saved.tabs.is_empty() {
                continue;
            }
            if n == self.half {
                session.half = session.halves.len();
            }
            session.halves.push(saved);
        }
        session
    }

    /// Save the session when it changes. Call this after tab, pane, or folder changes and on exit.
    /// There is no periodic save.
    fn save(&self) {
        self.windows.save(self.window, self.session());
    }

    fn restore(&mut self, session: Session) {
        if let (Some(path), Some(wake)) = (session.folder, &self.wake) {
            self.folder = Some(Folder::with_tex(
                path,
                wake.clone(),
                self.settings.show_tex_output_pdfs,
            ));
        }
        for (n, half) in session.halves.into_iter().enumerate() {
            if n > 0 {
                self.halves.push(Half::default());
            }
            self.half = n;
            for tab in half.tabs {
                let kind = if tab.changes {
                    Kind::Changes
                } else {
                    Kind::File
                };
                self.push(kind, tab.at, tab.place);
            }
            self.halves[n].active = half.active;
        }
        self.half = session.half;
        self.ratio = session.ratio;
    }
}

pub fn setup(s: &mut App, wake: Waker) {
    s.math.set_waker(wake.clone());
    s.begin(Arc::new(move || wake()));
    s.show_others();
}

impl App {
    /// Restore tabs and open command-line paths.
    /// Load only the visible documents.
    fn begin(&mut self, wake: Wake) {
        self.wake = Some(wake.clone());
        let session = std::mem::take(&mut self.first);
        self.restore(session);
        for path in std::mem::take(&mut self.start) {
            if path.is_folder() {
                if let Some((half, i)) = self.tab_of(Kind::Changes)
                    && self.halves[half].tabs[i].path != path
                {
                    self.halves[half].take(i);
                    if self.halves[half].tabs.is_empty() && self.halves.len() == 2 {
                        self.halves.remove(half);
                        self.half = 0;
                    }
                }
                self.folder = Some(Folder::with_tex(
                    path,
                    wake.clone(),
                    self.settings.show_tex_output_pdfs,
                ));
            } else {
                let i = self.add(path);
                self.halves[self.half].active = i;
            }
        }
        for half in 0..self.halves.len() {
            self.start_viewer(half);
        }
        self.list_changes = matches!(self.viewer(), Some(Viewer::Changes(_)));
        self.save();
    }
}

/// Defer updates while the window is hidden. Check for changes when it becomes visible again.
pub fn poll(s: &mut App, _: f64, tx: &mut Tx) -> bool {
    s.screen.set_visible(tx.window_visible());
    if !tx.window_visible() {
        if let Some(c) = s.changes_mut() {
            c.follow(false, tx);
        }
        return false;
    }
    let listed = s.folder.as_mut().is_some_and(Folder::poll);
    let prompted = s.poll_visibility_prompt(tx);
    if listed {
        s.keep_top(tx);
        s.update_finder(tx);
    }
    let mut shown = false;
    if let Some(Panel::Files(files)) = &mut s.panel
        && let Some(open) = files.poll()
    {
        shown = true;
        if open {
            s.take_chosen(tx);
        } else {
            files.list.scroll_to_chosen(tx);
        }
    }
    for tab in s.halves.iter_mut().filter_map(Half::shown_mut) {
        shown |= match &mut tab.viewer {
            Some(Viewer::Pdf(p)) => {
                let changed = p.poll(tx);
                if p.take_replaced() {
                    s.links.invalidate(&tab.path);
                }
                if let Some(problem) = p.take_problem() {
                    s.notice = Some(language::reference_not_copied(&problem));
                }
                changed
            }
            Some(Viewer::Text(t)) => t.poll(tx),
            Some(Viewer::Image(i)) => i.poll(tx),
            Some(Viewer::Servers(v)) => v.poll(),
            Some(Viewer::Changes(_)) | None => false,
        };
    }
    let jumped = s.go_on(tx);
    // Update the list of changed files even when another tab is active.
    let listed_changes = s.shows_changes();
    let compared = s
        .changes_mut()
        .is_some_and(|c| c.poll(tx) | c.follow(listed_changes, tx));
    let drawn = s.math.changed();
    let refused = s.poll_editor() | s.poll_downloads();
    let title = match s.here().shown() {
        Some(tab) => format!("{} - Nunjari", title(tab)),
        None => "Nunjari".to_owned(),
    };
    if s.title != title {
        tx.set_title(title.as_str());
        s.title = title;
    }
    listed || shown || jumped || compared || drawn || refused || prompted
}

/// Handle the chord before the diff viewer can treat it as ordinary Copy.
pub fn on_key_capture(s: &mut App, key: &KeyEvent, tx: &mut Tx) -> bool {
    // Let the in-window menu handle keys before the focused file or document.
    if s.visibility_menu.is_some() {
        return false;
    }
    if s.panel.is_none() && !tx.text_focused() && s.file_shortcut(key, tx) {
        return true;
    }
    if !reference::SHORTCUT.matches_key(key) {
        return false;
    }
    if s.panel.is_none() && !tx.text_focused() && !tx.key_repeat() {
        s.copy_selected_reference(tx);
    }
    true
}

pub fn on_key(s: &mut App, key: &KeyEvent, tx: &mut Tx) -> bool {
    match key.key {
        Key::Command('n') if key.mods.shift => {
            s.open_empty_window();
            return true;
        }
        Key::Command('q') if !key.mods.shift => {
            tx.quit();
            return true;
        }
        _ => {}
    }
    if s.panel.is_some() || s.visibility_menu.is_some() {
        // Leave document shortcuts inactive while a dialog or menu is open.
        return false;
    }
    let escaped = key.key == Key::Escape && (s.jump.take().is_some() | s.notice.take().is_some());
    let id = s.here().shown().map(|t| t.id);
    let mut step = |by| {
        if let Some(id) = id {
            s.step(id, by, None, tx);
        }
    };
    match key.key {
        Key::Command('+' | '=') => step(Step::Larger),
        Key::Command('-') => step(Step::Smaller),
        Key::Command('0') => step(Step::Reset),
        // Ignore key repeats so holding F5 triggers only one refresh.
        Key::Function(5) if tx.key_repeat() => {}
        Key::Function(5) => s.refresh(),
        Key::Command('p') => s.find_file(),
        Key::Command('w') => s.close(s.half, s.here().active, tx),
        Key::Command('o') => s.choose(FILES, tx),
        Key::Command('1') => s.go_to_half(0),
        Key::Command('2') => s.go_to_half(1),
        // On a Korean keyboard, the backslash key can display the won sign (₩).
        Key::Command('\\' | '₩') => s.split(tx),
        Key::Tab if key.mods.cmd || key.mods.ctrl => {
            let count = s.here().tabs.len().max(1);
            let step = if key.mods.shift { count - 1 } else { 1 };
            s.activate(s.half, (s.here().active + step) % count, tx);
        }
        _ => {
            return match s.viewer_mut() {
                Some(Viewer::Text(t)) => t.on_key(key, tx),
                Some(Viewer::Changes(c)) => c.on_key(key, tx),
                Some(Viewer::Pdf(p)) => p.on_key(key, tx),
                Some(Viewer::Image(_) | Viewer::Servers(_)) | None => false,
            } || escaped;
        }
    }
    true
}

/// Key for the scrollable document. It uses the tab ID initially and can change when the tab
/// moves.
pub fn document_key(id: u64) -> String {
    format!("document{id}")
}

/// The key of the field that searches the document in a tab.
pub fn search_key(id: u64) -> String {
    format!("search{id}")
}

/// Show a message in place of the document. Wrap long messages to fit the available width.
pub fn note(k: &Kit, message: String) -> El {
    text(message).max_w(600.0).color(k.c.text_base)
}

pub fn button(k: &Kit, help: &'static str, label: impl Into<String>) -> El {
    control(help, text(label.into()).color(k.c.text_base))
}

fn control(help: &'static str, shown: El) -> El {
    col()
        .key(help)
        .role("button")
        .label(help)
        .focusable(true)
        .padding(6.0)
        .child(shown)
}

/// A field for one line of text, on `fill`. `submit` runs when the user presses Enter.
pub fn field(
    k: &Kit,
    key: String,
    help: &'static str,
    fill: Color,
    value: &TextEdit,
    edit: impl for<'a> Fn(&'a mut App) -> Option<&'a mut TextEdit> + 'static,
    submit: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    framed(fill, input(k, key, help, value, edit).on_submit(submit))
}

/// A single-line input field that fills the available width.
pub fn input(
    k: &Kit,
    key: String,
    help: &'static str,
    value: &TextEdit,
    edit: impl for<'a> Fn(&'a mut App) -> Option<&'a mut TextEdit> + 'static,
) -> El {
    text_input(value, k.ty.ui)
        .key(key)
        .label(help)
        .single_line()
        .caret_blink(false)
        .on_edit_opt(edit)
        .on_input_change(|s: &mut App, tx: &mut Tx| s.typed(tx))
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .color(k.c.text_base)
        .placeholder(help, k.c.text_muted)
}

pub fn framed(fill: Color, input: El) -> El {
    row().px(8.0).py(4.0).radius(4.0).fill(fill).child(input)
}

/// Keep the leading controls and size controls visible. Scroll the middle section if space runs
/// out.
pub fn bar(k: &Kit, first: Vec<El>, items: El, sizes: El) -> El {
    let items = items
        .key("bar")
        .h(BAR)
        .gap(12.0)
        .items_center()
        .shrink()
        .min_w(0.0)
        .scroll_x();
    row()
        .w_full()
        .h(BAR)
        .px(12.0)
        .gap(12.0)
        .items_center()
        .fill(k.c.page)
        .children(first)
        .child(items)
        .child(sizes)
}

/// Controls for font size and zoom. The middle button shows the current value.
/// Click it to choose a size from the menu.
pub fn sizes(k: &Kit, id: u64, help: &'static str, shown: String) -> El {
    let step = |label: &str, help, by| {
        button(k, help, label).on_press(move |s: &mut App, tx: &mut Tx| s.step(id, by, None, tx))
    };
    // Anchor the menu to this tab's button.
    let key = format!("sizes{id}");
    let choose =
        button(k, help, shown)
            .key(key.as_str())
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(menu) = s.size_menu(id) {
                    tx.popup_menu(menu, &key, move |s: &mut App, chosen, tx| {
                        if let Some(chosen) = chosen {
                            s.choose_size(id, chosen, tx);
                        }
                    });
                }
            });
    row()
        .gap(6.0)
        .items_center()
        .child(step("−", language::smaller(), Step::Smaller))
        .child(choose)
        .child(step("+", language::larger(), Step::Larger))
}

fn title(tab: &Tab) -> String {
    match tab.kind {
        Kind::File => tab.path.name(),
        Kind::Changes => language::changes().to_owned(),
        Kind::Servers => language::open_server_folder().to_owned(),
    }
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = s.settings.theme.is_dark(cx.system_dark());
    let k = Kit::neutral(dark);
    let main = match s.halves.len() {
        2 => beside(s.ratio, half(s, 0, &k, dark), half(s, 1, &k, dark), &k),
        _ => half(s, 0, &k, dark),
    };
    let mut root = row().w_full().h_full().fill(k.c.bg_deep);
    if let Some(folder) = &s.folder {
        root = root.child(side(s, folder, &k, dark));
    }
    let mut layer = vec![];
    if let Some(menu) = &s.visibility_menu {
        menu.build(&k, &mut layer);
    }
    root.on_window_focus(|s: &mut App, focused, tx| {
        if focused {
            s.come_back();
            s.read_settings(tx);
        } else {
            s.visibility_menu = None;
        }
        let shown = s.shows_changes();
        if let Some(c) = s.changes_mut().filter(|_| focused && shown) {
            c.look_again();
        }
    })
    .on_drop_files(|s: &mut App, paths, tx| {
        s.open(paths.iter().cloned().map(Location::Local).collect(), tx);
    })
    .child(
        // Keep the scroll position and selection when the file list appears or disappears.
        // Without a key, Rune treats the document area as a new element.
        col()
            .key("main")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .child(main)
            .child(commands(s, &k)),
    )
    .children(s.panel.as_ref().map(|p| {
        match p {
            Panel::Files(files) => files.view(s.folder.as_ref(), &k, dark),
            Panel::Pdfs(pdfs) => pdfs.list.view(
                None,
                pdfs.list
                    .is_empty()
                    .then(|| language::no_such_file().to_owned()),
                None,
                &k,
                dark,
            ),
            Panel::Fonts(fonts) => fonts.view(&k, dark),
            Panel::About => about::view(s.kept.as_ref().map(settings::Store::path), &k),
            Panel::External(asked) => asked.view(&k),
        }
    }))
    .children(layer)
}

/// A pane with tabs above the active document.
fn half(s: &App, half: usize, k: &Kit, dark: bool) -> El {
    let shown = s.halves[half].shown();
    let viewer = shown.and_then(|t| Some((t.id, t.viewer.as_ref()?)));
    let document = match viewer {
        Some((_, Viewer::Pdf(p))) => p.view(k),
        Some((_, Viewer::Text(t))) => t.view(k, dark, &s.settings),
        Some((_, Viewer::Image(i))) => i.view(k, None),
        Some((id, Viewer::Changes(c))) => c.view(id, s, k),
        Some((_, Viewer::Servers(v))) => v.view(k, dark),
        None => start(s, k),
    };
    let two = s.halves.len() == 2;
    let notice = s.notice.as_deref().filter(|_| half == s.half);
    let mut area = col().w_full().grow(1.0).min_h(0.0).child(document);
    if let Some((id, _)) = viewer {
        area = area.on_wheel(move |s: &mut App, turn, tx| s.wheel(id, turn, tx));
    }
    area = area.children(notice.map(|n| self::notice(k, n)));
    if !two {
        area = takes_tabs(area, None, s.over, k);
    }
    let all = col()
        .key(format!("half{half}"))
        .w_full()
        .h_full()
        .min_w(0.0)
        .child(tabs(s, half, k))
        .child(area);
    if !two {
        return all;
    }
    let all = all
        .on_any_press(move |s: &mut App, _, at, _| {
            // Clicking the toolbar must not activate the pane beneath it.
            let [x, y, w, h] = s.commands;
            let command = (x..x + w).contains(&at.window_x) && (y..y + h).contains(&at.window_y);
            if (0.0..at.w).contains(&at.x) && (0.0..at.h).contains(&at.y) && !command {
                s.go_to_half(half);
            }
        })
        .on_focus_within_change(move |s: &mut App, within, _: &mut Tx| {
            if within {
                s.go_to_half(half);
            }
        })
        .on_drop_files(move |s: &mut App, paths, tx| {
            s.go_to_half(half);
            s.open(paths.iter().cloned().map(Location::Local).collect(), tx);
        });
    takes_tabs(all, Some(half), s.over.filter(|&o| o == half), k)
}

/// Show the available actions when no document is open.
fn start(s: &App, k: &Kit) -> El {
    let message = match s.folder {
        Some(_) => language::choose_from_list(),
        None => language::drop_here(),
    };
    let choice = |what: &'static str| {
        button(k, action(what), action(what))
            .fill(k.c.bg_base)
            .radius(4.0)
            .on_press(move |s: &mut App, tx: &mut Tx| s.choose(what, tx))
    };
    let choices = row()
        .gap(12.0)
        .child(choice(FILES))
        .child(choice(FOLDER))
        .child(choice(SERVER));
    col()
        .w_full()
        .h_full()
        .center()
        .gap(16.0)
        .child(choices)
        .child(text(message).color(k.c.text_muted))
}

fn tabs(s: &App, half: usize, k: &Kit) -> El {
    let mut strip = row().key("tabs").shrink().min_w(0.0).h(BAR).scroll_x();
    let here = &s.halves[half];
    for (i, tab) in here.tabs.iter().enumerate() {
        let (id, title) = (tab.id, title(tab));
        let on = i == here.active;
        // Distinguish the focused tab from the active tab in the other pane.
        let bright = on && half == s.half;
        let label = col()
            .key("open")
            .role("tab")
            .label(title.clone())
            .focusable(true)
            .padding(6.0)
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some((half, i)) = s.find_tab(|t| t.id == id) {
                    s.activate(half, i, tx);
                }
            })
            .drag_payload(Dragged(id))
            .on_payload_drag_end(|s: &mut App, _, _| s.over = None)
            .child(text(title).nowrap().color(if bright {
                k.c.text_base
            } else {
                k.c.text_muted
            }));
        let close = button(k, language::close_tab(), "×")
            .on_press(move |s: &mut App, tx: &mut Tx| s.close_tab(id, tx));
        let mut tab = row()
            .key(format!("tab{id}"))
            .h_full()
            .px(6.0)
            .items_center()
            .on_middle_press(move |s: &mut App, tx: &mut Tx| s.close_tab(id, tx))
            .on_secondary_press(move |s: &mut App, _, tx| s.tab_menu(id, tx))
            .child(label)
            .child(close);
        if on {
            tab = tab.fill(k.c.bg_base);
        }
        strip = strip.child(tab);
    }
    let bar = row()
        .w_full()
        .h(BAR)
        .items_center()
        .fill(k.c.page)
        .child(strip)
        .child(el().grow(1.0));
    // Reserve space for the toolbar in the last tab strip.
    let last = half + 1 == s.halves.len();
    bar.children(last.then(|| el().w(s.commands[2])))
}

/// Each window has one toolbar in the upper-right corner.
/// Keep it outside the panes so that it can take focus without switching panes.
fn commands(s: &App, k: &Kit) -> El {
    let (name, sign) = match s.halves.len() {
        2 => (language::join_panes(), &JOIN),
        _ => (language::split_panes(), &SPLIT),
    };
    // Splitting a pane requires a tab to move or copy.
    let works = s.can_split();
    let color = if works { k.c.text_base } else { k.c.text_faint };
    let split = control(name, icon(sign, 19.0).color(color))
        .key("split")
        // Match the height of the menu buttons.
        .py(4.5)
        .help(name)
        .help_keys(["Ctrl", "\\"]);
    let split = match works {
        true => split.on_press(|s: &mut App, tx: &mut Tx| s.split(tx)),
        false => split.disabled(true),
    };
    // Use unique keys. Rune opens each menu below the first element with a matching key.
    const OPEN: &str = "open menu";
    const LOOK: &str = "view menu";
    let menu = |key: &str, name: &'static str| button(k, name, format!("{name} ▾")).key(key);
    let open = menu(OPEN, language::open()).on_press(|_: &mut App, tx: &mut Tx| {
        let item = |what: &str| PopupItem::new(what, action(what));
        let menu = PopupMenu::new()
            .item(item(FILES).shortcut_hint("Ctrl+O"))
            .items([FOLDER, SERVER].map(item));
        tx.popup_menu(menu, OPEN, |s: &mut App, what, tx| {
            if let Some(what) = what {
                s.choose(what, tx);
            }
        });
    });
    let look = menu(LOOK, language::view()).on_press(|s: &mut App, tx: &mut Tx| {
        tx.popup_menu(s.look_menu(), LOOK, |s: &mut App, chosen, tx| {
            if let Some(chosen) = chosen {
                s.change_look(chosen, tx);
            }
        });
    });
    let all = row()
        .key("commands")
        .pin(None, Some(0.0), Some(0.0), None)
        .h(BAR)
        .pl(6.0)
        .gap(6.0)
        .items_center()
        .fill(k.c.page)
        .on_layout(|s: &mut App, at| s.commands = at)
        .child(split)
        .child(el().w(1.0).h(16.0).fill(k.c.border_muted))
        .child(open)
        .child(look);
    match s.halves.len() {
        // Dropping a tab on the toolbar moves it to the right pane.
        2 => takes_tabs(all, Some(1), None, k),
        _ => all,
    }
}

/// Overlay the message at the bottom of the document without shifting the text. Click to dismiss
/// it.
fn notice(k: &Kit, message: &str) -> El {
    let panel = col()
        .key("notice")
        .role("status")
        .label(message)
        .shrink()
        .min_w(0.0)
        .px(12.0)
        .py(8.0)
        .radius(8.0)
        .fill(k.c.bg_base)
        .on_press(|s: &mut App, _: &mut Tx| s.notice = None)
        .child(text(message).wrap_anywhere().color(k.c.text_base));
    row()
        .pin(Some(0.0), None, Some(0.0), Some(16.0))
        .px(16.0)
        .child(k.elevate(panel, &k.elevation.floating))
}

fn side(s: &App, folder: &Folder, k: &Kit, dark: bool) -> El {
    let changes = s.changes().filter(|_| s.list_changes);
    let refresh = button(k, language::refresh_list(), language::refresh())
        .on_press(|s: &mut App| s.refresh());
    let find =
        button(k, language::find_file(), language::find()).on_press(|s: &mut App| s.find_file());
    let mut head = row().h(BAR).px(6.0).items_center();
    if folder.is_git() {
        let choice = |button: El, on| if on { button.fill(k.c.bg_base) } else { button };
        let files = button(k, language::file_list(), language::files())
            .on_press(|s: &mut App| s.list_changes = false);
        let changed = button(k, language::changed_files(), language::changed())
            .on_press(|s: &mut App, tx: &mut Tx| s.show_changes(tx));
        head = head
            .child(choice(files, changes.is_none()))
            .child(choice(changed, changes.is_some()));
    }
    let rows = col().w_full().growth(GrowthSpec::default());
    let rows = match changes {
        Some(c) => rows
            .key("changed")
            .virtual_rows(
                c.len(),
                ROW,
                |s: &App, i| match s.changes().and_then(|c| c.item(i)) {
                    Some(Item::File(f, _)) => format!("change:{}", f.path()).into(),
                    Some(Item::Other(_, path)) => format!("change:{path}").into(),
                    None => "".into(),
                },
                move |s: &App, i| changed_file(s, i, &Kit::neutral(dark)),
            )
            .virtual_rows_version(("changed", c.revision(), dark)),
        None => rows
            .key("files")
            .virtual_rows(
                folder.rows().len(),
                ROW,
                |s: &App, i| {
                    let row = s.folder.as_ref().and_then(|f| f.rows().get(i));
                    row.map_or("".into(), |r| format!("file:{}", r.path).into())
                },
                move |s: &App, i| file(s, i, &Kit::neutral(dark)),
            )
            .virtual_rows_version(("files", folder.revision(), dark)),
    };
    let viewport = col()
        .key(if changes.is_some() {
            "side-changes"
        } else {
            TREE
        })
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(rows);
    let viewport = match changes {
        Some(_) => viewport,
        None => viewport.on_scroll_offset_state(|s: &mut App, at, tx: &mut Tx| {
            s.scrolled = at.offset[1];
            tx.live_only();
        }),
    };
    let close = button(k, language::close_folder(), "×")
        .on_press(|s: &mut App, tx: &mut Tx| s.close_folder(tx));
    let mut side = col().w(SIDE).h_full().fill(k.c.page).child(
        head.child(find)
            .child(refresh)
            .children(filter_button(Some(folder), k).filter(|_| changes.is_none()))
            .child(el().grow(1.0))
            .child(close),
    );
    if changes.is_none() && folder.shows_all() && s.settings.show_visibility_hint {
        side = side.child(
            row()
                .key("visibility-hint")
                .padding(8.)
                .gap(4.)
                .fill(k.c.info.bg)
                .child(
                    text(language::visibility_hint())
                        .font(k.ty.small)
                        .color(k.c.text_base)
                        .wrap()
                        .grow(1.)
                        .min_w(0.),
                )
                .child(
                    button(k, language::dismiss_visibility_hint(), "×").on_press(
                        |s: &mut App, tx: &mut Tx| {
                            s.change_and_write(|p| p.show_visibility_hint = false, tx)
                        },
                    ),
                ),
        );
    }
    if let Some(message) = folder.message().filter(|_| changes.is_none()) {
        side = side.child(
            col()
                .padding(12.0)
                .child(text(message.to_owned()).color(k.c.text_muted)),
        );
    }
    side.children(changes.and_then(|c| c.heading(k)))
        .child(scroll_bar(viewport, k))
}

fn file(s: &App, i: usize, k: &Kit) -> El {
    let Some((folder, r)) = s
        .folder
        .as_ref()
        .and_then(|f| f.rows().get(i).map(|r| (f, r)))
    else {
        return el();
    };
    let shown = s.here().shown().map(|t| &t.path);
    let selected = !r.dir && shown == Some(&folder.full_path(&r.path));
    let mark = match (r.dir, r.open) {
        (false, _) => "",
        (true, false) => "▸",
        (true, true) => "▾",
    };
    let (path, dir) = (r.path.clone(), r.dir);
    let mut line = row()
        .w_full()
        .h(ROW)
        .pl(8.0 + 14.0 * r.depth as f32)
        .items_center()
        .role("button")
        .label(r.path.clone())
        .focusable(true)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            let Some(folder) = &mut s.folder else { return };
            if dir {
                folder.toggle(&path);
            } else {
                let path = folder.full_path(&path);
                s.open_file(path, tx);
            }
        })
        .child(col().w(16.0).child(text(mark).color(k.c.text_muted)))
        .child(
            text(r.name().to_owned())
                .truncate()
                .min_w(0.)
                .color(if r.extra { faded(k) } else { k.c.text_base }),
        );
    line = line.hover_fill(k.c.hover);
    let marker = if let Some(pattern) = folder.inclusion(&r.path) {
        Some((
            &crate::files::INCLUDED,
            k.role_color(rune_kit::TextRole::Added),
            language::inclusion_help(pattern),
        ))
    } else {
        folder.tex_output(&r.path).map(|proof| {
            (
                &crate::files::TEX_OUTPUT,
                crate::files::filter_color(k),
                language::tex_output_help(proof),
            )
        })
    };
    if let Some((symbol, color, help)) = marker {
        line = line
            .child(el().grow(1.))
            .child(
                icon(symbol, 20.)
                    .color(color)
                    .label(help.clone())
                    .help(help),
            )
            .child(el().w(10.));
    }
    if !dir || r.extra {
        let path = r.path.clone();
        line =
            line.on_secondary_press(move |s: &mut App, at, tx| s.file_menu(&path, false, at, tx));
    }
    if selected {
        line = line.fill(k.c.bg_base);
    }
    line
}

/// A row of the changed files. A file without a diff opens in a tab of its own.
fn changed_file(s: &App, i: usize, k: &Kit) -> El {
    let Some(item) = s.changes().and_then(|c| c.item(i)) else {
        return el();
    };
    let (mark, state, color) = item.state(k);
    let (path, compared) = match item {
        Item::File(f, _) => (f.path(), true),
        Item::Other(_, path) => (path, false),
    };
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let target = path.to_owned();
    let menu_path = target.clone();
    row()
        .w_full()
        .h(ROW)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .role("button")
        .label(format!("{state} {path}"))
        .focusable(true)
        .on_secondary_press(move |s: &mut App, at, tx| s.file_menu(&menu_path, true, at, tx))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if compared {
                s.show_changes(tx);
                if let Some(c) = s.changes_mut() {
                    c.go_to_file(i, tx);
                }
            } else if let Some(c) = s.changes() {
                let path = c.full_path(&target);
                s.open_file(path, tx);
            }
        })
        .child(
            col()
                .w(MARK)
                .items_center()
                .child(text(mark).nowrap().color(color)),
        )
        .child(text(name.to_owned()).nowrap().color(color))
        .child(text(folder.to_owned()).nowrap().color(k.c.text_muted))
}

#[cfg(test)]
pub mod tests {
    use std::path::Path;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use rune::{Env, LaunchArgs, Runtime};

    use super::windows::{on_open_args, on_quit};
    use super::*;
    use crate::render::tests::TempDir;
    use crate::session;
    use crate::synctex::Origin;

    /// The tabs and the bar of the viewer are above the document.
    const TOP: f32 = 2.0 * BAR;

    fn open(path: &Path) -> (Runtime<App>, Receiver<()>) {
        let (tx, rx) = channel();
        let mut app = App::new(None, None, vec![Location::Local(path.to_owned())]);
        app.begin(Arc::new(move || tx.send(()).unwrap_or_default()));
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut rt = Runtime::new(app, view, (900.0, 600.0), env);
        rt.frame(0.0);
        (rt, rx)
    }

    /// Handle wake-ups from `events` as the window does.
    fn run(rt: &mut Runtime<App>, rx: &Receiver<()>, events: usize) {
        for _ in 0..events {
            rx.recv_timeout(Duration::from_secs(10)).expect("a wake-up");
            rt.update(|s, tx| {
                s.text().unwrap().poll(tx);
            });
        }
        rt.frame(0.0);
        rt.frame(0.1);
    }

    #[test]
    fn copies_a_selection_that_reaches_beyond_the_rows_on_screen() {
        let dir = TempDir::new("copy");
        let path = dir.0.join("긴 글.txt");
        let body: String = (0..3000).map(|i| format!("줄 {i}\n")).collect();
        std::fs::write(&path, &body).unwrap();
        let (mut rt, rx) = open(&path);
        run(&mut rt, &rx, 1);
        rt.pointer_move(100.0, TOP + 5.0);
        rt.pointer_down(100.0, TOP + 5.0);
        rt.pointer_move(700.0, TOP + 200.0);
        rt.frame(0.1);
        rt.update(|s, tx| {
            let text = s.text().unwrap();
            text.scroll_to(2000, tx);
        });
        rt.frame(0.1);
        rt.pointer_move(700.0, TOP + 201.0);
        rt.frame(0.1);
        rt.pointer_up(700.0, TOP + 201.0);
        let selected = rt.selection().expect("a selection").text().to_owned();
        assert!(
            selected.lines().count() > 1900,
            "{}",
            selected.lines().count()
        );
        assert!(body.contains(&selected));
    }

    #[test]
    #[ignore = "prints timings"]
    fn times_a_large_file() {
        let path = std::env::var("NUNJARI_LARGE")
            .expect("Set NUNJARI_LARGE to the path of a large text file.");
        let start = std::time::Instant::now();
        let (mut rt, rx) = open(Path::new(&path));
        run(&mut rt, &rx, 1);
        println!("text on screen: {:?}", start.elapsed());
        // Languages without syntax highlighting send no further update.
        let _ = rx.recv_timeout(Duration::from_secs(5));
        println!("colours ready: {:?}", start.elapsed());
        rt.update(|s, tx| {
            s.text().unwrap().poll(tx);
        });
        rt.frame(0.1);
        rt.pointer_move(400.0, 300.0);
        let mut ms: Vec<f64> = (0..300)
            .map(|_| {
                let t = std::time::Instant::now();
                rt.wheel(400.0, 300.0, -100.0);
                rt.frame(1.0 / 60.0);
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        let mut top = 0;
        rt.update(|s, _| top = s.text().unwrap().top());
        ms.sort_by(f64::total_cmp);
        println!(
            "frames: median {:.1} ms, p95 {:.1} ms, max {:.1} ms; line {top}",
            ms[150], ms[285], ms[299]
        );
    }

    #[test]
    fn an_edit_above_keeps_the_lines_on_screen() {
        let dir = TempDir::new("place");
        let path = dir.0.join("a.txt");
        let body: String = (0..3000).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&path, &body).unwrap();
        let (mut rt, rx) = open(&path);
        run(&mut rt, &rx, 1);
        rt.update(|s, tx| s.text().unwrap().scroll_to(1500, tx));
        rt.frame(0.1);
        let top = |rt: &mut Runtime<App>| {
            let mut line = String::new();
            rt.update(|s, _| line = s.text().unwrap().top_line().to_owned());
            line
        };
        assert_eq!(top(&mut rt), "line 1500");
        std::fs::write(&path, format!("new\nnew\n{body}")).unwrap();
        run(&mut rt, &rx, 2);
        assert_eq!(top(&mut rt), "line 1500");
    }

    const MARKDOWN: &str = "[다음 문서](%EC%A0%88/%EB%8B%A4%EC%9D%8C%201.md)\n\n";

    #[test]
    fn copies_every_paragraph_of_a_markdown_document() {
        let dir = TempDir::new("copy-md");
        let path = dir.0.join("긴 글.md");
        let body: String = (0..400).map(|i| format!("문단 {i} 끝\n\n")).collect();
        std::fs::write(&path, &body).unwrap();
        let (mut rt, rx) = open(&path);
        run(&mut rt, &rx, 1);
        rt.pointer_move(25.0, TOP + 36.0);
        rt.pointer_down(25.0, TOP + 36.0);
        rt.pointer_move(700.0, TOP + 200.0);
        rt.frame(0.1);
        for _ in 0..60 {
            rt.wheel(700.0, TOP + 200.0, -300.0);
            rt.frame(0.1);
        }
        rt.pointer_move(700.0, TOP + 201.0);
        rt.frame(0.1);
        rt.pointer_up(700.0, TOP + 201.0);
        let selected = rt.selection().expect("a selection").text().to_owned();
        let count = (0..400)
            .take_while(|i| selected.contains(&format!("문단 {i} 끝")))
            .count();
        assert!(count > 100, "{count}: {selected:.200}");
        // No paragraph is missing between the first and the last.
        assert_eq!(selected.matches("문단").count(), count);
    }

    #[test]
    fn a_link_opens_the_document_and_coming_back_keeps_the_place() {
        let dir = TempDir::new("link");
        let path = dir.0.join("a.md");
        let next = dir.0.join("절").join("다음 1.md");
        std::fs::create_dir(dir.0.join("절")).unwrap();
        std::fs::write(&next, "다음").unwrap();
        let rest: String = (0..200)
            .map(|i| {
                format!(
                    "{}\n\n| 가 | 나 |\n| --- | --- |\n| {i} | $x^2$ |\n\n",
                    prose(2 * (i % 97))
                )
            })
            .collect();
        std::fs::write(&path, format!("{rest}{MARKDOWN}{rest}")).unwrap();
        let (mut rt, rx) = open(&path);
        run(&mut rt, &rx, 1);
        let shown = |rt: &mut Runtime<App>| rt.find_by_role("link", "다음 문서").map(|e| e.rect);
        for _ in 0..2000 {
            if shown(&mut rt).is_ok_and(|r| r[1] < 400.0) {
                break;
            }
            rt.wheel(400.0, 300.0, -100.0);
            rt.frame(0.1);
        }
        let before = shown(&mut rt).expect("the link on screen");
        assert!(before[1] < 400.0, "{before:?}");
        rt.click_by_role("link", "다음 문서");
        rt.frame(0.1);
        rt.update(|s, _| {
            assert_eq!(
                s.halves[0].tabs[s.halves[0].active].path,
                Location::Local(next.clone())
            )
        });
        rt.update(|s, tx| s.activate(0, 0, tx));
        rt.frame(0.1);
        rt.frame(0.1);
        let before = before[1];
        let after = shown(&mut rt).expect("the link on screen again");
        assert!((after[1] - before).abs() < 2.0, "{before:?} {after:?}");
        // Switch to Markdown source and back to the rendered document.
        rt.click_by_role("button", "원문 보기");
        rt.frame(0.1);
        rt.click_by_role("button", "렌더링한 문서 보기");
        rt.frame(0.1);
        rt.frame(0.1);
        let after = shown(&mut rt).expect("the link after the source");
        assert!((after[1] - before).abs() < 2.0, "{before:?} {after:?}");
        // An edit above moves the text by the new paragraph and by heights not known yet.
        std::fs::write(&path, format!("새 문단\n\n{rest}{MARKDOWN}{rest}")).unwrap();
        let mut tries = 0;
        let edited = |rt: &mut Runtime<App>| {
            let mut edited = false;
            rt.update(|s, _| edited = s.text().unwrap().top_line() == "새 문단");
            edited
        };
        while !edited(&mut rt) && tries < 5 {
            run(&mut rt, &rx, 1);
            tries += 1;
        }
        let after = shown(&mut rt).expect("the link after the edit");
        assert!((after[1] - before).abs() < 150.0, "{before:?} {after:?}");
    }

    /// Starts Nunjari with the session in `store`, as `main` does.
    pub(super) fn begin(store: &Path, start: Vec<Location>) -> (Runtime<App>, Receiver<()>) {
        let (tx, rx) = channel();
        let settings = settings::Store::open(store.with_file_name("settings.json"));
        let mut app = App::new(Some(store.to_owned()), Some(settings), start);
        app.begin(Arc::new(move || tx.send(()).unwrap_or_default()));
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut rt = Runtime::new(app, view, (900.0, 600.0), env);
        rt.frame(0.0);
        (rt, rx)
    }

    /// Handles wake-ups until `done`.
    pub(super) fn until(rt: &mut Runtime<App>, rx: &Receiver<()>, done: impl Fn(&App) -> bool) {
        while !done(&rt.state) {
            rx.recv_timeout(Duration::from_secs(20)).expect("a wake-up");
            rt.update(|s, tx| {
                poll(s, 0.0, tx);
            });
        }
        for _ in 0..4 {
            rt.frame(0.1);
        }
    }

    pub(super) fn names(s: &App) -> Vec<String> {
        s.halves[0].tabs.iter().map(title).collect()
    }

    impl App {
        /// The PDF in the focused pane.
        pub(super) fn pdf(&mut self) -> Option<&mut Pdf> {
            self.pdf_in(self.here().shown()?.id)
        }

        fn text(&mut self) -> Option<&mut TextView> {
            self.text_in(self.here().shown()?.id)
        }
    }

    fn shown_text(rt: &Runtime<App>) -> Option<&TextView> {
        rt.state.shown_text(rt.state.here().shown()?.id)
    }

    fn resize(s: &mut App, change: impl FnOnce(&mut Size), tx: &mut Tx) {
        s.resize(s.here().shown().unwrap().id, change, tx);
    }

    /// Jump from the specified source line in the focused pane to the corresponding PDF location.
    fn go_to_page(s: &mut App, line: usize, tx: &mut Tx) {
        s.go_to_page(s.here().shown().unwrap().id, line, tx);
    }

    /// Whether the visible document has finished loading.
    pub(super) fn loaded(s: &App) -> bool {
        match s.viewer() {
            Some(Viewer::Pdf(p)) => p.pages() > 0,
            Some(Viewer::Text(t)) => !t.top_line().is_empty(),
            Some(Viewer::Image(i)) => i.is_drawn(),
            _ => false,
        }
    }

    #[test]
    fn a_new_start_opens_the_tabs_where_they_were() {
        let dir = TempDir::new("restore");
        let (store, a, b, c, d) = (
            dir.0.join("session.json"),
            dir.0.join("가 나.txt"),
            dir.0.join("b.md"),
            dir.0.join("c.pdf"),
            dir.0.join("d.txt"),
        );
        let lines: String = (0..3000).map(|i| format!("line {i}\n")).collect();
        let blocks: String = (0..300)
            .map(|i| format!("{}\n\n## 절 {i}\n\n", prose(2 + 2 * (i % 97))))
            .collect();
        std::fs::write(&a, lines).unwrap();
        std::fs::write(&b, blocks).unwrap();
        std::fs::write(&c, crate::render::tests::pdf(9)).unwrap();
        std::fs::write(&d, "d").unwrap();
        let files = [&a, &b, &d, &c].map(|p| Location::Local(p.clone()));
        let (mut rt, rx) = begin(&store, files.to_vec());
        until(&mut rt, &rx, loaded);
        rt.wheel(400.0, 300.0, -3000.0);
        rt.frame(0.1);
        rt.update(|s, tx| {
            on_key(s, &KeyEvent::from(Key::Command('+')), tx);
        });
        rt.frame(0.1);
        rt.update(|s, tx| s.activate(0, 0, tx));
        until(&mut rt, &rx, loaded);
        rt.update(|s, tx| s.text().unwrap().scroll_to(1500, tx));
        rt.frame(0.1);
        rt.update(|s, tx| s.activate(0, 1, tx));
        until(&mut rt, &rx, loaded);
        for _ in 0..80 {
            rt.wheel(400.0, 300.0, -300.0);
            rt.frame(0.1);
        }
        // Visible headings and their vertical positions.
        let headings = |rt: &Runtime<App>| -> Vec<(usize, f32)> {
            (0..300)
                .filter_map(|i| Some((i, rt.find_by_role("heading", &format!("절 {i}")).ok()?)))
                .map(|(i, e)| (i, e.rect[1]))
                .filter(|h| (0.0..600.0).contains(&h.1))
                .collect()
        };
        let before = headings(&rt);
        assert!(before[0].0 > 5, "{before:?}");
        rt.update(on_quit);
        let session = rt.state.session();
        drop(rt);
        std::fs::remove_file(&d).unwrap();

        let (mut rt, rx) = begin(&store, Vec::new());
        assert_eq!(names(&rt.state), ["가 나.txt", "b.md", "c.pdf"]);
        let read = |s: &App| {
            s.halves[0]
                .tabs
                .iter()
                .map(|t| t.viewer.is_some())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            read(&rt.state),
            [false, true, false],
            "only the tab on screen"
        );
        until(&mut rt, &rx, loaded);
        let after = headings(&rt);
        assert_eq!(after[0].0, before[0].0);
        assert!(
            (after[0].1 - before[0].1).abs() < 2.0,
            "{before:?} {after:?}"
        );
        rt.update(|s, tx| s.activate(0, 0, tx));
        until(&mut rt, &rx, loaded);
        assert_eq!(shown_text(&rt).unwrap().top_line(), "line 1500");
        rt.update(|s, tx| s.activate(0, 2, tx));
        until(&mut rt, &rx, loaded);
        let place = |place: &Place| match place {
            Place::Page {
                page,
                fraction,
                zoom,
            } => (*page, *fraction, zoom.expect("a zoom")),
            other => panic!("{other:?}"),
        };
        let was = place(&session.halves[0].tabs[3].place);
        let is = place(&rt.state.session().halves[0].tabs[2].place);
        assert!(
            was.0 > 0 && was.0 == is.0 && was.2 == is.2,
            "{was:?} {is:?}"
        );
        assert!((was.1 - is.1).abs() < 0.01, "{was:?} {is:?}");
    }

    #[test]
    fn a_forced_end_keeps_the_tabs() {
        let dir = TempDir::new("forced");
        let store = dir.0.join("session.json");
        let paths = ["a.txt", "b.txt", "c.txt"].map(|n| dir.0.join(n));
        for path in &paths {
            std::fs::write(path, "글").unwrap();
        }
        let (mut rt, _rx) = begin(&store, Vec::new());
        rt.update(|s, tx| s.open(paths.iter().cloned().map(Location::Local).collect(), tx));
        rt.update(|s, tx| s.close(0, 1, tx));
        rt.update(|s, tx| s.open(vec![Location::Local(dir.0.clone())], tx));
        // Without `on_quit`.
        drop(rt);
        let (rt, _rx) = begin(&store, vec![Location::Local(paths[0].clone())]);
        assert_eq!(names(&rt.state), ["a.txt", "c.txt"]);
        assert_eq!(rt.state.halves[0].active, 0, "the file of the command line");
        let folder = rt.state.folder.as_ref().unwrap().root();
        assert_eq!(*folder, Location::Local(dir.0.clone()));
    }

    #[test]
    fn the_middle_button_closes_the_tab_under_it() {
        let dir = TempDir::new("middle");
        let store = dir.0.join("session.json");
        let paths = ["a.txt", "b.txt", "c.txt"].map(|n| dir.0.join(n));
        for path in &paths {
            std::fs::write(path, "글").unwrap();
        }
        let (mut rt, _rx) = begin(&store, paths.map(Location::Local).to_vec());
        rt.update(|s, tx| s.activate(0, 1, tx));
        rt.frame(0.1);
        let mut press = |name: &str| {
            let tab = rt.find_by_role("tab", name).unwrap().rect;
            let (x, y) = (tab[0] + tab[2] / 2.0, tab[1] + tab[3] / 2.0);
            rt.button_down(x, y, rune::PointerButton::Middle);
            rt.button_up(x, y, rune::PointerButton::Middle);
            rt.frame(0.1);
            (names(&rt.state), rt.state.halves[0].active)
        };
        assert_eq!(press("a.txt"), (vec!["b.txt".into(), "c.txt".into()], 0));
        assert_eq!(press("c.txt"), (vec!["b.txt".into()], 0));
        assert_eq!(press("b.txt"), (vec![], 0));
        // The three ways to open something are offered again.
        assert!(rt.find_by_role("button", action(SERVER)).is_ok());
    }

    #[test]
    fn files_are_added_in_every_way() {
        let dir = TempDir::new("add");
        let store = dir.0.join("session.json");
        let file = |name: &str| {
            let path = dir.0.join(name);
            std::fs::write(&path, "글").unwrap();
            path
        };
        let (mut rt, _rx) = begin(&store, Vec::new());
        // Drop a folder and several files, including one file twice.
        let folder = dir.0.join("폴더 1");
        std::fs::create_dir(&folder).unwrap();
        let dropped = vec![
            file("가 1.txt"),
            folder.clone(),
            file("b.md"),
            file("가 1.txt"),
        ];
        rt.drop_files(dropped, Some((400.0, 300.0)));
        rt.frame(0.1);
        assert_eq!(names(&rt.state), ["가 1.txt", "b.md"]);
        assert_eq!(rt.state.halves[0].active, 0);
        assert_eq!(
            *rt.state.folder.as_ref().unwrap().root(),
            Location::Local(folder)
        );
        // Select two files in the Windows file dialog.
        rt.click_by_role("button", language::open());
        rt.frame(0.1);
        rt.resolve_popup(Some(FILES)).unwrap();
        rt.frame(0.1);
        assert!(rt.file_dialog_multiple());
        let chosen = vec![file("c.txt"), file("d.txt")];
        rt.resolve_file_dialog_files(Some(chosen)).unwrap();
        rt.frame(0.1);
        assert_eq!(names(&rt.state), ["가 1.txt", "b.md", "c.txt", "d.txt"]);
        assert_eq!(rt.state.halves[0].active, 3);
        // Cancel the file dialog.
        rt.update(|s, tx| {
            on_key(s, &KeyEvent::from(Key::Command('o')), tx);
        });
        rt.frame(0.1);
        rt.resolve_file_dialog_files(None).unwrap();
        // A second start, from another folder.
        file("e 1.txt");
        let launch = LaunchArgs::new(vec!["e 1.txt".into()], Some(dir.0.clone()));
        rt.update(|s, tx| on_open_args(s, launch, tx));
        assert_eq!(names(&rt.state)[4..], ["e 1.txt"]);
        assert_eq!(rt.state.halves[0].active, 4);
        // The saved session excludes the server folder picker.
        rt.update(|s, tx| s.choose(SERVER, tx));
        assert_eq!(names(&rt.state)[5..], [action(SERVER)]);
        let [session] = session::read(&store).try_into().expect("one window");
        assert_eq!(
            (session.halves[0].tabs.len(), session.halves[0].active),
            (5, 4)
        );
    }

    #[test]
    fn the_theme_is_chosen_and_kept() {
        let dir = TempDir::new("theme-menu");
        let store = dir.0.join("session.json");
        let (mut rt, _rx) = begin(&store, Vec::new());
        assert_eq!(rt.state.settings.theme, Theme::System);
        for theme in [Theme::Light, Theme::Dark] {
            rt.click_by_role("button", language::view());
            rt.frame(0.1);
            rt.resolve_popup(Some(theme.id())).unwrap();
            rt.frame(0.1);
            assert_eq!(rt.state.settings.theme, theme);
        }
        // Dismiss the menu without choosing an item.
        rt.click_by_role("button", language::view());
        rt.frame(0.1);
        rt.resolve_popup(None).unwrap();
        drop(rt);
        let (rt, _rx) = begin(&store, Vec::new());
        assert_eq!(rt.state.settings.theme, Theme::Dark);
    }

    #[test]
    fn a_font_is_chosen_by_its_name() {
        let dir = TempDir::new("fonts");
        let store = dir.0.join("session.json");
        // Each line wraps at different positions depending on the font.
        let long = |i| format!("{i} {}\n", "wide and narrow words ".repeat(12));
        let path = dir.0.join("a.txt");
        std::fs::write(&path, (0..600).map(long).collect::<String>()).unwrap();
        let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
        until(&mut rt, &rx, loaded);
        let id = rt.state.here().shown().unwrap().id;
        rt.update(|s, tx| s.text_in(id).unwrap().scroll_to(300, tx));
        let frames = |rt: &mut Runtime<App>| {
            for _ in 0..4 {
                rt.frame(0.1);
            }
        };
        frames(&mut rt);
        let place = |rt: &Runtime<App>| rt.state.here().shown().unwrap().place();
        assert_eq!(place(&rt), Place::Line(300));
        let open = |rt: &mut Runtime<App>, what: &str| {
            rt.click_by_role("button", language::view());
            rt.frame(0.1);
            rt.resolve_popup(Some(what)).unwrap();
            frames(rt);
        };
        let kept = |code| {
            let file = store.with_file_name("settings.json");
            let read = settings::Store::open(file).read().unwrap();
            read.settings.unwrap().font(code).clone()
        };
        let code = |rt: &Runtime<App>| rt.font_families().1.to_owned();
        assert_eq!(code(&rt), "ui-monospace");

        // Preview the selected font, then cancel to restore the previous font.
        open(&mut rt, CODE_FONT);
        type_text(&mut rt, "courier");
        frames(&mut rt);
        assert_eq!(code(&rt), "\"Courier New\", ui-monospace");
        assert_eq!(place(&rt), Place::Line(300));
        assert!(rt.find_by_role("option", "Arial").is_err(), "not for code");
        assert_eq!(kept(true), None);
        press(&mut rt, Key::Escape);
        frames(&mut rt);
        assert_eq!(code(&rt), "ui-monospace");
        assert_eq!(place(&rt), Place::Line(300));
        assert!(rt.state.panel.is_none());

        // Enter saves the font. The picker selects it the next time it opens.
        open(&mut rt, CODE_FONT);
        type_text(&mut rt, "courier");
        press(&mut rt, Key::Enter);
        frames(&mut rt);
        assert!(rt.state.panel.is_none());
        assert_eq!(kept(true).as_deref(), Some("Courier New"));
        assert_eq!(place(&rt), Place::Line(300));
        open(&mut rt, CODE_FONT);
        assert!(rt.find_by_role("option", "Courier New").is_ok(), "in sight");
        press(&mut rt, Key::Down);
        frames(&mut rt);
        assert_ne!(code(&rt), "\"Courier New\", ui-monospace");
        // If no font matches, restore the font in use before the picker opened.
        type_text(&mut rt, "no such font");
        press(&mut rt, Key::Enter);
        frames(&mut rt);
        assert_eq!(code(&rt), "\"Courier New\", ui-monospace");
        assert!(rt.state.panel.is_some());
        press(&mut rt, Key::Escape);
        frames(&mut rt);
        assert_eq!(code(&rt), "\"Courier New\", ui-monospace");

        // Search by the Korean name and click the matching font.
        open(&mut rt, TEXT_FONT);
        type_text(&mut rt, "맑은");
        rt.frame(0.1);
        rt.click_by_role("option", "Malgun Gothic");
        frames(&mut rt);
        assert_eq!(rt.font_families().0, "\"Malgun Gothic\", Inter");
        assert_eq!(kept(false).as_deref(), Some("Malgun Gothic"));
        open(&mut rt, TEXT_FONT);
        type_text(&mut rt, "기본");
        press(&mut rt, Key::Enter);
        frames(&mut rt);
        assert_eq!(rt.font_families().0, "Inter");
        assert_eq!(kept(false), None);
    }

    /// Select an item from the View menu and let the window update.
    pub(super) fn choose_look(rt: &mut Runtime<App>, what: &str) {
        rt.click_by_role("button", language::view());
        rt.frame(0.1);
        rt.resolve_popup(Some(what)).unwrap();
        for _ in 0..4 {
            rt.frame(0.1);
        }
    }

    #[test]
    fn the_app_tells_what_it_is() {
        let dir = TempDir::new("about");
        let store = dir.0.join("session.json");
        let (mut rt, rx) = begin(&store, Vec::new());
        choose_look(&mut rt, ABOUT);
        let texts = |rt: &mut Runtime<App>| -> Vec<String> {
            let elements = rt.elements().into_iter();
            elements.filter_map(|e| Some(e.text?.to_string())).collect()
        };
        let shown = texts(&mut rt).join("\n");
        let settings = store.with_file_name("settings.json");
        for part in [
            env!("CARGO_PKG_VERSION"),
            env!("NUNJARI_COMMIT"),
            settings.to_str().unwrap(),
        ] {
            assert!(shown.contains(part), "{part}: {shown}");
        }
        assert!(rt.take_url_requests().is_empty(), "nothing opens by itself");
        rt.click_by_role("button", language::open_repository());
        assert_eq!(rt.take_url_requests(), [about::REPOSITORY]);
        press(&mut rt, Key::Escape);
        assert!(rt.state.panel.is_none());

        choose_look(&mut rt, ABOUT);
        rt.click_by_role("button", language::show_licenses());
        until(&mut rt, &rx, loaded);
        assert!(rt.state.panel.is_none());
        assert_eq!(names(&rt.state), ["licenses.txt"]);
        let written = std::fs::read_to_string(dir.0.join("licenses.txt")).unwrap();
        assert!(written.starts_with("Nunjari\n\nMIT License"));
        assert!(written.contains("- hayro ") && written.contains("SIL OPEN FONT LICENSE"));
        // The tab comes back when the app starts again.
        drop(rt);
        let (rt, _rx) = begin(&store, Vec::new());
        assert_eq!(names(&rt.state), ["licenses.txt"]);
    }

    #[test]
    fn dropping_text_in_a_nonempty_file_query_preserves_the_existing_text() {
        let dir = TempDir::new("query-drop");
        let (mut rt, _) = begin(&dir.0.join("session.json"), Vec::new());
        press(&mut rt, Key::Command('p'));
        type_text(&mut rt, "abcd");
        let field = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(crate::choice::FIELD))
            .unwrap();
        let [x, y, _, h] = field.rect;
        let at = Some((x + 1.0, y + h / 2.0));
        rt.drag_text(at);
        rt.frame(0.1);
        rt.drop_text("prefix", at);
        rt.frame(0.1);
        assert_eq!(rt.state.choice().unwrap().query.text, "prefixabcd");
    }

    #[test]
    fn the_language_is_chosen_and_kept() {
        let dir = TempDir::new("language");
        let store = dir.0.join("session.json");
        let path = dir.0.join("a.txt");
        std::fs::write(&path, "one line\n".repeat(600)).unwrap();
        let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
        until(&mut rt, &rx, loaded);
        let id = rt.state.here().shown().unwrap().id;
        rt.update(|s, tx| s.text_in(id).unwrap().scroll_to(300, tx));
        rt.frame(0.1);
        rt.frame(0.1);
        press(&mut rt, Key::Command('f'));
        choose_look(&mut rt, Break::Word.id());
        // All text on screen and in the view menu.
        let texts = |rt: &mut Runtime<App>| {
            let elements = rt.elements().into_iter();
            let texts = elements.flat_map(|e| [e.text.map(|t| t.to_string()), e.label]);
            let mut texts: Vec<String> = texts.flatten().collect();
            rt.click_by_role("button", language::view());
            rt.frame(0.1);
            texts.push(format!("{:?}", rt.popup_menu().expect("the menu")));
            rt.resolve_popup(None).unwrap();
            texts
        };
        let hangul = |texts: &[String]| -> Vec<String> {
            let is_hangul = |c| ('가'..='힣').contains(&c);
            let with = texts.iter().filter(|t| t.contains(is_hangul));
            with.cloned().collect()
        };
        let place = |rt: &Runtime<App>| rt.state.here().shown().unwrap().place();
        let schema = || {
            let schema = std::fs::read_to_string(dir.0.join("settings.schema.json"));
            schema.unwrap().contains("Nunjari 설정")
        };
        // The search bar covers the lines before this one.
        let before = Place::Line(302);
        let korean = texts(&mut rt);
        assert!(hangul(&korean).len() > 5, "{korean:?}");
        assert!(korean.last().unwrap().contains("줄 나눔 기준"));
        assert_eq!(rt.state.settings.line_break(), Break::Word);
        assert_eq!((place(&rt), schema()), (before.clone(), true));

        choose_look(&mut rt, "language en");
        assert_eq!(names(&rt.state), ["a.txt"]);
        assert_eq!((place(&rt), schema()), (before.clone(), false));
        let mut english = texts(&mut rt);
        // The menu item for the language stays readable for everyone.
        let menu = english.pop().unwrap();
        let menu = menu.replace("언어 / Language", "").replace("한국어", "");
        english.push(menu.clone());
        assert_eq!(hangul(&english), [""; 0]);
        assert!(menu.contains("Word wrap") && !menu.contains("Break Korean lines"));
        assert!(rt.find_by_role("button", "Close search").is_ok());
        // Rune's default applies to Korean text, and the setting is kept for later.
        assert_eq!(rt.state.settings.line_break(), Break::Letter);
        assert_eq!(rt.state.settings.korean_break, Break::Word);
        drop(rt);

        let (mut rt, rx) = begin(&store, Vec::new());
        until(&mut rt, &rx, loaded);
        assert_eq!(rt.state.settings.language, Language::English);
        assert!(rt.find_by_role("button", "View").is_ok());
        choose_look(&mut rt, "language ko");
        assert_eq!(rt.state.settings.line_break(), Break::Word);
        assert!(texts(&mut rt).last().unwrap().contains("줄 나눔 기준"));
        choose_look(&mut rt, Break::Letter.id());
    }

    /// Collect the prefixes of the rendered paragraph containing `part` that end at a line break
    /// for any tested width.
    fn breaks_in(rt: &Runtime<App>, part: &str) -> std::collections::BTreeSet<String> {
        let drawn = rt.elements().into_iter().filter_map(|e| e.text);
        let text = drawn.map(|t| t.to_string()).find(|t| t.contains(part));
        let text = text.expect("the paragraph");
        let style = Kit::neutral(false).ty.body;
        let mut before = std::collections::BTreeSet::new();
        let options =
            rune::text::RichLayoutOptions::new().word_break(rt.state.settings.word_break());
        for width in 1..500 {
            let lines =
                rune::text::measure_line_metrics_with(&text, style, Some(width as f32), options);
            before.extend(lines[1..].iter().map(|l| text[..l.range.start].to_owned()));
        }
        before
    }

    /// Return the bounding rectangle of the first element with the specified text.
    fn rect_of(rt: &Runtime<App>, text: &str) -> [f32; 4] {
        let mut elements = rt.elements().into_iter();
        let found = elements.find(|e| e.text.as_deref() == Some(text));
        found.unwrap_or_else(|| panic!("{text:.40}")).rect
    }

    #[test]
    fn long_lines_wrap_or_scroll_sideways() {
        let dir = TempDir::new("wrap");
        let store = dir.0.join("session.json");
        let long = |i| format!("{i}\t{}이곳{i} {}", prose(80), prose(40));
        let path = dir.0.join("a.txt");
        std::fs::write(&path, (0..600).map(|i| long(i) + "\n").collect::<String>()).unwrap();
        let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
        until(&mut rt, &rx, loaded);
        let id = rt.state.here().shown().unwrap().id;
        rt.update(|s, tx| s.text_in(id).unwrap().scroll_to(300, tx));
        for _ in 0..4 {
            rt.frame(0.1);
        }
        let place = |rt: &Runtime<App>| rt.state.here().shown().unwrap().place();
        let line = |rt: &Runtime<App>, i| rect_of(rt, &long(i));
        assert_eq!(place(&rt), Place::Line(300));
        let wrapped = line(&rt, 302);
        let window = rt.viewport().0;
        assert!(wrapped[2] < window && wrapped[3] > 60.0, "{wrapped:?}");

        choose_look(&mut rt, WRAP);
        assert_eq!(place(&rt), Place::Line(300));
        let whole = line(&rt, 302);
        assert!(whole[2] > 2.0 * window && whole[3] < 30.0, "{whole:?}");
        let number = rect_of(&rt, "303");
        // Scroll horizontally to the search result and keep the line numbers visible.
        type_into_search(&mut rt, "이곳305");
        let found = line(&rt, 305);
        let part = rt.find("found").expect("the match on screen");
        assert!(found[0] < 0.0, "{found:?}");
        assert!(
            part.0 > number[0] + number[2] && part.0 < window,
            "{part:?}"
        );
        assert_eq!(rect_of(&rt, "303")[0], number[0]);
        // The end of the widest line can be reached.
        let key = document_key(id);
        rt.update(|_, tx| tx.scroll_to_x(key.as_str(), 1e6));
        rt.frame(0.1);
        rt.frame(0.1);
        let end = line(&rt, 305);
        let end = end[0] + end[2];
        assert!(end <= window && end > window - 40.0, "{end}");
        // A match at the start of a line scrolls back.
        type_into_search(&mut rt, "306");
        assert!(line(&rt, 306)[0] > 0.0);

        drop(rt);
        let (mut rt, rx) = begin(&store, Vec::new());
        until(&mut rt, &rx, loaded);
        assert!(!rt.state.settings.word_wrap, "kept");

        // Jump to a word in a file that is not open yet.
        let path = Location::Local(dir.0.join("b.txt"));
        std::fs::copy(dir.0.join("a.txt"), dir.0.join("b.txt")).unwrap();
        let text = long(400);
        let words = Around::new(&text, text.find("이곳400").unwrap() + 1);
        rt.update(|s, tx| {
            s.open(vec![path.clone()], tx);
            let id = s.here().shown().unwrap().id;
            let origin = Origin {
                file: path,
                lines: (400, 400),
                words,
            };
            s.text_in(id).unwrap().go_to(origin, tx);
        });
        until(&mut rt, &rx, loaded);
        for _ in 0..4 {
            rt.frame(0.1);
        }
        assert_eq!(shown_text(&rt).unwrap().marked(), Some((400, "이곳400")));
        let part = rt.find("marked").expect("the word on screen");
        assert!(part.0 > 0.0 && part.0 < window, "{part:?}");
        choose_look(&mut rt, WRAP);
        assert!(rt.state.settings.word_wrap);
        assert!(line(&rt, 400)[0] > 0.0);
    }

    fn type_into_search(rt: &mut Runtime<App>, text: &str) {
        press(rt, Key::Escape);
        press(rt, Key::Command('f'));
        type_text(rt, text);
        press(rt, Key::Enter);
        for _ in 0..4 {
            rt.frame(0.1);
        }
    }

    /// Test the rendered text because Rune inserts direction controls between inline code and the
    /// Korean particle.
    #[test]
    fn a_particle_stays_with_the_code_before_it() {
        let dir = TempDir::new("particles");
        let store = dir.0.join("session.json");
        let path = dir.0.join("a.md");
        std::fs::write(
            &path,
            "명령 `nunj.exe`는 문서를 열고 `a.rs`와`b.rs`를 함께 보여 준다.\n",
        )
        .unwrap();
        let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
        until(&mut rt, &rx, loaded);
        let breaks = |rt: &Runtime<App>| breaks_in(rt, "a.rs");
        assert!(breaks(&rt).iter().any(|text| text.ends_with('명')));
        choose_look(&mut rt, Break::Word.id());
        let whole = breaks(&rt);
        // Rune allows a break after 와, before the next code span. Ignore only
        // the padding and direction controls that surround the code.
        let mut inside = whole.iter().filter(|text| !text.ends_with(' '));
        assert_eq!(whole.len(), 8, "{whole:?}");
        let prefix = inside.next().expect("a break before the second code span");
        let visible = prefix.replace(['\u{2066}', '\u{2069}', '\u{202f}', '\u{200b}'], "");
        assert_eq!(visible, "명령 nunj.exe는 문서를 열고 a.rs와");
        assert_eq!(inside.next(), None, "{whole:?}");
    }

    /// The schema and the plan say that a line can also end after `/` and `-` in word mode.
    #[test]
    fn korean_words_can_break_after_a_slash_or_hyphen() {
        let dir = TempDir::new("slash and hyphen");
        let store = dir.0.join("session.json");
        let path = dir.0.join("a.md");
        std::fs::write(&path, "입력/출력 장치의 읽기-쓰기 속도를 확인한다.\n").unwrap();
        let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
        until(&mut rt, &rx, loaded);
        choose_look(&mut rt, Break::Word.id());
        let breaks = breaks_in(&rt, "입력");
        let ends = breaks.iter().filter_map(|text| text.chars().next_back());
        let ends: std::collections::BTreeSet<char> = ends.collect();
        assert_eq!(ends, [' ', '-', '/'].into());
    }

    /// A word that goes to the next line as a whole leaves room at the end of its line.
    #[test]
    fn korean_words_stay_whole_when_asked() {
        let dir = TempDir::new("korean words");
        let store = dir.0.join("session.json");
        let korean = prose(300).trim_end().to_owned();
        let japanese = "日本語の文章は、単語の間に空白を入れずに書く。".repeat(20);
        let body = format!("{korean}\n\n{japanese}\n");
        // Include a windowed document. Rune builds these blocks after the root view.
        let paths = ["a.txt", "b.md", "long.md"].map(|name| dir.0.join(name));
        for path in &paths[..2] {
            std::fs::write(path, &body).unwrap();
        }
        std::fs::write(
            &paths[2],
            format!("{body}{}", "\nnext paragraph\n".repeat(50)),
        )
        .unwrap();
        for path in paths {
            let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
            until(&mut rt, &rx, loaded);
            rt.set_viewport((420.0, 1000.0), 1.0);
            for _ in 0..4 {
                rt.frame(0.1);
            }
            let heights = |rt: &Runtime<App>| [&korean, &japanese].map(|t| rect_of(rt, t)[3]);
            let split = heights(&rt);
            choose_look(&mut rt, Break::Word.id());
            let whole = heights(&rt);
            assert!(whole[0] > split[0] + 10.0, "{split:?} {whole:?}");
            assert_eq!(whole[1], split[1]);
            assert_eq!(rt.state.settings.korean_break, Break::Word);
            choose_look(&mut rt, Break::Letter.id());
            let again = heights(&rt);
            // Pixel alignment can slightly change paragraph height even when the line breaks stay
            // the same.
            assert!((again[0] - split[0]).abs() < 1.0, "{split:?} {again:?}");
            assert_eq!(rt.state.settings.korean_break, Break::Letter);
        }
    }

    /// A narrow column of a table is at least as wide as its longest word.
    #[test]
    fn korean_words_stay_whole_in_narrow_table_columns() {
        let dir = TempDir::new("korean table");
        let store = dir.0.join("session.json");
        let table = format!(
            "| 제약조건 | 이름 | 설명 |\n| --- | --- | --- |\n| 작업순서 | **선행관계** | {} |\n",
            prose(120).trim_end()
        );
        // Rune builds the blocks of the long document after the root view.
        for (name, rest) in [("short.md", 0), ("long.md", 50)] {
            let path = dir.0.join(name);
            std::fs::write(&path, table.clone() + &"\nnext paragraph\n".repeat(rest)).unwrap();
            let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
            until(&mut rt, &rx, loaded);
            rt.set_viewport((420.0, 1000.0), 1.0);
            for _ in 0..4 {
                rt.frame(0.1);
            }
            let heights = |rt: &Runtime<App>| {
                ["제약조건", "작업순서", "선행관계"].map(|word| rect_of(rt, word)[3])
            };
            let split = heights(&rt);
            choose_look(&mut rt, Break::Word.id());
            let whole = heights(&rt);
            for (split, whole) in split.iter().zip(whole) {
                assert!(whole + 10.0 < *split, "{name}: {split} -> {whole}");
            }
            choose_look(&mut rt, Break::Letter.id());
            // Allow for the same pixel alignment as above.
            for (split, again) in split.iter().zip(heights(&rt)) {
                assert!((again - split).abs() < 1.0, "{name}: {split} -> {again}");
            }
        }
    }

    #[test]
    fn the_file_of_the_settings_can_be_edited() {
        let dir = TempDir::new("edit settings");
        let store = dir.0.join("session.json");
        let file = dir.0.join("settings.json");
        std::fs::write(&file, "{\"theme\": \"dark\", \"size\": 3}").unwrap();
        let (mut rt, _rx) = begin(&store, Vec::new());
        assert_eq!(rt.state.settings.theme, Theme::Dark);
        let says = |rt: &Runtime<App>, part: &str| {
            let notice = rt.state.notice.as_deref();
            notice.is_some_and(|n| n.contains(part))
        };
        assert!(says(&rt, "(size)"), "{:?}", rt.state.notice);
        let edit = |rt: &mut Runtime<App>, text: &str| {
            rt.window_focus(false);
            std::fs::write(&file, text).unwrap();
            rt.window_focus(true);
            rt.frame(0.1);
        };
        let text = "{\"theme\":\"light\",\"codeFont\":\"Courier New\",\"code\":{\"default\":12}}";
        edit(&mut rt, text);
        assert_eq!(rt.state.notice, None);
        assert_eq!(rt.state.settings.theme, Theme::Light);
        assert_eq!(rt.state.settings.code.now, 12.0);
        rt.frame(0.1);
        assert_eq!(rt.font_families().1, "\"Courier New\", ui-monospace");
        // Invalid JSON leaves the current settings intact. Nunjari backs up the invalid file
        // before saving.
        edit(&mut rt, "{\"theme\": dark}");
        assert!(says(&rt, "1번째 줄"), "{:?}", rt.state.notice);
        assert_eq!(rt.state.settings.theme, Theme::Light);
        rt.update(|s, tx| s.change_look("dark", tx));
        let bad = std::fs::read_to_string(dir.0.join("settings.json.bad")).unwrap();
        assert_eq!(bad, "{\"theme\": dark}");
        drop(rt);
        let (rt, _rx) = begin(&store, Vec::new());
        let settings = &rt.state.settings;
        assert_eq!((settings.theme, settings.code.now), (Theme::Dark, 12.0));
        assert_eq!(rt.state.notice, None);
    }

    #[test]
    fn the_file_of_the_settings_opens_in_another_program() {
        let dir = TempDir::new("open settings");
        let store = dir.0.join("session.json");
        let file = dir.0.join("settings.json");
        let (mut rt, rx) = begin(&store, Vec::new());
        // The user may have deleted it.
        std::fs::remove_file(&file).unwrap();
        choose_look(&mut rt, EDIT);
        let opened = || editor::OPENED.lock().unwrap().contains(&file);
        let begun = std::time::Instant::now();
        while !opened() && begun.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(opened());
        assert_eq!(rt.state.notice, None);
        let read = settings::Store::open(file.clone()).read().unwrap();
        assert_eq!(read.settings, Some(Settings::default()));

        // The folder disappears during startup.
        let wake = rt.state.wake.clone().unwrap();
        rt.state.opening = Some(editor::start(dir.0.join("none.json"), wake).unwrap());
        until(&mut rt, &rx, |s| s.notice.is_some());
        let notice = rt.state.notice.as_deref().unwrap();
        assert!(
            notice.starts_with("설정 파일을 열지 못했습니다."),
            "{notice}"
        );
    }

    #[test]
    fn the_size_can_be_changed_in_a_narrow_window() {
        let dir = TempDir::new("narrow");
        std::fs::write(dir.0.join("a.txt"), "글").unwrap();
        let store = dir.0.join("session.json");
        let start = [dir.0.clone(), dir.0.join("a.txt")].map(Location::Local);
        let (mut rt, rx) = begin(&store, start.to_vec());
        until(&mut rt, &rx, loaded);
        rt.set_viewport((640.0, 480.0), 1.0);
        rt.frame(0.1);
        let button = rt.find_by_role("button", "확대").unwrap().rect;
        assert!(button[0] + button[2] <= 640.0, "{button:?}");
        rt.click_by_role("button", "확대");
        assert_eq!(rt.state.settings.code.now, 10.5);
    }

    /// Send a keystroke as the window does.
    pub(super) fn press(rt: &mut Runtime<App>, key: impl Into<KeyEvent>) {
        rt.hooks.on_key_capture = Some(on_key_capture);
        rt.on_key = Some(on_key);
        rt.key(key.into());
        rt.frame(0.1);
        rt.frame(0.1);
    }

    pub(super) fn type_text(rt: &mut Runtime<App>, text: &str) {
        for c in text.chars() {
            press(rt, Key::Text(c.to_string()));
        }
    }

    /// Most recent clipboard contents.
    pub(super) fn copied(rt: &mut Runtime<App>) -> Option<String> {
        rt.take_copy_request()
            .map(|c| c.content().text().to_owned())
    }

    pub(super) fn shows(rt: &Runtime<App>, text: &str) -> bool {
        let mut elements = rt.elements().into_iter();
        elements.any(|e| e.text.as_deref() == Some(text))
    }

    /// Convert a position on a PDF page to window coordinates. The inputs are fractions of the
    /// page width and height.
    pub(super) fn on_page(rt: &Runtime<App>, page: usize, x: f32, y: f32) -> (f32, f32) {
        let name = format!("페이지 {page}");
        let r = rt.find_by_role("img", &name).expect("the page").rect;
        (r[0] + x * r[2], r[1] + y * r[3])
    }

    /// Open a test PDF and move the pointer over the first page to trigger text extraction.
    pub(super) fn open_pages(dir: &TempDir, contents: &[&str]) -> (Runtime<App>, Receiver<()>) {
        let path = dir.0.join("a.pdf");
        std::fs::write(&path, crate::render::tests::pdf_with(contents)).unwrap();
        let store = dir.0.join("session.json");
        let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
        until(&mut rt, &rx, loaded);
        let (x, y) = on_page(&rt, 1, 0.5, 0.5);
        rt.pointer_move(x, y);
        rt.frame(0.1);
        until(&mut rt, &rx, |s| read_pages(s) > 0);
        (rt, rx)
    }

    /// The number of pages whose text has been read.
    pub(super) fn read_pages(s: &App) -> usize {
        match s.viewer() {
            Some(Viewer::Pdf(p)) => p.read_pages(),
            _ => 0,
        }
    }

    pub(super) const PAGE: &str = "BT /F 10 Tf 20 80 Td (Flow shop) Tj 0 -12 Td (opti-) Tj 0 -12 Td \
                        (mal makespan) Tj ET";

    #[test]
    fn text_of_a_pdf_is_selected_and_copied() {
        let dir = TempDir::new("select-pdf");
        let (mut rt, rx) = open_pages(&dir, &[PAGE, "", PAGE]);
        // From the middle of the first line to the end of the last.
        let (x, y) = on_page(&rt, 1, 0.1, 0.18);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        let (x, y) = on_page(&rt, 1, 0.9, 0.42);
        rt.pointer_move(x, y);
        rt.frame(0.1);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        press(&mut rt, Key::Command('c'));
        assert_eq!(copied(&mut rt).unwrap(), "Flow shop\nopti-\nmal makespan");
        // A double-click selects a word. A triple-click selects a paragraph.
        let (x, y) = on_page(&rt, 1, 0.12, 0.18);
        for expected in [None, Some("Flow"), Some("Flow shop\nopti-\nmal makespan")] {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.01);
            press(&mut rt, Key::Command('c'));
            assert_eq!(copied(&mut rt).as_deref(), expected);
        }
        // One page was never visible, so its text is still unavailable.
        assert_eq!(read_pages(&rt.state), 2);
        press(&mut rt, Key::Command('a'));
        press(&mut rt, Key::Command('c'));
        until(&mut rt, &rx, |s| read_pages(s) == 3);
        let all = copied(&mut rt).expect("the text of every page");
        assert_eq!(all.matches("makespan").count(), 2);
        press(&mut rt, Key::Escape);
        press(&mut rt, Key::Command('c'));
        assert_eq!(copied(&mut rt), None);
    }

    #[test]
    fn a_drag_past_the_edge_moves_the_pages() {
        let dir = TempDir::new("pull-pdf");
        let (mut rt, rx) = open_pages(&dir, &[PAGE; 6]);
        let (x, y) = on_page(&rt, 1, 0.0, 0.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(700.0, 640.0);
        rt.frame(0.1);
        for _ in 0..400 {
            rt.update(|s, tx| {
                poll(s, 0.0, tx);
            });
            rt.frame(0.016);
            // The text of the next pages arrives in between.
            let _ = rx.recv_timeout(Duration::from_millis(1));
        }
        rt.pointer_up(700.0, 640.0);
        rt.frame(0.1);
        press(&mut rt, Key::Command('c'));
        let text = copied(&mut rt).expect("a selection");
        assert_eq!(text.matches("makespan").count(), 6, "{text}");
    }

    #[test]
    fn a_pdf_is_searched() {
        let dir = TempDir::new("search-pdf");
        let (mut rt, rx) = open_pages(&dir, &[PAGE, "", PAGE, PAGE]);
        press(&mut rt, Key::Command('f'));
        type_text(&mut rt, "Optimal");
        until(&mut rt, &rx, |s| read_pages(s) == 4);
        assert!(shows(&rt, "3개"));
        let page = |rt: &Runtime<App>| match rt.state.session().halves[0].tabs[0].place {
            Place::Page { page, .. } => page,
            _ => 0,
        };
        press(&mut rt, Key::Enter);
        assert!(shows(&rt, "1 / 3"));
        assert_eq!(page(&rt), 0);
        press(&mut rt, Key::Enter);
        assert!(shows(&rt, "2 / 3"));
        assert!(page(&rt) > 0);
        press(&mut rt, Key::Enter);
        press(&mut rt, Key::Function(3));
        assert!(shows(&rt, "1 / 3"), "after the last comes the first");
        rt.click_by_role("button", "이전 결과");
        rt.frame(0.1);
        assert!(shows(&rt, "3 / 3"));
        // The next search replaces the last one.
        press(&mut rt, Key::Command('f'));
        type_text(&mut rt, "x");
        assert_eq!(rt.state.pdf().unwrap().query().text, "x");
        assert!(shows(&rt, "0개"));
        // The file changes: the search goes on in the new text.
        press(&mut rt, Key::Backspace);
        type_text(&mut rt, "new");
        let new = PAGE.replace("Flow", "New");
        std::fs::write(
            dir.0.join("a.pdf"),
            crate::render::tests::pdf_with(&[&new, &new]),
        )
        .unwrap();
        until(&mut rt, &rx, |s| match s.viewer() {
            Some(Viewer::Pdf(p)) => p.pages() == 2 && p.read_pages() == 2,
            _ => false,
        });
        assert!(shows(&rt, "2개"));
        // Dragging a selection moves focus from the search field to the PDF so that Ctrl+C copies
        // the selected text.
        press(&mut rt, Key::Enter);
        press(&mut rt, Key::Command('f'));
        let searching = |rt: &Runtime<App>| {
            let mut elements = rt.elements().into_iter();
            elements.any(|e| e.focused && e.key.as_deref().is_some_and(|k| k.starts_with("search")))
        };
        assert!(searching(&rt));
        let (x, y) = on_page(&rt, 2, 0.1, 0.18);
        assert!(y > TOP, "the page is on screen: {y}");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        let (x, y) = on_page(&rt, 2, 0.9, 0.18);
        rt.pointer_move(x, y);
        rt.frame(0.1);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        assert!(!searching(&rt));
        press(&mut rt, Key::Command('c'));
        assert_eq!(copied(&mut rt).as_deref(), Some("New shop"));
    }

    #[test]
    fn a_pdf_without_text_says_so() {
        let dir = TempDir::new("no-text");
        let (mut rt, _rx) = open_pages(&dir, &["0 0 50 50 re f"]);
        press(&mut rt, Key::Command('f'));
        type_text(&mut rt, "a");
        assert!(shows(&rt, "검색할 텍스트 없음"));
    }

    /// Presses and releases the button with Ctrl held.
    pub(super) fn ctrl_click(rt: &mut Runtime<App>, (x, y): (f32, f32)) {
        let hold = |rt: &mut Runtime<App>, mods| {
            rt.physical_input(rune::PhysicalInput::Modifiers(mods));
        };
        rt.pointer_move(x, y);
        rt.frame(0.1);
        hold(rt, rune::Mods::CTRL);
        rt.pointer_down(x, y);
        // Move the pointer slightly between pressing and releasing the mouse button.
        rt.pointer_move(x + 2.0, y + 1.0);
        rt.pointer_up(x + 2.0, y + 1.0);
        hold(rt, rune::Mods::NONE);
        rt.frame(0.1);
    }

    #[test]
    fn a_pdf_keeps_its_thread_while_hidden_and_ends_it_when_closed() {
        let dir = TempDir::new("pdf tabs");
        let [pdf, note] = ["a.pdf", "b.txt"].map(|n| dir.0.join(n));
        std::fs::write(&pdf, crate::render::tests::pdf(3)).unwrap();
        std::fs::write(&note, "b").unwrap();
        let [pdf, note] = [pdf, note].map(Location::Local);
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![note]);
        let drawn = |s: &App| matches!(s.viewer(), Some(Viewer::Pdf(p)) if p.drawn_pages() > 0);
        let mut closed: Vec<Box<dyn Fn() -> usize>> = Vec::new();
        for _ in 0..5 {
            rt.update(|s, tx| s.open(vec![pdf.clone()], tx));
            until(&mut rt, &rx, drawn);
            let Some(Viewer::Pdf(p)) = rt.state.viewer() else {
                panic!("not a PDF")
            };
            let owners = p.renderer().owners();
            rt.update(|s, tx| s.activate(0, 0, tx));
            rt.frame(0.1);
            assert_eq!(owners(), 2, "hidden");
            // The page is drawn again by the same thread.
            rt.update(|s, tx| s.activate(0, 1, tx));
            rt.frame(0.1);
            until(&mut rt, &rx, drawn);
            assert_eq!(owners(), 2, "shown again");
            press(&mut rt, Key::Command('w'));
            assert_eq!(names(&rt.state), ["b.txt"]);
            closed.push(Box::new(owners));
        }
        let start = std::time::Instant::now();
        while closed.iter().any(|owners| owners() > 0) {
            assert!(start.elapsed() < Duration::from_secs(20), "still running");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(super) fn copy_samples(dir: &TempDir, names: &[&str]) {
        for name in names {
            let from = crate::synctex::tests::sample(name);
            std::fs::copy(from, dir.0.join(name)).unwrap();
        }
    }

    /// Find the screen position of the line that starts with `text`.
    pub(super) fn line_at(rt: &Runtime<App>, text: &str) -> Option<[f32; 4]> {
        let found = rt.elements().into_iter().find(|e| {
            let line = e.text.as_deref();
            line.is_some_and(|t| t.starts_with(text))
        });
        found.map(|e| e.rect)
    }

    #[test]
    fn ctrl_and_a_click_go_from_a_page_to_the_source_and_back() {
        let dir = TempDir::new("jump");
        copy_samples(&dir, &["paper.pdf", "paper.tex", "paper.synctex.gz"]);
        let pdf = Location::Local(dir.0.join("paper.pdf"));
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![pdf.clone()]);
        until(&mut rt, &rx, loaded);
        let (x, y) = on_page(&rt, 1, 0.5, 0.4);
        rt.pointer_move(x, y);
        rt.frame(0.1);
        until(&mut rt, &rx, |s| read_pages(s) > 0);

        // To the word "Nulla" of line 32.
        let nulla = |rt: &mut Runtime<App>| {
            let Some(pdf) = rt.state.pdf() else {
                panic!("not the PDF")
            };
            let area = pdf.find_on(0, "Nulla nisi inflexit").expect("the word");
            on_page(rt, 1, area[0] + 0.01, (area[1] + area[3]) / 2.0)
        };
        rt.wheel(400.0, 300.0, -400.0);
        rt.frame(1.0);
        rt.frame(1.0);
        let at = nulla(&mut rt);
        assert!((TOP..600.0).contains(&at.1), "on screen: {at:?}");
        ctrl_click(&mut rt, at);
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(names(&rt.state), ["paper.pdf", "paper.tex"]);
        assert_eq!(rt.state.notice, None);
        assert_eq!(shown_text(&rt).unwrap().marked(), Some((31, "Nulla")));
        let line = "laudantium tempor consequat sufficit. Nulla";
        let rect = line_at(&rt, line).expect("the line on screen");
        assert!((TOP..600.0).contains(&rect[1]), "{rect:?}");

        // Scroll away from the target, then jump back to it from the source.
        rt.update(|s, tx| s.activate(0, 0, tx));
        rt.frame(0.1);
        rt.wheel(400.0, 300.0, -4000.0);
        rt.frame(1.0);
        rt.frame(1.0);
        rt.update(|s, tx| s.activate(0, 1, tx));
        rt.frame(0.1);
        rt.frame(0.1);
        let rect = line_at(&rt, line).expect("the line is still on screen");
        ctrl_click(&mut rt, (rect[0] + 5.0, rect[1] + 5.0));
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(
            (rt.state.halves[0].active, rt.state.notice.clone()),
            (0, None)
        );
        let (_, y) = nulla(&mut rt);
        assert!((TOP..600.0).contains(&y), "the word is on screen: {y}");
        assert!(rt.state.pdf().unwrap().is_marked(0));

        // A source line with no corresponding PDF region.
        rt.update(|s, tx| s.activate(0, 1, tx));
        rt.frame(0.1);
        rt.update(|s, tx| go_to_page(s, 0, tx));
        until(&mut rt, &rx, |s| s.jump.is_none());
        assert!(
            rt.state
                .notice
                .as_deref()
                .unwrap()
                .contains("PDF에서 찾지 못했습니다")
        );
        press(&mut rt, Key::Escape);
        assert_eq!(rt.state.notice, None);
        assert!(!rt.state.pdf().unwrap().is_marked(0));
    }

    #[test]
    fn turned_tables_are_found_in_both_directions() {
        let dir = TempDir::new("turned");
        copy_samples(&dir, &["turned.pdf", "turned.tex", "turned.synctex.gz"]);
        let pdf = Location::Local(dir.0.join("turned.pdf"));
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![pdf]);
        until(&mut rt, &rx, loaded);
        for (page, text, line) in [
            // Check a column heading, tables running down and up the page,
            // and a page rotated as a whole.
            (1, "Grinding machine", 31),
            (2, "three legs and", 54),
            (3, "Frame 50 58", 79),
            (5, "Each plank needs", 112),
        ] {
            rt.update(|s, tx| s.activate(0, 0, tx));
            rt.frame(0.1);
            // The search reads all pages and goes to the text.
            press(&mut rt, Key::Command('f'));
            type_text(&mut rt, text);
            until(&mut rt, &rx, |s| read_pages(s) == 6);
            press(&mut rt, Key::Enter);
            for _ in 0..3 {
                rt.frame(1.0);
            }
            let found = rt.state.pdf().and_then(|p| p.find_on(page - 1, text));
            let area = found.unwrap_or_else(|| panic!("{text}"));
            let (x, y) = ((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0);
            let at = on_page(&rt, page, x, y);
            assert!((TOP..600.0).contains(&at.1), "{text}: {at:?}");
            ctrl_click(&mut rt, at);
            until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
            let word = text.split(' ').next().unwrap();
            let marked = shown_text(&rt).unwrap().marked();
            assert_eq!(marked, Some((line, word)), "{text}");

            rt.update(|s, tx| go_to_page(s, line, tx));
            until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
            assert!(
                rt.state.pdf().unwrap().is_marked_at(page - 1, area),
                "{text}"
            );
        }
    }

    #[test]
    fn the_pdf_of_a_source_is_found_beside_it() {
        let dir = TempDir::new("jump-new");
        copy_samples(&dir, &["korean.pdf", "korean.tex", "korean.synctex.gz"]);
        let source = Location::Local(dir.0.join("korean.tex"));
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![source]);
        until(&mut rt, &rx, loaded);
        // Line 118 is on the second page.
        rt.update(|s, tx| go_to_page(s, 117, tx));
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(names(&rt.state), ["korean.tex", "korean.pdf"]);
        assert_eq!(rt.state.notice, None);
        for _ in 0..3 {
            rt.frame(0.1);
        }
        assert!(rt.state.pdf().unwrap().is_marked(1));
        let (_, y) = on_page(&rt, 2, 0.6, 0.128);
        assert!((TOP..600.0).contains(&y), "on screen: {y}");
        // If the SyncTeX file is missing, show how to generate it.
        std::fs::remove_file(dir.0.join("korean.synctex.gz")).unwrap();
        rt.update(|s, tx| s.close(0, 1, tx));
        rt.update(|s, tx| go_to_page(s, 117, tx));
        until(&mut rt, &rx, |s| s.jump.is_none());
        assert_eq!(names(&rt.state), ["korean.tex"]);
        assert!(rt.state.notice.as_deref().unwrap().contains("-synctex=1"));
    }

    #[test]
    fn a_message_is_all_in_sight_in_a_narrow_window() {
        let message = "a-long-name.synctex.gz 파일을 찾지 못했습니다. TeX에 -synctex=1 옵션을 지정해 PDF를 다시 만드세요.";
        let names = ["a.tex", "b.tex", "c.tex", "d.tex", "e.tex"];
        let tabs = names.map(|n| Location::Local(std::env::temp_dir().join(n)));
        let mut app = App::new(None, None, tabs.to_vec());
        app.begin(Arc::new(|| ()));
        app.notice = Some(message.to_owned());
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut rt = Runtime::new(app, view, (320.0, 400.0), env);
        rt.frame(0.0);
        rt.frame(0.1);
        assert_eq!(rt.state.halves[0].tabs.len(), names.len());
        let r = rt
            .find_by_role("status", message)
            .expect("expected the SyncTeX status message to be visible")
            .rect;
        assert!(r[0] >= 0.0 && r[0] + r[2] <= 320.0, "{r:?}");
        assert!(r[1] > 300.0 && r[1] + r[3] <= 400.0, "{r:?}");
        assert!(r[3] > 45.0, "more than one line: {r:?}");
        rt.click_by_role("status", message);
        assert_eq!(rt.state.notice, None);
    }

    #[test]
    fn a_new_version_of_the_pdf_is_read_with_its_own_lines() {
        let dir = TempDir::new("jump-again");
        copy_samples(&dir, &["paper.pdf", "paper.tex", "paper.synctex.gz"]);
        let files = ["paper.pdf", "paper.tex"].map(|n| dir.0.join(n));
        let start = files.iter().cloned().map(Location::Local).collect();
        let (mut rt, rx) = begin(&dir.0.join("session.json"), start);
        until(&mut rt, &rx, loaded);
        rt.update(|s, tx| go_to_page(s, 32, tx));
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert!(rt.state.pdf().unwrap().is_marked(0));
        // Another document takes its place while the source is on screen.
        rt.update(|s, tx| s.activate(0, 1, tx));
        rt.frame(0.1);
        for extension in ["tex", "synctex.gz", "pdf"] {
            let from = crate::synctex::tests::sample(&format!("korean.{extension}"));
            std::fs::copy(from, dir.0.join(format!("paper.{extension}"))).unwrap();
        }
        let packed = std::fs::read(dir.0.join("paper.synctex.gz")).unwrap();
        let mut text = String::new();
        let mut unpacked = flate2::read::GzDecoder::new(packed.as_slice());
        std::io::Read::read_to_string(&mut unpacked, &mut text).unwrap();
        let text = text.replace("korean.tex", "paper.tex");
        let file = std::fs::File::create(dir.0.join("paper.synctex.gz")).unwrap();
        let mut pack = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        std::io::Write::write_all(&mut pack, text.as_bytes()).unwrap();
        pack.finish().unwrap();
        let changed = |s: &App| match &s.halves[0].tabs[0].viewer {
            Some(Viewer::Pdf(p)) => p.may_have_changed(),
            _ => false,
        };
        until(&mut rt, &rx, changed);
        rt.update(|s, tx| go_to_page(s, 117, tx));
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(rt.state.notice, None);
        let pdf = rt.state.pdf().unwrap();
        assert_eq!(pdf.pages(), 2);
        assert!(pdf.is_marked(1));
    }

    #[test]
    fn distinguishes_an_empty_folder_from_a_search_with_no_matches() {
        let dir = TempDir::new("empty-search");
        let folder = dir.0.join("empty");
        std::fs::create_dir(&folder).unwrap();
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![Location::Local(folder)]);
        press(&mut rt, Key::Command('p'));
        until(&mut rt, &rx, |s| {
            s.folder.as_ref().and_then(Folder::files).is_some()
        });
        assert!(shows(&rt, "이 폴더에 검색할 파일이 없습니다."));
        type_text(&mut rt, "main");
        assert!(shows(&rt, "검색어와 일치하는 파일이 없습니다."));
    }

    #[test]
    fn the_file_finder_opens_an_ignored_output_only_when_included() {
        let dir = TempDir::new("ignored output");
        let root = dir.0.join("repo");
        std::fs::create_dir_all(root.join("out")).unwrap();
        git(&root, &["init", "-q"]);
        std::fs::write(root.join(".gitignore"), "out/\n*.pdf\n").unwrap();
        std::fs::write(root.join("ignored.pdf"), "").unwrap();
        std::fs::write(root.join("out/run.log"), "finished").unwrap();
        std::fs::write(root.join("out/cache.bin"), "").unwrap();
        std::fs::write(
            root.join(".nunjari.jsonc"),
            r#"{"fileScanInclusions":["out/*.log"]}"#,
        )
        .unwrap();
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![Location::Local(root)]);
        press(&mut rt, Key::Command('p'));
        until(&mut rt, &rx, |s| {
            s.folder.as_ref().and_then(Folder::files).is_some()
        });
        assert!(rt.find_by_role("option", "out/run.log").is_ok());
        assert!(rt.find_by_role("option", "ignored.pdf").is_err());
        assert!(rt.find_by_role("option", "out/cache.bin").is_err());
        type_text(&mut rt, "run.log");
        press(&mut rt, Key::Enter);
        assert_eq!(names(&rt.state), ["run.log"]);
    }

    #[test]
    fn a_file_is_opened_by_its_name() {
        let dir = TempDir::new("find-file");
        let store = dir.0.join("session.json");
        let folder = dir.0.join("폴더");
        std::fs::create_dir_all(folder.join("절 1")).unwrap();
        for name in ["main.txt", "domain.txt", "절 1/서론.txt"] {
            std::fs::write(folder.join(name), name).unwrap();
        }
        let (mut rt, rx) = begin(&store, vec![Location::Local(folder.clone())]);
        press(&mut rt, Key::Command('p'));
        let count = |s: &App| s.folder.as_ref().and_then(Folder::files).map(<[_]>::len);
        until(&mut rt, &rx, |s| count(s) == Some(3));
        type_text(&mut rt, "main");
        let option = |rt: &Runtime<App>, name: &str| rt.find_by_role("option", name).is_ok();
        assert!(option(&rt, "main.txt") && option(&rt, "domain.txt"));
        assert!(!option(&rt, "절 1/서론.txt"));
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        assert_eq!(names(&rt.state), ["domain.txt"]);
        assert!(rt.state.panel.is_none());
        // Its button, and a click on a file.
        rt.click_by_role("button", "파일 찾기");
        rt.frame(0.1);
        type_text(&mut rt, "서");
        rt.click_by_role("option", "절 1/서론.txt");
        rt.frame(0.1);
        assert_eq!(names(&rt.state), ["domain.txt", "서론.txt"]);
        // Escape closes the file picker and restores document shortcuts.
        press(&mut rt, Key::Command('p'));
        press(&mut rt, Key::Command('w'));
        assert_eq!(names(&rt.state).len(), 2);
        press(&mut rt, Key::Escape);
        assert!(rt.state.panel.is_none());
        press(&mut rt, Key::Command('w'));
        assert_eq!(names(&rt.state), ["domain.txt"]);
        // Without a folder, an empty query has no results.
        rt.update(|s, tx| s.close_folder(tx));
        press(&mut rt, Key::Command('p'));
        press(&mut rt, Key::Enter);
        assert!(rt.state.panel.is_some());
    }

    #[test]
    fn a_zoom_is_chosen_from_the_menu() {
        let dir = TempDir::new("zoom-menu");
        let path = dir.0.join("a.pdf");
        std::fs::write(&path, crate::render::tests::pdf(3)).unwrap();
        let store = dir.0.join("session.json");
        let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
        until(&mut rt, &rx, loaded);
        let zoom = |rt: &Runtime<App>| match rt.state.session().halves[0].tabs[0].place {
            Place::Page { zoom, .. } => zoom,
            ref other => panic!("{other:?}"),
        };
        assert_eq!(zoom(&rt), None, "the width of the window");
        for percent in crate::layout::ZOOMS {
            rt.click_by_role("button", language::zoom());
            rt.frame(0.1);
            rt.resolve_popup(Some(&percent.to_string())).unwrap();
            rt.frame(0.1);
            assert_eq!(zoom(&rt), Some(f32::from(percent) / 100.0));
        }
        rt.click_by_role("button", language::zoom());
        rt.frame(0.1);
        rt.resolve_popup(None).unwrap();
        assert_eq!(zoom(&rt), Some(5.0), "closed without a choice");
        // The next start shows the middle of the page, not its left edge.
        rt.update(on_quit);
        drop(rt);
        let (mut rt, rx) = begin(&store, Vec::new());
        until(&mut rt, &rx, loaded);
        let page = rt.find_by_role("img", "페이지 1").unwrap().rect;
        let middle = page[0] + page[2] / 2.0;
        assert!((middle - 450.0).abs() < 2.0, "{page:?}");
    }

    /// Turns the wheel at the point `(x, y)` with Ctrl held.
    pub(super) fn ctrl_wheel(rt: &mut Runtime<App>, x: f32, y: f32, notches: f32) {
        let mods = rune::Mods {
            ctrl: true,
            cmd: true,
            ..rune::Mods::NONE
        };
        let turn = WheelEvent::new(0.0, notches * 100.0).at(x, y).mods(mods);
        rt.wheel_event(turn.ticks(Some(notches)));
        rt.frame(0.1);
        rt.frame(0.1);
    }

    #[test]
    fn ctrl_and_the_wheel_zoom_a_pdf_around_the_pointer() {
        let dir = TempDir::new("zoom-wheel");
        let path = dir.0.join("a.pdf");
        std::fs::write(&path, crate::render::tests::pdf(9)).unwrap();
        let (mut rt, rx) = begin(
            &dir.0.join("session.json"),
            vec![Location::Local(path.clone())],
        );
        until(&mut rt, &rx, loaded);
        rt.wheel(400.0, 300.0, -3000.0);
        rt.frame(1.0);
        rt.frame(1.0);
        let (x, y) = (650.0, 420.0);
        // Page and position under the pointer.
        let under = |rt: &Runtime<App>| {
            (0..9).find_map(|i| {
                let [left, top, width, height] = rt
                    .find_by_role("img", &format!("페이지 {}", i + 1))
                    .ok()?
                    .rect;
                let at = ((x - left) / width, (y - top) / height);
                (0.0..1.0).contains(&at.1).then_some((i, at, width))
            })
        };
        let before = under(&rt).expect("a page");
        // At both 500% and 400%, the page is wider than the window and can scroll horizontally.
        for (turns, notch) in [(2, 1.0), (1, -1.0)] {
            for _ in 0..turns {
                ctrl_wheel(&mut rt, x, y, notch);
            }
            let after = under(&rt).expect("a page");
            assert_eq!(after.0, before.0);
            assert!((after.2 - before.2).abs() > 100.0, "{before:?} {after:?}");
            let moved = (after.1.0 - before.1.0, after.1.1 - before.1.1);
            assert!(
                moved.0.abs() * after.2 < 2.0 && moved.1.abs() * after.2 < 3.0,
                "{before:?} {after:?}"
            );
        }
        // Accumulate partial wheel steps. Reset the accumulator when the direction changes.
        let width = |rt: &Runtime<App>| under(rt).expect("a page").2;
        let before = width(&rt);
        ctrl_wheel(&mut rt, x, y, 0.5);
        ctrl_wheel(&mut rt, x, y, -0.25);
        ctrl_wheel(&mut rt, x, y, 0.75);
        assert_eq!(width(&rt), before);
        ctrl_wheel(&mut rt, x, y, 0.25);
        assert!((width(&rt) / before - 1.25).abs() < 0.01);
    }

    #[test]
    fn a_pdf_is_zoomed_by_the_steps_of_the_menu() {
        let dir = TempDir::new("zoom-steps");
        let path = dir.0.join("a.pdf");
        std::fs::write(&path, crate::render::tests::pdf(3)).unwrap();
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![Location::Local(path)]);
        let zoom = |rt: &Runtime<App>| match rt.state.session().halves[0].tabs[0].place {
            Place::Page { zoom, .. } => zoom.map(|z| (z * 100.0).round()),
            ref other => panic!("{other:?}"),
        };
        // Ignore zoom commands until the viewer knows the page sizes.
        press(&mut rt, Key::Command('+'));
        press(&mut rt, Key::Command('-'));
        until(&mut rt, &rx, loaded);
        assert_eq!(zoom(&rt), None);
        rt.update(|s, tx| s.pdf().unwrap().choose("100", tx));
        for percent in [110.0, 125.0] {
            press(&mut rt, Key::Command('+'));
            assert_eq!(zoom(&rt), Some(percent));
        }
        for percent in [110.0, 100.0] {
            rt.click_by_role("button", "축소");
            assert_eq!(zoom(&rt), Some(percent));
        }
        for (notches, percent) in [(1.0, 110.0), (2.0, 150.0), (-1.0, 125.0)] {
            ctrl_wheel(&mut rt, 400.0, 300.0, notches);
            assert_eq!(zoom(&rt), Some(percent));
        }
        for (key, last) in [('+', 500.0), ('-', 25.0)] {
            for _ in 0..20 {
                press(&mut rt, Key::Command(key));
            }
            assert_eq!(zoom(&rt), Some(last));
        }
    }

    /// The file list changes the position of the document area in the layout tree.
    #[test]
    fn a_document_stays_in_place_when_a_folder_opens_or_closes() {
        type Test = (Runtime<App>, Receiver<()>);
        let dir = TempDir::new("folder-place");
        let folder = dir.0.join("folder");
        std::fs::create_dir(&folder).unwrap();
        let rest = |rt: &mut Runtime<App>| {
            for _ in 0..20 {
                rt.frame(0.1);
            }
        };
        let mut lost = Vec::new();
        // Scroll before each step so a reset to the top is visible.
        let mut check = |what: &str,
                         (mut rt, rx): Test,
                         scroll: &dyn Fn(&mut Runtime<App>),
                         place: &dyn Fn(&Runtime<App>) -> String| {
            for step in ["open", "close"] {
                let start = place(&rt);
                scroll(&mut rt);
                rest(&mut rt);
                let before = place(&rt);
                assert_ne!(before, start, "{what} has scrolled");
                rt.update(|s, tx| match step {
                    "open" => s.open_folder(Location::Local(folder.clone()), tx),
                    _ => s.close_folder(tx),
                });
                until(&mut rt, &rx, |s| s.folder().is_none_or(|f| !f.is_busy()));
                rest(&mut rt);
                let after = place(&rt);
                if after != before {
                    lost.push(format!("{what}, {step}: {before} -> {after}"));
                }
            }
        };
        let down = |rt: &mut Runtime<App>| {
            // In split view, scroll both panes.
            for x in [300.0, 700.0] {
                rt.wheel(x, 300.0, -600.0);
            }
        };

        // Compare the top two visible lines and their vertical positions.
        let lines = |rt: &Runtime<App>| {
            let below = rt.elements().into_iter().filter(|e| e.rect[1] >= TOP);
            let texts = below.filter_map(|e| Some((e.rect[1], e.text?)));
            let mut lines: Vec<_> = texts.filter(|(_, t)| t.starts_with("line ")).collect();
            lines.sort_by(|a, b| a.0.total_cmp(&b.0));
            lines.truncate(2);
            format!("{lines:.0?}")
        };
        let text: String = (0..2000).map(|i| format!("line {i}\n\n")).collect();
        for (name, two) in [("a.txt", false), ("b.txt", true), ("a.md", false)] {
            let path = dir.0.join(name);
            std::fs::write(&path, &text).unwrap();
            let store = dir.0.join(name).with_extension("json");
            let (mut rt, rx) = begin(&store, vec![Location::Local(path)]);
            until(&mut rt, &rx, loaded);
            if two {
                rt.update(|s, tx| s.split(tx));
                until(&mut rt, &rx, loaded);
            }
            check(name, (rt, rx), &down, &lines);
        }

        let page = |rt: &Runtime<App>| match rt.state.viewer() {
            Some(Viewer::Pdf(pdf)) => match pdf.place() {
                Place::Page { page, fraction, .. } => format!("{page} {fraction:.2}"),
                _ => String::new(),
            },
            _ => panic!("a PDF"),
        };
        check("PDF", open_pages(&dir, &[PAGE; 12]), &down, &page);

        let path = dir.0.join("wide.txt");
        std::fs::write(&path, "wide ".repeat(400)).unwrap();
        let (mut rt, rx) = begin(&dir.0.join("wide.json"), vec![Location::Local(path)]);
        until(&mut rt, &rx, loaded);
        rt.update(|s, tx| s.change_and_write(|s| s.word_wrap = false, tx));
        rest(&mut rt);
        let key = document_key(rt.state.here().shown().unwrap().id);
        let across = |rt: &Runtime<App>| rt.scroll_offset_f64(&key).unwrap().0;
        let right = |rt: &mut Runtime<App>| {
            let to = across(rt) as f32 + 200.0;
            rt.update(|_, tx| tx.scroll_to_x(key.as_str(), to));
        };
        check("sideways", (rt, rx), &right, &|rt| across(rt).to_string());
        assert!(lost.is_empty(), "{lost:#?}");
    }

    #[test]
    fn text_changes_its_size_and_keeps_its_place() {
        let dir = TempDir::new("text-size");
        let (store, code, document) = (
            dir.0.join("session.json"),
            dir.0.join("a.txt"),
            dir.0.join("b.md"),
        );
        let lines: String = (0..3000).map(|i| format!("line {i}\n")).collect();
        let blocks: String = (0..300)
            .map(|i| format!("## 절 {i}\n\n{}\n\n", prose(2 + 2 * (i % 97))))
            .collect();
        std::fs::write(&code, lines).unwrap();
        std::fs::write(&document, blocks).unwrap();
        let files = [&document, &code].map(|p| Location::Local(p.clone()));
        let (mut rt, rx) = begin(&store, files.to_vec());
        until(&mut rt, &rx, loaded);
        rt.update(|s, tx| s.text().unwrap().scroll_to(1500, tx));
        rt.frame(0.1);
        let place = |rt: &Runtime<App>| shown_text(rt).unwrap().top_line().to_owned();
        let press = |rt: &mut Runtime<App>, key| {
            rt.update(|s, tx| {
                on_key(s, &KeyEvent::from(Key::Command(key)), tx);
            });
            rt.frame(0.1);
            rt.frame(0.1);
        };
        for key in ['+', '+', '+', '-', '0', '-'] {
            press(&mut rt, key);
            assert_eq!(place(&rt), "line 1500", "{key}");
        }
        assert_eq!(rt.state.settings.code.now, 8.0);
        for points in SIZES {
            rt.update(|s, tx| resize(s, |size| size.now = points, tx));
            rt.frame(0.1);
            rt.frame(0.1);
            assert_eq!(place(&rt), "line 1500", "{points}");
        }
        rt.update(|s, tx| resize(s, |size| size.now = 8.0, tx));
        rt.frame(0.1);
        ctrl_wheel(&mut rt, 400.0, 300.0, 2.0);
        assert_eq!(rt.state.settings.code.now, 10.5);
        assert_eq!(place(&rt), "line 1500");
        // Without Ctrl the wheel scrolls.
        rt.wheel(400.0, 300.0, -300.0);
        rt.frame(1.0);
        assert_eq!(rt.state.settings.code.now, 10.5);
        assert_ne!(place(&rt), "line 1500");

        rt.update(|s, tx| s.activate(0, 0, tx));
        until(&mut rt, &rx, loaded);
        for _ in 0..80 {
            rt.wheel(400.0, 300.0, -300.0);
            rt.frame(0.1);
        }
        // First heading below the top of the viewport and its vertical offset.
        let heading = |rt: &Runtime<App>| {
            (0..300_usize)
                .filter_map(|i| Some((i, rt.find_by_role("heading", &format!("절 {i}")).ok()?)))
                .map(|(i, e)| (i, e.rect[1]))
                .find(|h| h.1 >= TOP)
                .expect("a heading")
        };
        let before = heading(&rt);
        assert!(before.0 > 5, "{before:?}");
        press(&mut rt, '+');
        let larger = heading(&rt);
        assert_eq!(rt.state.settings.document.now, 12.0);
        assert!(larger.0.abs_diff(before.0) <= 1, "{before:?} {larger:?}");
        press(&mut rt, '0');
        let after = heading(&rt);
        assert_eq!(after.0, before.0);
        assert!((after.1 - before.1).abs() < 40.0, "{before:?} {after:?}");

        // The menu, and a new default.
        let mut choose = |what: &str| {
            rt.click_by_role("button", language::font_size());
            rt.frame(0.1);
            rt.resolve_popup(Some(what)).unwrap();
            rt.frame(0.1);
            rt.state.settings.document
        };
        assert_eq!(choose("16").now, 16.0);
        assert_eq!(choose(AS_DEFAULT).default, 16.0);
        assert_eq!(choose("9").now, 9.0);
        press(&mut rt, '0');
        assert_eq!(rt.state.settings.document.now, 16.0);
        let settings = rt.state.settings.clone();
        drop(rt);
        let (rt, _rx) = begin(&store, Vec::new());
        assert_eq!(rt.state.settings, settings);
        assert_eq!((settings.code.now, settings.code.default), (10.5, 9.0));
    }

    /// Three sentences quoted verbatim from pp. 182 and 192 of 정동경,
    /// 「한국어 대역사전 외래어 연구: 19세기 말~20세기 초의 한영ㆍ영한 대역사전에 수록된
    /// 서구 외래어를 중심으로」, 『한국학』 48(3), 166–204 (2025).
    /// <https://doi.org/10.25024/ksq.48.3.202509.166>
    ///
    /// The journal's copyright policy lists the author (정동경) and publisher
    /// (한국학중앙연구원) as joint copyright holders.
    /// <https://copyright.oak.go.kr/search/copyInfo.do?jourCopySeq=443>
    ///
    /// These quotations are excluded from Nunjari's MIT license. CC BY-ND 4.0 permits
    /// sharing them unchanged with attribution. <https://creativecommons.org/licenses/by-nd/4.0/>
    const QUOTED: [&str; 3] = [
        "이는 이 시기의 문헌에서 보이는 특징으로, 1908년에 간행된 池錫永의 『兒學編』에서 현대국어와 달리 [z]이 파찰음으로 음역되지 않은 것과 같은 양상을 띠고 있다.",
        "모든 사전에서 외래어로 음역된 서구어는 ‘opium’으로 ‘아편연’ 또는 ‘아편’으로 음역되었다.",
        "전자에 해당하는 단어들은 모두 한자로 음역되었으며, ‘Jesus’, ‘Judea’는 대부분의 사전에서 한자 음역어와 한글 음역어가 함께 등장한다.",
    ];

    /// Repeat the quoted sentences until the sample contains the requested number of words.
    /// Append a space after each word.
    pub fn prose(words: usize) -> String {
        let quoted = QUOTED.iter().flat_map(|sentence| sentence.split(' '));
        let words = quoted.cycle().take(words);
        words.flat_map(|word| [word, " "]).collect()
    }

    /// Opens the changes of the work tree at `path` and waits for Git.
    pub(super) fn open_changes(path: &Path) -> (Runtime<App>, Receiver<()>) {
        let (tx, rx) = channel();
        let mut app = App::new(None, None, vec![Location::Local(path.to_owned())]);
        app.begin(Arc::new(move || tx.send(()).unwrap_or_default()));
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut rt = Runtime::new(app, view, (1200.0, 900.0), env);
        rt.update(|s, tx| s.show_changes(tx));
        compare(&mut rt, &rx);
        (rt, rx)
    }

    /// Handles wake-ups until Git has answered.
    pub(super) fn compare(rt: &mut Runtime<App>, rx: &Receiver<()>) {
        let mut done = false;
        while !done {
            rx.recv_timeout(Duration::from_secs(20)).expect("a wake-up");
            rt.update(|s, tx| {
                s.folder.as_mut().unwrap().poll();
                s.changes_mut().unwrap().poll(tx);
                done = !s.changes().unwrap().waiting();
            });
        }
        for _ in 0..3 {
            rt.frame(0.1);
        }
    }

    pub(super) fn git(root: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .status();
        assert!(ok.unwrap().success());
    }

    #[test]
    fn a_restored_diff_loads_without_a_focus_event() {
        let dir = TempDir::new("restore diff");
        let repo = dir.0.join("repo");
        let store = dir.0.join("session.json");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        let file = repo.join("a.txt");
        std::fs::write(&file, "before\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        git(&repo, &["commit", "-qm", "a"]);
        std::fs::write(&file, "after\n").unwrap();

        let (first, _rx) = open_changes(&repo);
        assert_eq!(first.state.changes().unwrap().requests(), 1);
        session::write(&store, &[first.state.session()]).unwrap();
        drop(first);

        let (mut rt, _rx) = begin(&store, Vec::new());
        rt.poll = Some(poll);
        assert_eq!(rt.state.changes().unwrap().requests(), 1);
        assert!(wait_for(&mut rt, 5.0, |c| c.diff_files() == 1 && !c.waiting()));
        assert!(shows(&rt, "before"));
        assert!(shows(&rt, "after"));
    }

    #[test]
    fn shows_changes_and_keeps_the_place_when_they_are_read_again() {
        let dir = TempDir::new("diff");
        git(&dir.0, &["init", "-q"]);
        let body = |mark: &str| -> String {
            let line = |i: usize| match i % 50 {
                25 => format!("{mark} {i}\n"),
                _ => format!("줄 {i}\n"),
            };
            (0..1000).map(line).collect()
        };
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(dir.0.join(name), body("옛")).unwrap();
        }
        git(&dir.0, &["add", "-A"]);
        git(&dir.0, &["commit", "-qm", "a"]);
        for name in ["a.txt", "b.txt"] {
            std::fs::write(dir.0.join(name), body("새")).unwrap();
        }
        std::fs::write(dir.0.join("추가.txt"), "가\n").unwrap();
        let (mut rt, rx) = open_changes(&dir.0);
        let mut count = 0;
        rt.update(|s, _| count = s.changes().unwrap().len());
        assert_eq!(count, 3);

        rt.click_by_role("button", "Modified b.txt");
        for _ in 0..3 {
            rt.frame(0.1);
        }
        for _ in 0..5 {
            rt.click_by_role("button", "다음 변경");
            rt.frame(0.1);
            rt.frame(0.1);
        }
        let place = |rt: &mut Runtime<App>| {
            let mut place = None;
            rt.update(|s, _| place = s.changes().unwrap().top_line());
            place.expect("a line")
        };
        let before = place(&mut rt);
        assert_eq!(before.0, "b.txt");
        assert!(before.1 > 100, "{before:?}");
        // Editing another file preserves the scroll position.
        std::fs::write(dir.0.join("a.txt"), body("다른")).unwrap();
        std::fs::write(dir.0.join("c.txt"), body("새")).unwrap();
        rt.window_focus(false);
        rt.window_focus(true);
        rt.frame(0.1);
        compare(&mut rt, &rx);
        rt.update(|s, _| count = s.changes().unwrap().len());
        assert_eq!(count, 4);
        let after = place(&mut rt);
        assert_eq!(after.0, "b.txt");
        assert_eq!(after.1, before.1);

        // Verify the same behavior at every font size.
        for points in SIZES {
            rt.update(|s, tx| resize(s, |size| size.now = points, tx));
            rt.frame(0.1);
            rt.frame(0.1);
            assert_eq!(place(&mut rt), before, "{points}");
        }

        // A file without a diff opens in a tab, and the list stays.
        rt.click_by_role("button", "Untracked 추가.txt");
        rt.frame(0.1);
        rt.update(|s, _| {
            assert_eq!(
                s.halves[0].tabs[s.halves[0].active].path,
                Location::Local(dir.0.join("추가.txt"))
            );
            assert!(s.list_changes);
        });
        rt.click_by_role("tab", "변경 내용");
        rt.frame(0.1);
        compare(&mut rt, &rx);
        let back = place(&mut rt);
        assert_eq!(back.0, "b.txt");
        assert_eq!(back.1, before.1);
    }

    /// Advance the clock for up to `seconds`. Return true if `done` succeeds.
    pub(super) fn wait_for(
        rt: &mut Runtime<App>,
        seconds: f32,
        mut done: impl FnMut(&mut Changes) -> bool,
    ) -> bool {
        let start = std::time::Instant::now();
        while start.elapsed().as_secs_f32() < seconds {
            rt.frame(0.02);
            let mut now = false;
            rt.update(|s, _| now = done(s.changes_mut().unwrap()));
            if now {
                for _ in 0..3 {
                    rt.frame(0.02);
                }
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// How far below the top of the window a line of the diff is.
    fn height(rt: &mut Runtime<App>, path: &str, text: &str) -> f32 {
        let mut key = None;
        rt.update(|s, _| key = s.changes_mut().unwrap().key_of(path, text));
        let key = key.unwrap_or_else(|| panic!("{text} is not on screen"));
        rt.presented(&key).expect("the line on screen").0[1]
    }

    #[test]
    fn the_diff_follows_the_worktree_and_stays_in_place() {
        let dir = TempDir::new("live diff");
        git(&dir.0, &["init", "-q"]);
        let body = |mark: &str, above: usize| -> String {
            let line = |i: usize| match i % 50 {
                25 => format!("{mark} {i} {}\n", prose(60)),
                _ => format!("줄 {i}\n"),
            };
            let above = (0..above).map(|i| format!("위 {i}\n"));
            above.chain((0..1000).map(line)).collect()
        };
        let write = |name: &str, text: String| std::fs::write(dir.0.join(name), text).unwrap();
        for name in ["a.txt", "b.txt"] {
            write(name, body("옛", 0));
        }
        write(".gitignore", "target/\n".into());
        std::fs::create_dir(dir.0.join("target")).unwrap();
        git(&dir.0, &["add", "-A"]);
        git(&dir.0, &["commit", "-qm", "a"]);
        write("b.txt", body("새", 0));
        let (mut rt, _rx) = open_changes(&dir.0);
        rt.poll = Some(poll);
        assert!(wait_for(&mut rt, 5.0, |c| c.is_watched() && !c.waiting()));
        for _ in 0..10 {
            rt.click_by_role("button", "다음 변경");
            rt.frame(0.1);
            rt.frame(0.1);
        }
        let mut step = 0;
        rt.update(|s, _| step = s.changes_mut().unwrap().stepped().unwrap().0);
        assert_eq!(step, 476);
        // Part of a line is above the top.
        rt.wheel(700.0, 500.0, -7.0);
        for _ in 0..20 {
            rt.frame(0.1);
        }
        let before = height(&mut rt, "b.txt", "줄 478");

        // Another file changes before this one, and lines are added above.
        write("a.txt", body("새", 0));
        write("b.txt", body("새", 30));
        assert!(wait_for(&mut rt, 10.0, |c| c.len() == 2));
        assert!(wait_for(&mut rt, 10.0, |c| !c.waiting()));
        let after = height(&mut rt, "b.txt", "줄 478");
        assert!((after - before).abs() < 1.0, "{before} {after}");
        // The next change comes after the last one that was shown.
        rt.click_by_role("button", "다음 변경");
        rt.frame(0.1);
        rt.update(|s, _| step = s.changes_mut().unwrap().stepped().unwrap().0);
        // The removed line keeps its original line number.
        assert_eq!(step, 526);

        // Git does not run for an ignored folder.
        let mut asked = 0;
        assert!(!wait_for(&mut rt, 1.5, |_| false));
        rt.update(|s, _| asked = s.changes().unwrap().requests());
        write("target/a.o", "x".into());
        assert!(!wait_for(&mut rt, 2.0, |c| c.requests() != asked));

        // Many files change one after another.
        let start = std::time::Instant::now();
        let mut i = 0;
        while start.elapsed().as_secs_f32() < 6.5 {
            write(&format!("새 파일 {i}.txt"), "가\n".into());
            i += 1;
            wait_for(&mut rt, 0.05, |_| false);
        }
        let mut reads = 0;
        rt.update(|s, _| reads = s.changes().unwrap().requests() - asked);
        assert!((1..=2).contains(&reads), "{reads} reads for {i} files");
        assert!(wait_for(&mut rt, 10.0, |c| c.len() == 2 + i));
        // Staging changes the scopes, and a commit removes the changes.
        git(&dir.0, &["add", "-A"]);
        assert!(wait_for(&mut rt, 10.0, |c| c.diff_files() == 2 + i));
        git(&dir.0, &["commit", "-qm", "b"]);
        assert!(wait_for(&mut rt, 10.0, |c| c.len() == 0));

        // Nothing is watched behind another tab.
        rt.update(|s, tx| {
            s.open(vec![Location::Local(dir.0.join("a.txt"))], tx);
            s.list_changes = false;
        });
        assert!(wait_for(&mut rt, 1.0, |c| !c.is_watched()));
        write("a.txt", body("또", 0));
        rt.click_by_role("tab", "변경 내용");
        assert!(wait_for(&mut rt, 5.0, |c| c.len() == 1 && c.is_watched()));
    }

    #[test]
    fn a_new_diff_stays_in_place_in_two_columns_and_behind_another_tab() {
        let dir = TempDir::new("live columns");
        git(&dir.0, &["init", "-q"]);
        let body = |mark: &str, above: usize| -> String {
            let line = |i: usize| match i % 50 {
                25 => format!("{mark} {i} {}\n", prose(60)),
                _ => format!("줄 {i}\n"),
            };
            let above = (0..above).map(|i| format!("위 {i}\n"));
            // Line numbers keep three digits, so the width of the text stays the same.
            above.chain((0..900).map(line)).collect()
        };
        let write = |name: &str, text: String| std::fs::write(dir.0.join(name), text).unwrap();
        for name in ["a.txt", "b.txt"] {
            write(name, body("옛", 0));
        }
        git(&dir.0, &["add", "-A"]);
        git(&dir.0, &["commit", "-qm", "a"]);
        write("b.txt", body("새", 0));
        let (mut rt, _rx) = open_changes(&dir.0);
        rt.poll = Some(poll);
        rt.click_by_role("radio", "나눠 보기");
        assert!(wait_for(&mut rt, 5.0, |c| c.is_watched() && !c.waiting()));
        for _ in 0..10 {
            rt.click_by_role("button", "다음 변경");
            rt.frame(0.1);
            rt.frame(0.1);
        }
        let before = height(&mut rt, "b.txt", "줄 478");
        write("a.txt", body("새", 0));
        write("b.txt", body("새", 30));
        assert!(wait_for(&mut rt, 10.0, |c| c.len() == 2));
        let after = height(&mut rt, "b.txt", "줄 478");
        assert!((after - before).abs() < 1.0, "{before} {after}");

        // The list of changed files stays visible, so the diff updates in the background.
        rt.update(|s, tx| s.open(vec![Location::Local(dir.0.join("a.txt"))], tx));
        for i in 1..=2 {
            write(&format!("0{i}.txt"), "가\n".into());
            git(&dir.0, &["add", "-N", "."]);
            write("b.txt", body("새", 30 + 10 * i));
            assert!(wait_for(&mut rt, 10.0, |c| c.diff_files() == 2 + i));
        }
        rt.click_by_role("tab", "변경 내용");
        for _ in 0..3 {
            rt.frame(0.1);
        }
        height(&mut rt, "b.txt", "줄 478");
    }

    #[test]
    fn changing_korean_word_break_reflows_existing_diff_rows() {
        let dir = TempDir::new("diff-wrap-words");
        git(&dir.0, &["init", "-q"]);
        // A row fits more than one of these words, but cannot fit the next word whole.
        let line = "한글줄바꿈검증용긴낱말 ".repeat(22);
        let line = line.trim_end();
        std::fs::write(dir.0.join("a.txt"), line).unwrap();
        git(&dir.0, &["add", "a.txt"]);
        let (mut rt, _rx) = open_changes(&dir.0);
        rt.set_viewport((625.0, 920.0), 1.0);
        for _ in 0..4 {
            rt.frame(0.1);
        }
        let height = |rt: &Runtime<App>| rect_of(rt, line)[3];
        let before = height(&rt);
        choose_look(&mut rt, Break::Word.id());
        assert!(height(&rt) > before + 1.0, "{before} -> {}", height(&rt));
        choose_look(&mut rt, Break::Letter.id());
        assert!((height(&rt) - before).abs() < 1.0);
    }

    #[test]
    fn selected_text_in_the_diff_never_becomes_other_text() {
        let dir = TempDir::new("live selection");
        git(&dir.0, &["init", "-q"]);
        let write = |name: &str, text: &str| std::fs::write(dir.0.join(name), text).unwrap();
        let body = "하나 둘\n셋 넷\n다섯 여섯\n일곱 여덟\n아홉 열\n";
        let other = "일 이\n삼 사\n오 육\n칠 팔\n구 십\n";
        let changed = body.replace("셋 넷", "셋 사");
        for name in ["a.txt", "b.txt"] {
            write(name, body);
        }
        git(&dir.0, &["add", "-A"]);
        git(&dir.0, &["commit", "-qm", "a"]);
        let below = changed.replace("아홉 열", "아홉 십");
        let above = format!("영\n{changed}");
        let itself = changed.replace("다섯 여섯", "여섯 다섯");
        // The first selected line, the number of selected lines, the file that changes, and
        // whether the selection stays.
        for (line, count, name, text, stays) in [
            ("다섯 여섯", 1, "b.txt", &below, true),
            ("다섯 여섯", 2, "b.txt", &above, true),
            ("셋 사", 1, "b.txt", &above, true),
            // Another file appears before this one.
            ("다섯 여섯", 1, "a.txt", &other.to_owned(), true),
            ("다섯 여섯", 2, "a.txt", &other.to_owned(), false),
            ("다섯 여섯", 1, "b.txt", &itself, false),
        ] {
            write("a.txt", body);
            write("b.txt", &changed);
            let (mut rt, _rx) = open_changes(&dir.0);
            rt.poll = Some(poll);
            assert!(wait_for(&mut rt, 5.0, |c| c.is_watched() && !c.waiting()));
            let mut key = None;
            rt.update(|s, _| key = s.changes_mut().unwrap().key_of("b.txt", line));
            let ([x, y, _, h], _) = rt.presented(&key.unwrap()).unwrap();
            let end = y + h * (count as f32 - 0.5);
            rt.pointer_down(x + 100.0, y + h / 2.0);
            rt.pointer_move(x + 300.0, end);
            rt.frame(0.1);
            rt.pointer_up(x + 300.0, end);
            rt.frame(0.1);
            let selected = |rt: &mut Runtime<App>| {
                let mut text = None;
                rt.update(|_, tx| text = tx.text_selection().map(|t| t.text.clone()));
                text
            };
            let before = selected(&mut rt);
            assert_eq!(before.as_ref().map(|t| t.lines().count()), Some(count));
            let mut shown = 0;
            rt.update(|s, _| shown = s.changes().unwrap().revision());
            write(name, text);
            assert!(wait_for(&mut rt, 10.0, |c| c.revision() != shown));
            let after = selected(&mut rt);
            assert_eq!(after, before.filter(|_| stays), "{line} {count} {name}");
        }
    }

    #[test]
    fn unchanged_lines_stay_expanded_when_the_diff_changes() {
        let dir = TempDir::new("live gaps");
        git(&dir.0, &["init", "-q"]);
        let body = |mark: &str, above: usize| -> String {
            let line = |i: usize| match i % 100 {
                50 => format!("{mark} {i}\n"),
                _ => format!("줄 {i}\n"),
            };
            let above = (0..above).map(|i| format!("위 {i}\n"));
            above.chain((0..500).map(line)).collect()
        };
        std::fs::write(dir.0.join("a.txt"), body("옛", 0)).unwrap();
        git(&dir.0, &["add", "-A"]);
        git(&dir.0, &["commit", "-qm", "a"]);
        std::fs::write(dir.0.join("a.txt"), body("새", 0)).unwrap();
        let (mut rt, _rx) = open_changes(&dir.0);
        rt.poll = Some(poll);
        assert!(wait_for(&mut rt, 5.0, |c| c.is_watched() && !c.waiting()));
        // Show 20 lines at each end of the range between the first two changes, and all lines
        // after the last change.
        rt.update(|s, _| {
            let c = s.changes_mut().unwrap();
            assert!(c.state_mut().request_expand_around(0, 1));
            c.state_mut()
                .request_expand(0, 5, rune_kit::diff::Expand::All);
            c.fetch(0);
        });
        assert!(wait_for(&mut rt, 5.0, |c| c
            .state()
            .attached_text(0)
            .is_some()));
        let hidden = |c: &Changes| (0..6).map(|g| c.state().hidden(0, g)).collect::<Vec<_>>();
        let mut before = Vec::new();
        rt.update(|s, _| before = hidden(s.changes().unwrap()));
        assert_eq!(before[1], Some(93 - 40), "{before:?}");
        assert_eq!(before[5], Some(0));

        std::fs::write(dir.0.join("a.txt"), body("다른", 0)).unwrap();
        let shows = |c: &mut Changes, text: &str| {
            let hunks = &c.state().files()[0].hunks;
            hunks.iter().flat_map(|h| &h.lines).any(|l| l.text == text)
        };
        assert!(wait_for(&mut rt, 10.0, |c| shows(c, "다른 50")));
        rt.update(|s, _| assert_eq!(hidden(s.changes().unwrap()), before));

        // The second change is taken back, so two ranges become one. The lines that were shown
        // in the middle stay.
        std::fs::write(
            dir.0.join("a.txt"),
            body("다른", 0).replace("다른 150", "옛 150"),
        )
        .unwrap();
        assert!(wait_for(&mut rt, 10.0, |c| !shows(c, "다른 150")));
        let mut lines = std::collections::BTreeSet::new();
        rt.update(|s, _| lines = s.changes().unwrap().old_lines(0));
        for line in [55, 74, 128, 147, 500] {
            assert!(lines.contains(&line), "{line} in {lines:?}");
        }
        for line in [170, 247] {
            assert!(!lines.contains(&line), "{line} in {lines:?}");
        }
    }

    #[test]
    fn the_changes_stay_in_place_when_their_lines_wrap_or_not() {
        let dir = TempDir::new("wrapped diff");
        git(&dir.0, &["init", "-q"]);
        let body = |mark: &str| -> String {
            let line = |i: usize| match i % 20 {
                10 => format!("{mark} {i} {}\n", prose(100)),
                _ => format!("줄 {i} {}\n", prose(100)),
            };
            (0..1000).map(line).collect()
        };
        std::fs::write(dir.0.join("a.txt"), body("옛")).unwrap();
        git(&dir.0, &["add", "-A"]);
        git(&dir.0, &["commit", "-qm", "a"]);
        std::fs::write(dir.0.join("a.txt"), body("새")).unwrap();
        let (mut rt, _rx) = open_changes(&dir.0);
        for _ in 0..20 {
            rt.click_by_role("button", "다음 변경");
            rt.frame(0.1);
            rt.frame(0.1);
        }
        let seen = |rt: &mut Runtime<App>| {
            let mut line = (0, String::new());
            let mut top = None;
            rt.update(|s, _| {
                let changes = s.changes_mut().unwrap();
                line = changes.stepped().unwrap();
                top = changes.top_line();
            });
            let (rect, _) = rt.presented(&line.1).expect("the line on screen");
            (line.0, top.expect("a line"), rect[3])
        };
        let wrap = |rt: &mut Runtime<App>, on: bool| {
            rt.update(|s, tx| assert!(s.change(|settings| settings.word_wrap = on, tx)));
            for _ in 0..4 {
                rt.frame(0.1);
            }
        };
        let wrapped = seen(&mut rt);
        assert_eq!(wrapped.0, 391);
        wrap(&mut rt, false);
        let single = seen(&mut rt);
        assert_eq!((single.0, &single.1), (wrapped.0, &wrapped.1));
        assert!(wrapped.2 > 1.9 * single.2, "{wrapped:?} {single:?}");
        wrap(&mut rt, true);
        assert_eq!(seen(&mut rt), wrapped);
    }

    #[test]
    fn steps_to_each_change_among_long_lines() {
        let dir = TempDir::new("steps");
        git(&dir.0, &["init", "-q"]);
        // Each line fills about a third of the window.
        let long = prose(300);
        let body = |mark: &str| -> String {
            let line = |i: usize| match i % 20 {
                10 => format!("{mark} {i} {long}\n"),
                _ => format!("줄 {i} {long}\n"),
            };
            (0..60).map(line).collect()
        };
        std::fs::write(dir.0.join("a.txt"), body("옛")).unwrap();
        git(&dir.0, &["add", "-A"]);
        git(&dir.0, &["commit", "-qm", "a"]);
        std::fs::write(dir.0.join("a.txt"), body("새")).unwrap();
        let (mut rt, _rx) = open_changes(&dir.0);
        let mut press = |shift: bool| {
            let mut key = KeyEvent::from(Key::Function(7));
            key.mods.shift = shift;
            let mut line = (0, String::new());
            rt.update(|s, tx| {
                on_key(s, &key, tx);
            });
            rt.frame(0.1);
            rt.frame(0.1);
            rt.update(|s, _| line = s.changes_mut().unwrap().stepped().unwrap());
            let (rect, _) = rt.presented(&line.1).expect("the line on screen");
            (line.0, rect[1] - 2.0 * BAR)
        };
        for (shift, line) in [
            (false, 11),
            (false, 31),
            (false, 51),
            // There is no change after the last one.
            (false, 51),
            (true, 31),
            (true, 11),
            (true, 11),
        ] {
            let (at, y) = press(shift);
            assert_eq!(at, line);
            assert!((60.0..68.0).contains(&y), "line {line} at {y}");
        }
    }

    #[test]
    #[ignore = "prints timings"]
    fn times_many_changes() {
        let path = std::env::var("NUNJARI_REPO")
            .expect("Set NUNJARI_REPO to the path of a Git worktree with changes.");
        let start = std::time::Instant::now();
        let (mut rt, _rx) = open_changes(Path::new(&path));
        println!("changes on screen: {:?}", start.elapsed());
        rt.pointer_move(700.0, 500.0);
        let mut ms: Vec<f64> = (0..600)
            .map(|_| {
                let t = std::time::Instant::now();
                rt.wheel(700.0, 500.0, -100.0);
                rt.frame(1.0 / 60.0);
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        let mut top = None;
        rt.update(|s, _| top = s.changes().unwrap().top_line());
        ms.sort_by(f64::total_cmp);
        println!(
            "frames: median {:.1} ms, p95 {:.1} ms, max {:.1} ms; {top:?}",
            ms[300], ms[570], ms[599]
        );
    }
}
