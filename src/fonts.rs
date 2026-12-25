//! Preview and select a body or code font by name.

use std::borrow::Cow;

use rune::El;
use rune::text::{family_maps, installed_families};
use rune_kit::Kit;

use crate::choice::{About, Choice, find};

/// An empty name selects the default font.
const DEFAULT: &str = "";
/// Rune uses the first installed font in this list for code.
const CODE: [&str; 3] = ["Cascadia Mono", "Consolas", "Courier New"];
/// The Korean names of the fonts that come with Windows. Rune knows only the English ones.
const KOREAN: [(&str, &str); 9] = [
    ("Malgun Gothic", "맑은 고딕"),
    ("Batang", "바탕"),
    ("BatangChe", "바탕체"),
    ("Dotum", "돋움"),
    ("DotumChe", "돋움체"),
    ("Gulim", "굴림"),
    ("GulimChe", "굴림체"),
    ("Gungsuh", "궁서"),
    ("GungsuhChe", "궁서체"),
];

static FOR_TEXT: About = About {
    title: "본문 글꼴",
    asks: "글꼴 이름",
    rows: 8,
    label: |font| (name(font).into_owned(), beside(font, "Inter")),
};
static FOR_CODE: About = About {
    title: "코드 글꼴",
    asks: "글꼴 이름",
    rows: 8,
    label: |font| {
        let installed = |name: &&str| installed_families().iter().any(|f| f.name() == *name);
        let own = CODE.into_iter().find(installed).unwrap_or_default();
        (name(font).into_owned(), beside(font, own))
    },
};

fn name(font: &str) -> Cow<'_, str> {
    if font == DEFAULT {
        return "기본값".into();
    }
    match KOREAN.iter().find(|(name, _)| *name == font) {
        Some((_, korean)) => format!("{korean} ({font})").into(),
        None => font.into(),
    }
}

/// Return the default font name or a note about missing Hangul support.
fn beside(font: &str, own: &str) -> String {
    match font {
        DEFAULT => own.to_owned(),
        // Rune uses a fallback font for missing glyphs.
        _ if family_maps(font, '가') == Some(false) => "한글 없음".to_owned(),
        _ => String::new(),
    }
}

/// The name of the font that is set, for the menu.
pub fn shown(font: Option<&str>) -> Cow<'_, str> {
    name(font.unwrap_or(DEFAULT))
}

pub struct Fonts {
    /// True for the code font picker and false for the body font picker.
    pub code: bool,
    /// The font in use before the picker opened.
    pub was: Option<String>,
    pub list: Choice,
    /// Every font that can be chosen.
    all: Vec<String>,
}

impl Fonts {
    pub fn new(code: bool, now: Option<String>) -> Self {
        let installed = installed_families().iter();
        let fonts = installed.filter(|f| f.monospace() || !code);
        let all = std::iter::once(DEFAULT).chain(fonts.map(|f| f.name()));
        let mut fonts = Fonts {
            code,
            was: now,
            list: Choice::new(if code { &FOR_CODE } else { &FOR_TEXT }),
            all: all.map(str::to_owned).collect(),
        };
        fonts.search();
        fonts
    }

    /// Searches for a new query, and chooses the best match.
    pub fn search(&mut self) {
        let query = &self.list.query.text;
        // For an empty query, select the original font.
        let was = query.trim().is_empty().then_some(self.was.as_deref());
        let found = find(&self.all, query, name);
        self.list.show(found, was.map(|w| w.unwrap_or(DEFAULT)));
    }

    /// Return the selected font, or the original font if no name matches.
    pub fn chosen(&self) -> Option<String> {
        match self.list.chosen() {
            Some(font) => (font != DEFAULT).then(|| font.to_owned()),
            None => self.was.clone(),
        }
    }

    pub fn view(&self, k: &Kit, dark: bool) -> El {
        let note = match self.list.is_empty() {
            true => "검색어와 일치하는 글꼴이 없습니다.",
            false => {
                "선택한 글꼴을 바로 미리 볼 수 있습니다. Enter를 누르면 저장하고 Esc를 누르면 취소합니다."
            }
        };
        self.list.view(Some(note.to_owned()), k, dark)
    }
}
