//! Git pathspecs for ignored files that the project explicitly includes.
use std::io::Read;
use std::path::Path;

use crate::language;

pub(super) const FILE: &str = ".nunjari.jsonc";
/// Bound the file read and SSH transfer before decoding JSON.
pub(super) const LIMIT: usize = 16 * 1024;

pub(super) fn local(top: &Path) -> Result<Vec<String>, &'static str> {
    let path = top.join(FILE);
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Ok(meta) if meta.is_file() => {}
        _ => return Err(language::project_not_read()),
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take((LIMIT + 1) as u64).read_to_end(&mut bytes))
        .map_err(|_| language::project_not_read())?;
    parse(&bytes)
}

/// Replace comments with whitespace so invalid tokens such as 1/**/2 stay invalid.
/// Only ASCII delimiters are used for slicing. Leave strings to the JSON parser.
fn uncomment(text: &str) -> Option<String> {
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

/// Only pass literal arguments with our own magic prefix. Never accept absolute
/// paths, parent traversal, or line breaks (the SSH reply uses one argument per line).
pub(super) fn parse(bytes: &[u8]) -> Result<Vec<String>, &'static str> {
    let invalid = language::invalid_inclusions();
    if bytes.len() > LIMIT {
        return Err(language::project_too_large());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid)?;
    let json = uncomment(text.trim_start_matches('\u{feff}')).ok_or(invalid)?;
    let value = rune_json::parse_owned(&json).map_err(|_| invalid)?;
    let fields = value.as_object().ok_or(invalid)?;
    let mut specs = Vec::new();
    for (key, value) in fields {
        match key.as_str() {
            "$schema" => continue,
            "fileScanInclusions" => {}
            _ => return Err(invalid),
        }
        for item in value.as_array().ok_or(invalid)? {
            let pattern = item.as_str().ok_or(invalid)?;
            if pattern.contains(['\\', ':'])
                || pattern.chars().any(char::is_control)
                || pattern
                    .split('/')
                    .any(|p| matches!(p, "" | "." | "..") || p.eq_ignore_ascii_case(".git"))
            {
                return Err(invalid);
            }
            specs.push(format!(":(top,glob){pattern}"));
        }
    }
    Ok(specs)
}

/// Git reports matches outside the opened subfolder relative to it, with "../".
pub(super) fn inside(path: &str) -> bool {
    !path.is_empty() && !path.starts_with("../") && path != ".."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignore_the_legacy_file_and_parse_both_prompt_templates() {
        let dir = crate::render::tests::TempDir::new("old config");
        std::fs::write(dir.0.join(".nunjari.json"), "invalid").unwrap();
        assert!(local(&dir.0).unwrap().is_empty());
        for lang in [language::Language::English, language::Language::Korean] {
            lang.apply();
            let prompt = language::create_visibility_prompt();
            let template = prompt
                .split_once("```jsonc\n")
                .unwrap()
                .1
                .split_once("```")
                .unwrap()
                .0;
            assert!(parse(template.as_bytes()).unwrap().is_empty());
        }
    }

    #[test]
    fn comments_preserve_urls_globs_and_escaped_quotes() {
        let body = r#"// Example
        {
            "$schema": "https://example.org/a\"//b",
            /* block
               comment */ "fileScanInclusions": ["out/**/*.pdf" /* or "*.txt" */]
        }// end"#;
        assert_eq!(parse(body.as_bytes()).unwrap(), [":(top,glob)out/**/*.pdf"]);
        for bad in ["{}/*", "{/*/}", r#"{"$schema":1/**/2}"#, "{} /", "{,}"] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn accept_only_relative_patterns_and_pass_them_as_git_arguments() {
        for body in ["{}", r#"{"fileScanInclusions":[]}"#] {
            assert!(parse(body.as_bytes()).unwrap().is_empty());
        }
        let config = "\u{feff}".to_owned()
            + r#"{"fileScanInclusions":["build/*.pdf","a b/it's $(echo test).log"]}"#;
        assert_eq!(
            parse(config.as_bytes()).unwrap(),
            [
                ":(top,glob)build/*.pdf",
                ":(top,glob)a b/it's $(echo test).log"
            ]
        );
        for body in [
            "{",
            "[]",
            r#"{"fileScanInclusions":"*.pdf"}"#,
            r#"{"fileScanInclusions":[true]}"#,
            r#"{"fileScanInclusions":[""]}"#,
            r#"{"fileScanInclusions":["/tmp/x"]}"#,
            r#"{"fileScanInclusions":["C:/dir"]}"#,
            r#"{"fileScanInclusions":["a\\b"]}"#,
            r#"{"fileScanInclusions":["x/../y"]}"#,
            r#"{"fileScanInclusions":["a\nb"]}"#,
            r#"{"fileScanInclusions":["x\u0000y"]}"#,
            r#"{"fileScanInclusions":[":(exclude)*"]}"#,
            r#"{"fileScanInclusions":[".git/*"]}"#,
        ] {
            assert!(parse(body.as_bytes()).is_err(), "{body}");
        }
        assert!(parse(&vec![b' '; LIMIT + 1]).is_err());
    }
}
