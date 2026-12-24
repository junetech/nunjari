//! The window: a folder's file list, tabs, and the viewer of the tab on screen.

use std::sync::Arc;

use rune::{Cx, El, GrowthSpec, Key, KeyEvent, ScrollSpec, Tx, Waker, col, el, row, text};
use rune_kit::diff::DiffState;
use rune_kit::{Kit, math};

use crate::changes::{Changes, Item, Other, status_name};
use crate::folder::Folder;
use crate::markdown::{Rendered, Target};
use crate::pdf::Pdf;
use crate::source::Location;
use crate::text::TextView;
use crate::watch;

pub type Wake = Arc<dyn Fn() + Send + Sync>;

pub const BAR: f32 = 40.0;
const SIDE: f32 = 260.0;
const ROW: f32 = 26.0;

enum Viewer {
    Pdf(Box<Pdf>),
    Text(Box<TextView>),
    Changes(Box<Changes>),
}

struct Tab {
    id: u64,
    path: Location,
    viewer: Viewer,
}

pub struct App {
    /// The path from the command line, until the window exists.
    start: Option<Location>,
    wake: Option<Wake>,
    folder: Option<Folder>,
    /// The list on the left shows the changed files.
    list_changes: bool,
    /// Stands in for the changes after their tab has closed.
    no_diff: DiffState,
    tabs: Vec<Tab>,
    /// The tab on screen.
    active: usize,
    next_id: u64,
    /// Tells when formulas have been drawn.
    math: math::Client,
}

impl App {
    pub fn new(start: Option<Location>) -> Self {
        App {
            start,
            wake: None,
            folder: None,
            list_changes: false,
            no_diff: DiffState::new(Vec::new()),
            tabs: Vec::new(),
            active: 0,
            next_id: 0,
            math: math::Client::default(),
        }
    }

    pub fn pdf(&mut self) -> Option<&mut Pdf> {
        match &mut self.tabs.get_mut(self.active)?.viewer {
            Viewer::Pdf(p) => Some(p),
            _ => None,
        }
    }

    pub fn text(&mut self) -> Option<&mut TextView> {
        match &mut self.tabs.get_mut(self.active)?.viewer {
            Viewer::Text(t) => Some(t),
            _ => None,
        }
    }

    /// Finds a Markdown document in any tab.
    pub fn find_rendered(&mut self, key: &str) -> Option<&mut Rendered> {
        self.tabs.iter_mut().find_map(|t| match &mut t.viewer {
            Viewer::Text(t) => t.find_rendered(key),
            _ => None,
        })
    }

    pub fn shown_text(&self) -> Option<&TextView> {
        match &self.tabs.get(self.active)?.viewer {
            Viewer::Text(t) => Some(t),
            _ => None,
        }
    }

    /// The changes that are not committed, on screen or not. There is one such tab at most.
    pub fn changes(&self) -> Option<&Changes> {
        self.tabs.iter().find_map(|t| match &t.viewer {
            Viewer::Changes(c) => Some(&**c),
            _ => None,
        })
    }

    pub fn changes_mut(&mut self) -> Option<&mut Changes> {
        self.tabs.iter_mut().find_map(|t| match &mut t.viewer {
            Viewer::Changes(c) => Some(&mut **c),
            _ => None,
        })
    }

    pub fn diff(&self) -> &DiffState {
        self.changes().map_or(&self.no_diff, Changes::state)
    }

    pub fn diff_mut(&mut self) -> &mut DiffState {
        match self.changes_tab() {
            Some(i) => match &mut self.tabs[i].viewer {
                Viewer::Changes(c) => c.state_mut(),
                _ => &mut self.no_diff,
            },
            None => &mut self.no_diff,
        }
    }

    fn changes_tab(&self) -> Option<usize> {
        let is = |t: &Tab| matches!(t.viewer, Viewer::Changes(_));
        self.tabs.iter().position(is)
    }

