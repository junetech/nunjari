//! Splits SVG files into tags and text, and style sheets into declarations. The parts together are
//! the whole file, so that unchanged parts can be written back as they were.
//!
//! A file with errors ends in one part with the rest of it. The renderer tells what is wrong.

use std::ops::Range;

/// The start of an element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tag<'a> {
    /// With the prefix of its namespace.
    pub name: &'a str,
    /// Everything between the name and the end of the tag.
    pub attributes: &'a str,
    /// It ends with `/>`.
    pub is_empty: bool,
}

impl<'a> Tag<'a> {
    pub fn local(&self) -> &'a str {
        local(self.name)
    }

    pub fn prefix(&self) -> &'a str {
        prefix(self.name)
    }

    /// The value of an attribute, whatever the prefix of its name is.
    pub fn attribute(&self, name: &str) -> Option<&'a str> {
        attributes(self.attributes)
            .find(|a| local(a.0) == name)
            .map(|a| a.1)
    }
}

/// A name without the prefix of its namespace.
pub fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// The prefix of a name such as `svg:text`, with its colon.
pub fn prefix(name: &str) -> &str {
    &name[..name.len() - local(name).len()]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Token<'a> {
    Open(Tag<'a>),
    Close(&'a str),
    Text(&'a str),
    /// The contents of a `CDATA` section.
    Data(&'a str),
    /// Comments, instructions, the document type, and anything that cannot be read.
    Other(&'a str),
}

impl<'a> Token<'a> {
    pub fn all(text: &'a str) -> impl Iterator<Item = Token<'a>> {
        let mut rest = text;
        std::iter::from_fn(move || {
            if rest.is_empty() {
                return None;
            }
            let (token, length) = first(rest).unwrap_or((Token::Other(rest), rest.len()));
            rest = &rest[length..];
            Some(token)
        })
    }
}

/// The first part of `text` and its length.
fn first(text: &str) -> Option<(Token<'_>, usize)> {
    if !text.starts_with('<') {
        let end = text.find('<').unwrap_or(text.len());
        return Some((Token::Text(&text[..end]), end));
    }
    let until = |end: &str| Some(text.find(end)? + end.len());
    if text.starts_with("<!--") {
        let end = until("-->")?;
        return Some((Token::Other(&text[..end]), end));
    }
    if let Some(data) = text.strip_prefix("<![CDATA[") {
        let end = data.find("]]>")?;
        return Some((Token::Data(&data[..end]), "<![CDATA[".len() + end + 3));
    }
    if text.starts_with("<?") {
        let end = until("?>")?;
        return Some((Token::Other(&text[..end]), end));
    }
    if text.starts_with("<!") {
        let end = end_of(text, true)?;
        return Some((Token::Other(&text[..end]), end));
    }
    let end = end_of(text, false)?;
    let inside = &text[1..end - 1];
    if let Some(name) = inside.strip_prefix('/') {
        return Some((Token::Close(name.trim_end()), end));
    }
    let is_empty = inside.ends_with('/');
    let inside = inside.strip_suffix('/').unwrap_or(inside);
    let name = inside
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(inside.len());
    let (name, attributes) = inside.split_at(name);
    Some((
        Token::Open(Tag {
            name,
            attributes,
            is_empty,
        }),
        end,
    ))
}

/// The end of a tag, after its `>`. Values in quotes can have that character. The document type
/// can also have declarations in brackets.
fn end_of(text: &str, is_type: bool) -> Option<usize> {
    let mut quote = None;
    let mut brackets = 0usize;
    for (i, b) in text.bytes().enumerate() {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'[') if is_type => brackets += 1,
            (None, b']') if is_type => brackets = brackets.saturating_sub(1),
            (None, b'>') if brackets == 0 => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// The names and values of attributes, and where each value is.
pub fn attributes(text: &str) -> impl Iterator<Item = (&str, &str, Range<usize>)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let equals = at + text[at..].find('=')?;
        let name = text[at..equals].trim();
        let start = equals + 1 + text[equals + 1..].find(['"', '\''])?;
        let quote = text.as_bytes()[start] as char;
        let end = start + 1 + text[start + 1..].find(quote)?;
        at = end + 1;
        let range = start + 1..end;
        Some((name, &text[range.clone()], range))
    })
}

/// Calls `change` with the name and the value of each CSS declaration, and returns the CSS with
/// the declarations that it changed.
pub fn declarations(css: &str, mut change: impl FnMut(&str, &str) -> Option<String>) -> String {
    let mut out = String::with_capacity(css.len());
    let mut start = 0;
    let mut quote = None;
    let mut colon = None;
    let mut written = 0;
    let bytes = css.as_bytes();
    let mut i = 0;
    while i <= bytes.len() {
        let b = bytes.get(i).copied();
        match (quote, b) {
            (Some(q), Some(b)) => {
                if b == q {
                    quote = None;
                }
            }
            (None, Some(b'/')) if bytes.get(i + 1) == Some(&b'*') => {
                let end = css[i + 2..].find("*/").map(|e| i + 2 + e + 2);
                i = end.unwrap_or(bytes.len());
                // A comment before a declaration is not a part of its name.
                if colon.is_none() {
                    start = i;
                }
                continue;
            }
            (None, Some(b @ (b'"' | b'\''))) => quote = Some(b),
            (None, Some(b'{')) => (start, colon) = (i + 1, None),
            (None, Some(b':')) if colon.is_none() => colon = Some(i),
            // `&quot;` in an attribute is a quotation mark, and its semicolon ends nothing.
            (None, Some(b';')) if ends_entity(&css[start..i]) => {}
            (None, Some(b';' | b'}') | None) | (Some(_), None) => {
                if let Some(colon) = colon.take() {
                    let name = css[start..colon].trim().to_ascii_lowercase();
                    let value = css[colon + 1..i].trim();
                    if let Some(new) = change(&name, value) {
                        out.push_str(&css[written..start]);
                        out.push_str(&new);
                        written = i;
                    }
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push_str(&css[written..]);
    out
}

/// Whether the text ends in a character reference that lacks its semicolon.
fn ends_entity(text: &str) -> bool {
    let start = text.rfind('&').map(|at| &text[at + 1..]);
    start.is_some_and(|name| {
        let name = name.strip_prefix('#').unwrap_or(name);
        !name.is_empty() && name.len() <= 8 && name.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// The characters of text, each with the way to write it. An unknown entity counts as a space, so
/// that no font is needed for it.
pub fn units(raw: &str, is_data: bool) -> impl Iterator<Item = (char, String)> {
    let mut rest = raw;
    std::iter::from_fn(move || {
        let c = rest.chars().next()?;
        let end = rest.find(';').filter(|&end| ends_entity(&rest[..end]));
        if let Some(end) = end.filter(|_| c == '&' && !is_data) {
            let (written, after) = rest.split_at(end + 1);
            rest = after;
            return Some((entity(&written[1..end]).unwrap_or(' '), written.to_owned()));
        }
        rest = &rest[c.len_utf8()..];
        let written = match c {
            '&' if is_data => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            c => c.to_string(),
        };
        Some((c, written))
    })
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let hex = number.strip_prefix(['x', 'X']);
        let code = hex.map_or_else(|| number.parse(), |hex| u32::from_str_radix(hex, 16));
        return code.ok().and_then(char::from_u32);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_of_a_file_are_the_file() {
        let file = "<?xml version=\"1.0\"?>\n<!DOCTYPE svg [<!ENTITY a \">\">]>\n<!-- <g> -->\
            <svg a='>' b=\"1\"><g/><t x = '2' >a &lt; b<![CDATA[1 < 2]]></t ></svg>";
        let tokens: Vec<Token> = Token::all(file).collect();
        let tag = |name, attributes, is_empty| {
            Token::Open(Tag {
                name,
                attributes,
                is_empty,
            })
        };
        assert_eq!(
            tokens,
            [
                Token::Other("<?xml version=\"1.0\"?>"),
                Token::Text("\n"),
                Token::Other("<!DOCTYPE svg [<!ENTITY a \">\">]>"),
                Token::Text("\n"),
                Token::Other("<!-- <g> -->"),
                tag("svg", " a='>' b=\"1\"", false),
                tag("g", "", true),
                tag("t", " x = '2' ", false),
                Token::Text("a &lt; b"),
                Token::Data("1 < 2"),
                Token::Close("t"),
                Token::Close("svg"),
            ]
        );
        // A file that is still being written.
        for end in 0..file.len() {
            let _ = Token::all(&file[..end]).count();
        }
    }

    #[test]
    fn attributes_keep_their_places() {
        let text = " a='1' xlink:href = \"#b\"\n c=\"\"";
        let all: Vec<_> = attributes(text).map(|(n, v, r)| (n, v, &text[r])).collect();
        assert_eq!(
            all,
            [("a", "1", "1"), ("xlink:href", "#b", "#b"), ("c", "", "")]
        );
        assert_eq!(attributes(" a b='1").count(), 0);
    }

    #[test]
    fn declarations_are_changed_in_place() {
        let css = "/* a: b; */ .a{ font : 1px x; fill:url(#a) } @media b{.c:hover{font:2px 'y;'}}";
        let new = declarations(css, |name, value| {
            (name == "font").then(|| format!("F({value})"))
        });
        assert_eq!(
            new,
            "/* a: b; */ .a{F(1px x); fill:url(#a) } @media b{.c:hover{F(2px 'y;')}}"
        );
        let mut seen = Vec::new();
        let style = "font-family:&quot;A B&quot;, C;fill:red";
        let same = declarations(style, |name, value| {
            seen.push(format!("{name}={value}"));
            None
        });
        assert_eq!(same, style);
        assert_eq!(seen, ["font-family=&quot;A B&quot;, C", "fill=red"]);
    }

    #[test]
    fn letters_are_read_with_the_way_to_write_them() {
        let read = |raw, is_data| {
            let units = units(raw, is_data).map(|(c, raw)| format!("{c}{raw}"));
            units.collect::<Vec<_>>().join("|")
        };
        assert_eq!(read("가&#xac00;&amp;", false), "가가|가&#xac00;|&&amp;");
        assert_eq!(read("a & b", false), "aa|  |&&|  |bb");
        assert_eq!(read("&lt;<", true), "&&amp;|ll|tt|;;|<&lt;");
        assert_eq!(read("&unknown;", false), " &unknown;");
    }
}
