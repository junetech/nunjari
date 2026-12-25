//! The halves of the window: two lists of tabs beside each other, each with a document on screen.

use rune::{El, PopupItem, PopupMenu, Tx, el};
use rune_kit::{Kit, SplitPane};

use super::{App, Kind, Tab, Viewer, document_key};
use crate::source::Location;

/// The least width of a half, in points.
const NARROWEST: f32 = 200.0;

const MOVE: &str = "move";
const COPY: &str = "copy";
const CLOSE: &str = "close";

/// The left or the right half of the window, or all of it.
#[derive(Default)]
pub(super) struct Half {
    pub(super) tabs: Vec<Tab>,
    /// The tab on screen.
    pub(super) active: usize,
}

impl Half {
    pub(super) fn shown(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub(super) fn shown_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    /// The tab that has the file at `path`.
    pub(super) fn find(&self, path: &Location) -> Option<usize> {
        let is = |t: &Tab| t.kind == Kind::File && t.path.same(path);
        self.tabs.iter().position(is)
    }

    /// Takes a tab out. If it was on screen, one beside it is next.
    pub(super) fn take(&mut self, index: usize) -> Tab {
        let tab = self.tabs.remove(index);
        if index < self.active || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        tab
    }

    /// Puts in a tab, unless its file is there already. Returns where the file is.
    fn put(&mut self, tab: Tab) -> usize {
        let same = self.find(&tab.path).filter(|_| tab.kind == Kind::File);
        same.unwrap_or_else(|| {
            self.tabs.push(tab);
            self.tabs.len() - 1
        })
    }
}

/// A tab that is being dragged.
pub(super) struct Dragged(pub(super) u64);

impl App {
    /// The half that the keys go to.
    pub(super) fn here(&self) -> &Half {
        &self.halves[self.half]
    }

    /// Every tab, those of the left half first.
    pub(super) fn tabs(&self) -> impl Iterator<Item = &Tab> {
        self.halves.iter().flat_map(|h| &h.tabs)
    }

    pub(super) fn tabs_mut(&mut self) -> impl Iterator<Item = &mut Tab> {
        self.halves.iter_mut().flat_map(|h| &mut h.tabs)
    }

    /// The half of a tab, and its place there.
    pub(super) fn find_tab(&self, is: impl Fn(&Tab) -> bool) -> Option<(usize, usize)> {
        let halves = self.halves.iter().enumerate();
        halves
            .filter_map(|(half, h)| Some((half, h.tabs.iter().position(&is)?)))
            .next()
    }

    /// Lets a half have the keys.
    pub(super) fn go_to_half(&mut self, half: usize) {
        if half < self.halves.len() && half != self.half {
            self.half = half;
            self.notice = None;
        }
    }

    /// Whether a tab can go to the half `to`, which would be new if there are none.
    pub(super) fn can_move(&self, id: u64, to: usize) -> bool {
        self.find_tab(|t| t.id == id).is_some_and(|(half, _)| {
            if self.halves.len() == 2 {
                half != to
            } else {
                self.halves[half].tabs.len() > 1
            }
        })
    }

    /// Moves a tab to the half `to`, and closes the other one if it is empty then.
    pub(super) fn move_tab(&mut self, id: u64, to: usize, tx: &mut Tx) {
        let found = self.find_tab(|t| t.id == id);
        let Some((from, index)) = found.filter(|_| self.can_move(id, to)) else {
            return;
        };
        let shown = index == self.halves[from].active;
        let tab = self.halves[from].take(index);
        let new = self.halves.len() == 1;
        if new {
            self.halves.insert(to, Half::default());
        } else {
            self.hide(to, tx);
        }
        self.halves[to].active = self.halves[to].put(tab);
        self.half = to;
        let empty = self.halves[1 - to].tabs.is_empty();
        if empty {
            self.halves.remove(1 - to);
            self.half = 0;
        }
        if new || empty {
            self.rearranged(tx);
            return;
        }
        if shown {
            self.show(1 - to, tx);
        }
        self.show_anew(to, tx);
        self.notice = None;
        self.over = None;
        self.save();
    }

