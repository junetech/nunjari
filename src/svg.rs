//! Draws SVG files with the SVG renderer of Rune.
//!
//! The renderer draws a run of text with one font and does not look for another one if a letter is
//! missing. It also ignores the `font` shorthand and uses only the first position of a list, both
//! of which Matplotlib writes. It turns circles into curves with an error of up to 0.25 units of
//! the file, so that small ones are not round when they are enlarged. [`prepare`] rewrites both
//! before the renderer reads them, and [`css::resolve`] does so for the variables of style sheets.
//!
//! Nothing outside the file is read, and scripts do not run.

mod css;
mod markup;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rune::text::family_coverage;
use rune::text::fonts::system_fonts::{direct_write, installed_family_files};
use rune::{ImageLimits, probe_raster, raster_rgba_contain};
use rune_svg::xml::{AspectAlign, PreserveAspectRatio, ViewBox, view_box_transform};
use rune_svg::{CompiledSvg, DecodedRaster, FontSet, RenderOptions, SvgError, SvgOptions};

use markup::{Tag, Token, attributes, units};

/// The renderer accepts at most this many pixels on each side.
pub const MAX_SIDE: u32 = 4096;
/// The renderer accepts files of up to this many bytes.
const MOST_BYTES: usize = 32 << 20;
/// The element for HTML inside a picture.
const HTML: &str = "foreignObject";
/// Fonts for the generic names, and for text whose fonts are not installed.
const SANS: &str = "Arial";
const SERIF: &str = "Times New Roman";
const MONO: &str = "Consolas";
/// Fonts that come with Windows, for letters that the fonts of the file do not have.
const SUBSTITUTES: [&str; 12] = [
    "Malgun Gothic",
    "Segoe UI",
    "Cambria Math",
    "Segoe UI Symbol",
    "Yu Gothic",
    "Microsoft YaHei",
    "Microsoft JhengHei",
    "Segoe UI Historic",
    "Nirmala UI",
    "Leelawadee UI",
    "Ebrima",
    "Segoe UI Emoji",
];

/// What the picture lacks or shows in another way than a browser does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lacks {
    /// Images and other files outside this one.
    pub files: usize,
    /// Images inside this file that cannot be read.
    pub images: usize,
    /// Text without shapes, such as text in an SVG file inside this one.
    pub text: bool,
    /// Letters without a font.
    pub letters: BTreeSet<char>,
    /// HTML inside the picture. Only its text is shown.
    pub html: bool,
    /// Text along a curve, which is shown on a straight line.
    pub curved: bool,
    /// Animations, which stay at their first state.
    pub animated: bool,
    pub scripts: bool,
    /// Fonts inside the file. Installed fonts are used in their place.
    pub fonts: bool,
    /// Names from CSS that the renderer does not know.
    pub names: BTreeSet<&'static str>,
}

/// An SVG file that has been read and can be drawn at any size.
pub struct Drawing {
    compiled: CompiledSvg,
    /// Its own size in CSS pixels.
    pub size: (f32, f32),
    view_box: Option<(ViewBox, PreserveAspectRatio)>,
    /// Whether a part of it can be drawn. Otherwise lengths relative to the size of the picture
    /// would change.
    pub has_parts: bool,
    /// The colour behind the picture.
    background: Option<[u8; 4]>,
    pub lacks: Lacks,
}

impl Drawing {
    pub fn new(text: &str) -> Result<Self, String> {
        let (resolved, unknown) = css::resolve(text);
        let text = resolved.as_deref().unwrap_or(text);
        let mut scan = Scan::new(text);
        scan.lacks.names.extend(unknown);
        let (prepared, fonts, letters) = prepare(text, &scan);
        let broken = Arc::new(AtomicUsize::new(0));
        let options = options(fonts, broken.clone());
        let source = prepared.as_deref().unwrap_or(text);
        let compiled = rune_svg::compile_svg(source.as_bytes(), &options).map_err(problem)?;
        let dropped_text = compiled.has_dropped_text();
        let [width, height] = compiled.intrinsic_size();
        let usable = |side: f32| side.is_finite() && side > 0.0;
        if !usable(width) || !usable(height) {
            return Err("SVG has no size".to_owned());
        }
        Ok(Drawing {
            compiled,
            size: (width, height),
            view_box: scan.view_box,
            has_parts: !scan.relative_paint,
            background: scan.background,
            lacks: Lacks {
                letters,
                images: scan.lacks.images + broken.load(Ordering::Relaxed),
                text: dropped_text,
                ..scan.lacks
            },
        })
    }

