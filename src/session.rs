//! Save open tabs across sessions. Store paths and reading positions, never document contents.

use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use rune_json::{Value, json};

use crate::source::Location;

/// Maximum time to wait for file checks during startup.
const LONGEST_CHECK: Duration = Duration::from_millis(300);

/// The field for the windows after the first one.
const OTHERS: &str = "others";

/// How a picture is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// 1.0 is 100%. `None` fits the picture into the window.
    pub zoom: Option<f32>,
    /// The share of the picture that is left of the middle of the window, and the share above it.
    pub x: f32,
    pub y: f32,
}

impl Default for View {
    fn default() -> Self {
        View {
            zoom: None,
            x: 0.5,
            y: 0.5,
        }
    }
}

/// Where the reader was in a document.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Place {
    #[default]
    Start,
    Page {
        /// Counted from 0.
        page: usize,
        /// How far down the page the top of the window is.
        fraction: f32,
        /// `None` fits the width.
        zoom: Option<f32>,
    },
    /// The first line on screen, counted from 0. For Markdown this is a line of the source.
    Line(usize),
    /// How far a rendered Markdown document is scrolled.
    Rendered {
        scroll: f32,
        /// The first block on screen of a long document, and how far down it the window starts.
        top: Option<(String, f64)>,
    },
    Picture(View),
    /// An SVG file has a picture and a source, and one of them is on screen.
    Drawing {
        view: View,
        /// The first line of the source on screen, counted from 0.
        line: usize,
        source: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub at: Location,
    /// The changes of the work tree at `at`, rather than a file.
    pub changes: bool,
    pub place: Place,
}

/// Tabs and active tab index for one pane.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tabs {
    pub tabs: Vec<Saved>,
    pub active: usize,
}

/// What one window shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub folder: Option<Location>,
    /// Up to two nonempty panes.
    pub halves: Vec<Tabs>,
    /// Index of the pane that had keyboard focus.
    pub half: usize,
    /// Fraction of the document area assigned to the left pane.
    pub ratio: f32,
}

impl Default for Session {
    fn default() -> Self {
        Session {
            folder: None,
            halves: Vec::new(),
            half: 0,
            ratio: 0.5,
        }
    }
}

/// Path to session.json. Return None if LOCALAPPDATA is missing or empty.
pub fn file() -> Option<PathBuf> {
    let folder = std::env::var_os("LOCALAPPDATA").filter(|f| !f.is_empty())?;
    Some(Path::new(&folder).join("Nunjari").join("session.json"))
}

/// Load the sessions of all windows from `file`, starting with the most recently used one. If the
/// file is missing, unreadable, or invalid, return one empty session.
pub fn read(file: &Path) -> Vec<Session> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let value = rune_json::parse_owned(&text).unwrap_or(Value::Null);
    let others = value.get(OTHERS).and_then(Value::as_array);
    let mut all: Vec<Session> = std::iter::once(&value)
        .chain(others.into_iter().flatten())
        .filter_map(Session::parse)
        .filter(|s| s.folder.is_some() || !s.halves.is_empty())
        .collect();
    if all.is_empty() {
        all.push(Session::default());
    }
    all
}

/// Save the sessions of all windows, starting with the most recently used one.
pub fn write(file: &Path, all: &[Session]) -> std::io::Result<()> {
    let Some((first, others)) = all.split_first() else {
        return Ok(());
    };
    let mut value = first.value();
    if let Some(fields) = value.as_object_mut().filter(|_| !others.is_empty()) {
        let others = others.iter().map(Session::value).collect();
        fields.push((OTHERS.to_owned(), Value::Array(others)));
    }
    replace(file, &value.to_string())
}

impl Session {
    fn value(&self) -> Value {
        let tabs = |half: usize| {
            let tabs = self.halves.get(half).into_iter().flat_map(|h| &h.tabs);
            tabs.filter_map(write_tab).collect::<Vec<Value>>()
        };
        let active = |half: usize| self.halves.get(half).map_or(0, |h| h.active) as u64;
        json!({
            "folder": self.folder.as_ref().and_then(write_location),
            // Keep active and tabs at the top level for compatibility with older session files.
            // Older versions of Nunjari restore only the window at the top level.
            "active": active(0),
            "tabs": tabs(0),
            "right": { "active": active(1), "tabs": tabs(1) },
            "half": self.half as u64,
            "ratio": self.ratio,
        })
    }

