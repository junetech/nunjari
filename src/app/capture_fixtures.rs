//! Build sample repositories from public project files and generated examples.
use super::tests::git;
use std::{fs, path::Path};

pub fn prepare(root: &Path) {
    let demo = root.join("nunjari");
    fs::create_dir_all(demo.join("src")).unwrap();
    for name in [
        "README.md",
        "src/reference.rs",
        "assets/icons/dark/128.png",
        "assets/icons/light/128.png",
        "assets/icons/dark/512.png",
        "assets/icons/nunjari-dark.svg",
        "samples/turned.pdf",
        "samples/turned.tex",
        "samples/turned.synctex.gz",
        "samples/korean.pdf",
        "assets/screenshots/copy-reference-diff.png",
        "assets/screenshots/copy-reference-pdf.png",
        "assets/screenshots/file-visibility-light.png",
        "assets/screenshots/file-visibility.png",
        "assets/screenshots/file-visibility-prompt-light.png",
        "assets/screenshots/file-visibility-prompt-dark.png",
    ] {
        let target = demo.join(name);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(name, target).unwrap();
    }
    git(&demo, &["init", "-q", "-b", "main"]);
    let app = demo.join("src/app.rs");
    fs::write(&app, "fn main() {\n    println!(\"Hello\");\n}\n").unwrap();
    git(
        &demo,
        &["add", "-f", "src/app.rs", "README.md", "assets", "samples"],
    );
    git(&demo, &["commit", "-qm", "Start the example"]);
    fs::write(
        &app,
        "fn main() {\n    let name = \"Nunjari\";\n    println!(\"Hello, {name}!\");\n}\n",
    )
    .unwrap();
    git(&demo, &["add", "-f", "src/reference.rs"]);
    fs::write(demo.join("notes.txt"), "Review the changes.").unwrap();

    for name in ["default", "included"] {
        let path = root.join(name);
        fs::create_dir_all(path.join("figures")).unwrap();
        fs::create_dir_all(path.join("build")).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        for file in [
            "figures/icon.png",
            "paper.tex",
            "references.bib",
            "README.md",
            "build/paper.aux",
            "build/paper.log",
            "build/paper.pdf",
        ] {
            fs::write(path.join(file), "").unwrap();
        }
        fs::write(path.join(".gitignore"), "/build/\n").unwrap();
        if name == "included" {
            fs::write(
                path.join(".nunjari.jsonc"),
                r#"{
  // Keep the paper visible even though Git ignores build/.
  "fileScanInclusions": ["build/paper.pdf"]
}"#,
            )
            .unwrap();
        }
    }
    fs::write(
        root.join("Workshop.md"),
        r#"# The workshop

Three jobs visit two machines in the same order. Each machine works on one job at a time.

## Processing times

| Job | Cutting | Finishing |
| --- | --- | --- |
| Table | 4 | 3 |
| Chair | 2 | 5 |
| Desk | 6 | 2 |

## Completion time

Job $i$ can start on machine $j$ when both the job and the machine are ready.

$$
C_{i,j} = \max\{C_{i-1,j}, C_{i,j-1}\} + p_{i,j}
$$

For the order above, the last job finishes after **14 minutes**.
"#,
    )
    .unwrap();
}
