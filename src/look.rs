//! How the window looks: themes, sizes of text, fonts and scroll bars.

use rune::{ColorScheme, El, FontSmoothing};
use rune_kit::{Kit, ScrollBar, ScrollBarStyle};

/// The fonts for text and for code that Rune has by itself. It draws Korean text in Malgun Gothic
/// then.
pub const FONTS: (&str, &str) = ("Inter", "ui-monospace");
/// ClearType, unless it is off in Windows. It follows the hints of Malgun Gothic, which Rune's own
/// way of drawing gets wrong at 14 px: the stroke of `받` leaves its place.
pub const SMOOTHING: FontSmoothing = FontSmoothing::ClearType;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Theme {
    /// As Windows is set, also when that changes.
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    /// The name in the file of the settings.
    pub fn id(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::System => "시스템 설정 따르기",
            Theme::Light => "밝게",
            Theme::Dark => "어둡게",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Theme::ALL.into_iter().find(|t| t.id() == id)
    }

    /// For the title bar and the menus, which Windows draws.
    pub fn scheme(self) -> ColorScheme {
        match self {
            Theme::System => ColorScheme::System,
            Theme::Light => ColorScheme::Light,
            Theme::Dark => ColorScheme::Dark,
        }
    }

    pub fn is_dark(self, system: bool) -> bool {
        match self {
            Theme::System => system,
            Theme::Light => false,
            Theme::Dark => true,
        }
    }
}

/// Where a line of Korean text can end, besides at a space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Break {
    /// Only inside a word that does not fit in a line.
    Word,
    /// Between any two syllables, as Rune does by itself.
    Letter,
}

impl Break {
    pub const ALL: [Break; 2] = [Break::Word, Break::Letter];

    /// The name in the file of the settings.
    pub fn id(self) -> &'static str {
        match self {
            Break::Word => "word",
            Break::Letter => "letter",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Break::Word => "어절",
            Break::Letter => "글자",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Break::ALL.into_iter().find(|b| b.id() == id)
    }
}

/// The sizes of text in points: those of Microsoft Office up to 26, without 10 and 11. These differ
/// from 10.5 by less than a pixel, which a turn of the wheel should not be spent on.
pub const SIZES: [f32; 11] = [
    8.0, 9.0, 10.5, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0,
];
/// Points of the screen for a point of a font.
const PER_POINT: f32 = 96.0 / 72.0;

/// A change of size, by a key, a button or the wheel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Larger,
    Smaller,
    /// Back to the size that the user starts from.
    Reset,
}

/// The size of text in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub now: f32,
    pub default: f32,
}

impl Size {
    pub const fn new(points: f32) -> Self {
        Size {
            now: points,
            default: points,
        }
    }

    pub fn step(&mut self, step: Step) {
        let next = match step {
            Step::Larger => SIZES.into_iter().find(|&s| s > self.now),
            Step::Smaller => SIZES.into_iter().rev().find(|&s| s < self.now),
            Step::Reset => Some(self.default),
        };
        self.now = next.unwrap_or(self.now);
    }
}

/// `k` with its text in proportion, so that text that `k` draws `from` points of the screen large
/// has the size `to`.
pub fn sized(k: &Kit, from: f32, to: f32) -> Kit {
    k.with_text_scale(to * PER_POINT / from)
}

/// Always shown while there is something to scroll to, in a colour that stands out from every
/// background of the window.
pub fn scroll_style(k: &Kit) -> ScrollBarStyle {
    ScrollBarStyle::from_kit(k)
        .thumb(k.c.text_faint)
        .thumb_hover(k.c.text_muted)
        .width(8.0)
        .always_visible()
}

/// `viewport` with its scroll bar.
pub fn scroll_bar(viewport: El, k: &Kit) -> El {
    viewport.scroll_bar_styled(scroll_style(k))
}

/// `viewport` with both of its scroll bars.
pub fn scroll_bars(viewport: El, k: &Kit) -> El {
    let style = scroll_style(k);
    viewport.scroll_bars_xy_styled(style, style.horizontal())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    /// 3 is what WCAG 2.1 asks of the parts of a control (success criterion 1.4.11).
    #[test]
    fn scroll_bars_stand_out() {
        for dark in [false, true] {
            let k = Kit::neutral(dark);
            for back in [k.c.bg_base, k.c.bg_deep, k.c.page] {
                for thumb in [k.c.text_faint, k.c.text_muted] {
                    let thumb = rune_kit::over(thumb, back).luminance() + 0.05;
                    let back = back.luminance() + 0.05;
                    let ratio = thumb.max(back) / thumb.min(back);
                    assert!(ratio >= 3.0, "dark: {dark}, {ratio:.2}");
                }
            }
        }
    }

    #[test]
    fn sizes_go_up_and_down_and_back() {
        let mut size = Size::new(10.5);
        let mut seen = Vec::new();
        for _ in 0..20 {
            size.step(Step::Larger);
            seen.push(size.now);
        }
        assert_eq!(seen[..3], [12.0, 14.0, 16.0]);
        assert_eq!(size.now, 26.0);
        for _ in 0..20 {
            size.step(Step::Smaller);
        }
        assert_eq!(size.now, 8.0);
        size.step(Step::Reset);
        assert_eq!(size.now, 10.5);
        // A size of the user's own, from the file.
        size.now = 11.0;
        size.step(Step::Smaller);
        assert_eq!(size.now, 10.5);
    }

    /// The largest size must not reach the limit of `with_text_scale`.
    #[test]
    fn text_has_the_size_asked_for() {
        let k = Kit::neutral(false);
        for points in SIZES {
            for px in [k.ty.body.size, k.ty.mono.size, crate::changes::FONT] {
                let drawn = px * sized(&k, px, points).text_scale();
                assert!((drawn - points * 96.0 / 72.0).abs() < 0.01, "{points}");
            }
        }
        let default = Settings::default();
        let px = |points: f32| points * 96.0 / 72.0;
        assert_eq!(px(default.document.default), k.ty.body.size);
        assert_eq!(px(default.code.default), k.ty.mono.size);
    }
}