    fn parse(value: &Value) -> Option<Self> {
        let half = |value: &Value| {
            let tabs = value.get("tabs")?.as_array()?;
            Some(Tabs {
                tabs: tabs.iter().filter_map(read_tab).collect(),
                active: number(value, "active").unwrap_or_default(),
            })
        };
        let ratio = real(value, "ratio").map(|r| r as f32);
        let session = Session {
            folder: value.get("folder").and_then(read_location),
            halves: [Some(half(value)?), value.get("right").and_then(half)]
                .into_iter()
                .flatten()
                .collect(),
            half: number(value, "half").unwrap_or_default(),
            ratio: ratio.filter(|r| (0.0..=1.0).contains(r)).unwrap_or(0.5),
        };
        Some(session.without_empty())
    }

    /// Remove empty panes and adjust the active tab and pane indices.
    fn without_empty(mut self) -> Self {
        if self.halves.first().is_some_and(|h| h.tabs.is_empty()) {
            self.half = 0;
        }
        self.halves.retain(|h| !h.tabs.is_empty());
        self.half = self.half.min(self.halves.len().saturating_sub(1));
        for half in &mut self.halves {
            half.active = half.active.min(half.tabs.len() - 1);
        }
        self
    }

    /// Remove tabs for missing local files. Keep remote tabs and tabs on drives that are
    /// unavailable or slow to respond.
    pub fn without_missing(mut self) -> Self {
        let (tx, rx) = channel();
        let mut paths: Vec<(Option<(usize, usize)>, PathBuf)> = Vec::new();
        for (n, half) in self.halves.iter().enumerate() {
            for (i, tab) in half.tabs.iter().enumerate() {
                if let Location::Local(path) = &tab.at {
                    paths.push((Some((n, i)), path.clone()));
                }
            }
        }
        if let Some(Location::Local(path)) = &self.folder {
            paths.push((None, path.clone()));
        }
        let mut waiting = 0;
        for (i, path) in paths {
            let tx = tx.clone();
            // Check each file on a separate thread so one slow drive does not block the other
            // checks.
            let spawned = std::thread::Builder::new().spawn(move || {
                let _ = tx.send((i, is_missing(&path)));
            });
            waiting += usize::from(spawned.is_ok());
        }
        let start = Instant::now();
        let mut missing = Vec::new();
        for _ in 0..waiting {
            let left = LONGEST_CHECK.saturating_sub(start.elapsed());
            match rx.recv_timeout(left) {
                Ok((i, true)) => missing.push(i),
                Ok((_, false)) => {}
                Err(_) => break,
            }
        }
        if missing.contains(&None) {
            self.folder = None;
        }
        for (n, half) in self.halves.iter_mut().enumerate() {
            let is_missing = |i: usize| missing.contains(&Some((n, i)));
            let before = (0..half.active).filter(|&i| is_missing(i)).count();
            half.active -= before;
            let mut i = 0;
            half.tabs.retain(|_| {
                i += 1;
                !is_missing(i - 1)
            });
        }
        self.without_empty()
    }
}

/// Writes a new file and puts it in place of the old one, so that the file is never half written.
pub fn replace(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let new = file.with_extension("new");
    std::fs::write(&new, text)?;
    std::fs::rename(new, file)
}

/// Whether the drive is there and the file is not.
fn is_missing(path: &Path) -> bool {
    let gone =
        |p: &Path| std::fs::metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    gone(path) && path.ancestors().last().is_some_and(|root| root.exists())
}

fn number(value: &Value, key: &str) -> Option<usize> {
    value.get(key)?.as_u64()?.try_into().ok()
}

fn real(value: &Value, key: &str) -> Option<f64> {
    let value = value.get(key)?;
    let number = match value {
        Value::Float(f) => *f,
        _ => value.as_i64()? as f64,
    };
    Some(number).filter(|n| n.is_finite())
}

/// Return None if the path cannot be represented as a Unicode string.
fn write_location(at: &Location) -> Option<Value> {
    Some(match at {
        Location::Local(path) => json!({ "path": path.to_str()? }),
        Location::Remote { host, path } => json!({ "host": host, "path": path }),
    })
}

fn read_location(value: &Value) -> Option<Location> {
    let path = value.get("path")?.as_str()?;
    match value.get("host") {
        None => {
            let path = PathBuf::from(path);
            path.is_absolute().then_some(Location::Local(path))
        }
        Some(host) => Location::remote(host.as_str()?, path),
    }
}

