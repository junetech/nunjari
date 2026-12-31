use super::reference_tests::{ctrl_c, ctrl_shift_c};
use super::tests::{copied, git, open_changes, press};
use super::*;
use crate::render::tests::TempDir;
use rune::{Mods, Runtime};

fn menu(rt: &mut Runtime<App>, name: &str) {
    let [x, y, w, h] = rt.find_by_role("button", name).unwrap().rect;
    let (x, y) = (x + w / 2., y + h / 2.);
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
}

fn local_shortcuts(rt: &mut Runtime<App>) -> Vec<rune::PathRequest> {
    let mut key = KeyEvent::from(Key::Enter);
    key.mods = Mods::ALT;
    press(rt, key);
    let mut key = KeyEvent::from(Key::Text("R".into()));
    key.mods = Mods::SHIFT | Mods::ALT;
    press(rt, key);
    rt.take_path_requests()
}

#[test]
fn changed_actions_follow_the_clicked_row_and_keep_the_diff() {
    let dir = TempDir::new("file actions");
    super::changes_tests::repository(&dir.0);
    std::fs::write(dir.0.join("other.txt"), "other").unwrap();
    let (mut rt, _rx) = open_changes(&dir.0);
    rt.focus_by_role("button", "Modified a.txt");
    menu(&mut rt, "Untracked other.txt");
    assert!(rt.popup_menu().unwrap().find("open-default").is_some());
    assert!(rt.popup_menu().unwrap().find("download").is_none());
    rt.resolve_popup(Some("copy-relative")).unwrap();
    assert_eq!(copied(&mut rt).as_deref(), Some("other.txt"));
    rt.focus_by_role("button", "Modified a.txt");
    rt.frame(0.1);
    assert_eq!(ctrl_c(&mut rt).as_deref(), Some("a.txt"));
    let requests = local_shortcuts(&mut rt);
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|r| r.path == dir.0.join("a.txt")));
    assert_eq!(requests[0].action, rune::PathAction::Open);
    assert_eq!(requests[1].action, rune::PathAction::Reveal);
    assert_eq!(
        ctrl_shift_c(&mut rt).unwrap(),
        dir.0.join("a.txt").to_string_lossy()
    );
    let mut key = KeyEvent::from(Key::Enter);
    key.mods = Mods::CTRL | Mods::CMD;
    press(&mut rt, key);
    assert_eq!(rt.state.halves.len(), 2);
    assert!(rt.state.halves[0].shown().unwrap().kind == Kind::Changes);
    assert_eq!(
        rt.state.halves[1].shown().unwrap().path,
        Location::Local(dir.0.join("a.txt"))
    );
}

#[test]
fn deleted_file_keeps_both_paths() {
    let dir = TempDir::new("deleted actions");
    super::changes_tests::repository(&dir.0);
    std::fs::remove_file(dir.0.join("a.txt")).unwrap();
    let (mut rt, _rx) = open_changes(&dir.0);
    menu(&mut rt, "Deleted a.txt");
    let popup = rt.popup_menu().unwrap();
    for name in ["open-default", "open-side", "reveal"] {
        assert!(!popup.find(name).unwrap().is_enabled())
    }
    assert!(popup.find("copy-relative").unwrap().is_enabled());
    rt.resolve_popup(Some("copy-absolute")).unwrap();
    rt.focus_by_role("button", "Deleted a.txt");
    assert!(local_shortcuts(&mut rt).is_empty());
    let mut key = KeyEvent::from(Key::Enter);
    key.mods = Mods::CTRL | Mods::CMD;
    press(&mut rt, key);
    assert_eq!(rt.state.halves.len(), 1);
    assert_eq!(
        copied(&mut rt).unwrap(),
        dir.0.join("a.txt").to_string_lossy()
    );
}

#[test]
fn files_use_the_open_folder() {
    let dir = TempDir::new("folder actions");
    super::changes_tests::repository(&dir.0);
    let sub = dir.0.join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("item.txt"), "old").unwrap();
    git(&dir.0, &["add", "sub"]);
    git(&dir.0, &["commit", "-qm", "add"]);
    std::fs::write(sub.join("item.txt"), "new").unwrap();
    let (mut rt, _rx) = open_changes(&sub);
    menu(&mut rt, "Modified sub/item.txt");
    rt.resolve_popup(Some("copy-relative")).unwrap();
    assert_eq!(copied(&mut rt).as_deref(), Some("item.txt"));
    rt.focus_by_role("button", "Modified sub/item.txt");
    rt.frame(0.1);
    assert_eq!(ctrl_c(&mut rt).as_deref(), Some("item.txt"));
    rt.click_by_role("button", language::file_list());
    for _ in 0..4 {
        rt.frame(0.1);
    }
    rt.focus_by_role("button", "item.txt");
    rt.frame(0.1);
    assert_eq!(ctrl_c(&mut rt).as_deref(), Some("item.txt"));
    menu(&mut rt, "item.txt");
    rt.resolve_popup(Some("copy-absolute")).unwrap();
    assert_eq!(
        copied(&mut rt).unwrap(),
        sub.join("item.txt").to_string_lossy()
    );
}

#[test]
fn added_and_renamed_files_open_at_their_new_paths() {
    let dir = TempDir::new("rename actions");
    super::changes_tests::repository(&dir.0);
    git(&dir.0, &["restore", "a.txt"]);
    git(&dir.0, &["mv", "a.txt", "new name.txt"]);
    std::fs::write(dir.0.join("added.txt"), "added").unwrap();
    git(&dir.0, &["add", "added.txt"]);
    let (mut rt, _rx) = open_changes(&dir.0);
    for (status, name) in [("Added", "added.txt"), ("Renamed", "new name.txt")] {
        let label = format!("{status} {name}");
        rt.click_by_role("button", &label);
        rt.frame(0.1);
        assert_eq!(ctrl_c(&mut rt).as_deref(), Some(name));
        menu(&mut rt, &label);
        rt.resolve_popup(Some("open-side")).unwrap();
        rt.frame(0.1);
        assert_eq!(rt.state.halves.len(), 2);
        assert_eq!(
            rt.state.here().shown().unwrap().path,
            Location::Local(dir.0.join(name))
        );
    }
}
