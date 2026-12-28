//! The open windows. Each has its own tabs, panes and folder. They share the settings, the session
//! file, and the files that another start of Nunjari passes on.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rune::{AppHandle, AppSpec, LaunchArgs, Tx};

use super::{App, Kind, Panel, SIZE};
use crate::look;
use crate::session::{self, Session, Tabs};
use crate::settings::Settings;
use crate::source::Location;

struct Open {
    id: u64,
    /// What the next start restores.
    session: Session,
    /// Runs code in this window from another one. The tests have no event loop.
    handle: Option<AppHandle<App>>,
}

struct Shared {
    /// Path to the session file. None disables session storage.
    store: Option<PathBuf>,
    /// The sessions last saved to disk.
    stored: Vec<Session>,
    /// Starts with the most recently used window.
    open: Vec<Open>,
    next_id: u64,
    /// The windows that the tests would show.
    #[cfg(test)]
    shown: Vec<App>,
}

#[derive(Clone)]
pub(super) struct Windows(Rc<RefCell<Shared>>);

impl Windows {
    /// Read the windows of the last session, starting with the most recently used one.
    pub(super) fn read(store: Option<PathBuf>) -> (Self, Vec<(u64, Session)>) {
        let stored = store
            .as_deref()
            .map_or_else(|| vec![Session::default()], session::read);
        let sessions: Vec<_> = (0..).zip(stored.iter().cloned()).collect();
        let open = sessions.iter().cloned().map(|(id, session)| Open {
            id,
            session,
            handle: None,
        });
        let windows = Windows(Rc::new(RefCell::new(Shared {
            store,
            open: open.collect(),
            next_id: stored.len() as u64,
            stored,
            #[cfg(test)]
            shown: Vec::new(),
        })));
        (windows, sessions)
    }

    /// Add a window in front of the others.
    fn add(&self, session: Session) -> u64 {
        let mut all = self.0.borrow_mut();
        let id = all.next_id;
        all.next_id += 1;
        let handle = None;
        all.open.insert(
            0,
            Open {
                id,
                session,
                handle,
            },
        );
        id
    }

    /// The folder where Nunjari keeps its own data.
    pub(super) fn data_folder(&self) -> Option<PathBuf> {
        let all = self.0.borrow();
        all.store.as_deref().and_then(Path::parent).map(Into::into)
    }

    /// Save all windows if anything has changed.
    pub(super) fn save(&self, id: u64, session: Session) {
        let mut all = self.0.borrow_mut();
        if let Some(window) = all.open.iter_mut().find(|w| w.id == id) {
            window.session = session;
        }
        all.write();
    }

    /// Bring the window that the user has gone to forward.
    pub(super) fn used(&self, id: u64) {
        let open = &mut self.0.borrow_mut().open;
        if let Some(index) = open.iter().position(|w| w.id == id) {
            open[..=index].rotate_right(1);
        }
    }

    /// Forget a closed window. The last one stays because closing it ends Nunjari, and the next
    /// start restores it.
    fn close(&self, id: u64) {
        let mut all = self.0.borrow_mut();
        if all.open.len() > 1 {
            all.open.retain(|w| w.id != id);
            all.write();
        }
    }

    /// The most recently used window.
    fn front(&self) -> Option<(u64, Option<AppHandle<App>>)> {
        let all = self.0.borrow();
        all.open.first().map(|w| (w.id, w.handle.clone()))
    }

    fn others(&self, id: u64) -> Vec<AppHandle<App>> {
        let all = self.0.borrow();
        let others = all.open.iter().filter(|w| w.id != id);
        others.filter_map(|w| w.handle.clone()).collect()
    }

    fn set_handle(&self, id: u64, handle: AppHandle<App>) {
        let mut all = self.0.borrow_mut();
        if let Some(window) = all.open.iter_mut().find(|w| w.id == id) {
            window.handle = Some(handle);
        }
    }

    #[cfg(not(test))]
    fn show(&self, app: App) {
        let key = format!("window{}", app.window);
        rune::open_window(rune::WindowSpec::from_app(key, app.build()));
    }

    #[cfg(test)]
    fn show(&self, app: App) {
        self.0.borrow_mut().shown.push(app);
    }

    #[cfg(test)]
    pub(super) fn take_shown(&self) -> Vec<App> {
        std::mem::take(&mut self.0.borrow_mut().shown)
    }
}

impl Shared {
    fn write(&mut self) {
        let Some(file) = &self.store else { return };
        let sessions: Vec<Session> = self.open.iter().map(|w| w.session.clone()).collect();
        // If saving fails, the next launch may restore an older session.
        if sessions != self.stored && session::write(file, &sessions).is_ok() {
            self.stored = sessions;
        }
    }
}

