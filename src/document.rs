//! One background thread loads text and computes syntax highlighting. The thread sleeps when idle.

use std::borrow::Cow;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};

use rune_kit::syntax::{Highlight, SyntaxSession, lang_for_path};

use crate::source::{self, Loaded, Location, RETRY, SETTLE, Stamp};

/// A larger file opens only after the user agrees.
pub const LARGE: u64 = 10_000_000;

/// The text and the byte offset of each line start. Only a newline character (\n) starts a new
/// line.
#[derive(Debug, PartialEq)]
pub struct Text {
    pub body: String,
    starts: Vec<usize>,
    /// The file has a carriage return that is not part of `\r\n`. Programs disagree on whether it
    /// ends a line, so they number the lines of this file in different ways.
    pub has_lone_cr: bool,
}

impl Text {
    pub fn new(body: String) -> Self {
        let mut body = body;
        if body.contains('\r') {
            body = body.replace("\r\n", "\n");
        }
        let has_lone_cr = body.contains('\r');
        if has_lone_cr {
            body = body.replace('\r', "\n");
        }
        let starts = std::iter::once(0)
            .chain(body.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Text {
            body,
            starts,
            has_lone_cr,
        }
    }

    pub fn count(&self) -> usize {
        self.starts.len()
    }

    /// Byte range of the line, excluding the line break.
    pub fn range(&self, line: usize) -> std::ops::Range<usize> {
        let end = self.starts.get(line + 1).map_or(self.body.len(), |s| s - 1);
        self.starts[line]..end
    }

    pub fn line(&self, line: usize) -> &str {
        &self.body[self.range(line)]
    }

    /// Return up to `most` line indices with the largest estimated column counts. Count each
    /// non-ASCII character as two columns.
    pub fn longest(&self, most: usize) -> Vec<usize> {
        let mut lines: Vec<(usize, usize)> = (0..self.count())
            .map(|i| (columns(self.line(i)), i))
            .collect();
        let most = most.min(lines.len());
        if most < lines.len() {
            lines.select_nth_unstable_by(most, |a, b| b.cmp(a));
        }
        lines[..most].iter().map(|l| l.1).collect()
    }

    pub fn line_at(&self, byte: usize) -> usize {
        self.starts.partition_point(|&s| s <= byte) - 1
    }

    /// How many lines at the start and at the end are the same in `other`.
    pub fn common(&self, other: &Text) -> (usize, usize) {
        let most = self.count().min(other.count());
        let start = (0..most)
            .take_while(|&i| self.line(i) == other.line(i))
            .count();
        let end = (1..=most - start)
            .take_while(|&i| self.line(self.count() - i) == other.line(other.count() - i))
            .count();
        (start, end)
    }

    /// The part between two positions, each a line and a byte offset in it.
    pub fn part(&self, from: (usize, usize), to: (usize, usize)) -> Option<std::ops::Range<usize>> {
        let at = |(line, byte): (usize, usize)| {
            (line < self.count()).then(|| {
                let range = self.range(line);
                (range.start + byte).min(range.end)
            })
        };
        Some(at(from)?..at(to)?)
    }

    pub fn slice(&self, from: (usize, usize), to: (usize, usize)) -> Option<&str> {
        self.body.get(self.part(from, to)?)
    }
}

/// The distance between tab stops in columns, as `CodeView` draws them.
const TAB: usize = 4;

fn columns(line: &str) -> usize {
    if line.is_ascii() && !line.contains('\t') {
        return line.len();
    }
    line.chars().fold(0, |at, c| match c {
        '\t' => (at / TAB + 1) * TAB,
        c => at + if c.is_ascii() { 1 } else { 2 },
    })
}

/// Expand tabs to spaces before measuring the line width.
pub fn without_tabs(line: &str) -> Cow<'_, str> {
    if !line.contains('\t') {
        return Cow::Borrowed(line);
    }
    let mut text = String::with_capacity(line.len() + 16);
    let mut at = 0;
    for c in line.chars() {
        match c {
            '\t' => {
                let next = (at / TAB + 1) * TAB;
                text.extend(std::iter::repeat_n(' ', next - at));
                at = next;
            }
            c => {
                text.push(c);
                at += if c.is_ascii() { 1 } else { 2 };
            }
        }
    }
    Cow::Owned(text)
}

