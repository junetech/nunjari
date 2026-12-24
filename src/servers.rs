//! Chooses a file or a folder on a server: first the server, then a folder at a time. Each folder
//! is read over a new connection, and only when the user goes there.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::{El, GrowthSpec, ScrollSpec, TextEdit, Tx, col, el, row, text, text_input};
use rune_kit::Kit;

use crate::app::{App, BAR, ROW, Wake, button};
use crate::folder::Entry;
use crate::source::Location;
use crate::ssh;

const HOST: &str = "server name";
const PATH: &str = "server path";

/// Finds what `$1` names, from the home folder: `file` and its path, or `folder`, its path and
/// what is in it, with the type before each name.
const FIND: &str = r#"at=${1:-.}
if [ -f "$at" ]; then
    cd -- "$(dirname -- "$at")" && printf 'file\0%s\0' "${PWD%/}/${at##*/}"
    exit
fi
cd -- "$at" || exit 1
printf 'folder\0%s\0' "$PWD"
find . -mindepth 1 -maxdepth 1 -printf '%Y%f\0'"#;

#[derive(Debug, PartialEq)]
pub enum Found {
    File(String),
    Folder(String, Vec<Entry>),
}

/// The folder on screen.
struct Shown {
    path: String,
    entries: Vec<Entry>,
}

pub struct Servers {
    hosts: Vec<String>,
    host: Option<String>,
    shown: Option<Shown>,
    /// The folders read so far on this server.
    read: HashMap<String, Vec<Entry>>,
    name: TextEdit,
    path: TextEdit,
    message: Option<String>,
    /// The number of the last request. Answers to earlier ones are dropped.
    request: u64,
    /// Counts the changes of the list.
    revision: u64,
    wake: Wake,
    tx: Sender<(u64, Result<Found, String>)>,
    rx: Receiver<(u64, Result<Found, String>)>,
}

impl Servers {
    /// Starts with the servers, or with the folder that was on screen last.
    pub fn open(last: Option<(String, String)>, wake: Wake) -> Self {
        let (tx, rx) = channel();
        let mut servers = Servers {
            hosts: hosts(&config()),
            host: None,
            shown: None,
            read: HashMap::new(),
            name: TextEdit::default(),
            path: TextEdit::default(),
            message: None,
            request: 0,
            revision: 0,
            wake,
            tx,
            rx,
        };
        if let Some((host, path)) = last {
            servers.host = Some(host);
            servers.go(path);
        }
        servers
    }

    /// The server and the folder on screen.
    pub fn place(&self) -> Option<(String, String)> {
        Some((self.host.clone()?, self.shown.as_ref()?.path.clone()))
    }

    fn choose(&mut self, host: &str) {
        let host = host.trim();
        if Location::remote(host, "/").is_none() {
            self.message = Some("서버 이름으로 사용할 수 없는 글자가 있습니다.".to_owned());
            return;
        }
        self.leave();
        self.host = Some(host.to_owned());
        self.go(String::new());
    }

    /// Goes back to the list of servers.
    fn leave(&mut self) {
        self.request += 1;
        self.host = None;
        self.shown = None;
        self.read.clear();
        self.message = None;
        self.path = TextEdit::default();
    }

