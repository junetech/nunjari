//! Rewrites the parts of CSS that the renderer does not know: variables, `light-dark()`, `:root`,
//! and rules with conditions. Tells which other properties the renderer would ignore.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use rune_svg::css::color::parse_color;

use super::markup::{Token, attributes, declarations};

/// The text that the values of variables can add to one file. Variables can have other variables
/// in their values, so that a small file could otherwise become very large.
const MOST_ADDED: usize = 16 << 20;

/// What the values of variables are.
struct Variables {
    /// From style sheets and the root element. The first definition counts.
    all: BTreeMap<String, String>,
    /// From the elements around the current one.
    near: Vec<(String, String)>,
    /// How much text can still be added.
    left: Cell<usize>,
}

/// Returns the file with the values of its variables, or `None` if nothing changes, and the names
/// of what cannot be known without a full style engine.
pub fn resolve(text: &str) -> (Option<String>, BTreeSet<&'static str>) {
    let mut unknown = BTreeSet::new();
    let known = ["var(", "light-dark(", ":root", "@media", "@supports"];
    if !known.iter().any(|word| text.contains(word)) {
        return (None, unknown);
    }
    let mut variables = Variables {
        all: BTreeMap::new(),
        near: Vec::new(),
        left: Cell::new(MOST_ADDED),
    };
    // Variables of single elements. A rule in a style sheet can have another value for each.
    let mut inner: BTreeSet<String> = BTreeSet::new();
    let mut has_root = false;
    let mut is_sheet = false;
    for token in Token::all(text) {
        match token {
            Token::Open(tag) => {
                is_sheet = tag.local() == "style" && !tag.is_empty;
                own_variables(tag.attribute("style"), |name, value| {
                    if has_root {
                        inner.insert(name);
                    } else {
                        variables.all.insert(name, value);
                    }
                });
                has_root = true;
            }
            Token::Close(_) => is_sheet = false,
            Token::Text(raw) | Token::Data(raw) if is_sheet => {
                let sheet = without_conditions(raw, &mut unknown);
                own_variables(Some(&sheet), |name, value| {
                    let first = variables.all.entry(name).or_insert_with(|| value.clone());
                    if *first != value {
                        unknown.insert("var()");
                    }
                });
            }
            _ => {}
        }
    }

    let mut out = String::with_capacity(text.len());
    // How many variables there are outside of each open element.
    let mut open: Vec<usize> = Vec::new();
    is_sheet = false;
    for token in Token::all(text) {
        let mut sheet = |raw: &str| {
            let sheet = without_conditions(raw, &mut unknown);
            let sheet = sheet.replace("svg:root", ":root").replace(":root", "svg");
            if inner.iter().any(|name| uses(&sheet, name)) {
                unknown.insert("var()");
            }
            variables.expand(&sheet, 0)
        };
        let _ = match token {
            Token::Open(tag) => {
                is_sheet = tag.local() == "style" && !tag.is_empty;
                let outside = variables.near.len();
                own_variables(tag.attribute("style"), |name, value| {
                    variables.near.push((name, value));
                });
                let _ = write!(out, "<{}", tag.name);
                let mut end = 0;
                for (_, value, range) in attributes(tag.attributes) {
                    out.push_str(&tag.attributes[end..range.start]);
                    out.push_str(&variables.expand(value, 0));
                    end = range.end;
                }
                out.push_str(&tag.attributes[end..]);
                if tag.is_empty {
                    variables.near.truncate(outside);
                } else {
                    open.push(outside);
                }
                out.write_str(if tag.is_empty { "/>" } else { ">" })
            }
            Token::Close(name) => {
                is_sheet = false;
                variables.near.truncate(open.pop().unwrap_or(0));
                write!(out, "</{name}>")
            }
            Token::Text(raw) if is_sheet => out.write_str(&sheet(raw)),
            Token::Data(raw) if is_sheet => write!(out, "<![CDATA[{}]]>", sheet(raw)),
            Token::Data(raw) => write!(out, "<![CDATA[{raw}]]>"),
            Token::Text(raw) | Token::Other(raw) => out.write_str(raw),
        };
    }
    (Some(out), unknown)
}

/// Calls `found` with the name and the value of each variable that CSS defines.
fn own_variables(css: Option<&str>, mut found: impl FnMut(String, String)) {
    declarations(css.unwrap_or_default(), |name, value| {
        if name.starts_with("--") {
            found(name.to_owned(), value.to_owned());
        }
        None
    });
}

/// Whether CSS has the variable in a `var()`.
fn uses(css: &str, name: &str) -> bool {
    let starts = css.match_indices("var(").map(|(at, word)| at + word.len());
    starts.into_iter().any(|at| {
        let used = css[at..].split([',', ')']).next().unwrap_or_default();
        used.trim().eq_ignore_ascii_case(name)
    })
}

impl Variables {
    fn value(&self, name: &str) -> Option<&str> {
        let name = name.trim().to_ascii_lowercase();
        let near = self.near.iter().rev().find(|v| v.0 == name).map(|v| &v.1);
        near.or_else(|| self.all.get(&name)).map(String::as_str)
    }