impl App {
    /// Connect the state to Rune.
    pub fn build(self) -> rune::App<App> {
        let scheme = self.settings.theme.scheme();
        // Rune requires font family names that remain valid for the lifetime of the app.
        let (text, code) = self.settings.families();
        let (windows, window) = (self.windows.clone(), self.window);
        let app = AppSpec {
            families: (text.leak(), code.leak()),
            setup: Some(super::setup),
            poll: Some(super::poll),
            on_key: Some(super::on_key),
            ..AppSpec::without_init("Nunjari", SIZE, super::view)
        }
        .with_state(self)
        .on_key_capture(super::on_key_capture)
        .color_scheme(scheme)
        .font_smoothing(look::SMOOTHING)
        .on_close(on_close)
        .on_quit(on_quit)
        .on_open_args(on_open_args);
        windows.set_handle(window, app.handle());
        app
    }

    /// Show the windows that wait for the event loop.
    pub(super) fn show_others(&mut self) {
        for app in std::mem::take(&mut self.others) {
            self.windows.show(app);
        }
    }

    fn open_window(&self, session: Session) {
        let id = self.windows.add(session.clone());
        let mut app = App::window(
            (self.windows.clone(), id),
            session,
            self.settings.clone(),
            self.kept.clone(),
        );
        app.server = self.server.clone();
        self.windows.show(app);
    }

    /// Open a window without tabs.
    pub(super) fn open_empty_window(&self) {
        self.open_window(Session::default());
    }

    /// Whether the tab can move to another window without leaving this one empty.
    pub(super) fn can_leave(&self, id: u64) -> bool {
        let tab = self.tabs().find(|t| t.id == id);
        tab.is_some_and(|t| t.kind != Kind::Servers)
            && (self.folder.is_some() || self.tabs().count() > 1)
    }

    /// Move a tab to a new window. It keeps the reading position.
    pub(super) fn move_to_window(&mut self, id: u64, tx: &mut Tx) {
        let found = self.find_tab(|t| t.id == id);
        let Some((half, index)) = found.filter(|_| self.can_leave(id)) else {
            return;
        };
        let tab = &self.halves[half].tabs[index];
        // The list of changed files is in the sidebar of the folder.
        let folder = (tab.kind == Kind::Changes).then(|| tab.path.clone());
        self.open_window(Session {
            folder,
            halves: vec![Tabs {
                tabs: vec![tab.saved()],
                active: 0,
            }],
            ..Session::default()
        });
        self.close(half, index, tx);
    }

    /// Show the settings of this window in the other windows too.
    pub(super) fn share_settings(&self) {
        for window in self.windows.others(self.window) {
            let settings = self.settings.clone();
            window.update(move |s, tx| s.take_settings(settings, tx));
        }
    }

    pub(super) fn take_settings(&mut self, settings: Settings, tx: &mut Tx) {
        if let Some(Panel::Fonts(_)) = self.panel {
            self.close_panel();
        }
        self.apply(|s| *s = settings, tx);
    }

    /// Note that the user has come to this window. A font that another window only previews goes
    /// back to the saved one, because all windows show the same fonts.
    pub(super) fn come_back(&self) {
        self.windows.used(self.window);
        for window in self.windows.others(self.window) {
            window.update_if(|s, tx| {
                let previews = matches!(s.panel, Some(Panel::Fonts(_)));
                if previews {
                    s.choose_nothing(tx);
                }
                previews
            });
        }
    }
}

/// Handle paths from another start of Nunjari in the most recently used window. A start without
/// paths, such as a middle click on the taskbar button, opens an empty window.
pub fn on_open_args(s: &mut App, launch: LaunchArgs, tx: &mut Tx) {
    if launch.args().is_empty() {
        s.open_empty_window();
        return;
    }
    let folder = launch.cwd();
    let paths = launch.args().iter().map(|a| Location::parse(a, folder));
    let paths = paths.collect();
    let front = s.windows.front();
    match &front {
        Some((id, Some(window))) if *id != s.window => {
            window.update(move |s, tx| s.open(paths, tx));
        }
        _ => s.open(paths, tx),
    }
    if let Some((_, Some(window))) = front {
        window.open();
    }
}

/// The next start does not restore a window that the user closes while others are open.
pub fn on_close(s: &mut App, _: &mut Tx) {
    if !rune::quitting() {
        s.windows.close(s.window);
    }
}

/// Rune calls this for every open window when Nunjari quits or the Windows session ends.
pub fn on_quit(s: &mut App, _: &mut Tx) {
    s.save();
}
