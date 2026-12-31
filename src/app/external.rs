//! Confirm a document's link destination before opening the browser or mail app.

use rune::{
    Direction, El, Key, KeyEvent, PointerButton, PointerEvent, ScrollSpec, Tx, col, row, text,
};
use rune_kit::Kit;

use super::{App, Panel, button};
use crate::language;
use crate::look::scroll_bar;
use crate::markdown::percent_encode;

/// Keys for the scrollable address and the initially focused button.
const ADDRESS: &str = "external-address";
const CANCEL: &str = "external-cancel";

/// Match Rune's double-tap tolerance in window points.
const SAME_PLACE: f32 = 40.0;

/// The program that opens the address.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Opener {
    Browser,
    Mail,
}

/// The dialog has its own copy of the address, so an update of the document cannot change it.
pub(super) struct External {
    /// Each dialog in the window has its own ID, so a result cannot reach a later dialog.
    id: u64,
    opener: Opener,
    /// The dialog shows, copies and opens this address. A mail address has no `mailto:`.
    address: String,
    state: State,
    /// The click that opened the dialog, or a later click that repeats it.
    last_click: Option<Click>,
    /// Whether the latest pointer press continues the click sequence that opened the dialog.
    is_repeated: bool,
}

/// A click that can be the first one of a double click.
struct Click {
    /// Rune frame time in seconds.
    at: f64,
    /// Position in the window, or `None` if Rune does not know it.
    place: Option<(f32, f32)>,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Asking,
    /// Wait for the result of a request to open the address. The user can only close the dialog.
    Opening,
    /// Wait for the clipboard to accept or reject the copy.
    Copying,
    NotOpened,
    NotCopied,
}

impl Opener {
    fn problem(self) -> &'static str {
        match self {
            Opener::Browser => language::browser_not_opened(),
            Opener::Mail => language::mail_not_opened(),
        }
    }
}

impl External {
    fn is_waiting(&self) -> bool {
        matches!(self.state, State::Opening | State::Copying)
    }

    /// Check for a repeated click on pointer down. The user might hold the second
    /// press past the double-click interval before releasing the button.
    fn compare_press(&mut self, press: &PointerEvent, tx: &Tx) {
        let place = (press.window_x, press.window_y);
        self.is_repeated = self.last_click.take().is_some_and(|last| {
            let is_near = |(x, y): (f32, f32)| (place.0 - x).hypot(place.1 - y) <= SAME_PLACE;
            tx.clock() - last.at <= tx.double_click_interval() && last.place.is_none_or(is_near)
        });
        // A third click can follow the second one, but a click at another place starts anew.
        self.last_click = self.is_repeated.then(|| Click {
            at: tx.clock(),
            place: Some(place),
        });
    }

    /// The address as Windows receives it.
    fn uri(&self) -> String {
        // Escape a character such as `?` or `%`, because it has another meaning in a mail link.
        let keep = |c: char| c.is_ascii_alphanumeric() || "!$'*+-._~@".contains(c);
        match self.opener {
            Opener::Browser => self.address.clone(),
            Opener::Mail => format!("mailto:{}", percent_encode(&self.address, keep)),
        }
    }