    fn show_changes(&mut self, tx: &mut Tx) {
        let index = match (self.changes_tab(), &self.folder, &self.wake) {
            (Some(i), ..) => i,
            (None, Some(folder), Some(wake)) => {
                let path = folder.root().to_owned();
                let changes = Changes::open(path.clone(), wake.clone());
                self.push(path, |_| Viewer::Changes(Box::new(changes)))
            }
            _ => return,
        };
        self.open_tab(index, tx);
        self.list_changes = true;
    }

    /// Adds a tab for `path`, or finds the one that has it. Returns its index.
    fn add(&mut self, path: Location) -> usize {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
            return i;
        }
        let Some(wake) = self.wake.clone() else {
            return self.active;
        };
        let is_pdf = path.has_extension(&["pdf"]);
        self.push(path.clone(), |key| {
            if is_pdf {
                Viewer::Pdf(Box::new(Pdf::open(path, key, wake)))
            } else {
                Viewer::Text(Box::new(TextView::open(path, key, wake)))
            }
        })
    }

    fn push(&mut self, path: Location, viewer: impl FnOnce(String) -> Viewer) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let viewer = viewer(format!("document{id}"));
        self.tabs.push(Tab { id, path, viewer });
        self.tabs.len() - 1
    }

    /// Shows a tab that may be new.
    fn open_tab(&mut self, index: usize, tx: &mut Tx) {
        if self.tabs.len() == 1 {
            // The first tab is active without having been shown.
            self.show(tx);
        } else {
            self.activate(index, tx);
        }
    }

    /// Opens a link of the document on screen.
    pub fn follow(&mut self, link: &str, tx: &mut Tx) {
        let Some(document) = self.text().and_then(|t| t.rendered()) else {
            return;
        };
        match document.target(link) {
            Target::Web => {
                // A malformed address opens nothing.
                let _ = tx.open_url(link);
            }
            Target::File(path) if !matches!(&path, Location::Local(p) if p.is_dir()) => {
                let i = self.add(path);
                self.activate(i, tx);
            }
            Target::File(_) | Target::Refused => {}
        }
    }

    fn activate(&mut self, index: usize, tx: &mut Tx) {
        if index == self.active {
            return;
        }
        match self.tabs.get_mut(self.active).map(|t| &mut t.viewer) {
            Some(Viewer::Pdf(p)) => p.hide(),
            Some(Viewer::Text(t)) => t.hide(tx),
            Some(Viewer::Changes(_)) | None => {}
        }
        self.active = index;
        self.show(tx);
    }

    fn show(&mut self, tx: &mut Tx) {
        if let Some(tab) = self.tabs.get(self.active) {
            tx.scroll_into_view(format!("tab{}", tab.id));
        }
        match self.tabs.get_mut(self.active).map(|t| &mut t.viewer) {
            Some(Viewer::Pdf(p)) => {
                p.show(tx);
                p.poll(tx);
            }
            Some(Viewer::Text(t)) => {
                t.show(tx);
                t.poll(tx);
            }
            Some(Viewer::Changes(c)) => {
                c.show(tx);
                self.list_changes = true;
            }
            None => {}
        }
    }

    fn close(&mut self, index: usize, tx: &mut Tx) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        self.list_changes &= self.changes_tab().is_some();
        if index < self.active {
            self.active -= 1;
        } else if index == self.active {
            self.active = index.min(self.tabs.len().saturating_sub(1));
            self.show(tx);
        }
    }
}

pub fn setup(s: &mut App, wake: Waker) {
    s.math.set_waker(wake.clone());
    let wake: Wake = Arc::new(move || wake());
    s.wake = Some(wake.clone());
    match s.start.take() {
        Some(path) if path.is_folder() => s.folder = Some(Folder::open(path, wake)),
        Some(path) => {
            s.add(path);
        }
        None => {}
    }
}

