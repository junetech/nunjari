//! Choose a server, then browse its folders. Open a new SSH connection for each uncached listing
//! and each refresh.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

use rune::{El, GrowthSpec, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::Kit;

use crate::app::{App, BAR, ROW, Wake, button, field};
use crate::language;
use crate::look::scroll_bar;
use crate::source::Location;
use crate::ssh;

const HOST: &str = "server name";
const PATH: &str = "server path";

/// Print the absolute directory path, then each entry's type and name. If the argument names a
/// file, list its parent directory.
const FIND: &str = r#"at=${1:-.}
[ -f "$at" ] && at=$(dirname -- "$at")
cd -- "$at" || exit 1
printf '%s\0' "$PWD"
find . -mindepth 1 -maxdepth 1 -printf '%Y%f\0'"#;

/// A folder on a server.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: String,
    /// Subfolder names.
    pub folders: Vec<String>,
    /// Number of files in this folder.
    pub files: usize,
}

pub struct Servers {
    hosts: io::Result<Vec<String>>,
    host: Option<String>,
    /// Current folder.
    shown: Option<Found>,
    /// The folders read so far on this server.
    read: HashMap<String, Found>,
    name: TextEdit,
    path: TextEdit,
    message: Option<String>,
    /// ID of the latest request. Ignore responses to earlier requests.
    request: u64,
    /// List revision counter.
    revision: u64,
    wake: Wake,
    tx: Sender<(u64, Result<Found, String>)>,
    rx: Receiver<(u64, Result<Found, String>)>,
}

impl Servers {
    /// Use sample hostnames and paths in screenshots to keep server details private.
    #[cfg(all(test, feature = "capture-ui"))]
    pub fn example(&mut self, browse: bool) {
        self.leave();
        self.hosts = Ok(vec!["lab".into(), "workstation".into()]);
        if browse {
            self.host = Some("lab".into());
            self.show(Found {
                path: "/home/demo/projects".into(),
                folders: vec!["analysis".into(), "paper".into(), "simulations".into()],
                files: 2,
            });
        }
    }

