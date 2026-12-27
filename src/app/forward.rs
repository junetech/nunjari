//! Choose among documents that actually map the clicked source line.

use super::*;
use crate::choice::{About, find};
use crate::synctex::discover::{self, Search};

static PDFS: About = About {
    title: language::choose_pdf,
    asks: language::file_name,
    rows: 10,
    faded: |_, _| false,
    label: |path| {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        (name.to_owned(), dir.to_owned())
    },
};

pub(super) struct Pdfs {
    pub list: Choice,
    paths: Vec<Location>,
    names: Vec<String>,
    from: u64,
    line: usize,
}

impl Pdfs {
    pub fn new(from: u64, line: usize, paths: Vec<Location>) -> Self {
        let names: Vec<_> = paths
            .iter()
            .map(|p| match p {
                Location::Local(_) => p.path().replace('\\', "/"),
                Location::Remote { path, .. } => path.clone(),
            })
            .collect();
        let mut list = Choice::new(&PDFS);
        list.show(names.clone(), None);
        Self {
            list,
            paths,
            names,
            from,
            line,
        }
    }

    pub fn search(&mut self) {
        self.list
            .show(find(&self.names, &self.list.query.text, |f| f.into()), None);
    }

    pub fn chosen(&self) -> Option<(u64, usize, Location)> {
        let chosen = self.list.chosen()?;
        let i = self.names.iter().position(|p| p == chosen)?;
        Some((self.from, self.line, self.paths[i].clone()))
    }
}

impl App {
    pub(super) fn pdfs_for_line(
        &mut self,
        source: &Location,
        line: usize,
        search: &mut Option<Search>,
    ) -> Option<Result<Vec<Location>, String>> {
        if let Some(task) = search {
            return task.poll(&mut self.links);
        }
        let wake = self.wake.as_ref()?;
        let mut open = Vec::new();
        // Prefer a matching PDF on screen, then any matching open tabs.
        for t in self
            .halves
            .iter()
            .filter_map(Half::shown)
            .chain(self.tabs())
        {
            if t.kind == Kind::File
                && t.path.has_extension(&["pdf"])
                && t.path.server() == source.server()
                && !open.iter().any(|p: &Location| p.same(&t.path))
            {
                open.push(t.path.clone());
            }
        }
        let beside = discover::sibling(source);
        let mut matches = Vec::new();
        let mut unmapped = Vec::new();
        let mut problem = None;
        for pdf in &open {
            match self.links.get(pdf, wake)? {
                Ok(sync) if sync.has(source) => {
                    if sync.areas(source, line).is_empty() {
                        unmapped.push(pdf.clone());
                    } else if self
                        .halves
                        .iter()
                        .filter_map(Half::shown)
                        .any(|t| t.path.same(pdf))
                    {
                        return Some(Ok(vec![pdf.clone()]));
                    } else {
                        matches.push(pdf.clone());
                    }
                }
                Err(e) if pdf.same(&beside) => problem = Some(e.clone()),
                _ => {}
            }
        }
        if !matches.is_empty() {
            return Some(Ok(matches));
        }
        let folder = self.folder.as_ref();
        let mut roots: Vec<_> = [
            folder.and_then(Folder::top),
            self.changes().and_then(Changes::top),
        ]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
        if let Some(folder) = folder
            && folder.top().is_none()
        {
            roots.push(folder.root().clone().normal());
        }
        let mut task = Search::start(source.clone(), line, roots, open, wake.clone());
        // Preserve the existing no-position message for an open source/PDF pair.
        task.fallback = match unmapped.len() {
            0 => problem.map(Err),
            1 => Some(Ok(unmapped)),
            _ => Some(Err(language::no_place_in_pdf().to_owned())),
        };
        *search = Some(task);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{begin, copy_samples, loaded, names, press, type_text, until};
    use crate::render::tests::TempDir;
    use crate::synctex::tests::sample;
    use flate2::{Compression, read::GzDecoder, write::GzEncoder};
    use std::fs;
    use std::io::{Read, Write};

    // Put the child Input record after Content, as TeX can do on the first page.
    fn project(dir: &TempDir) -> Location {
        let root = &dir.0;
        fs::create_dir(root.join("sections")).unwrap();
        fs::write(root.join(".gitignore"), "*.pdf\n*.synctex.gz\n").unwrap();
        let source = root.join("sections/abstract.tex");
        fs::copy(sample("paper.tex"), &source).unwrap();
        fs::copy(sample("paper.pdf"), root.join("main.pdf")).unwrap();
        let mut text = String::new();
        GzDecoder::new(fs::File::open(sample("paper.synctex.gz")).unwrap())
            .read_to_string(&mut text)
            .unwrap();
        let text = text
            .replace(
                "Input:1:/samples/./paper.tex",
                "Input:9999:/samples/main.tex",
            )
            .replace(
                "Content:",
                "Content:\nInput:1:/samples/sections/abstract.tex",
            );
        let mut out = GzEncoder::new(
            fs::File::create(root.join("main.synctex.gz")).unwrap(),
            Compression::fast(),
        );
        out.write_all(text.as_bytes()).unwrap();
        out.finish().unwrap();
        Location::Local(source)
    }

    fn jump(s: &mut App, tx: &mut Tx) {
        s.go_to_page(s.here().shown().unwrap().id, 31, tx);
    }

    #[test]
    fn find_parent_pdf_by_source_and_line_then_reuse_open_match() {
        let dir = TempDir::new("forward");
        crate::app::tests::git(&dir.0, &["init", "-q"]);
        let source = project(&dir);
        crate::app::tests::git(&dir.0, &["check-ignore", "-q", "main.pdf"]);
        copy_samples(&dir, &["korean.pdf", "korean.synctex.gz"]);
        // A stale sibling with the same name as the source does not map it.
        for ext in ["pdf", "synctex.gz"] {
            fs::copy(
                sample(&format!("paper.{ext}")),
                dir.0.join(format!("sections/abstract.{ext}")),
            )
            .unwrap();
        }
        let (mut rt, rx) = begin(
            &dir.0.join("session.json"),
            vec![Location::Local(dir.0.clone()), source],
        );
        until(&mut rt, &rx, loaded);
        rt.update(jump);
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(rt.state.notice, None);
        assert_eq!(names(&rt.state), ["abstract.tex", "main.pdf"]);
        assert!(rt.state.pdf().unwrap().is_marked(0));
        // The open PDF still has its parsed SyncTeX data.
        fs::remove_file(dir.0.join("main.synctex.gz")).unwrap();
        rt.update(|s, tx| s.activate(0, 0, tx));
        rt.update(jump);
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(rt.state.notice, None);
        assert!(rt.state.pdf().unwrap().is_marked(0));
    }

    #[test]
    fn choose_between_matching_pdfs_or_cancel() {
        let dir = TempDir::new("forward-many");
        let source = project(&dir);
        for ext in ["pdf", "synctex.gz"] {
            fs::copy(
                dir.0.join(format!("main.{ext}")),
                dir.0.join(format!("second.{ext}")),
            )
            .unwrap();
        }
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![source]);
        until(&mut rt, &rx, loaded);
        rt.update(jump);
        until(&mut rt, &rx, |s| s.jump.is_none());
        assert!(rt.state.choice().is_some(), "{:?}", rt.state.notice);
        press(&mut rt, Key::Escape);
        assert!(rt.state.choice().is_none());
        assert_eq!(names(&rt.state), ["abstract.tex"]);
        rt.update(jump);
        until(&mut rt, &rx, |s| s.jump.is_none());
        type_text(&mut rt, "second");
        assert!(
            rt.state
                .choice()
                .unwrap()
                .chosen()
                .unwrap()
                .ends_with("second.pdf")
        );
        press(&mut rt, Key::Enter);
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(names(&rt.state), ["abstract.tex", "second.pdf"]);
        assert!(rt.state.pdf().unwrap().is_marked(0));
    }

