//! What the user chose, in `settings.json`. The user can edit the file as well.

use std::io::{ErrorKind, Result};
use std::path::PathBuf;

use rune_json::{Value, json};

use crate::look::{Break, FONTS, SIZES, Size, Theme};
use crate::session::replace;

/// Tells editors what the file can hold. It lies beside the file, which names it.
const SCHEMA: &str = include_str!("settings.schema.json");
const SCHEMA_FILE: &str = "settings.schema.json";

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub theme: Theme,
    /// The font for all text but code. `None` is Rune's own.
    pub text_font: Option<String>,
    pub code_font: Option<String>,
    /// Long lines of a text file and of the changes go on in the next line of the window.
    pub word_wrap: bool,
    /// Where a line can end in Korean text.
    pub korean_break: Break,
    /// The text of rendered Markdown.
    pub document: Size,
    /// The lines of a text file and of the changes.
    pub code: Size,
}

impl Default for Settings {
    /// The sizes at which Rune draws these by itself, and its lines.
    fn default() -> Self {
        Settings {
            theme: Theme::System,
            text_font: None,
            code_font: None,
            word_wrap: true,
            korean_break: Break::Letter,
            document: Size::new(10.5),
            code: Size::new(9.0),
        }
    }
}

impl Settings {
    pub fn font(&mut self, code: bool) -> &mut Option<String> {
        match code {
            true => &mut self.code_font,
            false => &mut self.text_font,
        }
    }

    pub fn size(&mut self, document: bool) -> &mut Size {
        match document {
            true => &mut self.document,
            false => &mut self.code,
        }
    }

    /// The fonts for text and for code, as Rune takes them. Its own draw what the chosen ones lack.
    pub fn families(&self) -> (String, String) {
        let list = |font: &Option<String>, own: &str| match font {
            Some(font) => format!("\"{font}\", {own}"),
            None => own.to_owned(),
        };
        (
            list(&self.text_font, FONTS.0),
            list(&self.code_font, FONTS.1),
        )
    }

    fn text(&self) -> String {
        // As the user would write it: 10.4 has other digits after them as `f64`.
        let points = |p: f32| p.to_string().parse::<f64>().unwrap_or_default();
        let size = |s: Size| json!({ "now": points(s.now), "default": points(s.default) });
        let value = json!({
            "$schema": format!("./{SCHEMA_FILE}"),
            "theme": self.theme.id(),
            "textFont": self.text_font.as_deref(),
            "codeFont": self.code_font.as_deref(),
            "wordWrap": self.word_wrap,
            "koreanLineBreak": self.korean_break.id(),
            "document": size(self.document),
            "code": size(self.code),
        });
        let text = value.to_string_pretty();
        text.unwrap_or_else(|_| value.to_string()) + "\n"
    }

    /// The settings in a file, and the names of what can't be used, which stays at its default. An
    /// error with the line when the file can't be understood.
    fn parse(text: &str) -> std::result::Result<(Self, Vec<String>), usize> {
        let text = text.trim_start_matches('\u{feff}');
        let value = rune_json::parse_owned(text).map_err(|e| e.line)?;
        let own = Settings::default();
        let mut settings = own.clone();
        let mut wrong = Vec::new();
        for (name, value) in value.as_object().ok_or(1_usize)? {
            let used = match name.as_str() {
                "$schema" => true,
                "theme" => set(&mut settings.theme, value.as_str().and_then(Theme::from_id)),
                "textFont" => set(&mut settings.text_font, read_font(value)),
                "codeFont" => set(&mut settings.code_font, read_font(value)),
                "wordWrap" => set(&mut settings.word_wrap, value.as_bool()),
                "koreanLineBreak" => set(
                    &mut settings.korean_break,
                    value.as_str().and_then(Break::from_id),
                ),
                "document" => set(&mut settings.document, read_size(value, own.document)),
                "code" => set(&mut settings.code, read_size(value, own.code)),
                _ => false,
            };
            if !used {
                wrong.push(name.clone());
            }
        }
        Ok((settings, wrong))
    }
}

/// Whether there was a value to set.
fn set<T>(to: &mut T, value: Option<T>) -> bool {
    value.map(|v| *to = v).is_some()
}

fn read_font(value: &Value) -> Option<Option<String>> {
    if value.is_null() {
        return Some(None);
    }
    // These would end the name in the list of fonts that Rune reads.
    let odd = |c: char| c.is_control() || matches!(c, '"' | '\\');
    let font = value.as_str()?;
    (!font.trim().is_empty() && !font.contains(odd)).then(|| Some(font.to_owned()))
}

/// Without a size for now, text starts at the default.
fn read_size(value: &Value, own: Size) -> Option<Size> {
    let (mut now, mut default) = (None, own.default);
    for (name, value) in value.as_object()? {
        let points = value.as_f64()? as f32;
        if !(SIZES[0]..=SIZES[SIZES.len() - 1]).contains(&points) {
            return None;
        }
        match name.as_str() {
            "now" => now = Some(points),
            "default" => default = points,
            _ => return None,
        }
    }
    Some(Size {
        now: now.unwrap_or(default),
        default,
    })
}