pub enum Event {
    Loaded(Arc<Text>),
    /// Highlights for each line of the text loaded last.
    Colours(Vec<Vec<Highlight>>),
    /// The file has no text to show, and this says why.
    Notice(&'static str),
    /// The file has this many bytes, more than [`LARGE`].
    Large(u64),
    /// The read failed. Keep the previously loaded text available.
    Failed(String),
}

enum Command {
    Reload,
    AllowLarge,
    Colour,
}

pub struct Loader {
    commands: Sender<Command>,
    events: Receiver<Event>,
}

impl Loader {
    /// Starts the thread and loads a file. `wake` is called after each event. Without `colours`
    /// the text comes without syntax highlighting until [`Self::colour`].
    pub fn start(
        at: Location,
        colours: bool,
        wake: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let (commands, rx) = channel();
        let (tx, events) = channel();
        let send = move |event| {
            if tx.send(event).is_err() {
                return ControlFlow::Break(());
            }
            wake();
            ControlFlow::Continue(())
        };
        std::thread::Builder::new()
            .name("text".into())
            .spawn(move || run(&at, colours, &rx, &send))?;
        commands.send(Command::Reload).ok();
        Ok(Self { commands, events })
    }

    /// Reads the file again if it has changed.
    pub fn reload(&self) {
        self.commands.send(Command::Reload).ok();
    }

    /// Computes syntax highlighting from now on.
    pub fn colour(&self) {
        self.commands.send(Command::Colour).ok();
    }

    /// Opens a file larger than [`LARGE`].
    pub fn allow_large(&self) {
        self.commands.send(Command::AllowLarge).ok();
    }