    /// Draws `part` (left, top, width, height) of the picture, in pixels of the whole picture at
    /// `grid` pixels. Returns straight RGBA8, top row first.
    pub fn draw(&self, grid: (u32, u32), part: [u32; 4]) -> Result<Vec<u8>, String> {
        let [x, y, w, h] = part;
        let whole = part == [0, 0, grid.0, grid.1];
        let options = RenderOptions {
            target_px: [w, h],
            view_box_override: (!whole).then(|| {
                // One scale for both axes. Otherwise the rounded size of `grid` would shift parts.
                let scale = match self.size.0 >= self.size.1 {
                    true => grid.0 as f32 / self.size.0,
                    false => grid.1 as f32 / self.size.1,
                };
                self.in_view_box([x, y, w, h].map(|v| v as f32 / scale))
            }),
            ..RenderOptions::default()
        };
        let (_, _, mut rgba) = self.compiled.render_rgba(&options).map_err(problem)?;
        if let Some(colour) = self.background {
            css::put_behind(&mut rgba, colour);
        }
        Ok(rgba)
    }

    /// Converts an area from CSS pixels to the units inside the picture.
    fn in_view_box(&self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        let Some((view_box, ratio)) = self.view_box else {
            return [x, y, w, h];
        };
        let to = view_box_transform(view_box, 0.0, 0.0, self.size.0, self.size.1, ratio);
        [(x - to.x) / to.xx, (y - to.y) / to.yy, w / to.xx, h / to.yy]
    }
}

/// Unpacks an SVGZ file.
pub fn unzip(data: &[u8]) -> Result<Vec<u8>, String> {
    rune_svg::limits::decompress_svgz(data, MOST_BYTES).map_err(problem)
}

fn problem(e: SvgError) -> String {
    e.0.into_string()
}

/// `broken` counts the images inside the file that cannot be read.
fn options(fonts: Option<Arc<FontSet>>, broken: Arc<AtomicUsize>) -> SvgOptions {
    SvgOptions {
        raster_header_check: Some(Arc::new(|_, data| {
            let info = probe_raster(data, ImageLimits::new()).map_err(|e| SvgError::new(e.0))?;
            Ok((info.encoded_size[0], info.encoded_size[1]))
        })),
        raster_decode: Some(Arc::new(move |_, data| {
            let limits = ImageLimits::new().with_first_frame_only(true);
            let decoded = raster_rgba_contain(data, u32::MAX, u32::MAX, limits).ok();
            broken.fetch_add(usize::from(decoded.is_none()), Ordering::Relaxed);
            Ok(decoded.map(|(width, height, rgba)| DecodedRaster {
                width,
                height,
                rgba,
            }))
        })),
        fonts,
        ..SvgOptions::default()
    }
}

/// What has to be known about a file before its text can be rewritten.
#[derive(Default)]
struct Scan {
    /// The file has text to draw.
    has_text: bool,
    /// The values of `font-family` in style sheets, where it is unknown which text they are for.
    sheet_fonts: Vec<String>,
    /// All style sheets.
    sheets: String,
    /// Text can be bold or italic.
    has_styles: bool,
    view_box: Option<(ViewBox, PreserveAspectRatio)>,
    /// A gradient has lengths relative to the size of the picture.
    relative_paint: bool,
    /// The file has circles, ellipses or round corners.
    has_round: bool,
    /// Elements that style sheets name. They have to keep their names.
    named: BTreeSet<&'static str>,
    background: Option<[u8; 4]>,
    lacks: Lacks,
}

