use std::process::Command;

fn main() -> std::io::Result<()> {
    // Keep Light first so Explorer uses it for the executable.
    let mut resources = winresource::WindowsResource::new();
    resources
        .set("CompanyName", "JuneTech")
        .set("ProductName", "Nunjari")
        .set("FileDescription", "Nunjari")
        .set("OriginalFilename", "nunj.exe")
        .set("InternalName", "nunj")
        .set("LegalCopyright", "Copyright © 2026 JuneTech");
    for (id, theme) in [("1", "light"), ("2", "dark")] {
        let path = format!("assets/icons/nunjari-{theme}.ico");
        println!("cargo:rerun-if-changed={path}");
        resources.set_icon_with_id(&path, id);
    }
    tell_the_commit();
    resources.compile()
}

/// What the executable is built from. A change in one of them makes the build differ from its commit.
const SOURCES: [&str; 9] = [
    ".cargo",
    "Cargo.lock",
    "Cargo.toml",
    "LICENSE",
    "THIRD-PARTY-NOTICES.txt",
    "assets",
    "build.rs",
    "rust-toolchain.toml",
    "src",
];

/// Pass the commit to `src/about.rs`. Without Git or a repository, it is empty.
fn tell_the_commit() {
    let git = |arguments: &[&str]| {
        let done = Command::new("git").args(arguments).output().ok()?;
        let text = String::from_utf8(done.stdout).ok()?;
        done.status.success().then(|| text.trim().to_owned())
    };
    let commit = git(&["rev-parse", "--short=8", "HEAD"]).unwrap_or_default();
    let status = git(&[&["status", "--porcelain", "--"], &SOURCES[..]].concat());
    let changed = status.is_some_and(|s| !s.is_empty());
    println!("cargo:rustc-env=NUNJARI_COMMIT={commit}");
    println!("cargo:rustc-env=NUNJARI_CHANGED={changed}");
    for path in SOURCES {
        println!("cargo:rerun-if-changed={path}");
    }
    // Git adds a line to this file when HEAD moves to another commit.
    if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
        println!("cargo:rerun-if-changed={log}");
    }
}