    /// Show the server list or reopen the last folder viewed on a server.
    pub fn open(last: Option<(String, String)>, wake: Wake) -> Self {
        let (tx, rx) = channel();
        let mut servers = Servers {
            hosts: configured_hosts(std::env::home_dir().as_deref()),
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

    /// Server and folder currently on screen.
    pub fn place(&self) -> Option<(String, String)> {
        Some((self.host.clone()?, self.shown.as_ref()?.path.clone()))
    }

    fn choose(&mut self, host: &str) {
        let host = host.trim();
        if Location::remote(host, "/").is_none() {
            self.message = Some(language::bad_server_name().to_owned());
            return;
        }
        self.leave();
        self.host = Some(host.to_owned());
        self.go(String::new());
    }

    /// Return to the server list.
    fn leave(&mut self) {
        self.request += 1;
        self.host = None;
        self.shown = None;
        self.read.clear();
        self.message = None;
        self.path = TextEdit::default();
    }

    /// Read the folder at `path`. An empty path selects the home folder.
    fn go(&mut self, path: String) {
        let Some(host) = self.host.clone() else {
            return;
        };
        self.request += 1;
        self.path = TextEdit::new(path.as_str());
        if let Some(found) = self.read.get(&path) {
            self.show(found.clone());
            return;
        }
        self.message = Some(language::reading_folders().to_owned());
        let (request, tx, wake) = (self.request, self.tx.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new()
            .name("servers".into())
            .spawn(move || {
                if tx.send((request, find(&host, &path))).is_ok() {
                    wake();
                }
            });
        if let Err(e) = spawned {
            self.message = Some(language::folders_not_read(&e.to_string()));
        }
    }

    /// Open the path the user entered, resolving relative paths from the current folder.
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

    fn show(&mut self, found: Found) {
        let none = found.folders.is_empty();
        self.message = none.then(|| language::no_folders().to_owned());
        self.path = TextEdit::new(found.path.as_str());
        self.shown = Some(found);
        self.revision += 1;
    }

    /// Process pending responses and report whether the view changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((request, found)) = self.rx.try_recv() {
            if request != self.request {
                continue;
            }
            changed = true;
            match found {
                Ok(found) => {
                    self.read.insert(found.path.clone(), found.clone());
                    self.show(found);
                }
                Err(e) => self.message = Some(e),
            }
        }
        changed
    }

    /// List the parent directory first unless the current directory is the root.
    fn rows(&self) -> usize {
        self.shown
            .as_ref()
            .map_or(0, |s| s.folders.len() + usize::from(s.path != "/"))
    }

    /// Folder path and name for row `i`.
    fn folder(&self, i: usize) -> Option<(String, &str)> {
        let shown = self.shown.as_ref()?;
        let up = usize::from(shown.path != "/");
        if i < up {
            let parent = shown.path.rsplit_once('/').map_or("", |(p, _)| p);
            let parent = if parent.is_empty() { "/" } else { parent };
            return Some((parent.to_owned(), ".."));
        }
        let name = shown.folders.get(i - up)?;
        Some((join(&shown.path, name), name))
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
            PATH.to_owned(),
            language::path(),
            k.c.bg_deep,
            &self.path,
            |s| s.servers().map(|v| &mut v.path),
            |s, _| {
                if let Some(servers) = s.servers() {
                    servers.go_to_typed();
                }
            },
        );
        let open = button(
            k,
            language::open_this_folder(),
            language::open_this_folder(),
        )
        .fill(k.c.bg_base)
        .radius(4.0)
        .on_press(|s: &mut App, tx: &mut Tx| {
            let place = s.servers().and_then(|v| v.place());
            if let Some(at) = place.and_then(|(host, path)| Location::remote(&host, &path)) {
                s.open_server_folder(at, tx);
            }
        });
        let mut bar = row()
            .w_full()
            .h(BAR)
            .px(12.0)
            .gap(12.0)
            .items_center()
            .fill(k.c.page)
            .child(act(
                language::back_to_servers(),
                language::server_list(),
                Servers::leave,
            ))
            .child(text(host.clone()).nowrap().color(k.c.text_base))
            .child(path.grow(1.0).min_w(0.0))
            .child(act(
                language::refresh(),
                language::refresh_folder(),
                Servers::refresh,
            ));
        if let Some(shown) = &self.shown {
            let files = language::files_here(shown.files);
            bar = bar
                .child(text(files).nowrap().color(k.c.text_muted))
                .child(open);
        }
        let rows = col()
            .key("server folders")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                self.rows(),
                ROW,
                |s: &App, i| {
                    let folder = s.shown_servers().and_then(|v| v.folder(i));
                    folder.map_or("".into(), |f| format!("server:{}", f.0).into())
                },
                move |s: &App, i| match s.shown_servers().and_then(|v| v.folder(i)) {
                    Some((path, name)) => line(path, name, &Kit::neutral(dark)),
                    None => el(),
                },
            )
            .virtual_rows_version(("server folders", self.revision, dark));
        let viewport = col()
            // Start at the top of each folder.
            .key(format!("server folder{}", self.revision))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(rows);
        note(root.child(bar)).child(scroll_bar(viewport, k))
    }

    /// The servers to choose from.
    fn choice(&self, k: &Kit) -> El {
        let (hosts, note) = server_choices(&self.hosts);
        let name = field(
            k,
            HOST.to_owned(),
            language::server_name(),
            k.c.bg_deep,
            &self.name,
            |s| s.servers().map(|v| &mut v.name),
            |s, _| {
                if let Some(servers) = s.servers() {
                    let name = servers.name.text.clone();
                    servers.choose(&name);
                }
            },
        );
        let mut list = col()
            .w_full()
            .padding(12.0)
            .gap(4.0)
            .child(text(note).color(k.c.text_muted))
            .child(name.w(300.0));
        for host in hosts {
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
        scroll_bar(viewport, k)
    }
}

fn line(path: String, name: &str, k: &Kit) -> El {
    row()
        .w_full()
        .h(ROW)
        .px(12.0)
        .items_center()
        .role("button")
        .label(name.to_owned())
        .focusable(true)
        .on_press(move |s: &mut App| {
            if let Some(servers) = s.servers() {
                servers.go(path.clone());
            }
        })
        .child(col().w(16.0).child(text("▸").color(k.c.text_muted)))
        .child(text(name.to_owned()).nowrap().color(k.c.text_base))
}