/// While the window is hidden nothing is handled: files that change are read once it is visible.
pub fn poll(s: &mut App, _: f64, tx: &mut Tx) -> bool {
    watch::set_visible(tx.window_visible());
    if !tx.window_visible() {
        return false;
    }
    let listed = s.folder.as_mut().is_some_and(Folder::poll);
    let shown = match s.tabs.get_mut(s.active).map(|t| &mut t.viewer) {
        Some(Viewer::Pdf(p)) => p.poll(tx),
        Some(Viewer::Text(t)) => t.poll(tx),
        Some(Viewer::Changes(_)) | None => false,
    };
    // The list on the left can show them while another tab is active.
    let compared = s.changes_mut().is_some_and(|c| c.poll(tx));
    let drawn = s.math.changed();
    listed || shown || compared || drawn
}

pub fn on_key(s: &mut App, key: &KeyEvent, tx: &mut Tx) -> bool {
    match key.key {
        Key::Command('w') => s.close(s.active, tx),
        Key::Tab if key.mods.cmd || key.mods.ctrl => {
            let count = s.tabs.len().max(1);
            let step = if key.mods.shift { count - 1 } else { 1 };
            s.activate((s.active + step) % count, tx);
        }
        _ => {
            return match s.tabs.get_mut(s.active).map(|t| &mut t.viewer) {
                Some(Viewer::Pdf(p)) => p.on_key(key, tx),
                Some(Viewer::Text(t)) => t.on_key(key, tx),
                Some(Viewer::Changes(c)) => c.on_key(key, tx),
                None => false,
            };
        }
    }
    true
}

pub fn button(k: &Kit, help: &'static str, label: &'static str) -> El {
    col()
        .key(help)
        .role("button")
        .label(help)
        .focusable(true)
        .padding(6.0)
        .child(text(label).color(k.c.text_base))
}

fn title(tab: &Tab) -> String {
    if let Viewer::Changes(_) = tab.viewer {
        return "변경 내용".to_owned();
    }
    tab.path.name()
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = cx.system_dark();
    let k = Kit::neutral(dark);
    let document = match s.tabs.get(s.active).map(|t| &t.viewer) {
        Some(Viewer::Pdf(p)) => p.view(&k),
        Some(Viewer::Text(t)) => t.view(&k, dark),
        Some(Viewer::Changes(c)) => c.view(s, &k),
        None => {
            let message = match s.folder {
                Some(_) => "왼쪽 목록에서 파일을 고르면 여기에 표시합니다.",
                None => "사용법: natjang <파일 또는 폴더 경로>",
            };
            col()
                .w_full()
                .h_full()
                .center()
                .child(text(message).color(k.c.text_muted))
        }
    };
    let mut main = col().grow(1.0).min_w(0.0).h_full();
    // One file on its own needs no tabs.
    if s.folder.is_some() || s.tabs.len() > 1 {
        main = main.child(tabs(s, &k));
    }
    main = main.child(col().w_full().grow(1.0).min_h(0.0).child(document));
    let mut root = row().w_full().h_full().fill(k.c.bg_deep);
    if let Some(folder) = &s.folder {
        root = root.child(side(s, folder, &k, dark));
    }
    root.on_window_focus(|s: &mut App, focused, _| {
        let shown = s.list_changes || s.changes_tab() == Some(s.active);
        if let Some(c) = s.changes_mut().filter(|_| focused && shown) {
            c.refresh();
        }
    })
    .child(main)
}

