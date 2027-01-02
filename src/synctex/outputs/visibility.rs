//! Collect TeX outputs for a Git file list without opening PDFs or running build tools.
use super::{Inventory, Layout, Location, Stop, Target, below, inside, recorded_output, settings};
use std::collections::{BTreeMap, HashSet};

const MAX_DIRS: usize = 24;
pub(crate) const MAX_SOURCES: usize = 256;
const MAX_HEADERS: usize = 8;

/// Paths relative to the open folder, paired with the file that identified each output.
pub(crate) type Outputs = BTreeMap<String, String>;

fn add(dirs: &mut Vec<Location>, dir: Location) {
    if dirs.len() < MAX_DIRS && !dirs.iter().any(|p| p.same(&dir)) {
        dirs.push(dir);
    }
}

fn exists<'a>(files: &'a [Location], path: &Location) -> Option<&'a Location> {
    files.iter().find(|p| p.same(path))
}

/// Match Location::same for normalized paths relative to the open folder.
pub(crate) fn key(root: &Location, path: &str) -> String {
    if root.server().is_some() {
        path.to_owned()
    } else {
        path.to_ascii_lowercase()
    }
}

/// Prefer shallow sources in large repositories. Read only a few source prefixes per batch.
pub(crate) fn find(
    root: &Location,
    names: &[String],
    jumps: &Outputs,
    visible: &HashSet<String>,
    stop: &Stop,
) -> Outputs {
    let top = root.clone().normal();
    let sources: Vec<_> = names
        .iter()
        .take(MAX_SOURCES)
        .filter_map(|path| inside(&top, &top, path))
        .collect();
    let mut dirs = vec![top.clone()];
    let mut jobs = Vec::new();
    for (path, source) in jumps {
        if let Some(pdf) = inside(&top, &top, path) {
            add(&mut dirs, pdf.parent());
            jobs.push((pdf, source.clone()));
        }
    }
    if sources.is_empty() && jobs.is_empty() {
        return Outputs::new();
    }
    for source in &sources {
        let mut dir = source.parent();
        while !dir.same(&top) && dirs.len() < MAX_DIRS {
            if dirs.iter().any(|d| d.same(&dir)) {
                break;
            }
            dirs.push(dir.clone());
            dir = dir.parent();
        }
    }
    let mut list = Inventory::default();
    let sample = &sources[..sources.len().min(12)];
    if list.batch(&top, sample, &dirs, stop).is_err() || stop.is_stopped() {
        return Outputs::new();
    }
    let (mains, hints, next) = configured(&top, &sources, &dirs, &list.text);
    if list.batch(&top, &[], &next, stop).is_err() || stop.is_stopped() {
        return Outputs::new();
    }
    dirs.extend(next);
    let mut extra = Vec::new();
    for (file, text) in &list.text {
        if file.has_extension(&["fls"])
            && let Some((_, Some(pdf))) =
                recorded_output(&top, file, text, |f| exists(&sources, f).is_some())
            && let Some(proof) = below(file, &top)
        {
            if exists(&dirs, &pdf.parent()).is_none() {
                add(&mut extra, pdf.parent());
            }
            jobs.push((pdf, proof));
        }
    }
    if list.batch(&top, &[], &extra, stop).is_err() || stop.is_stopped() {
        return Outputs::new();
    }
    let mut result = Outputs::new();
    let mut include = |pdf: &Location, proof: String| {
        if let Some(actual) = exists(&list.files, pdf)
            && let Some(path) = below(actual, &top)
            && !visible.contains(&key(&top, &path))
        {
            result.entry(path).or_insert(proof);
        }
    };
    for (pdf, proof) in jobs {
        include(&pdf, proof);
    }
    let mut check = Vec::<Target>::new();
    for (layout, file) in hints {
        let Some(proof) = below(&file, &top) else {
            continue;
        };
        if let Some(job) = &layout.job {
            include(&layout.output.join(&format!("{job}.pdf")), proof);
            continue;
        }
        for main in &mains {
            if main.parent().same(&layout.base) {
                include(
                    &layout
                        .output
                        .join(&format!("{}.pdf", super::stem(&main.name()))),
                    proof.clone(),
                );
            }
        }
        let mut pairs = Vec::new();
        layout.collect(&list.files, &mut pairs);
        if pairs.len() == 1 && !list.overflow {
            include(&pairs[0].pdf, proof);
        } else {
            // Later settings can identify more PDFs without reading their maps.
            // Apply the limit in check_maps after removing all known outputs.
            check.extend(pairs);
        }
    }
    // For unconfigured builds, require a source in the map, even for a single PDF.
    for dir in &dirs {
        let base = if matches!(dir.name().as_str(), "out" | "build") {
            dir.parent()
        } else {
            dir.clone()
        };
        Layout {
            output: dir.clone(),
            base,
            job: None,
            aux: None,
        }
        .collect(&list.files, &mut check);
    }
    check.retain(|pair| {
        below(&pair.pdf, &top)
            .is_some_and(|p| !visible.contains(&key(&top, &p)) && !result.contains_key(&p))
    });
    check_maps(&top, &sources, &check, stop, &mut result);
    result
}

