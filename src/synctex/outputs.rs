//! Find PDFs in separate TeX output directories. Build settings suggest candidates.
//! SyncTeX determines whether a PDF contains the selected source line.

#[cfg(test)]
mod build_tests;
mod inventory;
mod settings;
pub(crate) mod visibility;

use crate::{reference::below, source::Location, ssh::Stop};
use inventory::Inventory;
use settings::Settings;

/// A PDF, the corresponding SyncTeX file and the base directory for relative `Input` paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub pdf: Location,
    pub data: Location,
    pub base: Location,
}

#[derive(Clone, Debug, PartialEq)]
struct Layout {
    base: Location,
    output: Location,
    aux: Option<Location>,
    job: Option<String>,
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Resolve a path within the search boundary on the same host. Reject UNC shares
/// and drive-relative paths.
fn inside(top: &Location, base: &Location, value: &str) -> Option<Location> {
    let value = value.replace('\\', "/");
    if value.is_empty()
        || value.len() > 2048
        || value.starts_with("//")
        || value.chars().any(char::is_control)
    {
        return None;
    }
    let file = match top {
        Location::Remote { host, .. } if value.starts_with('/') => Location::remote(host, &value)?,
        Location::Local(_)
            if value.as_bytes().get(1..3) == Some(b":/") && !value[2..].contains(':') =>
        {
            Location::Local(value.into())
        }
        _ if value.starts_with('/') || value.contains(':') => return None,
        _ => base.join(&value),
    }
    .normal();
    // Windows preserves some trailing separators after resolving a dot component.
    let file = match file {
        Location::Local(p) => Location::Local(p.components().collect()),
        other => other,
    };
    let rest = if file.same(top) {
        return Some(top.clone());
    } else {
        below(&file, top)?
    };
    if rest
        .split('/')
        .any(|s| s.eq_ignore_ascii_case(".git") || s.ends_with(['.', ' ']))
    {
        return None;
    }
    Some(file)
}

impl Layout {
    fn from_config(
        top: &Location,
        base: &Location,
        main: &str,
        settings: &Settings,
    ) -> Option<Self> {
        let expand = |s: &str| {
            s.replace("%DIR_W32%", ".")
                .replace("%DIR%", ".")
                .replace("%DOCFILE%", stem(main))
        };
        let dir = |s: &str| {
            let path = expand(s);
            if path.contains(['%', '$', '`']) {
                return None;
            }
            inside(top, base, &path)
        };
        let job = settings
            .job
            .as_deref()
            .map(expand)
            .filter(|s| !s.is_empty());
        if job
            .as_ref()
            .is_some_and(|s| s.contains(['/', '\\', ':', '%']) || s.len() > 255)
        {
            return None;
        }
        let output = dir(settings.output.as_deref().unwrap_or("."))?;
        let aux = settings.aux.as_deref().and_then(dir);
        Some(Self {
            base: base.clone(),
            output,
            aux,
            job,
        })
    }

