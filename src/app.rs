//! The window: a folder's file list, tabs, and the viewer of the tab on screen.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune::{Cx, El, GrowthSpec, Key, KeyEvent, ScrollSpec, Tx, Waker, col, el, row, text};
use rune_kit::{Kit, math};

use crate::folder::Folder;
use crate::markdown::{Rendered, Target};
use crate::pdf::Pdf;
use crate::text::TextView;

pub type Wake = Arc<dyn Fn() + Send + Sync>;

pub const BAR: f32 = 40.0;
const SIDE: f32 = 260.0;
const ROW: f32 = 26.0;

enum Viewer {
    Pdf(Box<Pdf>),
    Text(Box<TextView>),
}

struct Tab {
    id: u64,
    path: PathBuf,
    viewer: Viewer,
}

pub struct App {
    /// The path from the command line, until the window exists.
    start: Option<PathBuf>,
    wake: Option<Wake>,
    folder: Option<Folder>,
    tabs: Vec<Tab>,
    /// The tab on screen.
    active: usize,
    next_id: u64,
    /// Tells when formulas have been drawn.
    math: math::Client,
}

impl App {
    pub fn new(start: Option<PathBuf>) -> Self {
        App {
            start,
            wake: None,
            folder: None,
            tabs: Vec::new(),
            active: 0,
            next_id: 0,
            math: math::Client::default(),
        }
    }

    pub fn pdf(&mut self) -> Option<&mut Pdf> {
        match &mut self.tabs.get_mut(self.active)?.viewer {
            Viewer::Pdf(p) => Some(p),
            Viewer::Text(_) => None,
        }
    }

    pub fn text(&mut self) -> Option<&mut TextView> {
        match &mut self.tabs.get_mut(self.active)?.viewer {
            Viewer::Text(t) => Some(t),
            Viewer::Pdf(_) => None,
        }
    }

    /// Finds a Markdown document in any tab.
    pub fn find_rendered(&mut self, key: &str) -> Option<&mut Rendered> {
        self.tabs.iter_mut().find_map(|t| match &mut t.viewer {
            Viewer::Text(t) => t.find_rendered(key),
            Viewer::Pdf(_) => None,
        })
    }

    pub fn shown_text(&self) -> Option<&TextView> {
        match &self.tabs.get(self.active)?.viewer {
            Viewer::Text(t) => Some(t),
            Viewer::Pdf(_) => None,
        }
    }

    /// Adds a tab for `path`, or finds the one that has it. Returns its index.
    fn add(&mut self, path: PathBuf) -> usize {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
            return i;
        }
        let Some(wake) = self.wake.clone() else {
            return self.active;
        };
        let id = self.next_id;
        self.next_id += 1;
        let key = format!("document{id}");
        let is_pdf = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        let viewer = if is_pdf {
            Viewer::Pdf(Box::new(Pdf::open(path.clone(), key, wake)))
        } else {
            Viewer::Text(Box::new(TextView::open(path.clone(), key, wake)))
        };
        self.tabs.push(Tab { id, path, viewer });
        self.tabs.len() - 1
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
            Target::File(path) if !path.is_dir() => {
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
            None => {}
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
            None => {}
        }
    }

    fn close(&mut self, index: usize, tx: &mut Tx) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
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
        Some(path) if path.is_dir() => s.folder = Some(Folder::open(path, wake)),
        Some(path) => {
            s.add(path);
        }
        None => {}
    }
}

/// While the window is hidden nothing is handled: files that change are read once it is visible.
pub fn poll(s: &mut App, _: f64, tx: &mut Tx) -> bool {
    if !tx.window_visible() {
        return false;
    }
    let listed = s.folder.as_mut().is_some_and(Folder::poll);
    let shown = match s.tabs.get_mut(s.active).map(|t| &mut t.viewer) {
        Some(Viewer::Pdf(p)) => p.poll(tx),
        Some(Viewer::Text(t)) => t.poll(tx),
        None => false,
    };
    let drawn = s.math.changed();
    listed || shown || drawn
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

fn name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy())
        .into_owned()
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = cx.system_dark();
    let k = Kit::neutral(dark);
    let document = match s.tabs.get(s.active).map(|t| &t.viewer) {
        Some(Viewer::Pdf(p)) => p.view(&k),
        Some(Viewer::Text(t)) => t.view(&k, dark),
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
        root = root.child(side(folder, &k, dark));
    }
    root.child(main)
}

fn tabs(s: &App, k: &Kit) -> El {
    let mut strip = row().key("tabs").w_full().h(BAR).scroll_x().fill(k.c.page);
    for (i, tab) in s.tabs.iter().enumerate() {
        let (id, title) = (tab.id, name(&tab.path));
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

fn side(folder: &Folder, k: &Kit, dark: bool) -> El {
    let refresh = button(k, "목록 새로 고침", "새로 고침").on_press(|s: &mut App| {
        if let Some(folder) = &mut s.folder {
            folder.refresh();
        }
    });
    let rows = col()
        .key("files")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            folder.rows().len(),
            ROW,
            |s: &App, i| {
                let row = s.folder.as_ref().and_then(|f| f.rows().get(i));
                row.map_or("".into(), |r| format!("file:{}", r.path).into())
            },
            move |s: &App, i| file(s, i, &Kit::neutral(dark)),
        )
        .virtual_rows_version(folder.revision());
    let viewport = col()
        .key("side")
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
        .child(row().h(BAR).px(6.0).items_center().child(refresh));
    if let Some(message) = folder.message() {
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
    let shown = s.tabs.get(s.active).map(|t| t.path.as_path());
    let selected = !r.dir && shown == Some(folder.full_path(&r.path).as_path());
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
                let first = s.tabs.is_empty();
                let i = s.add(path);
                if first {
                    s.show(tx);
                } else {
                    s.activate(i, tx);
                }
            }
        })
        .child(col().w(16.0).child(text(mark).color(k.c.text_muted)))
        .child(text(r.name().to_owned()).nowrap().color(k.c.text_base));
    if selected {
        line = line.fill(k.c.bg_base);
    }
    line
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use rune::{Env, Runtime};

    use super::*;
    use crate::render::tests::TempDir;

    fn open(path: &Path) -> (Runtime<App>, Receiver<()>) {
        let (tx, rx) = channel();
        let mut app = App::new(None);
        app.wake = Some(Arc::new(move || tx.send(()).unwrap_or_default()));
        app.add(path.to_owned());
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
        rt.update(|s, _| assert_eq!(s.tabs[s.active].path, next));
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
}
