//! Read literal paths and tool arguments without running Perl or shell commands.

#[derive(Clone, Default, Debug, PartialEq)]
pub(super) struct Settings {
    pub output: Option<String>,
    pub aux: Option<String>,
    pub job: Option<String>,
}

pub(super) fn root(text: &str) -> Option<&str> {
    text.lines().take(32).find_map(|l| {
        let directive = l
            .trim_start()
            .strip_prefix('%')?
            .trim_start()
            .strip_prefix('!')?;
        let (key, path) = directive.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("tex root")
            .then(|| path.trim().trim_matches('"'))
    })
}

pub(super) fn latexmk(text: &str) -> Settings {
    let mut hints = Settings::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let field = match key.trim() {
            "$out_dir" => &mut hints.output,
            "$aux_dir" => &mut hints.aux,
            _ => continue,
        };
        let value = value.trim();
        let Some(quote @ ('\'' | '"')) = value.chars().next() else {
            continue;
        };
        let Some((path, rest)) = value[1..].split_once(quote) else {
            continue;
        };
        if rest.trim_start().starts_with(';') && !path.contains(['$', '@', '`']) {
            *field = Some(path.to_owned());
        }
    }
    hints
}

impl Settings {
    fn args(&mut self, args: &[rune_json::Value]) {
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let Some(s) = arg.as_str().and_then(|s| s.strip_prefix('-')) else {
                continue;
            };
            let s = s.strip_prefix('-').unwrap_or(s);
            let (key, inline) = s.split_once('=').map_or((s, None), |(k, v)| (k, Some(v)));
            let field = match key {
                "output-directory" | "outdir" | "out-directory" => &mut self.output,
                "aux-directory" | "auxdir" => &mut self.aux,
                "jobname" => &mut self.job,
                _ => continue,
            };
            if let Some(value) = inline.or_else(|| args.next()?.as_str())
                && !value.is_empty()
                && value != "%OUTDIR%"
            {
                *field = Some(value.trim_matches('"').to_owned());
            }
        }
    }
}

pub(super) fn workshop(text: &str) -> Vec<Settings> {
    let mut settings = Vec::new();
    let Some(mut json) = crate::jsonc::uncomment(text) else {
        return settings;
    };
    // VS Code permits a trailing comma. A closing bracket inside a string is not a delimiter.
    let (mut quoted, mut escape, mut comma) = (false, false, None);
    let mut trailing = Vec::new();
    for (i, c) in json.char_indices() {
        if quoted {
            if !escape && c == '"' {
                quoted = false;
            }
            escape = !escape && c == '\\';
        } else if !c.is_whitespace() {
            if matches!(c, ']' | '}')
                && let Some(at) = comma
            {
                trailing.push(at)
            }
            quoted = c == '"';
            comma = (c == ',').then_some(i);
        }
    }
    for i in trailing {
        json.replace_range(i..=i, " ");
    }
    let Ok(data) = rune_json::parse_owned(&json) else {
        return settings;
    };
    let field = |name| data.get(name).and_then(|v| v.as_str()).map(str::to_owned);
    let defaults = Settings {
        output: field("latex-workshop.latex.outDir"),
        aux: field("latex-workshop.latex.auxDir"),
        job: field("latex-workshop.latex.jobname"),
    };
    for key in [
        "latex-workshop.latex.tools",
        "latex-workshop.latex.external.build.args",
    ] {
        let Some(items) = data.get(key).and_then(|v| v.as_array()) else {
            continue;
        };
        if key.ends_with(".args") {
            let mut hint = defaults.clone();
            hint.args(items);
            settings.push(hint);
        } else {
            for tool in items.iter().take(32) {
                if let Some(args) = tool.get("args").and_then(|v| v.as_array()) {
                    let mut hint = defaults.clone();
                    hint.args(args);
                    if hint != defaults {
                        settings.push(hint)
                    }
                }
            }
        }
    }
    settings.push(defaults);
    settings
}
