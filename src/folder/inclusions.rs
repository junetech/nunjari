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

/// Git decides which ignored files to include. Attribute those results in memory
/// so displaying a tooltip never starts a process or another SSH connection.
pub(super) fn markers(
    opened: &crate::source::Location,
    top: &crate::source::Location,
    specs: &[String],
    included: &[String],
) -> super::Markers {
    use std::sync::Arc;
    let mut markers = super::Markers::new();
    if included.is_empty() {
        return markers;
    }
    let prefix = crate::reference::below(opened, top).map_or(String::new(), |p| p + "/");
    let rules: Vec<Arc<str>> = specs
        .iter()
        .filter_map(|s| s.strip_prefix(":(top,glob)").map(Arc::from))
        .collect();
    for file in included.iter().filter(|s| inside(s)) {
        let full = format!("{prefix}{file}");
        // A whole subtree takes precedence over more specific overlapping rules.
        // Only a folder visible inside the open tree can carry its marker.
        let mut folder = None;
        for (i, _) in file.match_indices('/') {
            let dir = &file[..i];
            if let Some(rule) = rules.iter().find(|r| {
                r.strip_suffix("/**")
                    .is_some_and(|base| matches_path(base, &full[..prefix.len() + i]))
            }) {
                folder = Some((dir, rule));
                break;
            }
        }
        if let Some((dir, rule)) = folder {
            markers
                .entry(dir.to_owned())
                .or_insert_with(|| rule.clone());
        } else if let Some(rule) = rules
            .iter()
            .find(|r| matches_path(r, &full))
            .or_else(|| rules.first().filter(|_| rules.len() == 1))
        {
            markers.insert(file.clone(), rule.clone());
        }
    }
    markers
}

/// Compare a known Git match with an individual top-level glob. A single star
/// stays inside a component. A double star can consume entire components.
fn matches_path(pattern: &str, path: &str) -> bool {
    if !pattern.contains(['*', '?', '[']) {
        return path == pattern
            || path
                .strip_prefix(pattern)
                .is_some_and(|s| s.starts_with('/'));
    }
    let mut parts = path.split('/');
    let mut rules = pattern.split('/');
    let mut retry = None;
    loop {
        let rule = rules.next();
        if rule == Some("**") {
            if rules.clone().next().is_none() {
                return true;
            }
            retry = Some((rules.clone(), parts.clone()));
            continue;
        }
        match (rule, parts.next()) {
            (None, None) => return true,
            (Some(p), Some(s)) if component(p.as_bytes(), s.as_bytes()) => continue,
            _ => {}
        }
        let Some((saved, next)) = &mut retry else {
            return false;
        };
        if next.next().is_none() {
            return false;
        }
        parts = next.clone();
        rules = saved.clone();
    }
}

fn component(mut pattern: &[u8], mut text: &[u8]) -> bool {
    let mut retry = None;
    while let Some((&ch, tail)) = text.split_first() {
        match pattern {
            [b'*', rest @ ..] => {
                pattern = rest;
                retry = Some((rest, text));
                continue;
            }
            [b'?', rest @ ..] => pattern = rest,
            [b'[', rest @ ..] if let Some(after) = class(rest, ch) => pattern = after,
            [b, rest @ ..] if *b == ch && *b != b'[' => pattern = rest,
            _ => {
                let Some((saved, [_, next @ ..])) = retry else {
                    return false;
                };
                pattern = saved;
                text = next;
                retry = Some((saved, next));
                continue;
            }
        }
        text = tail;
    }
    pattern.iter().all(|&b| b == b'*')
}

fn class(mut pattern: &[u8], ch: u8) -> Option<&[u8]> {
    let negate = matches!(pattern.first(), Some(b'!' | b'^'));
    if negate {
        pattern = &pattern[1..];
    }
    let mut matched = false;
    loop {
        let (&lo, rest) = pattern.split_first()?;
        if let [b'-', hi, after @ ..] = rest
            && *hi != b']'
        {
            matched |= (lo..=*hi).contains(&ch);
            pattern = after;
        } else {
            matched |= lo == ch;
            pattern = rest;
        }
        if let [b']', after @ ..] = pattern {
            return (matched != negate).then_some(after);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_only_included_files_and_collapse_whole_subtrees() {
        use crate::source::Location;
        let top = Location::remote("example", "/repo").unwrap();
        let root = top.join("sub");
        let files = vec![
            "build/paper.pdf".into(),
            "build/inner/a.pdf".into(),
            "other/b.sol".into(),
        ];
        let mut rules = vec![
            ":(top,glob)sub/build/**/*.pdf".into(),
            ":(top,glob)**/*.sol".into(),
        ];
        let selected = markers(&root, &top, &rules, &files);
        assert_eq!(&*selected["build/paper.pdf"], "sub/build/**/*.pdf");
        assert_eq!(&*selected["build/inner/a.pdf"], "sub/build/**/*.pdf");
        assert_eq!(&*selected["other/b.sol"], "**/*.sol");
        assert_eq!(selected.len(), 3);
        rules.push(":(top,glob)sub/build/**".into());
        let tree = markers(&root, &top, &rules, &files);
        assert_eq!(&*tree["build"], "sub/build/**");
        assert_eq!(tree.len(), 2);
        assert!(matches_path("sub/*/file[0-9]?.txt", "sub/foo/file1a.txt"));
        assert!(!matches_path(
            "sub/*/file[0-9]?.txt",
            "sub/foo/bar/file1a.txt"
        ));
        assert!(matches_path("sub/[[]x]/*", "sub/[x]/a"));
        assert!(!matches_path("build/*", "build/sub/x"));
    }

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