/// `~/.config/natjang/settings.json`. `XDG_CONFIG_HOME` can name a folder in place of `~/.config`.
pub fn file() -> Option<PathBuf> {
    let named = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let folder = match named.filter(|f| f.is_absolute()) {
        Some(folder) => folder,
        None => std::env::home_dir()?.join(".config"),
    };
    Some(folder.join("natjang").join("settings.json"))
}

/// What is in the file.
pub struct Read {
    /// `None` when the file can't be understood.
    pub settings: Option<Settings>,
    /// What is wrong with the file, for the user.
    pub problem: Option<String>,
}

fn read(bytes: &[u8]) -> Read {
    const KEPT: &str =
        "앱에서 설정을 변경하면 기존 파일을 settings.json.bad로 복사한 뒤 새 설정을 저장합니다.";
    let parsed = match std::str::from_utf8(bytes) {
        Ok(text) => Settings::parse(text),
        Err(e) => {
            let before = &bytes[..e.valid_up_to()];
            Err(before.iter().filter(|&&b| b == b'\n').count() + 1)
        }
    };
    let (settings, problem) = match parsed {
        Ok((settings, wrong)) => {
            let problem = (!wrong.is_empty()).then(|| {
                let wrong = wrong.join(", ");
                format!(
                    "settings.json에 알 수 없는 항목이나 잘못된 값이 있습니다({wrong}). 잘못된 값에는 기본값을 사용합니다."
                )
            });
            (Some(settings), problem)
        }
        Err(line) => (
            None,
            Some(format!(
                "settings.json의 {line}번째 줄 근처에 오류가 있습니다. 이 파일의 설정을 적용하지 않았습니다."
            )),
        ),
    };
    Read {
        settings,
        problem: problem.map(|p| format!("{p} {KEPT}")),
    }
}

/// The file on the disk.
pub struct Store {
    file: PathBuf,
    /// What the file held when it was last read or written.
    held: Vec<u8>,
}

impl Store {
    /// Without a file, writes one that the user can edit.
    pub fn open(file: PathBuf) -> Self {
        let held = Vec::new();
        let mut store = Store { file, held };
        if store.file.exists() {
            // Only editors need it.
            let _ = store.write_schema();
        } else {
            // A folder that can't be written leaves the settings as they are for this time.
            let _ = store.write(&Settings::default());
            store.held.clear();
        }
        store
    }