    /// Opens the document of a tab in the other half as well, at the same place.
    pub(super) fn copy_tab(&mut self, id: u64, tx: &mut Tx) {
        let Some((from, index)) = self.find_tab(|t| t.id == id) else {
            return;
        };
        let tab = &self.halves[from].tabs[index];
        if tab.kind != Kind::File {
            // There is only one of these.
            return self.move_tab(id, 1 - from, tx);
        }
        let (path, place) = (tab.path.clone(), tab.place());
        let new = self.halves.len() == 1;
        if new {
            self.halves.push(Half::default());
        }
        self.half = 1 - from;
        let there = self.here().find(&path);
        let index = there.unwrap_or_else(|| self.push(Kind::File, path, place));
        if new {
            self.rearranged(tx);
        } else {
            self.activate(self.half, index, tx);
            self.save();
        }
    }

    /// Splits the window, with the document on screen in both halves, or puts the halves together.
    pub(super) fn split(&mut self, tx: &mut Tx) {
        if self.halves.len() == 2 {
            self.join(tx);
        } else if let Some(id) = self.here().shown().map(|t| t.id) {
            self.copy_tab(id, tx);
        }
    }

    /// Puts all tabs into one half. The document that had the keys stays on screen.
    fn join(&mut self, tx: &mut Tx) {
        let Some(id) = self.here().shown().map(|t| t.id) else {
            return;
        };
        self.hide(1 - self.half, tx);
        let Some(right) = self.halves.pop() else {
            return;
        };
        self.half = 0;
        let left = &mut self.halves[0];
        for tab in right.tabs {
            // Of a file in both halves, the tab that had the keys stays.
            let same = left.find(&tab.path).filter(|_| tab.id == id);
            match same {
                Some(i) if tab.kind == Kind::File => left.tabs[i] = tab,
                _ => {
                    left.put(tab);
                }
            }
        }
        left.active = left.tabs.iter().position(|t| t.id == id).unwrap_or(0);
        self.rearranged(tx);
    }

    /// Shows the documents after a half has come or gone.
    pub(super) fn rearranged(&mut self, tx: &mut Tx) {
        self.notice = None;
        self.over = None;
        for half in 0..self.halves.len() {
            self.show_anew(half, tx);
        }
        self.save();
    }

    /// Shows a document whose element has another parent now. Rune takes it for a new one, which
    /// starts at the top, but scrolls the old one as long as both have the same key.
    fn show_anew(&mut self, half: usize, tx: &mut Tx) {
        let key = document_key(self.next_id);
        self.next_id += 1;
        let shown = self.halves[half].shown_mut();
        match shown.and_then(|t| t.viewer.as_mut()) {
            Some(Viewer::Pdf(p)) => p.rename(key),
            Some(Viewer::Text(t)) => t.rename(key),
            Some(Viewer::Changes(_) | Viewer::Servers(_)) | None => {}
        }
        self.show(half, tx);
    }

    /// The menu of a tab, below it.
    pub(super) fn tab_menu(&mut self, id: u64, tx: &mut Tx) {
        let Some((half, index)) = self.find_tab(|t| t.id == id) else {
            return;
        };
        let to = 1 - half;
        let side = ["왼쪽", "오른쪽"][to];
        let tab = &self.halves[half].tabs[index];
        let there = self.halves.get(to).and_then(|h| h.find(&tab.path));
        let copy = tab.kind == Kind::File && there.is_none();
        let menu = PopupMenu::new()
            .item(PopupItem::new(MOVE, format!("{side}으로 옮기기")).enabled(self.can_move(id, to)))
            .item(PopupItem::new(COPY, format!("{side}에도 열기")).enabled(copy))
            .separator()
            .item(PopupItem::new(CLOSE, "닫기"));
        tx.popup_menu(
            menu,
            format!("tab{id}"),
            move |s: &mut App, chosen, tx| match chosen {
                Some(MOVE) => s.move_tab(id, to, tx),
                Some(COPY) => s.copy_tab(id, tx),
                Some(CLOSE) => s.close_tab(id, tx),
                _ => {}
            },
        );
    }

