//! Look for PDFs on a forward jump only if no open PDF maps the source line.
//!
//! Try a PDF with the same stem as the source first. If it does not map the selected line,
//! search the source directory and its parents, then check the build settings.

use super::{Links, State, Sync, Target, Wake, outputs, read_for};
use crate::language;
use crate::source::Location;
use crate::ssh::{self, Stop};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

// Bound the number of compressed files a single click can fetch and decompress.
pub(super) const MAX_PAIRS: usize = 32;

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

/// List all ancestors in one SSH call. Paths are arguments, so the shell does not interpret them.
/// Each record starts with a letter: `s` the PDF named after the source, which ends the list if `$3`
/// asks for it, `d` a folder that was listed, `p` a PDF with SyncTeX data, `m` a PDF named after the
/// source without it, `x` too many PDFs.
///
/// Leave out a PDF only if its SyncTeX data was read to the end without finding the name of the
/// source. If a command is missing, fails or takes too long, Nunjari reads the data itself.
pub(crate) const LIST: &str = r#"sibling=$1 name=$2 alone=$3 limit=$4
shift 4
is_pair() {
    sync=${1%.*}.synctex.gz
    [ -f "$1" ] && [ ! -L "$1" ] && [ -f "$sync" ] && [ ! -L "$sync" ]
}
if [ -n "$alone" ] && is_pair "$sibling"; then
    printf 's%s\0' "$sibling"
    exit 0
