//! Page placement in device pixels, so that rendered pages map 1:1 to the screen.

/// Space around and between pages, in points.
const MARGIN: f32 = 12.0;
/// Screen points per PDF point at 100%.
const POINTS_PER_PT: f32 = 96.0 / 72.0;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 5.0;
/// Available zoom levels, as percentages.
pub const ZOOMS: [u16; 17] = [
    25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500,
];
/// The renderer takes page sizes up to `u16::MAX / 128 * 128` pixels.
const MAX_PIXELS: f32 = 65_408.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    FitWidth,
    /// 1.0 is 100%.
    Factor(f32),
}

/// A page rectangle in device pixels, relative to the scrolled content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub pages: Vec<PageRect>,
    /// Content size in device pixels.
    pub width: u32,
    pub height: u32,
    /// Current zoom factor. A value of 1.0 means 100%.
    pub factor: f32,
    /// Device pixels per point.
    pub scale: f32,
}

/// A position in the document that survives a change of zoom, window size or page sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub page: usize,
    pub fraction: f32,
}

impl Layout {
    /// Places pages of `sizes` (PDF points) in a viewport `viewport_w` points wide.
    pub fn new(sizes: &[(f32, f32)], zoom: Zoom, viewport_w: f32, scale: f32) -> Self {
        let widest = sizes.iter().map(|s| s.0).fold(1.0, f32::max);
        let factor = match zoom {
            Zoom::FitWidth => (viewport_w - 2.0 * MARGIN).max(1.0) / (widest * POINTS_PER_PT),
            Zoom::Factor(f) => f,
        }
        .clamp(MIN_ZOOM, MAX_ZOOM);
        let margin = (MARGIN * scale).round() as u32;
        let px = |pt: f32| {
            (pt * factor * POINTS_PER_PT * scale)
                .round()
                .clamp(1.0, MAX_PIXELS) as u32
        };
        let width = (px(widest) + 2 * margin).max((viewport_w * scale).floor() as u32);
        let mut y = margin;
        let pages = sizes
            .iter()
            .map(|&(w, h)| {
                let (w, h) = (px(w), px(h));
                let rect = PageRect {
                    x: width.saturating_sub(w) / 2,
                    y,
                    w,
                    h,
                };
                y += h + margin;
                rect
            })
            .collect();
        Layout {
            pages,
            width,
            height: y,
            factor,
            scale,
        }
    }

    /// The pages that intersect the viewport at `top` (points), `height` points tall.
    pub fn visible(&self, top: f32, height: f32) -> std::ops::Range<usize> {
        let (top, bottom) = (top * self.scale, (top + height) * self.scale);
        let first = self.pages.partition_point(|p| (p.y + p.h) as f32 <= top);
        let end = self.pages.partition_point(|p| (p.y as f32) < bottom);
        first..end.max(first)
    }

    /// The pages to render: those in `shown`, then the next and the previous page while all the
    /// images together stay within `budget` bytes.
    pub fn wanted(&self, shown: std::ops::Range<usize>, budget: u64) -> Vec<usize> {
        let bytes = |p: &PageRect| u64::from(p.w) * u64::from(p.h) * 4;
        let mut total: u64 = self.pages[shown.clone()].iter().map(bytes).sum();
        let mut wanted: Vec<usize> = shown.clone().collect();
        for page in [shown.end, shown.start.wrapping_sub(1)] {
            if let Some(rect) = self.pages.get(page)
                && total + bytes(rect) <= budget
            {
                total += bytes(rect);
                wanted.push(page);
            }
        }
        wanted
    }

    /// The page at the middle of the viewport.
    pub fn current(&self, top: f32, height: f32) -> usize {
        let middle = (top + height / 2.0) * self.scale;
        self.pages
            .partition_point(|p| ((p.y + p.h) as f32) < middle)
            .min(self.pages.len().saturating_sub(1))
    }

    /// Return the nearest page and the position on it as fractions of its width and height.
    pub fn at(&self, x: f32, y: f32) -> Option<(usize, f32, f32)> {
        let (x, y) = (x * self.scale, y * self.scale);
        let below = self.pages.partition_point(|p| (p.y as f32) <= y);
        let above = below.saturating_sub(1);
        let page = match (self.pages.get(above)?, self.pages.get(below)) {
            (a, Some(b)) if y - (a.y + a.h) as f32 > b.y as f32 - y => below,
            _ => above,
        };
        let r = self.pages[page];
        let part =
            |at: f32, from: u32, size: u32| ((at - from as f32) / size as f32).clamp(0.0, 1.0);
        Some((page, part(x, r.x, r.w), part(y, r.y, r.h)))
    }

    pub fn anchor(&self, top: f32) -> Option<Anchor> {
        let top = top * self.scale;
        let page = self.pages.partition_point(|p| ((p.y + p.h) as f32) < top);
        let rect = self.pages.get(page)?;
        Some(Anchor {
            page,
            fraction: (top - rect.y as f32) / rect.h as f32,
        })
    }

    /// How far `x` (points) is to the right of the middle of the pages, at a zoom of 100%.
    pub fn across(&self, x: f32) -> f32 {
        (x - self.width as f32 / self.scale / 2.0) / self.factor
    }

    /// The opposite of [`Self::across`].
    pub fn right_of_middle(&self, across: f32) -> f32 {
        across * self.factor + self.width as f32 / self.scale / 2.0
    }