    #[test]
    fn a_candidate_must_map_the_line_and_not_just_the_source() {
        let dir = TempDir::new("forward-line");
        let source = project(&dir);
        fs::copy(sample("paper.pdf"), dir.0.join("other.pdf")).unwrap();
        let mut other = GzEncoder::new(
            fs::File::create(dir.0.join("other.synctex.gz")).unwrap(),
            Compression::fast(),
        );
        other
            .write_all(
                b"SyncTeX Version:1\nInput:2:/samples/main.tex\n\
            Input:1:/samples/sections/abstract.tex\nContent:\n{1\n\
            (1,2:0,1000000:800000,100000,0\nx1,2:800000,1000000\n)\n}\n",
            )
            .unwrap();
        other.finish().unwrap();
        let source = source.normal();
        let other = Location::Local(dir.0.join("other.pdf"));
        let (mut rt, rx) = begin(
            &dir.0.join("session.json"),
            vec![other.clone(), source.clone()],
        );
        until(&mut rt, &rx, loaded);
        rt.update(jump);
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(rt.state.notice, None);
        assert_eq!(rt.state.here().shown().unwrap().path.name(), "main.pdf");
        let sync = rt
            .state
            .links
            .get(&other, rt.state.wake.as_ref().unwrap())
            .unwrap()
            .as_ref()
            .unwrap();
        assert!(sync.has(&source));
        assert!(sync.areas(&source, 31).is_empty());
    }

    #[test]
    fn escape_cancels_discovery_before_the_result_is_applied() {
        let dir = TempDir::new("forward-cancel");
        let source = project(&dir);
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![source]);
        until(&mut rt, &rx, loaded);
        rt.update(jump);
        press(&mut rt, Key::Escape);
        assert!(rt.state.jump.is_none());
        assert!(rt.state.panel.is_none());
        assert_eq!(names(&rt.state), ["abstract.tex"]);
    }

    #[test]
    fn no_root_pdf_does_not_ask_to_rebuild_a_child() {
        let dir = TempDir::new("forward-none");
        let source = project(&dir);
        fs::remove_file(dir.0.join("main.pdf")).unwrap();
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![source]);
        until(&mut rt, &rx, loaded);
        rt.update(jump);
        until(&mut rt, &rx, |s| s.jump.is_none());
        assert_eq!(rt.state.notice.as_deref(), Some(language::no_pdf()));
        assert_eq!(names(&rt.state), ["abstract.tex"]);
    }
}
