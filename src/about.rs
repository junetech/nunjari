//! What this program is: its version, and the licenses of everything that it contains.

use std::path::Path;

use rune::{El, Tx, col, row, text};
use rune_kit::Kit;

use crate::app::{App, button};
use crate::language;
use crate::session::replace;

pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// The commit that the program was built from, from `build.rs`. Empty without a Git repository.
const COMMIT: &str = env!("NATJANG_COMMIT");
/// `true` if the source differed from that commit.
const CHANGED: &str = env!("NATJANG_CHANGED");
const LICENSE: &str = include_str!("../LICENSE");
/// `tools/notices.py` writes this file.
const NOTICES: &str = include_str!("../THIRD-PARTY-NOTICES.txt");
/// The file with both texts.
const LICENSES_FILE: &str = "licenses.txt";

/// The build that this program came from.
fn build() -> Option<String> {
    let changed = CHANGED == "true";
    (!COMMIT.is_empty()).then(|| match changed {
        true => language::built_after(COMMIT),
        false => language::built_from(COMMIT),
    })
}

/// Write the license of Natjang and those of the works in it to a file in `folder`, for a tab.
pub fn write_licenses(folder: &Path) -> std::io::Result<std::path::PathBuf> {
    let file = folder.join(LICENSES_FILE);
    let all = format!("Natjang\n\n{LICENSE}\n{NOTICES}");
    if !std::fs::read(&file).is_ok_and(|held| held == all.as_bytes()) {
        replace(&file, &all)?;
    }
    Ok(file)
}

/// The dialog. Nothing in it uses the network: only a click opens the repository in the browser.
pub fn view(settings: Option<&Path>, k: &Kit) -> El {
    let quiet = |line: String| {
        let line = text(line).selectable(true).wrap_anywhere();
        line.color(k.c.text_muted)
    };
    let links = row()
        .gap(8.0)
        .wrap()
        .child(
            button(k, language::open_repository(), language::open_repository()).on_press(
                |_: &mut App, tx: &mut Tx| {
                    let _ = tx.open_url(REPOSITORY);
                },
            ),
        )
        .child(
            button(k, language::show_licenses(), language::show_licenses())
                .on_press(|s: &mut App, tx: &mut Tx| s.show_licenses(tx)),
        )
        .child(button(k, language::close(), language::close()).on_press(App::choose_nothing));
    let panel = col()
        .key("about")
        .role("dialog")
        .label(language::about())
        .w(480.0)
        .max_w_full()
        .padding(16.0)
        .gap(8.0)
        .radius(8.0)
        .fill(k.c.bg_base)
        .modal_tx(true, App::choose_nothing)
        .child(text("Natjang").font(k.ty.body_medium).color(k.c.text_base))
        .child(quiet(language::version(env!("CARGO_PKG_VERSION"))))
        .children(build().map(quiet))
        .child(quiet(language::licensed().to_owned()))
        .children(settings.map(|s| quiet(language::settings_at(&s.display().to_string()))))
        .child(links);
    col()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .items_center()
        .px(12.0)
        .pt(48.0)
        .child(k.elevate(panel, &k.elevation.floating))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::process::Command;

    use super::*;

    /// The notices list exactly the packages in the executable. If not, run `tools/notices.py`.
    #[test]
    fn the_notices_are_up_to_date() {
        let tree = Command::new(env!("CARGO"))
            .args([
                "tree",
                "--locked",
                "--offline",
                "--edges",
                "normal,no-proc-macro",
            ])
            .args(["--target", "x86_64-pc-windows-msvc", "--prefix", "none"])
            .args(["--format", "{p}"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        assert!(
            tree.status.success(),
            "{}",
            String::from_utf8_lossy(&tree.stderr)
        );
        // "rune v0.0.1 (https://github.com/junetech/rune?rev=77c1...#77c13e2c)", and the same line
        // with "(*)" if the package occurs again.
        let tree = String::from_utf8(tree.stdout).unwrap();
        let used: BTreeSet<String> = (tree.lines())
            .filter(|line| !line.is_empty() && !line.starts_with("natjang "))
            .map(|line| {
                let mut words = line.split(' ');
                let (name, version) = (words.next().unwrap(), words.next().unwrap());
                let commit = line
                    .split_once('#')
                    .map(|(_, commit)| format!(" ({})", &commit[..8]));
                format!("{name} {}{}", &version[1..], commit.unwrap_or_default())
            })
            .collect();
        let listed: BTreeSet<String> = (NOTICES.lines())
            .skip_while(|line| !line.starts_with("Packages ("))
            .take_while(|line| *line != "Other parts")
            .filter_map(|line| Some(line.strip_prefix("- ")?.split_once(": ")?.0.to_owned()))
            .collect();
        assert!(used.len() > 100, "{} packages", used.len());
        let differ: Vec<_> = used.symmetric_difference(&listed).collect();
        assert!(differ.is_empty(), "run tools/notices.py: {differ:?}");
        // Each package also has a text.
        let texts = NOTICES.split_once("\nOther parts\n").unwrap().1;
        for name in &listed {
            assert!(texts.contains(&format!("\n- {name}\n")), "{name}");
        }
    }
}