fi
# Replace the folders in the arguments with the PDFs found in them.
top=
for dir do
    shift
    [ -z "$top" ] || continue
    [ -r "$dir" ] && [ -x "$dir" ] || exit 1
    printf 'd%s\0' "$dir"
    for pdf in "${dir%/}"/*.[pP][dD][fF] "${dir%/}"/.*.[pP][dD][fF]; do
        if is_pair "$pdf"; then
            limit=$((limit - 1))
            [ "$limit" -lt 0 ] || set -- "$@" "$pdf"
        elif [ "$pdf" = "$sibling" ] && [ -f "$pdf" ] && [ ! -L "$pdf" ]; then
            printf 'm\0'
        fi
    done
    if [ -e "$dir/.git" ] || [ "$dir" = "$HOME" ]; then top=1; fi
done
if [ "$limit" -lt 0 ]; then
    printf 'x\0'
    exit 0
fi
end='End of SyncTeX data'
deadline=$(($(date +%s) + 10))
for pdf do
    seen=
    if [ "$(date +%s)" -lt "$deadline" ]; then
        seen=$({ timeout 5 gzip -dc -- "${pdf%.*}.synctex.gz" && printf '\n%s\n' "$end"; } |
            LC_ALL=C grep -aiF -m 1 -e "$name" -e "$end")
    fi
    [ "$seen" = "$end" ] || printf 'p%s\0' "$pdf"
done 2>/dev/null
exit 0"#;

#[derive(Default)]
struct Candidates {
    pairs: Vec<Location>,
    /// The PDF named after the source. Nothing else was listed then.
    named: Option<Location>,
    /// The folders that were listed.
    dirs: Vec<Location>,
    missing_sync: bool,
    too_many: bool,
}

/// List PDFs with SyncTeX data. If `alone` and a PDF matches the source name, return only that PDF.
fn candidates(
    source: &Location,
    dirs: &[Location],
    alone: bool,
    stop: &Stop,
) -> Result<Candidates, String> {
    let beside = sibling(source);
    let mut found = Candidates::default();
    if let Some(host) = source.server() {
        let alone = if alone { "1" } else { "" };
        let mut args = vec![beside.path(), source.name(), alone.to_owned()];
        args.push(MAX_PAIRS.to_string());
        args.extend(dirs.iter().map(Location::path));
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let done = ssh::run_until(host, LIST, &args, stop)?;
        if done.code != 0 {
            return Err(crate::command_error(
                language::folder_not_read(),
                &done.error,
            ));
        }
        let bad = || language::bad_answer().to_owned();
        let records = std::str::from_utf8(&done.output).map_err(|_| bad())?;
        for record in records.split_terminator('\0') {
            let kind = record.chars().next().ok_or_else(bad)?;
            let path = Location::remote(host, &record[kind.len_utf8()..]);
            match (kind, path) {
                ('s', Some(pdf)) if pdf == beside => found.named = Some(pdf),
                ('d', Some(dir)) if dirs.contains(&dir) => found.dirs.push(dir),
                ('p', Some(pdf)) if pdf.has_extension(&["pdf"]) && dirs.contains(&pdf.parent()) => {
                    found.pairs.push(pdf);
                }
                ('m', None) => found.missing_sync = true,
                ('x', None) => found.too_many = true,
                _ => return Err(bad()),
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
                let named = pdf.same(&beside);
                if sync.is_file() && !sync.is_symlink() {
                    if alone && named {
                        return Ok(Candidates {
                            named: Some(pdf),
                            ..Candidates::default()
                        });
                    }
                    if found.pairs.len() < MAX_PAIRS {
                        found.pairs.push(pdf);
                    } else {
                        found.too_many = true;
                    }
                } else if named {
                    found.missing_sync = true;
                }
            }
            found.dirs.push(dir.clone());
            if path.join(".git").exists() || std::env::home_dir().as_ref() == Some(path) {
                break;
            }
        }
    }
    Ok(found)
}

/// A PDF open in a tab, and why its SyncTeX data cannot be read.
pub type OpenPdf = (Location, Option<String>);

pub struct Search {
    result: Receiver<Result<Matches, String>>,
    stop: Stop,
    pub fallback: Option<Result<Vec<Location>, String>>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

#[derive(Default)]
struct Matches {
    targets: Vec<Target>,
    /// Keep parsed data only for an unambiguous match.
    sync: Option<Sync>,
    /// Why there is no match, if more is known than that.
    problem: Option<String>,
}

impl Search {
    pub fn start(
        source: Location,
        line: usize,
        roots: Vec<Location>,
        open: Vec<OpenPdf>,
        wake: Wake,
    ) -> Self {
        let (tx, result) = channel();
        let stop = Stop::default();
        let stopped = stop.clone();
        let _ = std::thread::Builder::new()
            .name("find-pdf".into())
            .spawn(move || {
                let answer = find(&source, line, &roots, &open, &stopped);
                if tx.send(answer).is_ok() {
                    wake();
                }
            });
        Self {
            result,
            stop,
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
            links.choices.clear();
            if found.targets.is_empty() {
                let problem = found.problem;
                return self.fallback.take().unwrap_or_else(|| {
                    Err(problem.unwrap_or_else(|| language::no_pdf().to_owned()))
                });
            }
            let pdfs = found.targets.iter().map(|t| t.pdf.clone()).collect();
            if let (Some(sync), [target]) = (found.sync, found.targets.as_slice()) {
                links.forget(&target.pdf);
                links.cache.push((target.clone(), State::Read(Ok(sync))));
            } else {
                links.choices = found.targets;
            }
            Ok(pdfs)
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
    open: &[OpenPdf],
    stop: &Stop,
) -> Result<Matches, String> {
    let dirs = directories(source, roots);
    let beside = sibling(source);
    let is_open = |p: &Location| open.iter().any(|(o, _)| o.same(p));
    let mut matches = Matches::default();
    let mut problem = None;
    let mut has_source = false;
    let mut checked = Vec::<Target>::new();
    let mut check = |matches: &mut Matches, target: Target| -> Result<(), String> {
        if matches.targets.iter().any(|t| t.pdf.same(&target.pdf)) || checked.contains(&target) {
            return Ok(());
        }
        if checked.len() == MAX_PAIRS {
            return Err(language::too_many_pdfs().to_owned());
        }
        checked.push(target.clone());
        match read_for(&target, Some(source)) {
            Ok(sync) if sync.has(source) => {
                has_source = true;
                if !sync.areas(source, line).is_empty() {
                    matches.targets.push(target);
                    matches.sync = (matches.targets.len() == 1).then_some(sync);
                }
            }
            Err(e) if target.pdf.same(&beside) => problem = Some(e),
            _ => {}
        }
        Ok(())
    };
    let mut found = candidates(source, &dirs, !is_open(&beside), stop)?;
    let named = found.named.take();
    if let Some(pdf) = &named {
        check(&mut matches, Target::beside(pdf))?;
        if !matches.targets.is_empty() {
            return Ok(matches);
        }
        found = candidates(source, &dirs, false, stop)?;
    }
    if !found.too_many {
        let known = |p: &Location| is_open(p) || named.as_ref().is_some_and(|n| n.same(p));
        found.pairs.retain(|p| !known(p));
        found
            .pairs
            .sort_by_cached_key(|p| (dirs.iter().position(|d| d.same(&p.parent())), p.name()));
        for pdf in found.pairs {
            if stop.is_stopped() {
                break;
            }
            check(&mut matches, Target::beside(&pdf))?;
        }
        if matches.targets.is_empty() && !stop.is_stopped() {
            let mut targets = outputs::discover(source, &found.dirs, stop)?;
            targets.sort_by_cached_key(|t| t.pdf.path());
            for target in targets {
                if stop.is_stopped() {
                    break;
                }
                check(&mut matches, target)?;
            }
        }
    }
    if !matches.targets.is_empty() {
        return Ok(matches);
    }
    // The PDF of the source can be open without SyncTeX data. Those outside the folders that were
    // listed belong to other documents.
    let of_open = open.iter().find_map(|(pdf, problem)| {
        let folder = pdf.clone().normal().parent();
        let listed = found.dirs.iter().any(|d| d.same(&folder));
        problem.as_ref().filter(|_| listed)
    });
    matches.problem = if has_source && !found.too_many {
        Some(language::no_place_in_pdf().to_owned())
    } else if let Some(problem) = of_open {
        Some(problem.clone())
    } else if found.too_many {
        Some(language::too_many_pdfs().to_owned())
    } else if found.missing_sync {
        let name = beside.name();
        let stem = &name[..name.len() - 4];
        Some(language::no_synctex(&format!("{stem}.synctex.gz")))
    } else {
        problem
    };
    Ok(matches)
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
        let got = candidates(&source, &dirs, true, &Stop::default()).unwrap();
        assert_eq!(got.pairs, [Location::Local(root.join("a.pdf"))]);
        assert_eq!(got.dirs, [Location::Local(root)]);
    }
}
