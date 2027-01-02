//! Choose among PDFs that map the selected source line.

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
        let names = below_common_folder(&names);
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

/// Remove the folders that all paths have in common.
fn below_common_folder(paths: &[String]) -> Vec<String> {
    let folder = |p: &str| p.rfind('/').map_or(0, |i| i + 1);
    let mut common = paths.first().map_or("", |p| &p[..folder(p)]);
    for path in paths {
        while !path.starts_with(common) {
            common = &common[..folder(&common[..common.len() - 1])];
        }
    }
    paths.iter().map(|p| p[common.len()..].to_owned()).collect()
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
        let mut problems = Vec::new();
        for pdf in &open {
            let mut problem = None;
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
                Ok(_) => {}
                Err(e) => problem = Some(e.clone()),
            }
            problems.push(problem);
        }
        if let Some(named) = matches.iter().position(|p| p.same(&beside)) {
            return Some(Ok(vec![matches.swap_remove(named)]));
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
        let open = open.into_iter().zip(problems).collect();
        let mut task = Search::start(source.clone(), line, roots, open, wake.clone());
        // Preserve the existing no-position message for an open source/PDF pair.
        task.fallback = match unmapped.len() {
            0 => None,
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
    use rune::Runtime;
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

    fn copy_output(dir: &TempDir, folder: &str, name: &str) {
        fs::create_dir_all(dir.0.join(folder)).unwrap();
        fs::create_dir_all(dir.0.join("aux-data")).unwrap();
        fs::copy(
            dir.0.join("main.pdf"),
            dir.0.join(folder).join(format!("{name}.pdf")),
        )
        .unwrap();
        fs::copy(
            dir.0.join("main.synctex.gz"),
            dir.0.join("aux-data").join(format!("{name}.synctex.gz")),
        )
        .unwrap();
    }

    #[test]
    fn separate_output_and_aux_folders_work_even_when_the_pdf_is_open() {
        for open in [false, true] {
            let dir = TempDir::new("aux-directory");
            let source = project(&dir);
            copy_output(&dir, "output files", "별도 원고");
            fs::remove_file(dir.0.join("main.pdf")).unwrap();
            fs::write(
                dir.0.join(".latexmkrc"),
                "$out_dir = 'output files';\n$aux_dir = 'aux-data';\n",
            )
            .unwrap();
            let pdf = Location::Local(dir.0.join("output files/별도 원고.pdf"));
            let mut files = Vec::new();
            if open {
                files.push(pdf.clone())
            }
            files.push(source.clone());
            let (mut rt, rx) = begin(&dir.0.join("session.json"), files);
            until(&mut rt, &rx, loaded);
            rt.update(jump);
            until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
            assert_eq!(rt.state.notice, None);
            assert_eq!(rt.state.here().shown().unwrap().path, pdf);
            assert_eq!(
                rt.state.tabs().count(),
                2,
                "reuse the open PDF even with mixed separators"
            );
            assert!(rt.state.pdf().unwrap().is_marked(0));

            // After a rebuild, read the map again from the same auxiliary directory.
            rt.state.links.invalidate(&pdf);
            let from = rt.state.tabs().find(|t| t.path.same(&source)).unwrap().id;
            rt.update(|s, tx| {
                let (half, i) = s.find_tab(|t| t.id == from).unwrap();
                s.activate(half, i, tx);
                s.go_to_page(from, 31, tx);
            });
            until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
            assert_eq!(rt.state.notice, None);
            assert!(rt.state.pdf().unwrap().is_marked(0));
        }
    }

    #[test]
    fn a_build_hint_cannot_override_the_synctex_path_or_line() {
        let dir = TempDir::new("wrong-build");
        let source = project(&dir);
        copy_output(&dir, "output", "wrong");
        fs::remove_file(dir.0.join("main.pdf")).unwrap();
        fs::write(
            dir.0.join("latexmkrc"),
            "$out_dir = 'output';\n$aux_dir = 'aux-data';\n",
        )
        .unwrap();
        for (input, expected) in [
            ("other/abstract.tex", language::no_pdf()),
            ("sections/abstract.tex", language::no_place_in_pdf()),
        ] {
            let mut data = GzEncoder::new(
                fs::File::create(dir.0.join("aux-data/wrong.synctex.gz")).unwrap(),
                Compression::fast(),
            );
            let line = if input.starts_with("other") { 32 } else { 2 };
            write!(
                data,
                "SyncTeX Version:1\nInput:2:./main.tex\nInput:1:./{input}\nContent:\n{{1\n\
                (1,{line}:0,1000000:800000,100000,0\nx1,{line}:800000,1000000\n)\n}}\n"
            )
            .unwrap();
            data.finish().unwrap();
            let (rt, notice) =
                jump_with(&dir, vec![Location::Local(dir.0.clone()), source.clone()]);
            assert_eq!(notice.as_deref(), Some(expected), "{input}");
            assert_eq!(names(&rt.state), ["abstract.tex"]);
        }
    }

    #[test]
    fn select_a_job_with_separate_synctex_data_for_a_shared_chapter() {
        let dir = TempDir::new("shared-chapter");
        let source = project(&dir);
        copy_output(&dir, "out", "body");
        copy_output(&dir, "부록", "appendix");
        copy_output(&dir, "부록", "unrelated");
        fs::remove_file(dir.0.join("main.pdf")).unwrap();
        fs::create_dir(dir.0.join(".vscode")).unwrap();
        fs::write(
            dir.0.join(".vscode/settings.json"),
            r#"{
            "latex-workshop.latex.tools": [
                {"args":["-output-directory=out","-auxdir=aux-data","-jobname=body"]},
                {"args":["-outdir=부록","-auxdir=aux-data","-jobname=appendix"]},
            ],
        }"#,
        )
        .unwrap();
        let (mut rt, rx) = begin(&dir.0.join("session.json"), vec![source]);
        until(&mut rt, &rx, loaded);
        rt.update(jump);
        until(&mut rt, &rx, |s| s.jump.is_none());
        let Some(Panel::Pdfs(pdfs)) = &rt.state.panel else {
            panic!("{:?}", rt.state.notice)
        };
        assert_eq!(pdfs.paths.len(), 2);
        type_text(&mut rt, "appendix");
        press(&mut rt, Key::Enter);
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        assert_eq!(rt.state.notice, None);
        assert_eq!(rt.state.here().shown().unwrap().path.name(), "appendix.pdf");
        assert!(rt.state.pdf().unwrap().is_marked(0));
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

    /// Write a PDF and a SyncTeX file that name no source.
    fn unrelated(stem: &std::path::Path) {
        for ext in ["pdf", "synctex.gz"] {
            fs::write(stem.with_extension(ext), "").unwrap();
        }
    }

    /// Open the files, the source last, and jump from it. Return the message.
    fn jump_with(dir: &TempDir, files: Vec<Location>) -> (Runtime<App>, Option<String>) {
        let (mut rt, rx) = begin(&dir.0.join("session.json"), files);
        until(&mut rt, &rx, loaded);
        rt.update(jump);
        until(&mut rt, &rx, |s| s.jump.is_none() && loaded(s));
        let notice = rt.state.notice.clone();
        (rt, notice)
    }

    #[test]
    fn a_pdf_named_after_the_source_comes_before_all_others() {
        // The other PDFs also map the line, but 33 exceeds the search limit.
        for others in [1, 33] {
            let dir = TempDir::new("forward-named");
            for ext in ["tex", "pdf", "synctex.gz"] {
                fs::copy(
                    sample(&format!("paper.{ext}")),
                    dir.0.join(format!("paper.{ext}")),
                )
                .unwrap();
            }
            for i in 0..others {
                for ext in ["pdf", "synctex.gz"] {
                    fs::copy(
                        sample(&format!("paper.{ext}")),
                        dir.0.join(format!("a{i:02}.{ext}")),
                    )
                    .unwrap();
                }
            }
            let source = Location::Local(dir.0.join("paper.tex"));
            let (mut rt, notice) = jump_with(&dir, vec![source.clone()]);
            assert_eq!(notice, None);
            assert!(rt.state.choice().is_none());
            assert_eq!(names(&rt.state), ["paper.tex", "paper.pdf"]);
            assert!(rt.state.pdf().unwrap().is_marked(0));
            drop(rt);
            // The same in hidden tabs.
            fs::remove_file(dir.0.join("session.json")).ok();
            let open = ["a00.pdf", "paper.pdf"].map(|n| Location::Local(dir.0.join(n)));
            let (rt, notice) = jump_with(&dir, [&open[..], &[source]].concat());
            assert_eq!(notice, None);
            assert!(rt.state.choice().is_none());
            assert_eq!(rt.state.here().shown().unwrap().path.name(), "paper.pdf");
        }
    }

    #[test]
    fn more_pdfs_than_can_be_checked_are_reported() {
        let dir = TempDir::new("forward-limit");
        let source = project(&dir);
        // Ignore stale SyncTeX data for a PDF that no longer exists.
        fs::copy(
            dir.0.join("main.synctex.gz"),
            dir.0.join("sections/abstract.synctex.gz"),
        )
        .unwrap();
        for i in 1..32 {
            unrelated(&dir.0.join(format!("a{i:02}")));
        }
        let (rt, notice) = jump_with(&dir, vec![source.clone()]);
        assert_eq!(notice, None);
        assert_eq!(names(&rt.state), ["abstract.tex", "main.pdf"]);
        drop(rt);
        fs::remove_file(dir.0.join("session.json")).ok();
        // One more, named after the source but without it.
        unrelated(&dir.0.join("sections/abstract"));
        let (rt, notice) = jump_with(&dir, vec![source]);
        assert_eq!(notice.as_deref(), Some(language::too_many_pdfs()));
        assert_eq!(names(&rt.state), ["abstract.tex"]);
    }

    #[test]
    fn an_open_pdf_in_the_project_tells_why_it_cannot_be_used() {
        let dir = TempDir::new("forward-open");
        let source = project(&dir);
        fs::remove_file(dir.0.join("main.synctex.gz")).unwrap();
        fs::create_dir(dir.0.join("references")).unwrap();
        for name in ["other.pdf", "references/study.pdf"] {
            fs::copy(sample("paper.pdf"), dir.0.join(name)).unwrap();
        }
        let at = |name: &str| Location::Local(dir.0.join(name));
        let ask = |open: &[&str]| {
            fs::remove_file(dir.0.join("session.json")).ok();
            let files = open.iter().map(|n| at(n)).chain([source.clone()]);
            jump_with(&dir, files.collect()).1.unwrap()
        };
        let missing = language::no_synctex("main.synctex.gz");
        // A PDF that is not open may belong to anything, and so may one outside the search.
        assert_eq!(ask(&[]), language::no_pdf());
        assert_eq!(ask(&["references/study.pdf"]), language::no_pdf());
        assert_eq!(ask(&["references/study.pdf", "main.pdf"]), missing);
        // Asking to open the PDF would not help.
        for i in 0..33 {
            unrelated(&dir.0.join(format!("a{i:02}")));
        }
        assert_eq!(ask(&[]), language::too_many_pdfs());
        assert_eq!(ask(&["main.pdf"]), missing);
        // The PDF on screen comes first.
        fs::remove_file(dir.0.join("session.json")).ok();
        let (mut rt, rx) = begin(
            &dir.0.join("session.json"),
            vec![at("other.pdf"), at("main.pdf"), source.clone()],
        );
        until(&mut rt, &rx, loaded);
        let main = rt.state.tabs().find(|t| t.path.name() == "main.pdf");
        let main = main.unwrap().id;
        rt.update(|s, tx| s.move_tab(main, 1, tx));
        until(&mut rt, &rx, loaded);
        let from = rt.state.tabs().find(|t| t.path.name() == "abstract.tex");
        let from = from.unwrap().id;
        rt.update(|s, tx| s.go_to_page(from, 31, tx));
        until(&mut rt, &rx, |s| s.jump.is_none());
        assert_eq!(rt.state.notice.as_deref(), Some(missing.as_str()));
        drop(rt);
        // The repository of the source ends the search.
        fs::write(dir.0.join("sections/.git"), "gitdir: elsewhere").unwrap();
        assert_eq!(ask(&["main.pdf"]), language::no_pdf());
    }

    #[test]
    fn pdfs_to_choose_from_are_named_from_their_common_folder() {
        let names = |paths: &[&str]| {
            let paths = paths.iter().map(|p| Location::remote("server", p).unwrap());
            Pdfs::new(0, 0, paths.collect()).names
        };
        assert_eq!(
            names(&["/home/me/support/main.pdf", "/home/me/support/a.pdf"]),
            ["main.pdf", "a.pdf"]
        );
        assert_eq!(
            names(&["/home/me/doc/a.pdf", "/home/me/doc/part/a.pdf"]),
            ["a.pdf", "part/a.pdf"]
        );
        assert_eq!(names(&["/a.pdf", "/b/a.pdf"]), ["a.pdf", "b/a.pdf"]);
        let drives = [r"C:\x\a.pdf", r"D:\x\a.pdf"].map(|p| Location::Local(p.into()));
        assert_eq!(
            Pdfs::new(0, 0, drives.to_vec()).names,
            ["C:/x/a.pdf", "D:/x/a.pdf"]
        );
    }
}