    pub fn next_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

/// Ends when the window has gone.
fn run(
    at: &Location,
    mut coloured: bool,
    commands: &Receiver<Command>,
    send: &dyn Fn(Event) -> ControlFlow<()>,
) -> ControlFlow<()> {
    let mut loaded: Option<Stamp> = None;
    let mut large = false;
    let mut shown = false;
    let mut first = true;
    let mut next = None;
    // The text without colours.
    let mut plain: Option<Arc<Text>> = None;
    let colour = |plain: &mut Option<Arc<Text>>| {
        let text = plain.take();
        let colours = text.and_then(|text| colours(&at.path(), &text));
        colours.map_or(ControlFlow::Continue(()), |c| send(Event::Colours(c)))
    };
    loop {
        let command = match next.take() {
            Some(command) => command,
            None => match commands.recv() {
                Ok(command) => command,
                Err(_) => return ControlFlow::Break(()),
            },
        };
        if matches!(command, Command::Colour) {
            coloured = true;
            colour(&mut plain)?;
            continue;
        }
        if !std::mem::take(&mut first) {
            std::thread::sleep(SETTLE);
        }
        for command in std::iter::once(command).chain(commands.try_iter()) {
            match command {
                Command::Reload => {}
                Command::AllowLarge => {
                    large = true;
                    loaded = None;
                }
                Command::Colour => coloured = true,
            }
        }
        for attempt in 0..=RETRY.len() {
            let message = match read(at, loaded, large) {
                Ok(None) => break,
                Ok(Some((stamp, event))) => {
                    loaded = Some(stamp);
                    shown = true;
                    plain = match &event {
                        Event::Loaded(text) => Some(text.clone()),
                        _ => None,
                    };
                    send(event)?;
                    break;
                }
                Err(message) => message,
            };
            let wait = RETRY.get(attempt);
            if wait.is_none() || (!shown && attempt == 0) {
                // The same file must load again to clear the message.
                loaded = None;
                send(Event::Failed(message))?;
            }
            let Some(&wait) = wait else { break };
            match commands.recv_timeout(wait) {
                Ok(command) => {
                    next = Some(command);
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return ControlFlow::Break(()),
            }
        }
        if coloured {
            colour(&mut plain)?;
        }
    }
}

fn read(
    at: &Location,
    loaded: Option<Stamp>,
    large: bool,
) -> Result<Option<(Stamp, Event)>, String> {
    let (stamp, data) = match source::load(at, loaded, (!large).then_some(LARGE))? {
        Loaded::Same => return Ok(None),
        Loaded::Large(stamp) => return Ok(Some((stamp, Event::Large(stamp.1)))),
        Loaded::Data(stamp, data) => (stamp, data),
    };
    let event = match decode(data) {
        Some(body) => Event::Loaded(Arc::new(Text::new(body))),
        None => Event::Notice(crate::language::not_text()),
    };
    Ok(Some((stamp, event)))
}

/// Strip an optional UTF-8 byte order mark. Return None for invalid UTF-8 or data that contains a
/// null byte.
fn decode(mut data: Vec<u8>) -> Option<String> {
    if data.starts_with(b"\xEF\xBB\xBF") {
        data.drain(..3);
    }
    if data.contains(&0) {
        return None;
    }
    String::from_utf8(data).ok()
}

/// Return `None` if the language is unknown or the line counts differ.
fn colours(path: &str, text: &Text) -> Option<Vec<Vec<Highlight>>> {
    let lang = lang_for_path(path)?;
    let mut session = SyntaxSession::new(Some(lang), &text.body);
    session.flush();
    // Skip highlighting if the line counts differ. Otherwise, colors can appear on the wrong
    // lines.
    (session.line_count() == text.count()).then(|| {
        (0..text.count())
            .map(|i| {
                session
                    .line_highlights(i)
                    .map_or(Vec::new(), |l| l.highlights)
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::render::tests::TempDir;

    #[test]
    fn finds_the_longest_lines() {
        let text = Text::new("abc\n한글\n\ta\n\nabcdefg".to_owned());
        assert_eq!(text.longest(1), [4]);
        let mut two = text.longest(3);
        two.sort_unstable();
        assert_eq!(two, [1, 2, 4]);
        assert_eq!(text.longest(9).len(), 5);
        assert_eq!(without_tabs("a\t한\tb"), "a   한  b");
        assert_eq!(without_tabs("ab"), "ab");
    }

    #[test]
    fn splits_lines_and_slices_across_them() {
        let t = Text::new("가나\r\nb\rc\n".into());
        assert_eq!(t.count(), 4);
        assert_eq!(
            (0..4).map(|i| t.line(i)).collect::<Vec<_>>(),
            ["가나", "b", "c", ""]
        );
        assert_eq!(t.line_at(0), 0);
        assert_eq!(t.line_at(7), 1);
        assert_eq!(t.slice((0, 3), (2, 1)), Some("나\nb\nc"));
        assert_eq!(t.slice((0, 0), (9, 0)), None);
        assert_eq!(Text::new(String::new()).count(), 1);
    }

    #[test]
    fn finds_the_unchanged_lines_of_an_edit() {
        let t = |s: &str| Text::new(s.into());
        assert_eq!(t("a\nb\nc").common(&t("a\nx\ny\nc")), (1, 1));
        assert_eq!(t("a\na").common(&t("a\na\na")), (2, 0));
        assert_eq!(t("a").common(&t("a")), (1, 0));
    }

    #[test]
    fn decodes_utf8_only() {
        assert_eq!(decode(b"\xEF\xBB\xBFabc".into()).as_deref(), Some("abc"));
        assert_eq!(decode(b"a\0b".into()), None);
        assert_eq!(decode(b"\xB0\xA1".into()), None);
    }

    #[test]
    fn colours_the_languages_of_the_first_version() {
        for (name, body, token) in [
            ("a.tex", "x % c\n\\section{a}", "% c"),
            ("a.py", "x = 1 # c", "# c"),
            ("a.sh", "ls # c", "# c"),
            ("a.yaml", "a: 1 # c", "# c"),
            ("a.toml", "a = 1 # c", "# c"),
            ("a.json", "{\"a\": \"b\"}", "\"b\""),
            ("a.md", "# title", "# title"),
            ("a.tex", "x \\section{a}", "\\section"),
            ("a.py", "x = 'b'", "'b'"),
            ("a.sh", "echo 'b'", "'b'"),
            ("a.yaml", "a: 'b'", "'b'"),
            ("a.toml", "a = 'b'", "'b'"),
            ("a.md", "x `code`", "`code`"),
        ] {
            let lines = colours(name, &Text::new(body.into())).unwrap();
            let start = body.find(token).unwrap();
            assert!(
                lines[0]
                    .iter()
                    .any(|(r, _)| r.end > start && r.start < start + token.len()),
                "{name}: {:?}",
                lines[0]
            );
        }
        assert!(colours("a.log", &Text::new("x".into())).is_none());
    }

    #[test]
    fn loads_reloads_and_reports() {
        let dir = TempDir::new("text 문서");
        let path = dir.0.join("메모.py");
        std::fs::write(&path, "x = 1\n").unwrap();
        let (tx, rx) = channel();
        let loader = Loader::start(Location::Local(path.clone()), true, move || {
            tx.send(()).unwrap()
        })
        .unwrap();
        let next = || {
            rx.recv_timeout(Duration::from_secs(5)).expect("an event");
            loader.next_event().unwrap()
        };
        assert!(matches!(next(), Event::Loaded(t) if t.count() == 2));
        assert!(matches!(next(), Event::Colours(c) if c.len() == 2));

        std::fs::write(&path, "y = 2\nz = 3\n").unwrap();
        loader.reload();
        assert!(matches!(next(), Event::Loaded(t) if t.line(1) == "z = 3"));
        assert!(matches!(next(), Event::Colours(_)));

        std::fs::write(&path, b"\0\x01").unwrap();
        loader.reload();
        assert!(matches!(next(), Event::Notice(_)));

        std::fs::write(&path, vec![b'a'; LARGE as usize + 1]).unwrap();
        loader.reload();
        assert!(matches!(next(), Event::Large(n) if n == LARGE + 1));
    }
}