    /// Puts values in the place of `var()` and `light-dark()`. The light one is the first.
    fn expand(&self, css: &str, depth: usize) -> String {
        let mut out = String::with_capacity(css.len());
        let mut rest = css;
        loop {
            let words = ["var(", "light-dark("].into_iter();
            let next = words.filter_map(|word| Some((rest.find(word)?, word)));
            let Some((at, word)) = next.min() else { break };
            let (before, call) = rest.split_at(at);
            let Some(end) = end_of_call(call) else { break };
            let inside = &call[word.len()..end - 1];
            let (first, second) = match top_comma(inside) {
                Some(comma) => (&inside[..comma], Some(&inside[comma + 1..])),
                None => (inside, None),
            };
            let value = match word {
                "var(" => self.value(first).or(second),
                _ => Some(first),
            };
            out.push_str(before);
            let left = self.left.get();
            match value.filter(|v| depth < 8 && v.len() <= left) {
                Some(value) => {
                    self.left.set(left - value.len());
                    out.push_str(&self.expand(value.trim(), depth + 1));
                }
                None => out.push_str(&call[..end]),
            }
            rest = &call[end..];
        }
        out.push_str(rest);
        out
    }
}

/// The end of `name(...)`, after its closing parenthesis.
fn end_of_call(call: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, b) in call.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' if depth <= 1 => return Some(i + 1),
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The first comma that is not inside parentheses.
fn top_comma(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    text.bytes().position(|b| {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        b == b',' && depth == 0
    })
}

/// Leaves out `@media` and `@supports`, as the renderer does. `unknown` gets their names unless
/// they are for a dark theme, for paper, or for animations.
fn without_conditions(css: &str, unknown: &mut BTreeSet<&'static str>) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    loop {
        let words = ["@media", "@supports"].into_iter();
        let next = words.filter_map(|word| Some((rest.find(word)?, word)));
        let Some((at, word)) = next.min() else { break };
        out.push_str(&rest[..at]);
        let rule = &rest[at..];
        let Some(start) = rule.find('{') else {
            rest = "";
            break;
        };
        let mut depth = 0usize;
        let end = rule[start..].bytes().position(|b| {
            match b {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0
        });
        let harmless = ["dark", "print", "reduced-motion"];
        if !harmless.iter().any(|w| rule[..start].contains(w)) {
            unknown.insert(word);
        }
        rest = end.map_or("", |end| &rule[start + end + 1..]);
    }
    out.push_str(rest);
    out
}

/// Selectors that the renderer does not know and that still change how a picture looks.
pub fn unknown_selectors(css: &str) -> impl Iterator<Item = &'static str> {
    let names = [":nth-", ":not(", ":is(", ":where(", ":has("];
    names.into_iter().filter(|name| css.contains(name))
}

/// The name of a property that the renderer ignores although it changes the picture.
pub fn ignored(name: &str, value: &str, is_css: bool) -> Option<&'static str> {
    let value = value.split('!').next().unwrap_or_default();
    let value = value.trim().to_ascii_lowercase();
    let value = value.as_str();
    if ["", "none", "inherit", "initial", "unset", "revert"].contains(&value) {
        return None;
    }
    let is_link = value.starts_with("url(");
    let is_colour = || parse_color(value, [0; 4]).is_some();
    let (name, is_drawn) = match name {
        "fill" => ("fill", is_link || is_colour()),
        "stroke" => ("stroke", is_link || is_colour()),
        "color" => ("color", is_colour()),
        "stop-color" => ("stop-color", is_colour()),
        "flood-color" => ("flood-color", is_colour()),
        "clip-path" => ("clip-path", is_link),
        "mask" => ("mask", is_link),
        "text-decoration" | "text-decoration-line" => ("text-decoration", false),
        "text-transform" => ("text-transform", false),
        "baseline-shift" => (
            "baseline-shift",
            ["baseline", "0", "0px", "0%"].contains(&value),
        ),
        "writing-mode" => (
            "writing-mode",
            value.starts_with("lr") || value == "horizontal-tb",
        ),
        // These are drawn only as attributes.
        "transform" if is_css => ("transform", false),
        "r" if is_css => ("r", false),
        "rx" | "ry" if is_css => ("rx", false),
        "cx" | "cy" if is_css => ("cx", false),
        "x" | "y" if is_css => ("x", false),
        "d" if is_css => ("d", false),
        "textLength" => ("textLength", false),
        "pathLength" => ("pathLength", false),
        _ => return None,
    };
    (!is_drawn).then_some(name)
}

/// The colour behind the picture that CSS asks for. `Err` if it cannot be read, such as an image.
pub fn background(css: &str) -> Result<Option<[u8; 4]>, ()> {
    let mut found = Ok(None);
    declarations(css, |name, value| {
        if matches!(name, "background" | "background-color") {
            let value = value.split('!').next().unwrap_or_default().trim();
            found = match value.to_ascii_lowercase().as_str() {
                "none" | "inherit" | "initial" | "unset" => Ok(None),
                _ => parse_color(value, [0, 0, 0, 255]).map(Some).ok_or(()),
            };
        }
        None
    });
    found
}

/// Puts a colour behind straight RGBA8 pixels.
pub fn put_behind(rgba: &mut [u8], behind: [u8; 4]) {
    let base = u32::from(behind[3]);
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let above = u32::from(pixel[3]);
        if above == 255 {
            continue;
        }
        let below = ((255 - above) * base + 127) / 255;
        let all = above + below;
        for (c, b) in pixel.iter_mut().zip(behind).take(3) {
            let sum = u32::from(*c) * above + u32::from(b) * below;
            *c = (sum + all / 2).checked_div(all).unwrap_or(0) as u8;
        }
        pixel[3] = all as u8;
    }
}
