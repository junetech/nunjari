//! Window appearance, including the theme, fonts, font sizes, and scrollbars.

use rune::{Color, ColorScheme, El, FontSmoothing};
use rune_kit::{Kit, ScrollBar, ScrollBarStyle};

use crate::language;

/// Default font families for body text and code. Rune uses Malgun Gothic for Korean text by
/// default.
pub const FONTS: (&str, &str) = ("Inter", "ui-monospace");
/// Use ClearType when Windows enables it. At 14 px, Rune's default renderer misplaces a stroke in
/// the Malgun Gothic glyph for 받.
pub const SMOOTHING: FontSmoothing = FontSmoothing::ClearType;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Theme {
    /// Follow the Windows theme, including changes while the app runs.
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    /// The value of the theme field in settings.json.
    pub fn id(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::System => language::follow_system(),
            Theme::Light => language::light(),
            Theme::Dark => language::dark(),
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

/// Line break options for Korean text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Break {
    /// Keep Korean words together when they fit on one line.
    Word,
    /// Allow breaks between Hangul syllables. This is the default.
    Letter,
}

impl Break {
    pub const ALL: [Break; 2] = [Break::Word, Break::Letter];

    /// The value of `koreanLineBreak` in `settings.json`.
    pub fn id(self) -> &'static str {
        match self {
            Break::Word => "word",
            Break::Letter => "letter",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Break::Word => language::break_words(),
            Break::Letter => language::break_letters(),
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Break::ALL.into_iter().find(|b| b.id() == id)
    }
}

/// The menu uses the Microsoft Office font sizes up to 26 pt, except 10 and 11 pt. At 100% display
/// scaling, both differ from 10.5 pt by less than one pixel.
pub const SIZES: [f32; 11] = [
    8.0, 9.0, 10.5, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0,
];
/// Logical screen units per typographic point.
const PER_POINT: f32 = 96.0 / 72.0;

/// A change of size, by a key, a button or the wheel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Larger,
    Smaller,
    /// Restore the default font size.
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

/// Scale the kit's text. The input size (`from`) uses logical screen units. The target size (`to`)
/// uses typographic points.
pub fn sized(k: &Kit, from: f32, to: f32) -> Kit {
    k.with_text_scale(to * PER_POINT / from)
}

/// The names of files that only the view of all files has. They open like any other file, so they
/// must stay readable on a selected row too, where the color of notes has too little contrast.
pub fn faded(k: &Kit) -> Color {
    k.c.text_muted.mix(k.c.text_base, 0.15)
}

/// Keep the scrollbar visible whenever the content can scroll. Use a thumb color that contrasts
/// with the background.
pub fn scroll_style(k: &Kit) -> ScrollBarStyle {
    ScrollBarStyle::from_kit(k)
        .thumb(k.c.text_faint)
        .thumb_hover(k.c.text_muted)
        .width(8.0)
        .always_visible()
}

/// The `viewport` and its scrollbar.
pub fn scroll_bar(viewport: El, k: &Kit) -> El {
    viewport.scroll_bar_styled(scroll_style(k))
}

/// The `viewport` with horizontal and vertical scrollbars.
pub fn scroll_bars(viewport: El, k: &Kit) -> El {
    let style = scroll_style(k);
    viewport.scroll_bars_xy_styled(style, style.horizontal())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    /// Check for a contrast ratio of at least 3:1 between the scrollbar thumb and its background.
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

    /// The contrast of body text in WCAG 2.1 is 4.5:1. The two colors must also differ at a glance.
    #[test]
    fn faded_names_are_readable_and_differ_from_the_others() {
        let ratio = |a: Color, b: Color| {
            let (a, b) = (a.luminance() + 0.05, b.luminance() + 0.05);
            a.max(b) / a.min(b)
        };
        for dark in [false, true] {
            let k = Kit::neutral(dark);
            let selected = rune_kit::over(k.selection(), k.c.bg_base);
            for back in [k.c.page, k.c.bg_base, selected] {
                let contrast = ratio(faded(&k), back);
                assert!(contrast >= 4.5, "dark: {dark}, {contrast:.2}");
            }
            let apart = ratio(faded(&k), k.c.text_base);
            assert!(apart >= 1.8, "dark: {dark}, {apart:.2}");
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
        // A custom font size from the settings file.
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