    /// The viewers on screen.
    pub(super) fn viewers(&mut self) -> impl Iterator<Item = &mut Viewer> {
        let shown = self.halves.iter_mut().filter_map(Half::shown_mut);
        shown.filter_map(|t| t.viewer.as_mut())
    }
}

/// Two halves with a line between them, which the user can move.
pub(super) fn beside(ratio: f32, left: El, right: El, k: &Kit) -> El {
    SplitPane::horizontal(ratio, left, right)
        .key("halves")
        .min_sizes(NARROWEST, NARROWEST)
        .label("왼쪽과 오른쪽의 너비")
        .divider_color(k.c.text_faint)
        .on_change(|s: &mut App, ratio| s.ratio = ratio)
        .on_double_press(|s: &mut App| s.ratio = 0.5)
        .build(k)
}

/// Lets a dragged tab be dropped on `area`: into the half `to`, or without one into the half of
/// `area` under the pointer. `over` is the half where it would go now.
pub(super) fn takes_tabs(area: El, to: Option<usize>, over: Option<usize>, k: &Kit) -> El {
    let half = move |x: f32, w: f32| to.unwrap_or(usize::from(x > w / 2.0));
    let shade = over.map(|over| {
        let (left, right) = match over {
            _ if to.is_some() => (0.0, 0.0),
            0 => (0.0, 0.5),
            _ => (0.5, 0.0),
        };
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .left_frac(left)
            .right_frac(right)
            .fill(k.selection())
    });
    area.on_payload_hover(move |s: &mut App, hover, tx| {
        let to = hover.point().map(|at| half(at.x, at.w));
        let id = hover.downcast_ref::<Dragged>().map(|d| d.0);
        let over = to.filter(|&to| id.is_some_and(|id| s.can_move(id, to)));
        if s.over == over {
            tx.live_only();
        }
        s.over = over;
    })
    .on_payload_drop_as(move |s: &mut App, tab: &Dragged, at, tx| {
        s.move_tab(tab.0, half(at.x, at.w), tx);
    })
    .children(shade)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::mpsc::Receiver;

    use rune::{Key, KeyEvent, Runtime};

    use super::super::tests::{
        begin, copied, copy_samples, ctrl_click, ctrl_wheel, line_at, press, type_text, until,
    };
    use super::super::{search_key, title};
    use super::*;
    use crate::render::tests::TempDir;
    use crate::session::Place;

    /// The names of the tabs in each half. That on screen is in brackets, and the half that has the
    /// keys starts with a star.
    fn tabs(s: &App) -> Vec<String> {
        let half = |(n, half): (usize, &Half)| {
            let star = if n == s.half { "*" } else { "" };
            let name = |(i, tab): (usize, &Tab)| match i == half.active {
                true => format!("[{}]", title(tab)),
                false => title(tab),
            };
            let names: Vec<String> = half.tabs.iter().enumerate().map(name).collect();
            format!("{star}{}", names.join(" "))
        };
        s.halves.iter().enumerate().map(half).collect()
    }

    fn loaded(s: &App) -> bool {
        let shown = s.halves.iter().filter_map(Half::shown);
        shown.into_iter().all(|t| match &t.viewer {
            Some(Viewer::Pdf(p)) => p.pages() > 0,
            Some(Viewer::Text(t)) => !t.top_line().is_empty(),
            _ => false,
        })
    }

    fn command(rt: &mut Runtime<App>, key: char) {
        press(rt, KeyEvent::from(Key::Command(key)));
    }

    /// The first line on screen in a half.
    fn top(s: &App, half: usize) -> usize {
        match s.halves[half].shown().unwrap().place() {
            Place::Line(line) => line,
            place => panic!("{place:?}"),
        }
    }

    fn page(s: &App, half: usize) -> (usize, Option<f32>) {
        match s.halves[half].shown().unwrap().place() {
            Place::Page { page, zoom, .. } => (page, zoom),
            place => panic!("{place:?}"),
        }
    }

    /// Whether the text of a page of the PDF in a half has been read.
    fn has_words(s: &App, half: usize) -> bool {
        match &s.halves[half].shown().unwrap().viewer {
            Some(Viewer::Pdf(p)) => p.read_pages() > 0,
            _ => false,
        }
    }

    /// Writes files with these names and what is in them. Returns their paths.
    fn files(dir: &TempDir, files: &[(&str, String)]) -> Vec<PathBuf> {
        let write = |(name, body): &(&str, String)| {
            let path = dir.0.join(name);
            std::fs::write(&path, body).unwrap();
            path
        };
        files.iter().map(write).collect()
    }

    fn start(dir: &TempDir, paths: &[PathBuf]) -> (Runtime<App>, Receiver<()>) {
        let paths = paths.iter().cloned().map(Location::Local).collect();
        let (mut rt, rx) = begin(&dir.0.join("session.json"), paths);
        until(&mut rt, &rx, loaded);
        (rt, rx)
    }

    fn lines(name: &str) -> String {
        (0..2000).map(|i| format!("{name} {i}\n")).collect()
    }

    fn frames(rt: &mut Runtime<App>) {
        for _ in 0..4 {
            rt.frame(0.1);
        }
    }

    #[test]
    fn a_document_is_on_screen_in_both_halves() {
        let dir = TempDir::new("split");
        let paths = files(&dir, &[("a.txt", lines("a")), ("b.txt", lines("b"))]);
        let (mut rt, rx) = start(&dir, &paths);
        assert_eq!(tabs(&rt.state), ["*a.txt [b.txt]"]);
        rt.wheel(400.0, 300.0, -3000.0);
        frames(&mut rt);
        let was = top(&rt.state, 0);
        assert!(was > 50, "{was}");
        command(&mut rt, '\\');
        until(&mut rt, &rx, loaded);
        assert_eq!(tabs(&rt.state), ["a.txt [b.txt]", "*[b.txt]"]);
        assert_eq!([top(&rt.state, 0), top(&rt.state, 1)], [was; 2]);

        // Both have lines with the same names. Scrolling one leaves the other where it is.
        rt.wheel(200.0, 300.0, -3000.0);
        frames(&mut rt);
        let left = top(&rt.state, 0);
        assert!(left > was + 50, "{left}");
        assert_eq!(top(&rt.state, 1), was);
        assert_eq!(rt.state.half, 1, "the wheel does not move the keys");
        rt.update(|s, tx| {
            let id = s.here().shown().unwrap().id;
            s.text_in(id).unwrap().scroll_to(1500, tx);
        });
        frames(&mut rt);
        assert_eq!([top(&rt.state, 0), top(&rt.state, 1)], [left, 1500]);

        // The search of a half finds in its own text.
        command(&mut rt, 'f');
        type_text(&mut rt, "b 1700");
        press(&mut rt, Key::Enter);
        frames(&mut rt);
        assert_eq!(top(&rt.state, 0), left);
        assert!((1650..1700).contains(&top(&rt.state, 1)));

        // A press moves the keys, also away from the field.
        rt.pointer_move(200.0, 300.0);
        rt.pointer_down(200.0, 300.0);
        rt.pointer_up(200.0, 300.0);
        frames(&mut rt);
        assert_eq!(rt.state.half, 0);
        command(&mut rt, 'f');
        type_text(&mut rt, "b 30");
        press(&mut rt, Key::Enter);
        frames(&mut rt);
        assert!(top(&rt.state, 0) < 301, "{}", top(&rt.state, 0));
        assert!((1650..1700).contains(&top(&rt.state, 1)));

        // A file that changes is read again in both.
        std::fs::write(&paths[1], format!("new\n{}", lines("b"))).unwrap();
        let (left, right) = (top(&rt.state, 0) + 1, top(&rt.state, 1) + 1);
        let read = |s: &App| {
            let mut shown = s.halves.iter().filter_map(Half::shown);
            shown.all(|t| s.shown_text(t.id).unwrap().lines() == 2002)
        };
        until(&mut rt, &rx, read);
        assert_eq!([top(&rt.state, 0), top(&rt.state, 1)], [left, right]);

        // Closing the last tab of a half closes the half.
        command(&mut rt, '2');
        command(&mut rt, 'w');
        assert_eq!(tabs(&rt.state), ["*a.txt [b.txt]"]);
        frames(&mut rt);
        assert_eq!(top(&rt.state, 0), left);
    }

    #[test]
    fn tabs_move_between_the_halves() {
        let dir = TempDir::new("move");
        let names = ["a.txt", "b.txt", "c.txt"];
        let paths = files(&dir, &names.map(|n| (n, lines(n))));
        let (mut rt, rx) = start(&dir, &paths);
        let scrolled = |rt: &mut Runtime<App>, line| {
            rt.update(|s, tx| {
                let id = s.here().shown().unwrap().id;
                s.text_in(id).unwrap().scroll_to(line, tx);
            });
            frames(rt);
        };
        scrolled(&mut rt, 700);
        let id = |rt: &Runtime<App>, name: &str| {
            let tab = rt.state.tabs().find(|t| title(t) == name);
            tab.expect("the tab").id
        };
        let go = |rt: &mut Runtime<App>, name: &str, to| {
            let id = id(rt, name);
            rt.update(|s, tx| s.move_tab(id, to, tx));
            until(rt, &rx, loaded);
            tabs(&rt.state)
        };
        assert_eq!(go(&mut rt, "c.txt", 1), ["a.txt [b.txt]", "*[c.txt]"]);
        assert_eq!(top(&rt.state, 1), 700, "it stays where it was");
        assert_eq!(go(&mut rt, "a.txt", 1), ["[b.txt]", "*c.txt [a.txt]"]);
        // Where it is already.
        assert_eq!(go(&mut rt, "c.txt", 1), ["[b.txt]", "*c.txt [a.txt]"]);
        scrolled(&mut rt, 900);
        // The last tab of the left half: the right half is all there is then.
        assert_eq!(go(&mut rt, "b.txt", 1), ["*c.txt a.txt [b.txt]"]);
        // To the left, which puts the others on the right.
        assert_eq!(go(&mut rt, "a.txt", 0), ["*[a.txt]", "c.txt [b.txt]"]);
        assert_eq!(top(&rt.state, 0), 900);
        // Of a file in both halves one tab is left.
        let b = id(&rt, "b.txt");
        rt.update(|s, tx| s.copy_tab(b, tx));
        until(&mut rt, &rx, loaded);
        assert_eq!(tabs(&rt.state), ["*a.txt [b.txt]", "c.txt [b.txt]"]);
        scrolled(&mut rt, 500);
        command(&mut rt, '\\');
        frames(&mut rt);
        assert_eq!(tabs(&rt.state), ["*a.txt [b.txt] c.txt"]);
        assert_eq!(top(&rt.state, 0), 500);
        // The only tab can't leave the other half empty.
        command(&mut rt, 'w');
        command(&mut rt, 'w');
        assert_eq!(tabs(&rt.state), ["*[a.txt]"]);
        assert_eq!(go(&mut rt, "a.txt", 1), ["*[a.txt]"]);
    }

    /// Drags what is at `from` to `to`, in steps.
    fn drag(rt: &mut Runtime<App>, from: (f32, f32), to: (f32, f32)) {
        rt.pointer_move(from.0, from.1);
        rt.frame(0.1);
        rt.pointer_down(from.0, from.1);
        for i in 1..=10 {
            let at = |a: f32, b: f32| a + (b - a) * i as f32 / 10.0;
            rt.pointer_move(at(from.0, to.0), at(from.1, to.1));
            rt.frame(0.02);
        }
    }

    #[test]
    fn a_tab_is_dragged_to_a_half() {
        let dir = TempDir::new("drag");
        let paths = files(&dir, &[("a.txt", lines("a")), ("b.txt", lines("b"))]);
        let (mut rt, rx) = start(&dir, &paths);
        let tab = |rt: &Runtime<App>, name: &str| {
            let r = rt.find_by_role("tab", name).expect("the tab").rect;
            (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
        };
        let from = tab(&rt, "a.txt");
        drag(&mut rt, from, (700.0, 300.0));
        assert_eq!(rt.state.over, Some(1), "it shows where the tab would go");
        // Over its own bar it goes nowhere.
        rt.pointer_move(500.0, 20.0);
        rt.frame(0.1);
        assert_eq!(rt.state.over, None);
        rt.pointer_up(500.0, 20.0);
        frames(&mut rt);
        assert_eq!(tabs(&rt.state), ["*a.txt [b.txt]"]);

        drag(&mut rt, from, (700.0, 300.0));
        rt.pointer_up(700.0, 300.0);
        until(&mut rt, &rx, loaded);
        assert_eq!(tabs(&rt.state), ["[b.txt]", "*[a.txt]"]);
        assert_eq!(rt.state.over, None);
        // Onto the tabs of the other half.
        let (from, to) = (tab(&rt, "a.txt"), tab(&rt, "b.txt"));
        drag(&mut rt, from, to);
        assert_eq!(rt.state.over, Some(0));
        rt.pointer_up(to.0, to.1);
        until(&mut rt, &rx, loaded);
        assert_eq!(tabs(&rt.state), ["*b.txt [a.txt]"]);
        // A press without a drag shows the tab.
        rt.click_by_role("tab", "b.txt");
        until(&mut rt, &rx, loaded);
        assert_eq!(tabs(&rt.state), ["*[b.txt] a.txt"]);
    }

    #[test]
    fn a_tab_has_a_menu_and_files_are_dropped_on_a_half() {
        let dir = TempDir::new("menu");
        let names = ["a.txt", "b.txt", "c.txt", "d.txt"];
        let paths = files(&dir, &names.map(|n| (n, lines(n))));
        let (mut rt, rx) = start(&dir, &paths[..2]);
        let choose = |rt: &mut Runtime<App>, name: &str, what: &str| {
            let r = rt.find_by_role("tab", name).expect("the tab").rect;
            rt.secondary_down(r[0] + 5.0, r[1] + 5.0);
            rt.secondary_up(r[0] + 5.0, r[1] + 5.0);
            rt.frame(0.1);
            rt.resolve_popup(Some(what)).unwrap();
            until(rt, &rx, loaded);
        };
        choose(&mut rt, "a.txt", COPY);
        assert_eq!(tabs(&rt.state), ["a.txt [b.txt]", "*[a.txt]"]);
        choose(&mut rt, "b.txt", MOVE);
        assert_eq!(tabs(&rt.state), ["[a.txt]", "*a.txt [b.txt]"]);

        // The files go where they are dropped, once each.
        for (path, x) in [(&paths[2], 200.0), (&paths[3], 700.0)] {
            rt.drop_files(vec![path.clone()], Some((x, 300.0)));
            until(&mut rt, &rx, loaded);
        }
        assert_eq!(tabs(&rt.state), ["a.txt [c.txt]", "*a.txt b.txt [d.txt]"]);
        // A press of either button gives the half the keys.
        choose(&mut rt, "c.txt", CLOSE);
        assert_eq!(tabs(&rt.state), ["*[a.txt]", "a.txt b.txt [d.txt]"]);
    }

    #[test]
    fn sizes_belong_to_a_pdf_and_to_all_text() {
        let dir = TempDir::new("sizes");
        let markdown = |name: &str| (0..300).map(|i| format!("{name} {i}\n\n")).collect();
        let mut paths = files(&dir, &[("a.md", markdown("a")), ("b.md", markdown("b"))]);
        let pdf = dir.0.join("c.pdf");
        std::fs::write(&pdf, crate::render::tests::pdf(9)).unwrap();
        paths.insert(0, pdf.clone());
        let (mut rt, rx) = start(&dir, &paths);
        let b = rt.state.here().shown().unwrap().id;
        rt.update(|s, tx| s.move_tab(b, 1, tx));
        until(&mut rt, &rx, loaded);
        assert_eq!(tabs(&rt.state), ["c.pdf [a.md]", "*[b.md]"]);
        for x in [200.0, 700.0] {
            for _ in 0..30 {
                rt.wheel(x, 300.0, -100.0);
                rt.frame(0.1);
            }
        }
        let shown = |rt: &Runtime<App>, name: &str| {
            let is = |e: &rune::ElementInfo| {
                let text = e.text.as_deref().unwrap_or_default();
                text.starts_with(name) && (80.0..600.0).contains(&e.rect[1])
            };
            let first = rt.elements().into_iter().filter(is);
            let first = first.min_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
            first.expect("a paragraph").text.unwrap().to_string()
        };
        let was = [shown(&rt, "a "), shown(&rt, "b ")];
        assert_ne!(was, ["a 0", "b 0"]);
        command(&mut rt, '+');
        frames(&mut rt);
        assert_eq!([shown(&rt, "a "), shown(&rt, "b ")], was, "both stay");

        rt.update(|s, tx| s.activate(0, 0, tx));
        until(&mut rt, &rx, loaded);
        rt.update(|s, _| s.go_to_half(1));
        let size = rt.state.settings.document.now;
        // The wheel changes what is under the pointer.
        ctrl_wheel(&mut rt, 200.0, 300.0, 1.0);
        assert!(page(&rt.state, 0).1.is_some());
        assert_eq!((rt.state.half, rt.state.settings.document.now), (1, size));
        // The same PDF in both halves has a zoom in each.
        command(&mut rt, '1');
        command(&mut rt, '0');
        let pdf = rt.state.here().shown().unwrap().id;
        rt.update(|s, tx| s.copy_tab(pdf, tx));
        until(&mut rt, &rx, loaded);
        command(&mut rt, '+');
        assert_eq!(page(&rt.state, 0).1, None);
        assert!(page(&rt.state, 1).1.is_some());
        rt.wheel(700.0, 300.0, -3000.0);
        rt.frame(1.0);
        assert!(page(&rt.state, 1).0 > page(&rt.state, 0).0);
    }

    #[test]
    fn the_search_field_makes_room_for_the_buttons() {
        let dir = TempDir::new("narrow");
        let names = ["paper.tex", "paper.pdf"];
        copy_samples(&dir, &names);
        let (mut rt, rx) = start(&dir, &names.map(|n| dir.0.join(n)));
        rt.update(|s, tx| {
            let id = s.here().shown().unwrap().id;
            s.move_tab(id, 1, tx);
        });
        until(&mut rt, &rx, loaded);
        for (width, field) in [(1600.0, 160.0), (1000.0, 64.0)] {
            rt.set_viewport((width, 700.0), 1.0);
            frames(&mut rt);
            for half in 0..2 {
                let id = rt.state.halves[half].shown().unwrap().id;
                let start = width / 2.0 * half as f32;
                let place = |key: &str| {
                    let is = |e: &rune::ElementInfo| {
                        let here = (start..start + width / 2.0).contains(&e.rect[0]);
                        here && e.key.as_deref() == Some(key)
                    };
                    let [x, _, w, _] = rt.elements().into_iter().find(is).expect(key).rect;
                    (x, x + w)
                };
                let (next, minus) = (place("다음 결과"), place("축소"));
                assert!(next.1 <= minus.0, "{width} {half}: {next:?} {minus:?}");
                // The field has a margin of 8 on both sides.
                let typed = place(&search_key(id));
                let wide = typed.1 - typed.0 + 16.0;
                assert!((field..=160.0).contains(&wide), "{width} {half}: {wide}");
            }
        }
    }

    #[test]
    fn a_jump_leaves_the_document_on_screen() {
        let dir = TempDir::new("jump-split");
        copy_samples(&dir, &["paper.pdf", "paper.tex", "paper.synctex.gz"]);
        std::fs::write(dir.0.join("a.txt"), "a").unwrap();
        let paths = ["a.txt", "paper.pdf"].map(|n| dir.0.join(n));
        let (mut rt, rx) = start(&dir, &paths);
        let a = rt.state.tabs().next().unwrap().id;
        rt.update(|s, tx| s.move_tab(a, 1, tx));
        until(&mut rt, &rx, loaded);
        assert_eq!(tabs(&rt.state), ["[paper.pdf]", "*[a.txt]"]);

        // The source opens beside the PDF, whichever half has the keys.
        let pdf = rt.state.halves[0].shown().unwrap().id;
        let r = rt.find_by_role("img", "페이지 1").expect("the page").rect;
        rt.pointer_move(r[0] + r[2] * 0.5, r[1] + r[3] * 0.4);
        rt.frame(0.1);
        until(&mut rt, &rx, |s| has_words(s, 0));
        ctrl_click(&mut rt, (r[0] + r[2] * 0.5, r[1] + r[3] * 0.4));
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(tabs(&rt.state), ["[paper.pdf]", "*a.txt [paper.tex]"]);
        let source = rt.state.here().shown().unwrap().id;
        let marked = rt.state.shown_text(source).unwrap().marked();
        assert!(marked.is_some(), "{marked:?}");

        // And back.
        let line = "Sed tempor duis";
        let at = line_at(&rt, line).expect("the line is on screen");
        ctrl_click(&mut rt, (at[0] + 5.0, at[1] + 5.0));
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(tabs(&rt.state), ["*[paper.pdf]", "a.txt [paper.tex]"]);
        assert!(rt.state.pdf_in(pdf).unwrap().is_marked(0));
    }

    #[test]
    fn a_new_start_opens_both_halves() {
        let dir = TempDir::new("halves");
        let names = ["a.txt", "b.txt", "c.txt"];
        let paths = files(&dir, &names.map(|n| (n, lines(n))));
        let (mut rt, rx) = start(&dir, &paths);
        command(&mut rt, '\\');
        until(&mut rt, &rx, loaded);
        rt.update(|s, tx| {
            let id = s.here().shown().unwrap().id;
            s.text_in(id).unwrap().scroll_to(1500, tx);
            s.ratio = 0.3;
        });
        frames(&mut rt);
        rt.update(|s, tx| s.activate(0, 1, tx));
        until(&mut rt, &rx, loaded);
        rt.update(super::super::on_quit);
        let was = tabs(&rt.state);
        assert_eq!(was, ["*a.txt [b.txt] c.txt", "[c.txt]"]);
        drop(rt);

        let (mut rt, rx) = begin(&dir.0.join("session.json"), Vec::new());
        until(&mut rt, &rx, loaded);
        assert_eq!(tabs(&rt.state), was);
        assert_eq!((top(&rt.state, 1), rt.state.ratio), (1500, 0.3));
        let read = |t: &Tab| t.viewer.is_some();
        let read: Vec<bool> = rt.state.tabs().map(read).collect();
        assert_eq!(read, [false, true, false, true], "only those on screen");
    }

    /// Text selected in one half is copied while a PDF is in the other, and the other way round.
    #[test]
    fn a_copy_comes_from_the_half_with_the_keys() {
        let dir = TempDir::new("copy-half");
        let mut paths = files(&dir, &[("a.txt", lines("a"))]);
        copy_samples(&dir, &["paper.pdf"]);
        paths.push(dir.0.join("paper.pdf"));
        let (mut rt, rx) = start(&dir, &paths);
        let pdf = rt.state.here().shown().unwrap().id;
        rt.update(|s, tx| s.move_tab(pdf, 1, tx));
        until(&mut rt, &rx, loaded);
        let r = rt.find_by_role("img", "페이지 1").expect("the page").rect;
        let at = |x: f32, y: f32| (r[0] + r[2] * x, r[1] + r[3] * y);
        let (from, to) = (at(0.3, 0.33), at(0.7, 0.45));
        rt.pointer_move(from.0, from.1);
        rt.frame(0.1);
        until(&mut rt, &rx, |s| has_words(s, 1));
        drag(&mut rt, from, to);
        rt.pointer_up(to.0, to.1);
        command(&mut rt, 'c');
        let first = copied(&mut rt).expect("text of the PDF");
        assert!(first.len() > 20, "{first}");

        drag(&mut rt, (100.0, 100.0), (150.0, 200.0));
        rt.pointer_up(150.0, 200.0);
        frames(&mut rt);
        assert_eq!(rt.state.half, 0);
        let selected = rt.selection().expect("a selection").text().to_owned();
        assert!(selected.contains("a 3\na 4"), "{selected}");
        // The PDF leaves the key to Rune, which copies the selected text.
        command(&mut rt, 'c');
        assert_eq!(copied(&mut rt), None);
    }
}