type Hint = (Layout, Location);

/// Only read settings from source directories and their ancestors.
fn configured(
    top: &Location,
    sources: &[Location],
    dirs: &[Location],
    text_files: &[(Location, String)],
) -> (Vec<Location>, Vec<Hint>, Vec<Location>) {
    let mut mains = Vec::new();
    for (file, text) in text_files {
        if !file.has_extension(&["tex"]) {
            continue;
        }
        if let Some(root) = settings::root(text)
            .and_then(|name| inside(top, &file.parent(), name))
            .and_then(|p| exists(sources, &p))
        {
            add(&mut mains, root.clone());
        }
        if sources.len() == 1
            || file.name().eq_ignore_ascii_case("main.tex")
            || text
                .lines()
                .any(|line| line.trim_start().starts_with("\\documentclass"))
        {
            add(&mut mains, file.clone());
        }
    }
    let mut hints = Vec::new();
    let mut next = Vec::new();
    let mut queue = |p: Location| {
        if exists(dirs, &p).is_none() {
            add(&mut next, p);
        }
    };
    for (file, text) in text_files {
        let (dir, settings) = match file.name().as_str() {
            ".latexmkrc" | "latexmkrc" => (file.parent(), vec![settings::latexmk(text)]),
            "settings.json" if file.parent().name() == ".vscode" => {
                (file.parent().parent(), settings::workshop(text))
            }
            _ => continue,
        };
        if !sources.iter().any(|s| below(s, &dir).is_some()) {
            continue;
        }
        for setting in settings {
            if setting == settings::Settings::default() {
                continue;
            }
            let mut bases: Vec<_> = mains.iter().filter(|p| below(p, &dir).is_some()).collect();
            if bases.is_empty() {
                bases.extend(sources.iter().filter(|s| below(s, &dir).is_some()).take(1));
            }
            for main in bases {
                for base in [dir.clone(), main.parent()] {
                    let Some(layout) = Layout::from_config(top, &base, &main.name(), &setting)
                    else {
                        continue;
                    };
                    if hints.len() >= 64 || hints.iter().any(|(l, _)| *l == layout) {
                        continue;
                    }
                    queue(layout.output.clone());
                    if let Some(aux) = &layout.aux {
                        queue(aux.clone());
                    }
                    hints.push((layout, file.clone()));
                }
            }
        }
    }
    // A conventional folder alone is not evidence that its PDFs came from TeX.
    for dir in dirs {
        for name in ["build", "out"] {
            queue(dir.join(name));
        }
    }
    (mains, hints, next)
}

/// A matching TeX input distinguishes a project output from unrelated pairs.
/// Read only complete input records from a bounded prefix of each map.
fn check_maps(
    top: &Location,
    sources: &[Location],
    check: &[Target],
    stop: &Stop,
    result: &mut Outputs,
) {
    let mut headers = Vec::new();
    // Different build settings can point to the same map.
    for pair in check {
        if headers.len() == MAX_HEADERS {
            break;
        }
        add(&mut headers, pair.data.clone());
    }
    let mut maps = Inventory::default();
    if !stop.is_stopped() && maps.batch(top, &headers, &[], stop).is_ok() {
        for (data, text) in maps.text {
            for pair in check.iter().filter(|p| p.data.same(&data)) {
                if text
                    .split_inclusive('\n')
                    .filter(|line| line.ends_with('\n'))
                    .take_while(|l| !l.starts_with("Content:"))
                    .filter_map(|l| l.trim_end().strip_prefix("Input:")?.split_once(':'))
                    .any(|(n, p)| {
                        n.parse::<u32>().is_ok()
                            && inside(top, &pair.base, p)
                                .is_some_and(|p| exists(sources, &p).is_some())
                    })
                    && let Some(proof) = below(&data, top)
                    && let Some(path) = below(&pair.pdf, top)
                {
                    result.entry(path).or_insert(proof);
                }
            }
        }
    }
}