    /// Reads what `path` names. An empty path is the home folder.
    fn go(&mut self, path: String) {
        let Some(host) = self.host.clone() else {
            return;
        };
        self.request += 1;
        self.path = TextEdit::new(path.as_str());
        if let Some(entries) = self.read.get(&path) {
            let entries = entries.clone();
            self.show(path, entries);
            return;
        }
        self.message = Some("읽는 중입니다.".to_owned());
        let (request, tx, wake) = (self.request, self.tx.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new()
            .name("servers".into())
            .spawn(move || {
                if tx.send((request, find(&host, &path))).is_ok() {
                    wake();
                }
            });
        if let Err(e) = spawned {
            self.message = Some(format!("목록을 읽을 수 없습니다: {e}"));
        }
    }

    /// Goes to the path that the user typed, which may start from the folder on screen.
    fn go_to_typed(&mut self) {
        let typed = self.path.text.trim();
        let shown = self.shown.as_ref().map(|s| s.path.as_str());
        let path = match (typed, shown) {
            ("~", _) => String::new(),
            (t, _) if t.starts_with("~/") => format!("./{}", &t[2..]),
            (t, Some(folder)) if !t.is_empty() && !t.starts_with('/') => join(folder, t),
            (t, _) => t.to_owned(),
        };
        self.go(path);
    }

    fn refresh(&mut self) {
        if let Some(shown) = &self.shown {
            let path = shown.path.clone();
            self.read.remove(&path);
            self.go(path);
        } else {
            self.go_to_typed();
        }
    }

    fn show(&mut self, path: String, entries: Vec<Entry>) {
        self.message = entries.is_empty().then(|| "빈 폴더입니다.".to_owned());
        self.path = TextEdit::new(path.as_str());
        self.shown = Some(Shown { path, entries });
        self.revision += 1;
    }

    /// Takes the answers that have arrived. Returns whether something changed, and the file that
    /// the typed path names.
    pub fn poll(&mut self) -> (bool, Option<Location>) {
        let (mut changed, mut file) = (false, None);
        while let Ok((request, found)) = self.rx.try_recv() {
            if request != self.request {
                continue;
            }
            changed = true;
            match found {
                Ok(Found::Folder(path, entries)) => {
                    self.read.insert(path.clone(), entries.clone());
                    self.show(path, entries);
                }
                Ok(Found::File(path)) => {
                    self.message = None;
                    file = self.at(&path);
                }
                Err(e) => self.message = Some(e),
            }
        }
        (changed, file)
    }

    fn at(&self, path: &str) -> Option<Location> {
        Location::remote(self.host.as_deref()?, path)
    }

    /// The folder above comes first, except at the top.
    fn rows(&self) -> usize {
        self.shown
            .as_ref()
            .map_or(0, |s| s.entries.len() + usize::from(s.path != "/"))
    }

    fn entry(&self, i: usize) -> Option<(String, &str, bool)> {
        let shown = self.shown.as_ref()?;
        let up = usize::from(shown.path != "/");
        if i < up {
            let parent = shown.path.rsplit_once('/').map_or("", |(p, _)| p);
            let parent = if parent.is_empty() { "/" } else { parent };
            return Some((parent.to_owned(), "..", true));
        }
        let entry = shown.entries.get(i - up)?;
        Some((join(&shown.path, &entry.path), &entry.path, entry.dir))
    }

    pub fn view(&self, k: &Kit, dark: bool) -> El {
        let root = col().w_full().h_full().fill(k.c.bg_base);
        let note = |root: El| match &self.message {
            Some(m) => root.child(
                col()
                    .w_full()
                    .padding(12.0)
                    .child(text(m.clone()).color(k.c.text_muted)),
            ),
            None => root,
        };
        let Some(host) = &self.host else {
            return note(root).child(self.choice(k));
        };
        let act = |label, help, act: fn(&mut Servers)| {
            button(k, help, label).on_press(move |s: &mut App| {
                if let Some(servers) = s.servers() {
                    act(servers);
                }
            })
        };
        let path = field(
            k,
            PATH,
            "경로",
            &self.path,
            |s| &mut s.path,
            |s| {
                s.go_to_typed();
            },
        );
        let mut bar = row()
            .w_full()
            .h(BAR)
            .px(12.0)
            .gap(12.0)
            .items_center()
            .fill(k.c.page)
            .child(act("← 서버 목록", "서버 목록", Servers::leave))
            .child(text(host.clone()).nowrap().color(k.c.text_base))
            .child(path.grow(1.0).min_w(0.0))
            .child(act("새로 고침", "폴더 새로 고침", Servers::refresh));
        if self.shown.is_some() {
            bar = bar.child(button(k, "이 폴더 열기", "이 폴더 열기").on_press(
                |s: &mut App, tx: &mut Tx| {
                    let at = s.servers().and_then(|v| v.at(&v.shown.as_ref()?.path));
                    if let Some(at) = at {
                        s.open_from_server(at, true, tx);
                    }
                },
            ));
        }
        let rows = col()
            .key("server files")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                self.rows(),
                ROW,
                |s: &App, i| {
                    let entry = s.shown_servers().and_then(|v| v.entry(i));
                    entry.map_or("".into(), |e| format!("server:{}", e.0).into())
                },
                move |s: &App, i| match s.shown_servers().and_then(|v| v.entry(i)) {
                    Some((path, name, dir)) => line(path, name, dir, &Kit::neutral(dark)),
                    None => el(),
                },
            )
            .virtual_rows_version(("server files", self.revision));
        let viewport = col()
            // Each folder starts at its top.
            .key(format!("server folder{}", self.revision))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(rows);
        note(root.child(bar)).child(k.scroll_bar(viewport))
    }

