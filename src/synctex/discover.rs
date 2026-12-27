//! Discover PDFs only on a forward jump that no open PDF can answer.

use super::{Links, State, Sync, Wake, read_for};
use crate::language;
use crate::source::Location;
use crate::ssh;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

// Bound the number of compressed files a single click can fetch and decompress.
const MAX_PAIRS: usize = 32;

fn directories(source: &Location, roots: &[Location]) -> Vec<Location> {
    let mut dir = source.parent().normal();
    let mut dirs = Vec::new();
    loop {
        let at_root = match &dir {
            Location::Local(p) => p.parent().is_none(),
            Location::Remote { path, .. } => path == "/",
        };
        if at_root && !dirs.is_empty() {
            break;
        }
        dirs.push(dir.clone());
        if at_root || roots.iter().any(|root| dir.same(root)) {
            return dirs;
        }
        dir = dir.parent();
    }
    // No known project contains this file. Allow three parents.
    dirs.truncate(4);
    dirs
}

// List all ancestors in one SSH call. An empty record denotes a sibling PDF
// with no SyncTeX file. No shell interpolation of paths supplied by the app.
const LIST: &str = r#"sibling=$1
limit=$2
shift 2
for dir do
    [ -r "$dir" ] && [ -x "$dir" ] || exit 1
    for pdf in "${dir%/}"/*.[pP][dD][fF] "${dir%/}"/.*.[pP][dD][fF]; do
        [ -f "$pdf" ] && [ ! -L "$pdf" ] || continue
        sync=${pdf%.*}.synctex.gz
        if [ -f "$sync" ] && [ ! -L "$sync" ]; then
            limit=$((limit - 1))
            [ "$limit" -ge 0 ] || exit 2
            printf '%s\0' "$pdf"
        elif [ "$pdf" = "$sibling" ]; then
            printf '\0'
        fi
    done
    if [ -e "$dir/.git" ] || [ "$dir" = "$HOME" ]; then break; fi
done"#;

#[derive(Default)]
struct Candidates {
    pairs: Vec<Location>,
    missing_sync: bool,
}

fn candidates(dirs: &[Location], sibling: &Location) -> Result<Candidates, String> {
    let mut found = Candidates::default();
    if let Some(host) = sibling.server() {
        let mut args = vec![sibling.path(), MAX_PAIRS.to_string()];
        args.extend(dirs.iter().map(Location::path));
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let done = ssh::run(host, LIST, &args)?;
        match done.code {
            0 => {}
            2 => return Err(language::too_many_pdfs().to_owned()),
            _ => {
                return Err(crate::command_error(
                    language::folder_not_read(),
                    &done.error,
                ));
            }
        }
        let bad = || language::bad_answer().to_owned();
        let paths = std::str::from_utf8(&done.output).map_err(|_| bad())?;
        for path in paths.split_terminator('\0') {
            if path.is_empty() {
                found.missing_sync = true;
            } else {
                let pdf = Location::remote(host, path).ok_or_else(bad)?;
                if !pdf.has_extension(&["pdf"]) || !dirs.contains(&pdf.parent()) {
                    return Err(bad());
                }
                found.pairs.push(pdf);
            }
        }
    } else {
        let error = |e| format!("{}: {e}", language::folder_not_read());
        for dir in dirs {
            let Location::Local(path) = dir else {
                unreachable!()
            };
            for entry in std::fs::read_dir(path).map_err(error)? {
                let entry = entry.map_err(error)?;
                let pdf = entry.path();
                if !pdf
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
                    || !entry.file_type().map_err(error)?.is_file()
                {
                    continue;
                }
                let sync = pdf.with_extension("synctex.gz");
                let pdf = Location::Local(pdf);
                if sync.is_file() && !sync.is_symlink() {
                    if found.pairs.len() == MAX_PAIRS {
                        return Err(language::too_many_pdfs().to_owned());
                    }
                    found.pairs.push(pdf);
                } else if pdf.same(sibling) {
                    found.missing_sync = true;
                }
            }
            if path.join(".git").exists() || std::env::home_dir().as_ref() == Some(path) {
                break;
            }
        }
    }
    Ok(found)
}

pub struct Search {
    result: Receiver<Result<Matches, String>>,
    cancelled: Arc<AtomicBool>,
    pub fallback: Option<Result<Vec<Location>, String>>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Matches {
    pdfs: Vec<Location>,
    // Keep parsed data only for an unambiguous match.
    sync: Option<Sync>,
}

impl Search {
    pub fn start(
        source: Location,
        line: usize,
        roots: Vec<Location>,
        open: Vec<Location>,
        wake: Wake,
    ) -> Self {
        let (tx, result) = channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let _ = std::thread::Builder::new()
            .name("find-pdf".into())
            .spawn(move || {
                let answer = find(&source, line, &roots, &open, &stop);
                if tx.send(answer).is_ok() {
                    wake();
                }
            });
        Self {
            result,
            cancelled,
            fallback: None,
        }
    }

    pub fn poll(&mut self, links: &mut Links) -> Option<Result<Vec<Location>, String>> {
        let answer = match self.result.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(language::synctex_not_read().to_owned()),
        };
        Some(answer.and_then(|found| {
            if found.pdfs.is_empty() {
                return self
                    .fallback
                    .take()
                    .unwrap_or_else(|| Err(language::no_pdf().to_owned()));
            }
            if let (Some(sync), [pdf]) = (found.sync, found.pdfs.as_slice()) {
                links.forget(pdf);
                links.0.push((pdf.clone(), State::Read(Ok(sync))));
            }
            Ok(found.pdfs)
        }))
    }
}

pub fn sibling(source: &Location) -> Location {
    let name = source.name();
    let stem = name.rsplit_once('.').map_or(name.as_str(), |n| n.0);
    source.parent().join(&format!("{stem}.pdf"))
}

fn find(
    source: &Location,
    line: usize,
    roots: &[Location],
    open: &[Location],
    stop: &AtomicBool,
) -> Result<Matches, String> {
    let dirs = directories(source, roots);
    let beside = sibling(source);
    let mut found = candidates(&dirs, &beside)?;
    found.pairs.retain(|p| !open.iter().any(|o| o.same(p)));
    found.pairs.sort_by_cached_key(|p| {
        (
            !p.same(&beside),
            dirs.iter().position(|d| d.same(&p.parent())),
            p.name(),
        )
    });
    let mut matches = Matches::default();
    let mut problem = None;
    let mut has_source = false;
    for pdf in found.pairs {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match read_for(&pdf, Some(source)) {
            Ok(sync) if sync.has(source) => {
                has_source = true;
                if !sync.areas(source, line).is_empty() {
                    matches.pdfs.push(pdf);
                    matches.sync = (matches.pdfs.len() == 1).then_some(sync);
                }
            }
            Err(e) if pdf.same(&beside) => problem = Some(e),
            _ => {}
        }
    }
    if !matches.pdfs.is_empty() {
        return Ok(matches);
    }
    if has_source {
        return Err(language::no_place_in_pdf().to_owned());
    }
    if found.missing_sync {
        let name = beside.name();
        return Err(language::no_synctex(&format!(
            "{}.synctex.gz",
            &name[..name.len() - 4]
        )));
    }
    problem.map_or(Ok(matches), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::TempDir;

    #[test]
    fn only_ancestors_inside_the_project_or_three_parents_for_a_single_file() {
        let project = Location::remote("server", "/home/me/doc").unwrap();
        let source = project.join("a/b/c/d/e/chapter.tex");
        let dirs = directories(&source, std::slice::from_ref(&project));
        assert_eq!(dirs.len(), 6);
        assert_eq!(dirs.last(), Some(&project));
        assert_eq!(directories(&source, &[]), dirs[..4]);
        assert_eq!(
            directories(
                &source,
                &[Location::remote("other", "/home/me/doc").unwrap()]
            ),
            dirs[..4]
        );
        assert_eq!(directories(&project.join("chapter.tex"), &[]).len(), 3);
    }

    #[test]
    fn stop_at_worktree_marker_and_do_not_descend() {
        let dir = TempDir::new("forward-boundary");
        let root = dir.0.join("nested");
        std::fs::create_dir_all(root.join("build")).unwrap();
        std::fs::write(root.join(".git"), "gitdir: elsewhere").unwrap();
        for folder in [&dir.0, &root, &root.join("build")] {
            for name in ["a.pdf", "a.synctex.gz"] {
                std::fs::write(folder.join(name), "").unwrap();
            }
        }
        let source = Location::Local(root.join("child.tex"));
        let dirs = directories(&source, &[Location::Local(dir.0.clone())]);
        let got = candidates(&dirs, &sibling(&source)).unwrap();
        assert_eq!(got.pairs, [Location::Local(root.join("a.pdf"))]);
    }
}