    fn collect(&self, files: &[Location], targets: &mut Vec<Target>) {
        let lookup = |p: &Location| files.iter().find(|f| f.same(p));
        for pdf in files
            .iter()
            .filter(|p| p.has_extension(&["pdf"]) && p.parent().same(&self.output))
        {
            let name = pdf.name();
            let job = stem(&name);
            if let Some(expected) = &self.job
                && !self.output.join(expected).same(&self.output.join(job))
            {
                continue;
            }
            let data = format!("{job}.synctex.gz");
            let Some(sync) = lookup(&self.output.join(&data))
                .or_else(|| lookup(&self.aux.as_ref()?.join(&data)))
            else {
                continue;
            };
            if targets
                .iter()
                .any(|t| t.pdf.same(pdf) && t.data.same(sync) && t.base.same(&self.base))
            {
                continue;
            }
            targets.push(Target {
                pdf: pdf.clone(),
                data: sync.clone(),
                base: self.base.clone(),
            });
        }
    }
}

/// A TeX recorder file can list thousands of packages. Check for the source path
/// in an `INPUT` record before following an `OUTPUT` record.
fn recorder(top: &Location, source: &Location, record: &Location, text: &str) -> Option<Layout> {
    let (base, result) = recorded_output(top, record, text, |f| f.same(source))?;
    let here = record.parent();
    let output = result
        .as_ref()
        .map_or_else(|| here.clone(), Location::parent);
    let name = result.as_ref().unwrap_or(record).name();
    Some(Layout {
        base,
        output,
        aux: Some(here),
        job: Some(stem(&name).to_owned()),
    })
}

fn recorded_output(
    top: &Location,
    record: &Location,
    text: &str,
    matches: impl Fn(&Location) -> bool,
) -> Option<(Location, Option<Location>)> {
    let here = record.parent();
    let pwd = text.lines().find_map(|line| line.strip_prefix("PWD "));
    let base = if let Some(pwd) = pwd {
        inside(top, &here, pwd)?
    } else {
        here.clone()
    };
    let is_source = text
        .lines()
        .filter_map(|line| line.strip_prefix("INPUT "))
        .any(|p| inside(top, &base, p).is_some_and(|f| matches(&f)));
    if !is_source {
        return None;
    }
    let result = text
        .lines()
        .filter_map(|l| l.strip_prefix("OUTPUT "))
        .filter_map(|p| inside(top, &base, p))
        .find(|f| f.has_extension(&["pdf"]));
    Some((base, result))
}

fn configs(
    top: &Location,
    source: &Location,
    main: Option<&Location>,
    dirs: &[Location],
    text_files: &[(Location, String)],
    layouts: &mut Vec<Layout>,
) {
    let file = main.unwrap_or(source);
    for (at, text) in text_files {
        if at.has_extension(&["fls"]) {
            if let Some(hint) = recorder(top, source, at, text) {
                layouts.push(hint)
            }
            continue;
        }
        let (at, settings) = match at.name().as_str() {
            ".latexmkrc" | "latexmkrc" => (at.parent(), vec![settings::latexmk(text)]),
            "settings.json" if at.parent().name() == ".vscode" => {
                (at.parent().parent(), settings::workshop(text))
            }
            _ => continue,
        };
        // An output folder may contain another project's configuration. Only
        // follow settings alongside the sources or an explicitly named root.
        if !dirs.iter().any(|d| d.same(&at)) && !main.is_some_and(|m| m.parent().same(&at)) {
            continue;
        }
        for entry in settings {
            if entry == Settings::default() {
                continue;
            }
            for base in [main.map(Location::parent), Some(at.clone())]
                .into_iter()
                .flatten()
            {
                if let Some(hint) = Layout::from_config(top, &base, &file.name(), &entry)
                    && !layouts.contains(&hint)
                {
                    layouts.push(hint);
                }
            }
        }
    }
}

pub(super) fn discover(
    source: &Location,
    dirs: &[Location],
    stop: &Stop,
) -> Result<Vec<Target>, String> {
    let Some(top) = dirs.last() else {
        return Ok(vec![]);
    };
    let mut list = Inventory::default();
    list.scan(top, source, dirs, stop)?;
    let main = list
        .text
        .iter()
        .find(|(at, _)| at.same(source))
        .and_then(|(_, text)| settings::root(text))
        .and_then(|path| inside(top, &source.parent(), path))
        .filter(|f| f.has_extension(&["tex"]));
    let mut seen = dirs.to_vec();
    let mut layouts = Vec::new();
    if let Some(root) = &main {
        let base = root.parent();
        for output in [base.clone(), base.join("build"), base.join("out")] {
            layouts.push(Layout {
                output,
                base: base.clone(),
                aux: None,
                job: Some(stem(&root.name()).to_owned()),
            });
        }
    }
    // After the initial scan, allow three more batches for the root document, its
    // configured directories and any output paths in the recorder files.
    for round in 0..=3 {
        if stop.is_stopped() {
            return Ok(vec![]);
        }
        if list.overflow {
            return Err(crate::language::too_many_pdfs().to_owned());
        }
        configs(top, source, main.as_ref(), dirs, &list.text, &mut layouts);
        list.text.clear();
        let mut next = Vec::new();
        let mut add = |dir: Location| {
            if !seen.iter().any(|p| p.same(&dir)) && !next.iter().any(|p: &Location| p.same(&dir)) {
                next.push(dir)
            }
        };
        if let Some(root) = &main {
            add(root.parent());
        }
        for layout in &layouts {
            add(layout.output.clone());
            if let Some(aux) = &layout.aux {
                add(aux.clone());
            }
        }
        if round == 0 {
            // Only a matching recorder file, root directive or setting makes a PDF
            // in a conventional output directory a candidate.
            for base in main
                .iter()
                .map(Location::parent)
                .chain(dirs.iter().take(4).cloned())
                .chain(std::iter::once(top.clone()))
            {
                for dir in ["build", "out"] {
                    add(base.join(dir));
                }
            }
        }
        if next.is_empty() || round == 3 {
            let mut targets = Vec::new();
            for layout in layouts {
                layout.collect(&list.files, &mut targets);
                if targets.len() > super::discover::MAX_PAIRS {
                    return Err(crate::language::too_many_pdfs().to_owned());
                }
            }
            return Ok(targets);
        }
        if seen.len() + next.len() > dirs.len() + 24 {
            return Err(crate::language::too_many_pdfs().to_owned());
        }
        list.scan(top, source, &next, stop)?;
        seen.extend(next);
    }
    unreachable!()
}
