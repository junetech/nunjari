//! The search bar below the toolbar of a PDF or text file. It takes space only while it is open.

use rune::{El, Icon, Key, KeyEvent, TextEdit, Tx, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

use crate::app::{App, framed, input, search_key};

/// The height of the bar in points.
const HEIGHT: f32 = 36.0;
/// Longer selections are for copying. They do not become the query.
const LONGEST: usize = 200;

/// The search bar of one document.
#[derive(Default)]
pub struct SearchBar {
    /// Kept while the bar is closed, so that F3 can continue the search.
    query: TextEdit,
    open: bool,
}

impl SearchBar {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Return how far the document moves down.
    pub fn open(&mut self) -> f32 {
        let before = self.height();
        self.open = true;
        self.height() - before
    }

    /// Return how far the document moves up.
    pub fn close(&mut self) -> f32 {
        let before = self.height();
        self.open = false;
        // Rune cannot do this once the field is gone, and would focus the field when it returns.
        self.query.focused = false;
        before
    }

    /// The space that the bar takes, in points.
    pub fn height(&self) -> f32 {
        if self.open { HEIGHT } else { 0.0 }
    }

    pub fn query(&self) -> &str {
        &self.query.text
    }

    pub fn field(&mut self) -> &mut TextEdit {
        &mut self.query
    }

    /// Move focus to the field of tab `id`. If part of a line is selected in the document, search
    /// for it. Otherwise, select the last query so that typing replaces it.
    pub fn focus(&mut self, id: u64, selected: Option<&str>, tx: &mut Tx) {
        let usable = |s: &&str| {
            let short = s.chars().nth(LONGEST).is_none();
            short && !s.contains('\n') && !s.is_empty()
        };
        // A double-click also selects the space after the word.
        if let Some(selected) = selected.map(str::trim).filter(usable) {
            self.query.replace_text(selected);
        }
        self.query.set_selection(0, self.query.text.len());
        tx.focus(search_key(id), true);
    }

    /// The bar with `count` inside the field, where a change of its length moves nothing else.
    pub fn view(&self, k: &Kit, id: u64, count: String) -> Option<El> {
        let find = move |forward| move |s: &mut App, tx: &mut Tx| s.find(id, forward, tx);
        let count = text(count)
            .role("status")
            .nowrap()
            .color(k.c.text_muted)
            .on_press(move |_: &mut App, tx: &mut Tx| tx.focus(search_key(id), true));
        let input = input(k, search_key(id), "검색", &self.query, move |s| {
            s.query(id)
        });
        let input = input.on_input_key(move |s: &mut App, key: &KeyEvent, tx: &mut Tx| {
            let enter = key.key == Key::Enter;
            if enter {
                s.find(id, !key.mods.shift, tx);
            }
            enter
        });
        let field = framed(k.c.bg_base, input)
            .gap(8.0)
            .items_center()
            .child(count);
        self.open.then(|| {
            row()
                .role("search")
                .w_full()
                .h(HEIGHT)
                .px(12.0)
                .gap(4.0)
                .items_center()
                .fill(k.c.page)
                .child(field.grow(1.0).shrink().min_w(0.0))
                .child(icon(k, k.glyph.chevron_up, "이전 결과", find(false)))
                .child(icon(k, k.glyph.chevron_down, "다음 결과", find(true)))
                .child(icon(k, k.glyph.close, "검색 닫기", move |s, tx| {
                    s.close_search(id, tx);
                }))
                // Rune calls this unless an input method is composing text.
                .on_key_preview(move |s: &mut App, key: &KeyEvent, tx: &mut Tx| {
                    let escape = key.key == Key::Escape;
                    if escape {
                        s.close_search(id, tx);
                    }
                    escape
                })
        })
    }
}

/// The toolbar button that opens the bar.
pub fn search_button(k: &Kit, id: u64) -> El {
    icon(k, k.glyph.search, "검색", move |s, tx| {
        s.open_search(id, tx);
    })
}

fn icon(
    k: &Kit,
    glyph: &'static Icon,
    help: &'static str,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    IconButton::new(glyph)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .help(help)
        .on_press(press)
        .build(k)
        .key(help)
}