fn write_tab(tab: &Saved) -> Option<Value> {
    let place = match &tab.place {
        Place::Start => Value::Null,
        Place::Page {
            page,
            fraction,
            zoom,
        } => json!({ "page": *page as u64, "fraction": *fraction, "zoom": *zoom }),
        Place::Line(line) => json!({ "line": *line as u64 }),
        Place::Rendered { scroll, top } => {
            let (block, offset) = top.clone().unzip();
            json!({ "scroll": *scroll, "block": block, "offset": offset })
        }
        Place::Picture(View { zoom, x, y }) => json!({ "zoom": *zoom, "x": *x, "y": *y }),
        Place::Drawing { view, line, source } => json!({
            "zoom": view.zoom,
            "x": view.x,
            "y": view.y,
            "line": *line as u64,
            "source": *source,
        }),
    };
    Some(json!({ "at": write_location(&tab.at)?, "changes": tab.changes, "place": place }))
}

fn read_tab(value: &Value) -> Option<Saved> {
    let place = value.get("place").and_then(|p| {
        if let Some(page) = number(p, "page") {
            return Some(Place::Page {
                page,
                fraction: real(p, "fraction")? as f32,
                zoom: real(p, "zoom").map(|z| z as f32),
            });
        }
        let line = number(p, "line");
        if let (Some(x), Some(y)) = (real(p, "x"), real(p, "y")) {
            let view = View {
                zoom: real(p, "zoom").map(|z| z as f32),
                x: x.clamp(0.0, 1.0) as f32,
                y: y.clamp(0.0, 1.0) as f32,
            };
            return Some(match (line, p.get("source")) {
                (Some(line), Some(Value::Bool(source))) => Place::Drawing {
                    view,
                    line,
                    source: *source,
                },
                _ => Place::Picture(view),
            });
        }
        if let Some(line) = line {
            return Some(Place::Line(line));
        }
        let block = p.get("block").and_then(Value::as_str);
        Some(Place::Rendered {
            scroll: real(p, "scroll")? as f32,
            top: block.map(str::to_owned).zip(real(p, "offset")),
        })
    });
    Some(Saved {
        at: read_location(value.get("at")?)?,
        changes: matches!(value.get("changes"), Some(Value::Bool(true))),
        place: place.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::TempDir;

    fn saved(at: Location, place: Place) -> Saved {
        Saved {
            at,
            changes: false,
            place,
        }
    }

    #[test]
    fn a_session_comes_back_as_it_was() {
        let dir = TempDir::new("session");
        let file = dir.0.join("없던 폴더").join("session.json");
        let local = Location::Local(r"C:\논문 \ a.pdf".into());
        let remote = Location::remote("server", "/논문/\"b\" \\.md").unwrap();
        let page = Place::Page {
            page: 3,
            fraction: 0.25,
            zoom: Some(1.5),
        };
        let fitted = Place::Page {
            page: 0,
            fraction: -0.5,
            zoom: None,
        };
        let long = Place::Rendered {
            scroll: 1234.0,
            top: Some(("b12".into(), 7.5)),
        };
        let short = Place::Rendered {
            scroll: 10.5,
            top: None,
        };
        let view = View {
            zoom: Some(2.0),
            x: 0.25,
            y: 0.75,
        };
        let graph = Place::Drawing {
            view: View::default(),
            line: 7,
            source: true,
        };
        let mut changes = saved(Location::Local(r"C:\논문".into()), Place::Start);
        changes.changes = true;
        let session = Session {
            folder: Location::remote("server", "/논문"),
            halves: vec![
                Tabs {
                    tabs: vec![
                        saved(local.clone(), page),
                        saved(local, fitted),
                        saved(remote.clone(), long),
                        saved(remote.clone(), short),
                        saved(remote.clone(), Place::Picture(view)),
                        saved(remote.clone(), graph),
                    ],
                    active: 2,
                },
                Tabs {
                    tabs: vec![saved(remote, Place::Line(41)), changes],
                    active: 1,
                },
            ],
            half: 1,
            ratio: 0.25,
        };
        let all = [session];
        // Twice: the second time there is a file to replace.
        for _ in 0..2 {
            write(&file, &all).unwrap();
            assert_eq!(read(&file), all);
        }
        let names = std::fs::read_dir(file.parent().unwrap()).unwrap();
        assert_eq!(names.count(), 1);
    }

    #[test]
    fn a_broken_file_gives_an_empty_session() {
        let dir = TempDir::new("broken");
        let file = dir.0.join("session.json");
        assert_eq!(read(&file), [Session::default()]);
        for text in ["", "{", "[]", "{\"tabs\":3}"] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(read(&file), [Session::default()], "{text}");
        }
        // Skip invalid tabs and restore the rest. The second host name starts with a dash, so SSH
        // would treat it as an option.
        let text = r#"{"tabs":[{"at":{}},{"at":{"host":"-oX","path":"/a"}},
            {"at":{"path":"C:\\a.txt"},"place":{"line":-1}}],"active":9}"#;
        std::fs::write(&file, text).unwrap();
        let only = || {
            let [session] = read(&file).try_into().expect("one window");
            assert_eq!((session.half, session.ratio), (0, 0.5));
            let [half] = session.halves.try_into().expect("one half");
            assert_eq!(half.active, 0);
            let tab = saved(Location::Local(r"C:\a.txt".into()), Place::Start);
            assert_eq!(half.tabs, [tab]);
        };
        only();
        // Ignore panes with no tabs.
        let tab = r#"{"at":{"path":"C:\\a.txt"}}"#;
        for text in [
            format!(r#"{{"tabs":[],"right":{{"tabs":[{tab}]}},"half":1,"ratio":7}}"#),
            format!(r#"{{"tabs":[{tab}],"right":{{"tabs":[]}},"half":1,"ratio":"a"}}"#),
            format!(r#"{{"tabs":[{tab}],"right":3,"half":9}}"#),
        ] {
            std::fs::write(&file, text).unwrap();
            only();
        }
    }

    #[test]
    fn every_window_comes_back_in_order() {
        let dir = TempDir::new("windows");
        let file = dir.0.join("session.json");
        let window = |name: &str, ratio: f32| Session {
            halves: vec![Tabs {
                tabs: vec![saved(
                    Location::Local(format!(r"C:\{name}").into()),
                    Place::Line(3),
                )],
                active: 0,
            }],
            ratio,
            ..Session::default()
        };
        let folder = Session {
            folder: Location::remote("server", "/논문"),
            ..Session::default()
        };
        let all = [window("a", 0.25), folder.clone(), window("b", 0.5)];
        write(&file, &all).unwrap();
        assert_eq!(read(&file), all);
        // An older version of Nunjari reads only the top level.
        let text = std::fs::read_to_string(&file).unwrap();
        let mut value = rune_json::parse_owned(&text).unwrap();
        value.remove(OTHERS).unwrap();
        assert_eq!(Session::parse(&value).as_ref(), Some(&all[0]));

        // An empty window comes back only if it is the only one.
        write(&file, &[Session::default(), folder.clone()]).unwrap();
        assert_eq!(read(&file), [folder]);
        write(&file, &[Session::default(), Session::default()]).unwrap();
        assert_eq!(read(&file), [Session::default()]);

        // A broken entry does not affect the other windows.
        let tab = r#"{"at":{"path":"C:\\a.txt"}}"#;
        for others in ["3", "[3,null,{}]", r#"[{"tabs":7}]"#] {
            let text = format!(r#"{{"tabs":[{tab}],"others":{others}}}"#);
            std::fs::write(&file, text).unwrap();
            let [only] = read(&file).try_into().expect("one window");
            assert_eq!(only.halves[0].tabs.len(), 1, "{others}");
        }
    }

    #[test]
    fn missing_files_are_left_out() {
        let dir = TempDir::new("missing");
        let here = |name: &str| {
            let path = dir.0.join(name);
            std::fs::write(&path, "").unwrap();
            saved(Location::Local(path), Place::Start)
        };
        let (a, b) = (here("a"), here("b"));
        let gone = saved(Location::Local(dir.0.join("c")), Place::Start);
        let free = ('D'..='Z')
            .rev()
            .find(|d| !Path::new(&format!("{d}:\\")).exists());
        let away = saved(
            Location::Local(format!("{}:\\a", free.unwrap()).into()),
            Place::Start,
        );
        let server = saved(Location::remote("server", "/a").unwrap(), Place::Start);
        let session = Session {
            folder: Some(gone.at.clone()),
            halves: vec![
                Tabs {
                    tabs: vec![gone.clone()],
                    active: 0,
                },
                Tabs {
                    tabs: vec![gone, a.clone(), away.clone(), b.clone(), server.clone()],
                    active: 3,
                },
            ],
            half: 1,
            ratio: 0.5,
        };
        let left = session.without_missing();
        assert_eq!((left.folder, left.half), (None, 0));
        let [left] = left.halves.try_into().expect("one half");
        assert_eq!(left.tabs, [a, away, b.clone(), server]);
        assert_eq!(left.tabs[left.active], b);
    }
}