impl Scan {
    fn new(text: &str) -> Self {
        let mut scan = Scan::default();
        let mut open: Vec<&str> = Vec::new();
        let mut has_root = false;
        for token in Token::all(text) {
            let within = |names: &[&str]| open.iter().any(|o| names.contains(o));
            match token {
                Token::Open(tag) => {
                    let name = tag.local();
                    if !has_root && name == "svg" {
                        has_root = true;
                        scan.view_box = view_box(&tag);
                        scan.look_behind(tag.attribute("style").unwrap_or_default());
                    }
                    scan.look_at(&tag, open.last() == Some(&"switch"));
                    if !within(&[HTML]) {
                        scan.look_for_ignored(&tag);
                    }
                    if !tag.is_empty {
                        open.push(name);
                    }
                }
                Token::Close(name) => {
                    if let Some(at) = open.iter().rposition(|o| *o == markup::local(name)) {
                        open.truncate(at);
                    }
                }
                Token::Text(raw) | Token::Data(raw) if within(&["style"]) => {
                    scan.has_styles |= has_styles(raw);
                    markup::declarations(raw, |name, value| {
                        match name {
                            "font-family" => scan.sheet_fonts.push(value.to_owned()),
                            "font" => scan.sheet_fonts.extend(shorthand(value).map(|f| f.family)),
                            _ => scan.lacks.names.extend(css::ignored(name, value, true)),
                        }
                        None
                    });
                    scan.lacks.names.extend(css::unknown_selectors(raw));
                    scan.sheets.push_str(raw);
                    let words = raw.split(|c: char| !c.is_ascii_alphanumeric());
                    let round = |word| ["circle", "ellipse"].into_iter().find(|n| *n == word);
                    scan.named.extend(words.filter_map(round));
                    scan.lacks.fonts |= raw.contains("@font-face");
                    scan.lacks.animated |= raw.contains("@keyframes");
                    scan.lacks.files += raw.matches("@import").count();
                }
                Token::Text(_) | Token::Data(_) => {}
                Token::Other(raw) => {
                    scan.lacks.files += usize::from(raw.starts_with("<?xml-stylesheet"));
                }
            }
        }
        // Only HTML has other elements with a background.
        if scan.background.is_none() && !scan.lacks.html {
            let sheets = std::mem::take(&mut scan.sheets);
            scan.look_behind(&sheets);
        }
        scan
    }

    fn look_behind(&mut self, css: &str) {
        match css::background(css) {
            Ok(colour) => self.background = colour,
            Err(()) => _ = self.lacks.names.insert("background"),
        }
    }

    fn look_for_ignored(&mut self, tag: &Tag) {
        for (name, value, _) in attributes(tag.attributes) {
            if name == "style" {
                markup::declarations(value, |name, value| {
                    self.lacks.names.extend(css::ignored(name, value, true));
                    None
                });
            } else {
                self.lacks.names.extend(css::ignored(name, value, false));
            }
        }
    }

    fn look_at(&mut self, tag: &Tag, in_switch: bool) {
        match tag.local() {
            "text" | "tref" => self.has_text = true,
            "circle" | "ellipse" => self.has_round = true,
            "rect" => self.has_round |= tag.attribute("rx").or(tag.attribute("ry")).is_some(),
            // The other children of `switch` replace the HTML.
            HTML if in_switch => {}
            HTML => {
                self.has_text = true;
                self.lacks.html = true;
            }
            "textPath" => self.lacks.curved = true,
            "script" => self.lacks.scripts = true,
            "animate" | "animateMotion" | "animateTransform" | "set" => self.lacks.animated = true,
            "linearGradient" | "radialGradient" => {
                let of = |name| tag.attribute(name);
                let positions = ["x1", "y1", "x2", "y2", "cx", "cy", "r", "fx", "fy"];
                let relative = positions
                    .iter()
                    .any(|p| of(p).is_some_and(|v| v.contains('%')));
                // Without a value the end of a gradient is at 100%.
                let end = if tag.local() == "linearGradient" {
                    "x2"
                } else {
                    "r"
                };
                self.relative_paint |= of("gradientUnits") == Some("userSpaceOnUse")
                    && (relative || of(end).is_none());
            }
            _ => {}
        }
        if matches!(tag.local(), "image" | "feImage" | "use")
            && let Some(link) = tag.attribute("href").map(str::trim)
        {
            self.lacks.files += usize::from(!is_inside(link));
            self.lacks.images += usize::from(has_other_format(link));
        }
        self.has_styles |= tag.attribute("font-weight").is_some()
            || tag.attribute("font-style").is_some()
            || tag.attribute("style").is_some_and(has_styles);
    }
}

