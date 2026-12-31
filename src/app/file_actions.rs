//! Actions shared by Files and Changed. Resolve the row before opening a popup:
//! a refresh may reorder the list while the native menu is open.
use super::*;

#[path = "visibility_menu.rs"]
mod visibility_menu;
use rune_kit::diff::FileStatus;
pub(super) use visibility_menu::VisibilityMenu;

const SIDE: &str = "open-side";
const DEFAULT: &str = "open-default";
const REVEAL: &str = "reveal";
const DOWNLOAD: &str = "download";
const RELATIVE: &str = "copy-relative";
const ABSOLUTE: &str = "copy-absolute";

#[derive(Clone)]
struct Target {
    file: Location,
    root: Location,
    deleted: bool,
}

impl Target {
    fn menu(&self) -> PopupMenu {
        let open = |id, title, hint| {
            PopupItem::new(id, title)
                .shortcut_hint(hint)
                .enabled(!self.deleted)
        };
        let mut menu = PopupMenu::new().item(open(SIDE, language::open_side(), "Ctrl+Enter"));
        menu = match self.file {
            Location::Remote { .. } => {
                menu.item(PopupItem::new(DOWNLOAD, language::download()).enabled(!self.deleted))
            }
            Location::Local(_) => menu
                .item(open(DEFAULT, language::open_default(), "Alt+Enter"))
                .item(open(REVEAL, language::reveal_file(), "Shift+Alt+R")),
        };
        menu.item(PopupItem::new(RELATIVE, language::copy_relative()).shortcut_hint("Ctrl+C"))
            .item(PopupItem::new(ABSOLUTE, language::copy_absolute()).shortcut_hint("Ctrl+Shift+C"))
    }

    fn show(self, at: PointerPress, tx: &mut Tx) {
        tx.popup_menu(self.menu(), at, move |s: &mut App, chosen, tx| {
            if let Some(action) = chosen {
                self.run(s, action, tx);
            }
        });
    }

    fn run(self, s: &mut App, action: &str, tx: &mut Tx) {
        match action {
            RELATIVE => tx.copy(relative(&self.root, &self.file)),
            ABSOLUTE => tx.copy(self.file.path()),
            _ if self.deleted => (),
            SIDE => s.open_side(self.file, tx),
            DEFAULT | REVEAL => {
                if let Location::Local(path) = self.file {
                    let result = if action == REVEAL {
                        tx.reveal_path(path)
                    } else {
                        tx.open_path(path)
                    };
                    if let Err(e) = result {
                        s.notice = Some(e.to_string());
                    }
                }
            }
            DOWNLOAD => {
                if let Location::Remote { host, path } = self.file {
                    let options = FileDialogOptions {
                        title: language::download().into(),
                        // A remote basename may contain Windows path separators or drive syntax.
                        file_name: path.rsplit('/').next().map(|name| {
                            name.replace(['\\', ':', '*', '?', '"', '<', '>', '|'], "_")
                        }),
                        ..Default::default()
                    };
                    tx.save_file(options, move |s: &mut App, result, _| match result {
                        Ok(Some(dest)) => s.download(host, path, dest),
                        Ok(None) => (),
                        Err(e) => s.notice = Some(language::download_failed(&e.0)),
                    });
                }
            }
            _ => (),
        }
    }
}

// Changed may list files outside the opened subfolder. Do not touch the filesystem:
// a deleted path must still copy, and a symlink must keep its displayed name.
fn relative(root: &Location, file: &Location) -> String {
    match (root, file) {
        (Location::Local(base), Location::Local(path)) => {
            for (n, dir) in base.ancestors().enumerate() {
                if let Ok(rest) = path.strip_prefix(dir) {
                    let mut out = PathBuf::new();
                    for _ in 0..n {
                        out.push("..");
                    }
                    return out.join(rest).to_string_lossy().into_owned();
                }
            }
            file.path()
        }
        (Location::Remote { path: base, .. }, Location::Remote { path, .. }) => {
            let mut dir = base.trim_end_matches('/');
            let mut prefix = String::new();
            loop {
                if let Some(rest) = path.strip_prefix(dir).and_then(|p| p.strip_prefix('/')) {
                    return prefix + rest;
                }
                let Some((parent, _)) = dir.rsplit_once('/') else {
                    return file.path();
                };
                dir = parent;
                prefix.push_str("../");
            }
        }
        _ => file.path(),
    }
}

