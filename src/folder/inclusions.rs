//! Git pathspecs for ignored files that the project wants to see in Nunjari.
use std::io::Read;
use std::path::Path;

use crate::language;

const FILE: &str = ".nunjari.json";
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

/// Only pass literal arguments with our own magic prefix. Never accept absolute
/// paths, parent traversal, or line breaks (the SSH reply uses one argument per line).
pub(super) fn parse(bytes: &[u8]) -> Result<Vec<String>, &'static str> {
    let invalid = language::invalid_inclusions();
    if bytes.len() > LIMIT {
        return Err(language::project_too_large());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid)?;
    let value = rune_json::parse_owned(text.trim_start_matches('\u{feff}')).map_err(|_| invalid)?;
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
