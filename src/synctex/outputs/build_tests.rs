use super::*;
use crate::render::tests::TempDir;
use std::fs;

#[test]
fn settings_are_data_not_commands() {
    assert_eq!(
        settings::root(" % !TeX root = ../별도 원고/main.tex\r\n"),
        Some("../별도 원고/main.tex")
    );
    assert_eq!(settings::root("text % !TeX root = other.tex"), None);
    let config = settings::latexmk(
        r#"
        $out_dir = '결과 1'; # comment
        $aux_dir = "temp";
        # $out_dir = 'other';
        $out_dir = 'one' . 'two';
        $aux_dir = "$ENV{TEMP}";
        system("touch marker");
    "#,
    );
    assert_eq!(config.output.as_deref(), Some("결과 1"));
    assert_eq!(config.aux.as_deref(), Some("temp"));
    let entries = settings::workshop(
        r#"{
        // A quoted bracket must survive comma removal.
        "latex-workshop.latex.outDir": "%DIR%/출력,]",
        "latex-workshop.latex.tools": [
            { "args": ["--output-directory=%OUTDIR%", "-jobname=%DOCFILE%-final", "-auxdir", "meta",], },
            { "args": ["-outdir=elsewhere", "--jobname", "another"] },
        ], /* trailing commas */
    }"#,
    );
    let base = Location::remote("host", "/project").unwrap();
    assert_eq!(entries.len(), 3);
    let layout = Layout::from_config(&base, &base, "a.b.tex", &entries[0]).unwrap();
    assert_eq!(layout.output, base.join("출력,]"));
    assert_eq!(layout.aux, Some(base.join("meta")));
    assert_eq!(layout.job.as_deref(), Some("a.b-final"));
    assert_eq!(entries[1].output.as_deref(), Some("elsewhere"));
    assert_eq!(entries[1].job.as_deref(), Some("another"));
}

#[test]
fn a_hint_cannot_switch_hosts_or_escape_the_project() {
    for base in [
        Location::remote("host", "/project").unwrap(),
        Location::Local(r"C:\project".into()),
    ] {
        for path in [
            "../project2",
            "a/../../outside",
            "//host/share",
            "other:/project",
            r"D:\output",
            r"\\spare\files",
            ".git/info",
            "a\nb",
        ] {
            assert_eq!(inside(&base, &base, path), None, "{path}");
        }
        assert_eq!(
            inside(&base, &base.join("chapters"), "../out"),
            Some(base.join("out"))
        );
    }
}

#[test]
fn recorder_requires_the_exact_input_and_uses_its_working_directory() {
    let dir = TempDir::new("recorder");
    let root = Location::Local(dir.0.clone());
    let source = root.join("chapters/1.tex");
    fs::create_dir_all(dir.0.join("chapters")).unwrap();
    fs::create_dir_all(dir.0.join("build")).unwrap();
    fs::create_dir_all(dir.0.join("pdfs")).unwrap();
    fs::write(dir.0.join("chapters/1.tex"), "").unwrap();
    fs::write(dir.0.join("pdfs/공동 원고.pdf"), "").unwrap();
    fs::write(dir.0.join("build/공동 원고.synctex.gz"), "").unwrap();
    let scan = || discover(&source, &[source.parent(), root.clone()], &Stop::default()).unwrap();
    for path in ["other/1.tex", "chapters/1.tex"] {
        let record = format!(
            "PWD {}\r\nINPUT ./{path}\r\nOUTPUT pdfs/공동 원고.pdf\r\n",
            root.path()
        );
        fs::write(dir.0.join("build/공동 원고.fls"), record).unwrap();
        let targets = scan();
        if path.starts_with("other") {
            assert!(targets.is_empty());
        } else {
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0].pdf, root.join("pdfs/공동 원고.pdf"));
            assert_eq!(targets[0].base, root);
            assert_eq!(targets[0].data, root.join("build/공동 원고.synctex.gz"));
        }
    }
}

#[test]
fn a_root_directive_can_point_to_a_sibling_project_but_not_outside_the_folder() {
    let dir = TempDir::new("tex-root");
    let root = Location::Local(dir.0.clone());
    let source = root.join("common/s.tex");
    fs::create_dir_all(dir.0.join("common")).unwrap();
    fs::create_dir_all(dir.0.join("paper/result")).unwrap();
    fs::write(dir.0.join("paper/main.tex"), "").unwrap();
    fs::write(dir.0.join("paper/latexmkrc"), "$out_dir = 'result';").unwrap();
    fs::write(dir.0.join("paper/result/final.pdf"), "").unwrap();
    fs::write(dir.0.join("paper/result/final.synctex.gz"), "").unwrap();
    fs::write(
        dir.0.join("common/s.tex"),
        "% !TEX root = ../paper/main.tex",
    )
    .unwrap();
    let scan = |dirs: &[Location]| discover(&source, dirs, &Stop::default()).unwrap();
    assert!(scan(&[source.parent()]).is_empty());
    let targets = scan(&[source.parent(), root.clone()]);
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].pdf, root.join("paper/result/final.pdf"));
    assert_eq!(targets[0].base, root.join("paper"));
}

#[test]
fn a_root_comment_finds_its_own_build_without_a_recorder() {
    let dir = TempDir::new("tex-output");
    let root = Location::Local(dir.0.clone());
    let source = root.join("chapter.tex");
    fs::create_dir(dir.0.join("build")).unwrap();
    for name in [
        "main.pdf",
        "main.synctex.gz",
        "unrelated.pdf",
        "unrelated.synctex.gz",
    ] {
        fs::write(dir.0.join("build").join(name), "").unwrap();
    }
    let scan = || discover(&source, std::slice::from_ref(&root), &Stop::default()).unwrap();
    fs::write(dir.0.join("chapter.tex"), "").unwrap();
    assert!(scan().is_empty());
    fs::write(dir.0.join("chapter.tex"), "% !TEX root = main.tex").unwrap();
    let targets = scan();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].pdf, root.join("build/main.pdf"));
}