fn join(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

pub fn find(host: &str, path: &str) -> Result<Found, String> {
    let done = ssh::run(host, FIND, &[path])?;
    let output = String::from_utf8_lossy(&done.output);
    let mut names = output.split_terminator('\0');
    let Some(path) = names.next() else {
        return Err(crate::command_error(
            language::folder_not_opened(),
            &done.error,
        ));
    };
    let (mut folders, mut files) = (Vec::new(), 0);
    for name in names {
        match name.split_at_checked(1) {
            Some(("d", name)) => folders.push(name.to_owned()),
            Some(("f", _)) => files += 1,
            _ => {}
        }
    }
    // List dot-prefixed folders last. Home directories often contain many of them.
    folders.sort_by_cached_key(|f| (f.starts_with('.'), f.to_lowercase()));
    Ok(Found {
        path: path.to_owned(),
        folders,
        files,
    })
}

/// Literal host names from the SSH configuration, excluding patterns.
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

/// Read host names from the user's SSH configuration. Keep read errors distinct from an empty list.
fn configured_hosts(home: Option<&Path>) -> io::Result<Vec<String>> {
    let home = home.ok_or_else(|| io::Error::other("Missing home directory"))?;
    let bytes = std::fs::read(home.join(".ssh").join("config"))?;
    Ok(hosts(&String::from_utf8_lossy(&bytes)))
}

fn server_choices(result: &io::Result<Vec<String>>) -> (&[String], &'static str) {
    let note = match result {
        Ok(names) if names.is_empty() => language::no_servers(),
        Ok(_) => language::choose_server(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => language::no_ssh_config(),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => language::ssh_config_denied(),
        Err(_) => language::ssh_config_not_read(),
    };
    (result.as_deref().unwrap_or_default(), note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_a_missing_config_from_an_empty_host_list() {
        let home = crate::render::tests::TempDir::new("ssh-config");
        let read = || configured_hosts(Some(&home.0));
        let dir = home.0.join(".ssh");
        std::fs::create_dir(&dir).unwrap();
        assert!(server_choices(&read()).1.contains("찾을 수 없습니다"));

        let path = dir.join("config");
        for contents in ["", "Host *\n", "Include other.conf\n"] {
            std::fs::write(&path, contents).unwrap();
            let result = read();
            let (names, note) = server_choices(&result);
            assert!(names.is_empty());
            assert!(note.contains("표시할 서버가 없습니다"));
        }
        std::fs::write(&path, "Host lab\n").unwrap();
        let result = read();
        let (names, note) = server_choices(&result);
        assert_eq!(names, ["lab"]);
        assert!(note.contains("서버를 고르거나"));
    }

    #[test]
    fn reports_config_read_errors_instead_of_an_empty_list() {
        let denied = Err(io::Error::from(io::ErrorKind::PermissionDenied));
        assert!(server_choices(&denied).1.contains("파일 권한"));
        let missing_home = configured_hosts(None);
        assert!(server_choices(&missing_home).1.contains("읽을 수 없습니다"));
    }

    #[test]
    fn lists_the_folder_above_and_the_folders_in_it() {
        let mut servers = Servers::open(None, std::sync::Arc::new(|| {}));
        assert_eq!((servers.rows(), servers.place()), (0, None));
        servers.host = Some("server".to_owned());
        let found = |path: &str, folders: &[&str]| Found {
            path: path.to_owned(),
            folders: folders.iter().map(|f| f.to_string()).collect(),
            files: 2,
        };
        servers.show(found("/home/a b", &["논문"]));
        assert_eq!(servers.rows(), 2);
        assert_eq!(servers.folder(0), Some(("/home".to_owned(), "..")));
        assert_eq!(
            servers.folder(1),
            Some(("/home/a b/논문".to_owned(), "논문"))
        );
        assert_eq!(servers.folder(2), None);
        let place = ("server".to_owned(), "/home/a b".to_owned());
        assert_eq!(servers.place(), Some(place));
        assert_eq!(servers.message, None);
        // Nothing is above the top.
        servers.show(found("/", &["home"]));
        assert_eq!(servers.folder(0), Some(("/home".to_owned(), "home")));
        servers.show(found("/home", &[]));
        assert_eq!(servers.folder(0), Some(("/".to_owned(), "..")));
        assert!(servers.message.is_some());
    }

    #[test]
    fn lists_the_servers_of_the_settings() {
        let config = "\u{feff}# Host no\nHost a b.example *.example !c\n  HostName a.example\n\
            \thost = \"d\"\nHOST=a # Host e\nHost -oX f/g\nHostName h\nMatch host i\nHost\n";
        assert_eq!(hosts(config), ["a", "b.example", "d"]);
        assert!(hosts("").is_empty());
    }
}
