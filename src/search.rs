//! The PDF and text viewers reserve space below the toolbar only when the search bar is open.

use rune::{El, Icon, Key, KeyEvent, TextEdit, Tx, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

use crate::app::{App, framed, input, search_key};
use crate::language;

/// The height of the bar in points.
const HEIGHT: f32 = 36.0;
/// Maximum number of characters in a selection that can replace the query.
const LONGEST: usize = 200;

/// Each document tab has its own search bar.
#[derive(Default)]
pub struct SearchBar {
    /// Keep the query after the bar closes so F3 can resume the search.
    query: TextEdit,
    open: bool,
}

impl SearchBar {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open the bar and return the height it adds, in points.
    pub fn open(&mut self) -> f32 {
        let before = self.height();
        self.open = true;
        self.height() - before
    }

    /// Close the bar and return the height it frees, in points.
    pub fn close(&mut self) -> f32 {
        let before = self.height();
        self.open = false;
        // Rune cannot clear focus after the field disappears. Clear it now so F3 keeps
        // focus on the document when the bar reopens.
        self.query.focused = false;
        before
    }

    /// Height in points, or zero when the bar is closed.
    pub fn height(&self) -> f32 {
        if self.open { HEIGHT } else { 0.0 }
    }

    pub fn query(&self) -> &str {
        &self.query.text
    }

    pub fn field(&mut self) -> &mut TextEdit {
        &mut self.query
    }

    /// Focus the search field in tab `id`. Use a short, single-line selection as the query.
    /// Otherwise, keep the previous query. Select the entire query so typing replaces it.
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

    /// Show `count` inside the field so the buttons stay in place as the count changes.
    pub fn view(&self, k: &Kit, id: u64, count: String) -> Option<El> {
        let find = move |forward| move |s: &mut App, tx: &mut Tx| s.find(id, forward, tx);
        let count = text(count)
            .role("status")
            .nowrap()
            .color(k.c.text_muted)
            .on_press(move |_: &mut App, tx: &mut Tx| tx.focus(search_key(id), true));
        let input = input(
            k,
            search_key(id),
            language::search(),
            &self.query,
            move |s| s.query(id),
        );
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
                .child(icon(
                    k,
                    k.glyph.chevron_up,
                    language::previous_match(),
                    find(false),
                ))
                .child(icon(
                    k,
                    k.glyph.chevron_down,
                    language::next_match(),
                    find(true),
                ))
                .child(icon(
                    k,
                    k.glyph.close,
                    language::close_search(),
                    move |s, tx| {
                        s.close_search(id, tx);
                    },
                ))
                // Rune skips this handler during text composition.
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
    icon(k, k.glyph.search, language::search(), move |s, tx| {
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