    /// The scroll offset in points that shows `anchor` at the top.
    pub fn offset(&self, anchor: Anchor) -> f32 {
        let Some(rect) = self.pages.get(anchor.page).or(self.pages.last()) else {
            return 0.0;
        };
        ((rect.y as f32 + anchor.fraction * rect.h as f32) / self.scale).max(0.0)
    }
}

/// Round the zoom factor to the whole percentage shown on the toolbar.
pub fn percent(factor: f32) -> u16 {
    (factor * 100.0).round() as u16
}

/// Return the next menu level above or below the displayed percentage, if one exists.
/// Compare rounded values so each step changes the number on the toolbar.
pub fn step(factor: f32, up: bool) -> Option<f32> {
    let now = percent(factor);
    let next = if up {
        ZOOMS.into_iter().find(|&z| z > now)
    } else {
        ZOOMS.into_iter().rfind(|&z| z < now)
    };
    next.map(|z| f32::from(z) / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTER: (f32, f32) = (612.0, 792.0);

    #[test]
    fn fit_width_fills_the_viewport_and_leaves_margins() {
        let l = Layout::new(&[LETTER; 3], Zoom::FitWidth, 1000.0, 1.5);
        assert_eq!(l.pages[0].w, 1464);
        assert_eq!(l.pages[0].x, 18);
        assert_eq!(l.width, 1500);
        assert_eq!(l.pages[1].y, l.pages[0].y + l.pages[0].h + 18);
    }

    #[test]
    fn visible_range_and_current_page_follow_the_scroll_offset() {
        let l = Layout::new(&[LETTER; 10], Zoom::Factor(1.0), 1000.0, 1.0);
        assert_eq!(l.visible(0.0, 600.0), 0..1);
        assert_eq!(l.visible(1000.0, 600.0), 0..2);
        assert_eq!(l.visible(1068.0, 600.0), 1..2);
        assert_eq!(l.current(0.0, 600.0), 0);
        assert_eq!(l.current(1000.0, 600.0), 1);
        assert_eq!(l.current(1e9, 600.0), 9);
    }

    #[test]
    fn a_point_is_on_the_closest_page() {
        let l = Layout::new(&[(75.0, 75.0); 3], Zoom::Factor(1.0), 200.0, 1.0);
        assert_eq!((l.pages[1].x, l.pages[1].y), (50, 124));
        assert_eq!(l.at(100.0, 174.0), Some((1, 0.5, 0.5)));
        assert_eq!(l.at(0.0, 117.0), Some((0, 0.0, 1.0)));
        assert_eq!(l.at(900.0, 119.0), Some((1, 1.0, 0.0)));
        assert_eq!(l.at(100.0, -5.0), Some((0, 0.5, 0.0)));
        assert_eq!(l.at(100.0, 1e6), Some((2, 0.5, 1.0)));
        assert_eq!(Layout::default().at(0.0, 0.0), None);
    }

    #[test]
    fn anchor_keeps_the_position_across_zoom() {
        let sizes = [LETTER; 10];
        let a = Layout::new(&sizes, Zoom::Factor(1.0), 1000.0, 1.0);
        let b = Layout::new(&sizes, Zoom::Factor(2.0), 1000.0, 1.0);
        let anchor = a.anchor(3700.0).unwrap();
        let top = b.offset(anchor);
        let back = b.anchor(top).unwrap();
        assert_eq!(back.page, anchor.page);
        assert!((back.fraction - anchor.fraction).abs() < 1e-3);
        assert!((a.offset(anchor) - 3700.0).abs() < 0.01);
    }

    #[test]
    fn a_shorter_document_keeps_the_last_page_in_view() {
        let long = Layout::new(&[LETTER; 10], Zoom::Factor(1.0), 1000.0, 1.0);
        let short = Layout::new(&[LETTER; 2], Zoom::Factor(1.0), 1000.0, 1.0);
        let top = short.offset(long.anchor(9000.0).unwrap());
        assert!(top < short.height as f32);
    }

    #[test]
    fn an_empty_document_has_no_pages() {
        let l = Layout::new(&[], Zoom::FitWidth, 1000.0, 1.0);
        assert!(l.visible(0.0, 600.0).is_empty());
        assert!(l.anchor(0.0).is_none());
    }

    #[test]
    fn a_step_goes_to_the_next_level_of_the_menu() {
        let both = |percent: f32| [false, true].map(|up| step(percent / 100.0, up));
        for levels in ZOOMS.windows(3) {
            let [below, now, above] = [0, 1, 2].map(|i| f32::from(levels[i]) / 100.0);
            assert_eq!(both(now * 100.0), [Some(below), Some(above)]);
        }
        assert_eq!(both(117.0), [Some(1.1), Some(1.25)]);
        // The toolbar shows 110% for both.
        assert_eq!(both(109.6), [Some(1.0), Some(1.25)]);
        assert_eq!(both(110.4), [Some(1.0), Some(1.25)]);
        assert_eq!(both(25.0), [None, Some(0.33)]);
        assert_eq!(both(500.0), [Some(4.0), None]);
    }

    #[test]
    fn neighbours_are_wanted_only_within_the_budget() {
        let l = Layout::new(&[(75.0, 75.0); 4], Zoom::Factor(1.0), 200.0, 1.0);
        let page = 100 * 100 * 4;
        assert_eq!(l.wanted(1..2, 3 * page), [1, 2, 0]);
        assert_eq!(l.wanted(1..2, 2 * page), [1, 2]);
        assert_eq!(l.wanted(1..2, 0), [1]);
        assert_eq!(l.wanted(0..4, 9 * page), [0, 1, 2, 3]);
    }
}