fn tabs(s: &App, k: &Kit) -> El {
    let mut strip = row().key("tabs").w_full().h(BAR).scroll_x().fill(k.c.page);
    for (i, tab) in s.tabs.iter().enumerate() {
        let (id, title) = (tab.id, title(tab));
        let on = i == s.active;
        let index = move |s: &App| s.tabs.iter().position(|t| t.id == id);
        let label = col()
            .key("open")
            .role("tab")
            .label(title.clone())
            .focusable(true)
            .padding(6.0)
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(i) = index(s) {
                    s.activate(i, tx);
                }
            })
            .child(
                text(title)
                    .nowrap()
                    .color(if on { k.c.text_base } else { k.c.text_muted }),
            );
        let close = button(k, "탭 닫기", "×").on_press(move |s: &mut App, tx: &mut Tx| {
            if let Some(i) = index(s) {
                s.close(i, tx);
            }
        });
        let mut tab = row()
            .key(format!("tab{id}"))
            .h_full()
            .px(6.0)
            .items_center()
            .child(label)
            .child(close);
        if on {
            tab = tab.fill(k.c.bg_base);
        }
        strip = strip.child(tab);
    }
    strip
}

fn side(s: &App, folder: &Folder, k: &Kit, dark: bool) -> El {
    let changes = s.changes().filter(|_| s.list_changes);
    let refresh = button(k, "목록 새로 고침", "새로 고침").on_press(|s: &mut App| {
        if s.list_changes {
            if let Some(c) = s.changes_mut() {
                c.refresh();
            }
        } else if let Some(folder) = &mut s.folder {
            folder.refresh();
        }
    });
    let mut head = row().h(BAR).px(6.0).items_center();
    if folder.is_git() {
        let choice = |button: El, on| if on { button.fill(k.c.bg_base) } else { button };
        let files = button(k, "파일 목록", "파일").on_press(|s: &mut App| s.list_changes = false);
        let changed = button(k, "변경된 파일 목록", "변경")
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
                    Some(Item::File(f)) => format!("change:{}", f.path()).into(),
                    Some(Item::Other(_, path)) => format!("change:{path}").into(),
                    None => "".into(),
                },
                move |s: &App, i| changed_file(s, i, &Kit::neutral(dark)),
            )
            .virtual_rows_version(("changed", c.revision())),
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
            .virtual_rows_version(("files", folder.revision())),
    };
    let viewport = col()
        .key(if changes.is_some() {
            "side-changes"
        } else {
            "side"
        })
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(rows);
    let mut side = col()
        .w(SIDE)
        .h_full()
        .fill(k.c.page)
        .child(head.child(refresh));
    if let Some(message) = folder.message().filter(|_| changes.is_none()) {
        side = side.child(
            col()
                .padding(12.0)
                .child(text(message.to_owned()).color(k.c.text_muted)),
        );
    }
    side.child(k.scroll_bar(viewport))
}