/// Whether a link leads to a part of the same file.
fn is_inside(link: &str) -> bool {
    let start = link.get(..5).unwrap_or_default();
    link.is_empty() || link.starts_with('#') || start.eq_ignore_ascii_case("data:")
}

/// Whether a link has data in a format that the renderer does not know.
fn has_other_format(link: &str) -> bool {
    let known = ["png", "jpeg", "jpg", "gif", "webp", "svg+xml"];
    let link = link.get(..30).unwrap_or(link).to_ascii_lowercase();
    let format = link.strip_prefix("data:image/");
    format.is_some_and(|f| !known.iter().any(|k| f.starts_with(k)))
}

fn has_styles(css: &str) -> bool {
    ["bold", "italic", "oblique", "font-weight", "font-style"]
        .iter()
        .any(|word| css.contains(word))
}

fn view_box(root: &Tag) -> Option<(ViewBox, PreserveAspectRatio)> {
    let mut numbers = root
        .attribute("viewBox")?
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<f32>().ok().filter(|n| n.is_finite()));
    let mut next = || numbers.next().flatten();
    let (x, y, w, h) = (next()?, next()?, next()?, next()?);
    let ratio = root.attribute("preserveAspectRatio");
    let ratio = ratio.map_or(
        PreserveAspectRatio {
            align: AspectAlign::XMidYMid,
            slice: false,
        },
        PreserveAspectRatio::parse,
    );
    (w > 0.0 && h > 0.0).then_some((ViewBox { x, y, w, h }, ratio))
}

/// The parts of the `font` shorthand that the renderer knows by themselves.
#[derive(Debug, PartialEq)]
struct Shorthand {
    style: &'static str,
    weight: String,
    size: String,
    family: String,
}

/// Reads `italic bold 12px/1.5 "A font", serif`.
fn shorthand(value: &str) -> Option<Shorthand> {
    let mut rest = value.trim();
    let mut font = Shorthand {
        style: "normal",
        weight: "normal".to_owned(),
        size: String::new(),
        family: String::new(),
    };
    loop {
        let end = rest.find(char::is_whitespace)?;
        let (word, after) = rest.split_at(end);
        rest = after.trim_start();
        let is_number = word.bytes().all(|b| b.is_ascii_digit());
        match word {
            "italic" => font.style = "italic",
            "oblique" => font.style = "oblique",
            "bold" | "bolder" | "lighter" => font.weight = word.to_owned(),
            _ if is_number => font.weight = word.to_owned(),
            _ if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') => {
                font.size = word.split('/').next()?.to_owned();
                // The height of a line can follow after a space.
                if let Some(height) = rest.strip_prefix('/') {
                    rest = height.trim_start().split_once(char::is_whitespace)?.1;
                }
                font.family = rest.trim().to_owned();
                return (!font.family.is_empty()).then_some(font);
            }
            // `normal`, `small-caps`, and the names of widths.
            _ => {}
        }
    }
}

/// Chooses installed fonts for the text of one file.
struct Fonts {
    /// Whether a font is installed.
    known: BTreeMap<String, bool>,
    /// The fonts that style sheets use.
    sheet: Vec<String>,
    /// The fonts to load.
    used: BTreeSet<String>,
    covered: BTreeMap<(String, char), bool>,
    missing: BTreeSet<char>,
    /// Text can be bold or italic.
    has_styles: bool,
}

impl Fonts {
    fn new(scan: &Scan) -> Self {
        let mut fonts = Fonts {
            known: BTreeMap::new(),
            sheet: Vec::new(),
            used: BTreeSet::from([SANS.to_owned()]),
            covered: BTreeMap::new(),
            missing: BTreeSet::new(),
            has_styles: scan.has_styles,
        };
        fonts.sheet = (scan.sheet_fonts.iter())
            .map(|value| fonts.choose(value))
            .collect();
        fonts
    }

