/// Replace comments with whitespace so invalid tokens such as 1/**/2 stay invalid.
/// Only ASCII delimiters are used for slicing. Leave strings to the JSON parser.
pub(crate) fn uncomment(text: &str) -> Option<String> {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(['"', '/']) {
        result.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with("//") {
            rest = &rest[rest.find(['\r', '\n']).unwrap_or(rest.len())..];
        } else if let Some(body) = rest.strip_prefix("/*") {
            rest = &body[body.find("*/")? + 2..];
        } else if rest.starts_with('"') {
            let mut chars = rest[1..].chars();
            loop {
                match chars.next()? {
                    '\\' => {
                        chars.next()?;
                    }
                    '"' => break,
                    _ => {}
                }
            }
            result.push_str(&rest[..rest.len() - chars.as_str().len()]);
            rest = chars.as_str();
            continue;
        } else {
            return None;
        }
        result.push(' ');
    }
    result.push_str(rest);
    Some(result)
}