fn file(s: &App, i: usize, k: &Kit) -> El {
    let Some((folder, r)) = s
        .folder
        .as_ref()
        .and_then(|f| f.rows().get(i).map(|r| (f, r)))
    else {
        return el();
    };
    let shown = s.tabs.get(s.active).map(|t| &t.path);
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
                let i = s.add(path);
                s.open_tab(i, tx);
            }
        })
        .child(col().w(16.0).child(text(mark).color(k.c.text_muted)))
        .child(text(r.name().to_owned()).nowrap().color(k.c.text_base));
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
    let (mark, path, compared) = match item {
        Item::File(f) => (status_name(f.status), f.path(), true),
        Item::Other(Other::Untracked, path) => ("추적 안 함", path, false),
        Item::Other(Other::Conflict, path) => ("충돌", path, false),
    };
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let target = path.to_owned();
    row()
        .w_full()
        .h(ROW)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .role("button")
        .label(format!("{mark} {path}"))
        .focusable(true)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if compared {
                s.show_changes(tx);
                if let Some(c) = s.changes_mut() {
                    c.go_to_file(i, tx);
                }
            } else if let Some(c) = s.changes() {
                let path = c.full_path(&target);
                let i = s.add(path);
                s.open_tab(i, tx);
            }
        })
        .child(
            col()
                .w(64.0)
                .child(text(mark).nowrap().color(k.c.text_muted)),
        )
        .child(text(name.to_owned()).nowrap().color(k.c.text_base))
        .child(text(folder.to_owned()).nowrap().color(k.c.text_muted))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use rune::{Env, Runtime};

    use super::*;
    use crate::render::tests::TempDir;

    fn open(path: &Path) -> (Runtime<App>, Receiver<()>) {
        let (tx, rx) = channel();
        let mut app = App::new(None);
        app.wake = Some(Arc::new(move || tx.send(()).unwrap_or_default()));
        app.add(Location::Local(path.to_owned()));
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut rt = Runtime::new(app, view, (900.0, 600.0), env);
        rt.frame(0.0);
        (rt, rx)
    }

    /// Handles `events` wake-ups as the window would.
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
        rt.pointer_move(100.0, BAR + 5.0);
        rt.pointer_down(100.0, BAR + 5.0);
        rt.pointer_move(700.0, BAR + 200.0);
        rt.frame(0.1);
        rt.update(|s, tx| {
            let text = s.text().unwrap();
            text.scroll_to(2000, tx);
        });
        rt.frame(0.1);
        rt.pointer_move(700.0, BAR + 201.0);
        rt.frame(0.1);
        rt.pointer_up(700.0, BAR + 201.0);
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
        let path = std::env::var("NATJANG_LARGE").expect("a file to open");
        let start = std::time::Instant::now();
        let (mut rt, rx) = open(Path::new(&path));
        run(&mut rt, &rx, 1);
        println!("text on screen: {:?}", start.elapsed());
        // A language without colours sends nothing more.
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
        rt.pointer_move(25.0, BAR + 36.0);
        rt.pointer_down(25.0, BAR + 36.0);
        rt.pointer_move(700.0, BAR + 200.0);
        rt.frame(0.1);
        for _ in 0..60 {
            rt.wheel(700.0, BAR + 200.0, -300.0);
            rt.frame(0.1);
        }
        rt.pointer_move(700.0, BAR + 201.0);
        rt.frame(0.1);
        rt.pointer_up(700.0, BAR + 201.0);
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
                    "긴 문단 ".repeat(i % 97)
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
        rt.update(|s, _| assert_eq!(s.tabs[s.active].path, Location::Local(next.clone())));
        rt.update(|s, tx| s.activate(0, tx));
        rt.frame(0.1);
        rt.frame(0.1);
        // The tabs have appeared above the document.
        let before = before[1] + BAR;
        let after = shown(&mut rt).expect("the link on screen again");
        assert!((after[1] - before).abs() < 2.0, "{before:?} {after:?}");
        // The source and back.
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

    /// Opens the changes of the work tree at `path` and waits for Git.
    fn open_changes(path: &Path) -> (Runtime<App>, Receiver<()>) {
        let (tx, rx) = channel();
        let mut app = App::new(None);
        let wake: Wake = Arc::new(move || tx.send(()).unwrap_or_default());
        app.wake = Some(wake.clone());
        app.folder = Some(Folder::open(Location::Local(path.to_owned()), wake));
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
    fn compare(rt: &mut Runtime<App>, rx: &Receiver<()>) {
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

    fn git(root: &Path, args: &[&str]) {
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

        rt.click_by_role("button", "수정 b.txt");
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
        // Another file changes: the place stays.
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

        // A file without a diff opens in a tab, and the list stays.
        rt.click_by_role("button", "추적 안 함 추가.txt");
        rt.frame(0.1);
        rt.update(|s, _| {
            assert_eq!(
                s.tabs[s.active].path,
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

    #[test]
    fn steps_to_each_change_among_long_lines() {
        let dir = TempDir::new("steps");
        git(&dir.0, &["init", "-q"]);
        // Each line fills about a third of the window.
        let long = "긴 문장 ".repeat(250);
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
        let path = std::env::var("NATJANG_REPO").expect("a work tree");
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