    fn is_usable(&mut self, family: &str) -> bool {
        if let Some(&known) = self.known.get(family) {
            return known;
        }
        // A character that ends the value of the style would break the file.
        let plain = !family.contains(['"', '\'', '<', '&', ';', '{', '}', ',']);
        let usable = plain && family_coverage(family, &[]).is_some();
        self.known.insert(family.to_owned(), usable);
        usable
    }

    /// The first installed font of a `font-family` value.
    fn choose(&mut self, value: &str) -> String {
        for name in value.split(',') {
            let name = name.replace("&quot;", "").replace("&apos;", "");
            let name = name.trim().trim_matches(['"', '\'']).trim();
            let name = match name.to_ascii_lowercase().as_str() {
                "" => continue,
                "serif" | "ui-serif" | "times" => SERIF,
                "monospace" | "ui-monospace" => MONO,
                "courier" => "Courier New",
                "helvetica" => "Arial",
                "sans-serif" | "system-ui" | "ui-sans-serif" | "ui-rounded" => SANS,
                _ => name,
            };
            if self.is_usable(name) {
                self.used.insert(name.to_owned());
                return name.to_owned();
            }
        }
        SANS.to_owned()
    }

    fn has(&mut self, family: &str, letter: char) -> bool {
        let key = (family.to_owned(), letter);
        *(self.covered.entry(key)).or_insert_with(|| family_coverage(family, &[letter]) == Some(1))
    }

    /// Whether text where the file asks for `family` can be drawn as it is. With style sheets
    /// every font that they use has to have the letters.
    fn is_enough(&mut self, letters: &[char], family: &str) -> bool {
        let sheet = self.sheet.clone();
        let mut fonts = std::iter::once(family).chain(sheet.iter().map(String::as_str));
        fonts.all(|f| letters.iter().all(|&c| self.has(f, c)))
    }

    /// The first of `families` that has all letters.
    fn find(&mut self, letters: &[char], families: &[&str]) -> Option<String> {
        let mut families = families.iter();
        let found = families.find(|f| letters.iter().all(|&c| self.has(f, c)))?;
        self.used.insert((*found).to_owned());
        Some((*found).to_owned())
    }

    /// Reads the font files. The fonts are needed only until the text has become shapes.
    fn load(&self) -> Arc<FontSet> {
        let mut set = FontSet::new();
        let mut read = BTreeSet::new();
        for family in &self.used {
            let regular = direct_write::default_face_path_and_index(family).map(|(path, _)| path);
            let others = match self.has_styles {
                true => installed_family_files(family),
                false => Vec::new(),
            };
            for path in regular.into_iter().chain(others) {
                if read.insert(path.clone())
                    && let Ok(bytes) = std::fs::read(&path)
                {
                    // The set refuses a font that exceeds its limit. The regular ones come first.
                    let _ = set.add_font_bytes(bytes);
                }
            }
        }
        set.set_fallback_family(SANS);
        // Lookups keep the list of installed fonts in memory for this thread.
        direct_write::rest();
        Arc::new(set)
    }
}

/// Whether a font has to have this character.
fn needs_font(c: char) -> bool {
    !(c.is_whitespace() || c.is_control() || joins(c))
}

/// Characters that change or join the letter before them.
fn joins(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
}

/// The attributes that give a circle or an ellipse the shape of a path. `None` if a length has a
/// unit.
fn round_path(tag: &Tag) -> Option<String> {
    let number = |name: &str| -> Option<f64> {
        let value = tag.attribute(name).unwrap_or("0").trim();
        let value = value.strip_suffix("px").unwrap_or(value);
        value.parse().ok().filter(|v: &f64| v.is_finite())
    };
    let (rx, ry) = match tag.local() {
        "circle" => (number("r")?, number("r")?),
        _ => (number("rx")?, number("ry")?),
    };
    let (x, y) = (number("cx")?, number("cy")?);
    let is_round = rx > 0.0 && ry > 0.0 && tag.attribute("d").is_none();
    let arc = format!("A{rx} {ry} 0 0 1");
    let (left, right) = (x - rx, x + rx);
    is_round.then(|| format!(" d=\"M{right} {y}{arc} {left} {y}{arc} {right} {y}Z\""))
}