    pub fn view(&self, k: &Kit) -> El {
        let (title, open) = match self.opener {
            Opener::Browser => (language::ask_browser(), language::open_browser()),
            Opener::Mail => (language::ask_mail(), language::open_mail()),
        };
        let problem = match self.state {
            State::Asking | State::Opening | State::Copying => None,
            State::NotOpened => Some(self.opener.problem()),
            State::NotCopied => Some(language::address_not_copied()),
        };
        let choice = |key: &'static str, label, choose: fn(&mut App, &mut Tx)| {
            button(k, label, label).key(key).press_on_return().on_press(
                move |s: &mut App, tx: &mut Tx| {
                    // A button can appear below the pointer during a double click on the link.
                    // Rune counts the clicks on each element separately.
                    let is_repeated = match tx.press_clicks() {
                        // The keyboard or a screen reader.
                        0 => false,
                        1 => matches!(&s.panel, Some(Panel::External(asked)) if asked.is_repeated),
                        _ => true,
                    };
                    if !is_repeated {
                        choose(s, tx);
                    }
                },
            )
        };
        let address = text(self.address.as_str()).wrap_anywhere();
        let address = col()
            .key(ADDRESS)
            .w_full()
            .max_h(200.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(address.dir(Direction::Ltr).color(k.c.text_base));
        let problem = problem.map(|p| {
            let shown = text(p).color(k.c.text_base);
            shown.key("external-problem").role("alert")
        });
        let panel = col()
            .key("external")
            .role("dialog")
            .label(title)
            .w(480.0)
            .max_w_full()
            .padding(16.0)
            .gap(8.0)
            .radius(8.0)
            .fill(k.c.bg_base)
            .modal_tx(false, App::choose_nothing)
            .on_any_press(
                |s: &mut App, button: PointerButton, press: PointerEvent, tx: &mut Tx| {
                    if let Some(Panel::External(asked)) = &mut s.panel
                        && button == PointerButton::Primary
                    {
                        asked.compare_press(&press, tx);
                    }
                },
            )
            // The buttons have the focus, so these keys do not reach the address otherwise.
            .on_key(|_: &mut App, key: &KeyEvent, tx: &mut Tx| {
                let pages = match key.key {
                    Key::PageUp => -1,
                    Key::PageDown => 1,
                    _ => return false,
                };
                tx.scroll_page(ADDRESS, pages);
                true
            })
            .child(
                text(title)
                    .key("external-title")
                    .font(k.ty.body_medium)
                    .color(k.c.text_base),
            )
            .child(scroll_bar(address, k))
            .children(problem)
            .child(
                row()
                    .key("external-choices")
                    .gap(8.0)
                    .flex_wrap()
                    .child(choice("external-open", open, App::open_external))
                    .child(choice(
                        "external-copy",
                        language::copy_address(),
                        App::copy_external,
                    ))
                    .child(choice(CANCEL, language::cancel(), App::choose_nothing)),
            );
        col()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .items_center()
            .px(12.0)
            .pt(48.0)
            .child(k.elevate(panel, &k.elevation.floating))
    }
}

impl App {
    /// Show the address and wait for the user's choice.
    pub(super) fn ask_external(&mut self, opener: Opener, address: String, tx: &mut Tx) {
        if self.panel.is_some() {
            return;
        }
        // A message about an earlier link does not belong to this address.
        self.notice = None;
        let id = self.next_id;
        self.next_id += 1;
        // Keyboard activation cannot start a double click. Menu actions supply no pointer
        // position, so only the time interval is available for the next click.
        let place = tx.press_point().map(|p| (p.window_x, p.window_y));
        let last_click = (!tx.by_keys()).then(|| Click {
            at: tx.clock(),
            place,
        });
        self.panel = Some(Panel::External(External {
            id,
            opener,
            address,
            state: State::Asking,
            last_click,
            is_repeated: false,
        }));
        tx.focus(CANCEL, true);
    }

    fn open_external(&mut self, tx: &mut Tx) {
        let Some(Panel::External(asked)) = &mut self.panel else {
            return;
        };
        if asked.is_waiting() {
            return;
        }
        let id = asked.id;
        // This function writes no address to the log if the program does not start.
        let started = tx.open_url_redacted_then(&asked.uri(), move |s: &mut App, result, _| {
            let Some(asked) = s.waiting(id, State::Opening) else {
                return;
            };
            match result {
                Ok(()) => s.close_panel(),
                // Keep the dialog so that the user can copy the address.
                Err(_) => asked.state = State::NotOpened,
            }
        });
        asked.state = match started {
            Ok(()) => State::Opening,
            Err(_) => State::NotOpened,
        };
    }

    fn copy_external(&mut self, tx: &mut Tx) {
        let Some(Panel::External(asked)) = &mut self.panel else {
            return;
        };
        if asked.is_waiting() {
            return;
        }
        let id = asked.id;
        asked.state = State::Copying;
        tx.copy_then(asked.address.clone(), move |s: &mut App, result, _| {
            let Some(asked) = s.waiting(id, State::Copying) else {
                return;
            };
            match result {
                Ok(()) => {
                    s.close_panel();
                    s.notice = Some(language::address_copied().to_owned());
                }
                Err(_) => asked.state = State::NotCopied,
            }
        });
    }

    /// Match the request to its dialog, even if the user has reopened the same link.
    fn waiting(&mut self, id: u64, state: State) -> Option<&mut External> {
        match &mut self.panel {
            Some(Panel::External(asked)) if asked.id == id && asked.state == state => Some(asked),
            _ => None,
        }
    }
}