    /// The servers to choose from.
    fn choice(&self, k: &Kit) -> El {
        let note = if self.hosts.is_empty() {
            "~/.ssh/config에 등록된 서버가 없습니다. 서버 이름을 입력하세요."
        } else {
            "서버를 고르거나 이름을 입력하세요. SSH 키로 접속할 수 있어야 합니다."
        };
        let name = field(
            k,
            HOST,
            "서버 이름",
            &self.name,
            |s| &mut s.name,
            |s| {
                let name = s.name.text.clone();
                s.choose(&name);
            },
        );
        let mut list = col()
            .w_full()
            .padding(12.0)
            .gap(4.0)
            .child(text(note).color(k.c.text_muted))
            .child(name.w(300.0));
        for host in &self.hosts {
            let chosen = host.clone();
            let choose = move |s: &mut App| {
                if let Some(servers) = s.servers() {
                    servers.choose(&chosen);
                }
            };
            list = list.child(
                row()
                    .key(format!("host:{host}"))
                    .w_full()
                    .h(ROW)
                    .items_center()
                    .role("button")
                    .label(host.clone())
                    .focusable(true)
                    .on_press(choose)
                    .child(text(host.clone()).nowrap().color(k.c.text_base)),
            );
        }
        let viewport = col()
            .key("hosts")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list);
        k.scroll_bar(viewport)
    }
}

fn field(
    k: &Kit,
    key: &'static str,
    help: &'static str,
    value: &TextEdit,
    edit: fn(&mut Servers) -> &mut TextEdit,
    submit: fn(&mut Servers),
) -> El {
    row().px(8.0).py(4.0).radius(4.0).fill(k.c.bg_deep).child(
        text_input(value, k.ty.ui)
            .key(key)
            .label(help)
            .single_line()
            .caret_blink(false)
            .on_edit_opt(move |s: &mut App| s.servers().map(edit))
            .on_submit(move |s: &mut App, _: &mut Tx| {
                if let Some(servers) = s.servers() {
                    submit(servers);
                }
            })
            .w_full()
            .color(k.c.text_base)
            .placeholder(help, k.c.text_muted),
    )
}

fn line(path: String, name: &str, dir: bool, k: &Kit) -> El {
    row()
        .w_full()
        .h(ROW)
        .px(12.0)
        .items_center()
        .role("button")
        .label(name.to_owned())
        .focusable(true)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            let Some(servers) = s.servers() else { return };
            if dir {
                servers.go(path.clone());
            } else if let Some(at) = servers.at(&path) {
                s.open_from_server(at, false, tx);
            }
        })
        .child(
            col()
                .w(16.0)
                .child(text(if dir { "▸" } else { "" }).color(k.c.text_muted)),
        )
        .child(text(name.to_owned()).nowrap().color(k.c.text_base))
}

fn join(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

pub fn find(host: &str, path: &str) -> Result<Found, String> {
    let done = ssh::run(host, FIND, &[path])?;
    let output = String::from_utf8_lossy(&done.output);
    let mut names = output.split_terminator('\0');
    match (names.next(), names.next()) {
        (Some("file"), Some(path)) => Ok(Found::File(path.to_owned())),
        (Some("folder"), Some(path)) => {
            let entry = |name: &str| {
                let (kind, name) = name.split_at_checked(1)?;
                // Reading anything else, such as a pipe, might never end.
                matches!(kind, "d" | "f").then(|| Entry {
                    path: name.to_owned(),
                    dir: kind == "d",
                })
            };
            let mut entries: Vec<Entry> = names.filter_map(entry).collect();
            // Names that start with a dot come last: a home folder has many of them.
            entries
                .sort_by_cached_key(|e| (e.path.starts_with('.'), !e.dir, e.path.to_lowercase()));
            Ok(Found::Folder(path.to_owned(), entries))
        }
        _ => Err(format!("열 수 없습니다: {}", done.error)),
    }
}

/// The names of the servers in the settings of `ssh`, without patterns.
pub fn hosts(config: &str) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for line in config.lines() {
        let line = line.trim();
        let Some((word, names)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else {
            continue;
        };
        if !word.eq_ignore_ascii_case("host") {
            continue;
        }
        let names = names.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
        for name in names.split_whitespace() {
            if name.starts_with('#') {
                break;
            }
            let name = name.trim_matches('"');
            let pattern = name.contains(['*', '?', '!']);
            if !pattern && Location::remote(name, "/").is_some() && !hosts.iter().any(|h| h == name)
            {
                hosts.push(name.to_owned());
            }
        }
    }
    hosts
}

/// The settings of `ssh` for this user. Empty when there are none.
pub fn config() -> String {
    let home = std::env::var_os("USERPROFILE").unwrap_or_default();
    let file = Path::new(&home).join(".ssh").join("config");
    let bytes = std::fs::read(file).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_servers_of_the_settings() {
        let config = "\u{feff}# Host no\nHost a b.example *.example !c\n  HostName a.example\n\
            \thost = \"d\"\nHOST=a # Host e\nHost -oX f/g\nHostName h\nMatch host i\nHost\n";
        assert_eq!(hosts(config), ["a", "b.example", "d"]);
        assert!(hosts("").is_empty());
    }
}