/// The renderer draws round corners exactly only if their width and height differ. Returns the
/// attribute to set, and its value.
fn round_corners(tag: &Tag) -> Option<(&'static str, String)> {
    let of = |name| {
        tag.attribute(name)
            .and_then(|v| v.trim().parse::<f32>().ok())
    };
    let (name, radius) = match (tag.attribute("rx"), tag.attribute("ry")) {
        (Some(_), None) => ("ry", of("rx")?),
        (None, Some(_)) => ("rx", of("ry")?),
        (Some(_), Some(_)) => ("ry", of("rx").filter(|&rx| Some(rx) == of("ry"))?),
        (None, None) => return None,
    };
    // Smaller, because half of the size is the largest radius.
    (radius > 0.01).then(|| (name, (radius * 0.9999 - 2e-5).to_string()))
}

/// Rewrites a file so that the renderer draws all of its text and exact circles, and reads the
/// fonts for it. Returns `None` in place of a file that needs no change, and the letters that no
/// font has.
fn prepare(text: &str, scan: &Scan) -> (Option<String>, Option<Arc<FontSet>>, BTreeSet<char>) {
    if !scan.has_text && !scan.has_round {
        return (None, None, BTreeSet::new());
    }
    let mut fonts = Fonts::new(scan);
    let mut writer = Writer {
        out: String::with_capacity(text.len() + text.len() / 8),
        fonts: &mut fonts,
        scan,
        open: Vec::new(),
        skipped: 0,
    };
    for token in Token::all(text) {
        writer.write(token);
    }
    let out = writer.out;
    let set = scan.has_text.then(|| fonts.load());
    (Some(out), set, fonts.missing)
}

/// An element that has not ended.
struct Open<'a> {
    name: &'a str,
    /// It has become a path.
    is_path: bool,
    /// The font of its text.
    family: String,
    /// Positions for each letter of its text.
    places: Option<Places<'a>>,
}

/// Lists of positions in the attributes `x`, `y`, `dx` and `dy`.
struct Places<'a> {
    lists: Vec<(&'static str, Vec<&'a str>)>,
    /// How many letters have been placed.
    used: usize,
}

impl<'a> Places<'a> {
    fn of(tag: &Tag<'a>) -> Option<Self> {
        let mut lists = Vec::new();
        for name in ["x", "y", "dx", "dy"] {
            let value = tag.attribute(name).unwrap_or_default();
            let split = value.split(|c: char| c == ',' || c.is_ascii_whitespace());
            let list: Vec<&str> = split.filter(|v| !v.is_empty()).collect();
            if list.len() > 1 {
                lists.push((name, list));
            }
        }
        (!lists.is_empty()).then_some(Places { lists, used: 0 })
    }

    /// The attributes for the next letter.
    fn next(&mut self) -> String {
        let mut attributes = String::new();
        for (name, list) in &self.lists {
            if let Some(value) = list.get(self.used) {
                let _ = write!(attributes, " {name}=\"{value}\"");
            }
        }
        self.used += 1;
        attributes
    }
}

struct Writer<'a, 'f> {
    out: String,
    fonts: &'f mut Fonts,
    scan: &'f Scan,
    open: Vec<Open<'a>>,
    /// How many elements are open inside an element that is left out.
    skipped: usize,
}

