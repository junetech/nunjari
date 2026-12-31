//! Rune's native Windows popup accepts plain labels. Use its in-window menu
//! for dimmed rows so the dynamic parts can use the code font and a background.
use super::*;
use rune_kit::{Menu, MenuEntry, MenuItem};

pub(in crate::app) struct VisibilityMenu {
    target: Target,
    at: PointerPress,
    dir: bool,
    options: Vec<OptionRow>,
    expanded: bool,
}

struct OptionRow {
    label: String,
    pattern: String,
}

// Control characters cannot occur in a valid inclusion path. Mark the dynamic
// portions before localization so Korean and English can reorder the fields.
const DELIM: char = '\u{1f}';

fn token(value: &str) -> String {
    format!("{DELIM}{value}{DELIM}")
}

fn literal(path: &str) -> String {
    path.replace('[', "[[]")
        .replace('*', "[*]")
        .replace('?', "[?]")
}

fn options(path: &str, dir: bool) -> Vec<OptionRow> {
    let mut items = vec![];
    let mut add = |label: String, pattern: String| {
        items.push(OptionRow { label, pattern });
    };
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    if dir {
        let folder = token(name);
        let escaped = literal(path);
        add(language::visibility_direct(&folder), format!("{escaped}/*"));
        add(language::visibility_tree(&folder), format!("{escaped}/**"));
    } else {
        add(language::visibility_file().into(), literal(path));
        if let Some((stem, suffix)) = name.rsplit_once('.')
            && !stem.is_empty()
            && !suffix.is_empty()
        {
            let ext = token(&format!(".{suffix}"));
            let glob = format!("*.{}", literal(suffix));
            if parent.is_empty() {
                add(language::visibility_root(&ext), glob.clone());
            } else {
                let folder = token(parent.rsplit('/').next().unwrap());
                let base = literal(parent);
                add(
                    language::visibility_extension(&folder, &ext),
                    format!("{base}/{glob}"),
                );
                add(
                    language::visibility_recursive(&folder, &ext),
                    format!("{base}/**/{glob}"),
                );
            }
            add(language::visibility_repo(&ext), format!("**/{glob}"));
        }
    }
    items
}

impl OptionRow {
    fn item(&self, index: usize, k: &Kit) -> MenuEntry {
        let mut label = row().items_center().shrink().min_w(0.);
        for (i, part) in self.label.split(DELIM).enumerate() {
            if part.is_empty() {
                continue;
            }
            let fragment = text(part.to_owned()).nowrap().color(k.c.text_base);
            label = label.child(if i % 2 == 1 {
                fragment
                    .font(k.ty.mono)
                    .px(4.)
                    .radius(3.)
                    .fill(k.c.layer_02)
                    .truncate()
            } else {
                fragment.font(k.ty.ui_compact)
            });
        }
        let scope = self.label.replace(DELIM, "");
        let pattern = rune_json::Value::String(self.pattern.clone()).to_string();
        MenuEntry::item(
            MenuItem::new("")
                .key(format!("visibility-{index}"))
                .a11y_label(scope.clone())
                .lead(label)
                .help(self.pattern.clone())
                .on_select_tx(move |s: &mut App, tx| {
                    s.visibility_menu = None;
                    s.copy_visibility_prompt(language::visibility_pattern(&scope, &pattern), tx);
                }),
        )
    }
}

impl VisibilityMenu {
    pub(super) fn new(target: Target, top: &Location, dir: bool, at: PointerPress) -> Option<Self> {
        let path = crate::reference::below(&target.file, top)?;
        if path.contains([':', '\\'])
            || path.chars().any(char::is_control)
            || path
                .split('/')
                .any(|p| matches!(p, "" | "." | "..") || p.eq_ignore_ascii_case(".git"))
        {
            return None;
        }
        Some(Self {
            target,
            at,
            dir,
            options: options(&path, dir),
            expanded: false,
        })
    }

    pub(in crate::app) fn build(&self, k: &Kit, layer: &mut Vec<El>) {
        let mut menu = Menu::new("visibility-menu")
            .at(self.at.x, self.at.y)
            .open(true)
            .modal(true)
            .on_close(|s: &mut App| s.visibility_menu = None);
        let actions = self.target.menu();
        for entry in actions.entries() {
            let rune::PopupEntry::Item(action) = entry else {
                continue;
            };
            if self.dir && !matches!(action.id(), REVEAL | RELATIVE | ABSOLUTE) {
                continue;
            }
            let id = action.id().to_owned();
            let target = self.target.clone();
            let mut item = MenuItem::new(action.title()).key(id.clone()).on_select_tx(
                move |s: &mut App, tx| {
                    s.visibility_menu = None;
                    target.clone().run(s, &id, tx);
                },
            );
            if let Some(hint) = action.shortcut_hint_text()
                && !self.dir
            {
                item = item.shortcut(hint);
            }
            menu = menu.item(item);
        }
        let choices = self
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| o.item(i, k))
            .collect();
        menu.item(
            MenuItem::new(language::visibility_submenu())
                .key("visibility-submenu")
                .submenu(choices, self.expanded)
                .on_submenu(|s: &mut App, on| {
                    if let Some(menu) = &mut s.visibility_menu {
                        menu.expanded = on;
                    }
                }),
        )
        .build_overlay(k, layer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_stay_in_scope_and_escape_literal_glob_metacharacters() {
        let patterns = |name, dir| {
            options(name, dir)
                .into_iter()
                .map(|o| o.pattern)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            patterns("work/build/paper.pdf", false),
            [
                "work/build/paper.pdf",
                "work/build/*.pdf",
                "work/build/**/*.pdf",
                "**/*.pdf"
            ]
        );
        assert_eq!(
            patterns("root.pdf", false),
            ["root.pdf", "*.pdf", "**/*.pdf"]
        );
        for path in [".env", "LICENSE", "name."] {
            assert_eq!(patterns(path, false), [path]);
        }
        assert_eq!(patterns("work/out", true), ["work/out/*", "work/out/**"]);
        assert_eq!(
            patterns("out [1]/x*?.txt", false)[0],
            "out [[]1]/x[*][?].txt"
        );
    }
}