    /// Reads the file if it is not as it was read or written last.
    pub fn read(&mut self) -> Option<Read> {
        let bytes = match std::fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return None,
            Err(e) => {
                return Some(Read {
                    settings: None,
                    problem: Some(format!("settings.json을 읽지 못했습니다. {e}")),
                });
            }
        };
        if bytes == self.held {
            return None;
        }
        self.held = bytes;
        Some(read(&self.held))
    }

    /// The file for the user to edit, also when something in it is wrong. It may have been deleted.
    pub fn file_to_edit(&mut self, settings: &Settings) -> Result<PathBuf> {
        if !self.file.exists() {
            self.write(settings)?;
        }
        Ok(self.file.clone())
    }

    /// Writes the settings. A file with something wrong in it is copied first.
    pub fn write(&mut self, settings: &Settings) -> Result<()> {
        match std::fs::read(&self.file) {
            Ok(old) if read(&old).problem.is_some() => {
                std::fs::write(self.file.with_extension("json.bad"), old)?;
            }
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let text = settings.text();
        replace(&self.file, &text)?;
        self.held = text.into_bytes();
        self.write_schema()
    }

    fn write_schema(&self) -> Result<()> {
        let file = self.file.with_file_name(SCHEMA_FILE);
        if std::fs::read(&file).is_ok_and(|held| held == SCHEMA.as_bytes()) {
            return Ok(());
        }
        replace(&file, SCHEMA)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::Step;
    use crate::render::tests::TempDir;

    fn settings(text: &str) -> (Option<Settings>, Option<String>) {
        let Read { settings, problem } = read(text.as_bytes());
        (settings, problem)
    }

    #[test]
    fn the_settings_are_kept() {
        let dir = TempDir::new("settings");
        let file = dir.0.join("new folder").join("settings.json");
        let mut store = Store::open(file.clone());
        let mut chosen = Settings::default();
        let first = store.read().expect("a file to edit");
        assert_eq!(
            (first.settings, first.problem),
            (Some(chosen.clone()), None)
        );
        assert!(store.read().is_none(), "nothing new");
        for theme in Theme::ALL {
            chosen.theme = theme;
            chosen.document.step(Step::Larger);
            chosen.code.default = 10.4;
            chosen.code_font = Some("Font 1".to_owned());
            chosen.word_wrap = !chosen.word_wrap;
            chosen.korean_break = Break::Word;
            store.write(&chosen).unwrap();
            assert!(store.read().is_none(), "written by the app itself");
            let read = Store::open(file.clone()).read().unwrap();
            assert_eq!((read.settings, read.problem), (Some(chosen.clone()), None));
        }
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.starts_with("{\n  \"$schema\": \"./settings.schema.json\",\n"),
            "{text}"
        );
        assert!(text.contains("\"default\": 10.4"), "{text}");
        assert!(text.contains("\"textFont\": null"), "{text}");
        // The user edits the file, with an editor that marks it as UTF-8.
        std::fs::write(&file, "\u{feff}{\"theme\":\"light\"}").unwrap();
        let read = store.read().unwrap();
        assert_eq!(read.settings.unwrap().theme, Theme::Light);
        assert!(!file.with_extension("json.bad").exists());
    }

    #[test]
    fn a_wrong_file_is_reported_and_kept() {
        for (text, name) in [
            ("{\"theme\":3,\"code\":{\"default\":12}}", "theme"),
            ("{\"theme\":\"blue\"}", "theme"),
            ("{\"document\":{\"now\":0}}", "document"),
            ("{\"code\":{\"now\":1e9,\"default\":9}}", "code"),
            ("{\"code\":{\"size\":9}}", "code"),
            ("{\"codeFont\":\"a\\\", b\"}", "codeFont"),
            ("{\"textFont\":\" \"}", "textFont"),
            ("{\"wordWrap\":\"false\"}", "wordWrap"),
            ("{\"koreanLineBreak\":\"line\"}", "koreanLineBreak"),
            ("{\"fontSize\":9}", "fontSize"),
        ] {
            let (settings, problem) = settings(text);
            let problem = problem.expect(text);
            assert!(problem.contains(&format!("({name})")), "{text}: {problem}");
            let settings = settings.expect("the rest is used");
            let code = if text.contains(":12") { 12.0 } else { 9.0 };
            assert_eq!(settings.code, Size::new(code), "{text}");
            assert_eq!(settings.document, Settings::default().document, "{text}");
        }
        for (text, line) in [
            ("", 1),
            ("[]", 1),
            ("{\n\"theme\": \"dark\"\n\"code\": 1}", 3),
        ] {
            let (settings, problem) = settings(text);
            assert_eq!(settings, None);
            let problem = problem.expect(text);
            assert!(
                problem.contains(&format!(" {line}번째")),
                "{text}: {problem}"
            );
        }
        let (settings, problem) = {
            let Read { settings, problem } = read(b"{\n\"theme\": \"\xff\"}");
            (settings, problem.unwrap())
        };
        assert!(
            settings.is_none() && problem.contains(" 2번째"),
            "{problem}"
        );

        let dir = TempDir::new("bad settings");
        let file = dir.0.join("settings.json");
        std::fs::write(&file, "{ mine").unwrap();
        let mut store = Store::open(file.clone());
        assert!(store.read().unwrap().problem.is_some());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ mine");
        store.write(&Settings::default()).unwrap();
        let bad = dir.0.join("settings.json.bad");
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "{ mine");
        // Only a wrong file takes the place of the last wrong one.
        store.write(&Settings::default()).unwrap();
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "{ mine");
    }

    /// The schema and the code that reads the file say the same.
    #[test]
    fn the_schema_is_right() {
        let schema = rune_json::parse_owned(SCHEMA).unwrap();
        let at = |path: &str| {
            let found = path.split('/').try_fold(&schema, |v, name| v.get(name));
            found.unwrap_or_else(|| panic!("{path}")).clone()
        };
        let written = rune_json::parse_owned(&Settings::default().text()).unwrap();
        let names = |v: &Value| -> Vec<String> {
            let items = v.as_object().unwrap().iter();
            items.map(|(name, _)| name.clone()).collect()
        };
        assert_eq!(names(&at("properties")), names(&written));
        assert_eq!(
            names(&at("definitions/size/properties")),
            names(written.get("code").unwrap())
        );
        for name in ["theme", "wordWrap", "koreanLineBreak", "document", "code"] {
            let value = at(&format!("properties/{name}/default"));
            let text = format!("{{\"{name}\":{value}}}");
            assert_eq!(settings(&text), (Some(Settings::default()), None), "{name}");
        }
        assert!(at("definitions/font/default").is_null());
        let ids = |name: &str| -> Vec<String> {
            let ids = at(&format!("properties/{name}/enum"));
            let ids = ids.as_array().unwrap().iter();
            ids.map(|id| id.as_str().unwrap().to_owned()).collect()
        };
        assert_eq!(ids("theme"), Theme::ALL.map(Theme::id));
        assert_eq!(ids("koreanLineBreak"), Break::ALL.map(Break::id));
        let limit = |name| at(&format!("definitions/points/{name}")).as_f64().unwrap() as f32;
        assert_eq!(limit("minimum"), SIZES[0]);
        assert_eq!(limit("maximum"), SIZES[SIZES.len() - 1]);
    }
}