impl<'a> Writer<'a, '_> {
    fn write(&mut self, token: Token<'a>) {
        if self.skipped > 0 {
            match token {
                Token::Open(tag) if !tag.is_empty => self.skipped += 1,
                Token::Close(_) => self.skipped -= 1,
                _ => {}
            }
            return;
        }
        match token {
            Token::Open(tag) => self.start(tag),
            Token::Close(name) => {
                let at = self.open.iter().rposition(|o| o.name == name);
                let is_path = at.is_some_and(|at| self.open[at].is_path);
                self.open.truncate(at.unwrap_or(self.open.len()));
                let prefix = markup::prefix(name);
                let _ = match markup::local(name) {
                    // Words of two paragraphs are apart.
                    _ if self.is_within(HTML) => write!(self.out, " "),
                    HTML => write!(self.out, "</{prefix}text></{prefix}g>"),
                    _ if is_path => write!(self.out, "</{prefix}path>"),
                    _ => write!(self.out, "</{name}>"),
                };
            }
            // A style sheet or a script of the HTML.
            Token::Text(_) | Token::Data(_) if self.is_within(HTML) && !self.is_drawn() => {}
            Token::Text(raw) if self.is_within("style") => {
                let css = self.with_fonts(raw);
                self.out.push_str(&css);
            }
            Token::Data(raw) if self.is_within("style") => {
                let css = self.with_fonts(raw);
                let _ = write!(self.out, "<![CDATA[{css}]]>");
            }
            Token::Text(raw) if self.is_drawn() => self.letters(raw, false),
            Token::Data(raw) if self.is_drawn() => self.letters(raw, true),
            Token::Data(raw) => {
                let _ = write!(self.out, "<![CDATA[{raw}]]>");
            }
            Token::Text(raw) | Token::Other(raw) => self.out.push_str(raw),
        }
    }

    fn is_within(&self, name: &str) -> bool {
        self.open.iter().any(|o| markup::local(o.name) == name)
    }

    /// Whether text at this place is drawn letter by letter.
    fn is_drawn(&self) -> bool {
        let is_within_any = |names: &[&str]| names.iter().any(|name| self.is_within(name));
        is_within_any(&["text", HTML]) && !is_within_any(&["title", "desc", "style", "script"])
    }

    /// Writes the start of a line of text in the place of HTML.
    fn start_html(&mut self, tag: &Tag) {
        let of = |name| tag.attribute(name).unwrap_or("0");
        let (prefix, x, y) = (tag.prefix(), of("x"), of("y"));
        let attributes = tag.attributes;
        // The colour of HTML is `color`. What style sheets say about text is not for HTML.
        let style = "fill:currentColor;stroke:none;text-anchor:start;dominant-baseline:auto";
        let _ = write!(
            self.out,
            "<{prefix}g{attributes}><{prefix}text x=\"{x}\" y=\"{y}\" dy=\"1em\" style=\"{style}\">"
        );
    }

    fn start(&mut self, tag: Tag<'a>) {
        let parent = self.open.last();
        if tag.local() == HTML && parent.is_some_and(|p| markup::local(p.name) == "switch") {
            // draw.io puts text or an image for programs without HTML next to it.
            self.skipped = usize::from(!tag.is_empty);
            return;
        }
        let mut family = parent.map_or_else(String::new, |p| p.family.clone());
        if self.is_within(HTML) || tag.local() == HTML {
            if !self.is_within(HTML) && !tag.is_empty {
                self.start_html(&tag);
            }
            if !tag.is_empty {
                self.open.push(Open {
                    name: tag.name,
                    is_path: false,
                    family,
                    places: None,
                });
            }
            return;
        }
        let mut end = 0;
        let local = tag.local();
        let path = match local {
            "circle" | "ellipse" if !self.scan.named.contains(local) => round_path(&tag),
            _ => None,
        };
        let mut corners = (local == "rect").then(|| round_corners(&tag)).flatten();
        let is_path = path.is_some();
        let _ = match path {
            Some(path) => write!(self.out, "<{}path{path}", tag.prefix()),
            None => write!(self.out, "<{}", tag.name),
        };
        for (name, value, range) in attributes(tag.attributes) {
            let new = match name {
                "font-family" => {
                    family = self.fonts.choose(value);
                    Some(family.clone())
                }
                "style" => {
                    let new = self.with_fonts(value);
                    markup::declarations(&new, |name, value| {
                        if name == "font-family" {
                            family = value.trim().to_owned();
                        }
                        None
                    });
                    (new != value).then_some(new)
                }
                _ => corners.take_if(|c| c.0 == name).map(|c| c.1),
            };
            if let Some(new) = new {
                self.out.push_str(&tag.attributes[end..range.start]);
                self.out.push_str(&new);
                end = range.end;
            }
        }
        self.out.push_str(&tag.attributes[end..]);
        if let Some((name, value)) = corners {
            let _ = write!(self.out, " {name}=\"{value}\"");
        }
        self.out.push_str(if tag.is_empty { "/>" } else { ">" });
        if !tag.is_empty {
            let is_text = matches!(tag.local(), "text" | "tspan");
            self.open.push(Open {
                name: tag.name,
                is_path,
                family,
                places: is_text.then(|| Places::of(&tag)).flatten(),
            });
        }
    }

    /// Replaces the fonts in CSS declarations by installed ones, and the `font` shorthand by the
    /// properties that the renderer knows.
    fn with_fonts(&mut self, css: &str) -> String {
        markup::declarations(css, |name, value| match name {
            "font-family" => Some(format!("font-family:{}", self.fonts.choose(value))),
            "font" => {
                let font = shorthand(value)?;
                let family = self.fonts.choose(&font.family);
                Some(format!(
                    "font-style:{};font-weight:{};font-size:{};font-family:{family}",
                    font.style, font.weight, font.size
                ))
            }
            _ => None,
        })
    }

    /// Writes text. Letters that the font does not have get another font.
    fn letters(&mut self, raw: &str, is_data: bool) {
        let family = self.open.last().map(|o| o.family.clone());
        let family = family.filter(|f| !f.is_empty());
        let family = family.unwrap_or_else(|| SANS.to_owned());
        let units: Vec<(char, String)> = units(raw, is_data).collect();
        let prefix = markup::prefix(self.open.last().map_or("", |o| o.name));
        if self.open.iter().any(|o| o.places.is_some()) {
            for (letter, raw) in units {
                let places = self.open.iter_mut().rev().find_map(|o| o.places.as_mut());
                let place = places.map(Places::next).unwrap_or_default();
                let font = self.font_of(letter, &family);
                self.span(prefix, &place, font.as_deref(), &raw);
            }
            return;
        }
        let letters: Vec<char> = units
            .iter()
            .map(|u| u.0)
            .filter(|&c| needs_font(c))
            .collect();
        let is_enough = self.fonts.is_enough(&letters, &family);
        // Where the file asks for no font in particular, one font for the whole text looks better
        // than two. These have both upright and bold letters.
        let is_free = self.fonts.sheet.is_empty() && family == SANS && !is_enough;
        let one = is_free
            .then(|| self.fonts.find(&letters, &SUBSTITUTES[..2]))
            .flatten();
        if is_enough || one.is_some() {
            let all: String = units.into_iter().map(|u| u.1).collect();
            return self.span(prefix, "", one.as_deref(), &all);
        }
        let mut run = (None, String::new());
        for (letter, raw) in units {
            let font = match needs_font(letter) {
                true => self.font_of(letter, &family),
                false => run.0.clone(),
            };
            if font != run.0 {
                let (font, raw) = std::mem::take(&mut run);
                self.span(prefix, "", font.as_deref(), &raw);
            }
            run.0 = font;
            run.1.push_str(&raw);
        }
        self.span(prefix, "", run.0.as_deref(), &run.1);
    }

    /// The font for a letter if the font in use does not have it.
    fn font_of(&mut self, letter: char, family: &str) -> Option<String> {
        if !needs_font(letter) || self.fonts.is_enough(&[letter], family) {
            return None;
        }
        // A style sheet can ask for another font than `family`, which has the letter then.
        let sheet = self.fonts.sheet.clone();
        let sheet = sheet.iter().map(String::as_str);
        let families: Vec<&str> = (std::iter::once(family).chain(sheet))
            .chain(SUBSTITUTES)
            .collect();
        let font = self.fonts.find(&[letter], &families);
        if font.is_none() {
            self.fonts.missing.insert(letter);
        }
        font
    }

    fn span(&mut self, prefix: &str, place: &str, font: Option<&str>, raw: &str) {
        if raw.is_empty() {
            return;
        }
        if place.is_empty() && font.is_none() {
            return self.out.push_str(raw);
        }
        let style = font.map(|f| format!(" style=\"font-family:{f}\""));
        let style = style.unwrap_or_default();
        let _ = write!(
            self.out,
            "<{prefix}tspan{place}{style}>{raw}</{prefix}tspan>"
        );
    }
}

#[cfg(test)]
#[path = "svg_tests.rs"]
pub mod tests;