impl App {
    fn file_target(&self, path: &str, changed: bool) -> Option<Target> {
        let folder = self.folder.as_ref()?;
        let (file, deleted) = if changed {
            let c = self.changes()?;
            let deleted = (0..c.len()).find_map(|i| match c.item(i)? {
                Item::File(f, _) if f.path() == path => Some(f.status == FileStatus::Deleted),
                Item::Other(_, p) if p == path => Some(false),
                _ => None,
            })?;
            (c.full_path(path), deleted)
        } else {
            if !folder.rows().iter().any(|r| !r.dir && r.path == path) {
                return None;
            }
            (folder.full_path(path), false)
        };
        Some(Target {
            file,
            deleted,
            root: folder.root().clone(),
        })
    }

    pub(super) fn file_menu(&mut self, path: &str, changed: bool, at: PointerPress, tx: &mut Tx) {
        if !changed
            && let Some(folder) = self.folder()
            && let Some(entry) = folder.rows().iter().find(|r| r.path == path && r.extra)
            && let Some(top) = folder.top()
        {
            let file = folder.full_path(path);
            let target = Target {
                file,
                root: folder.root().clone(),
                deleted: false,
            };
            if let Some(menu) = VisibilityMenu::new(target, top, entry.dir, at) {
                self.visibility_menu = Some(menu);
                return;
            }
        }
        if let Some(target) = self.file_target(path, changed) {
            target.show(at, tx)
        }
    }

    pub(super) fn file_shortcut(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        let m = key.mods;
        if m.logo || (m.cmd && !m.ctrl) {
            return false;
        }
        let action = match (&key.key, m.ctrl, m.alt, m.shift) {
            (Key::Enter, true, false, false) => SIDE,
            (Key::Enter, false, true, false) => DEFAULT,
            (Key::Command('c' | 'C'), true, false, false) => RELATIVE,
            (Key::Command('c' | 'C'), true, false, true) => ABSOLUTE,
            (Key::Text(t), true, false, shift) if t.eq_ignore_ascii_case("c") => {
                if shift {
                    ABSOLUTE
                } else {
                    RELATIVE
                }
            }
            (Key::Text(t), false, true, true) if t.eq_ignore_ascii_case("r") => REVEAL,
            (Key::Command('r' | 'R'), false, true, true) => REVEAL,
            _ => return false,
        };
        let Some(focus) = tx.focused() else {
            return false;
        };
        let changed = self.list_changes && self.changes().is_some();
        let Some(path) = focus.strip_prefix(if changed { "change:" } else { "file:" }) else {
            return false;
        };
        let Some(target) = self.file_target(path, changed) else {
            return false;
        };
        if !tx.key_repeat() {
            target.run(self, action, tx);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{begin, copied};
    use crate::render::tests::TempDir;

    #[test]
    fn remote_actions_use_remote_paths_and_a_local_save_dialog() {
        let dir = TempDir::new("ssh menu");
        let (mut rt, _rx) = begin(&dir.0.join("session"), vec![]);
        let target = |deleted| Target {
            file: Location::remote("sample", "/repo/lib/src/a.rs").unwrap(),
            root: Location::remote("sample", "/repo/lib/").unwrap(),
            deleted,
        };
        let menu = target(false).menu();
        assert_eq!(menu.entries().len(), 4);
        assert!(menu.find(REVEAL).is_none() && menu.find(DEFAULT).is_none());
        assert!(menu.find(DOWNLOAD).unwrap().is_enabled());
        assert!(!target(true).menu().find(DOWNLOAD).unwrap().is_enabled());
        rt.update(|s, tx| target(false).run(s, RELATIVE, tx));
        assert_eq!(copied(&mut rt).as_deref(), Some("src/a.rs"));
        rt.update(|s, tx| target(true).run(s, ABSOLUTE, tx));
        assert_eq!(copied(&mut rt).as_deref(), Some("/repo/lib/src/a.rs"));
        rt.update(|s, tx| target(false).run(s, DOWNLOAD, tx));
        let (_, options) = rt.file_dialog().unwrap();
        assert_eq!(options.file_name.as_deref(), Some("a.rs"));
    }
}
