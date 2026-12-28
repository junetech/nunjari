//! Test image loading, zoom, panning, and switching between SVG source and preview.

use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use rune::{Key, Runtime};

use super::tests::{begin, ctrl_wheel, press, shows};
use super::*;
use crate::decode::Area;
use crate::decode::tests::files;
use crate::render::tests::TempDir;
use crate::session::View;
use crate::svg::tests::svg;

fn shown(s: &mut App) -> &mut ImageView {
    let id = s.here().shown().unwrap().id;
    s.image_in(id).expect("a picture")
}

fn begin_with(dir: &TempDir, names: &[&str]) -> (Runtime<App>, Receiver<()>) {
    let paths = names
        .iter()
        .map(|n| Location::Local(dir.0.join(n)))
        .collect();
    begin(&dir.0.join("session.json"), paths)
}

/// Render frames and process events until `done`.
fn wait(rt: &mut Runtime<App>, rx: &Receiver<()>, done: impl Fn(&mut App) -> bool) {
    rt.frame(0.1);
    while !done(&mut rt.state) {
        rx.recv_timeout(Duration::from_secs(20)).expect("a wake-up");
        rt.update(|s, tx| {
            poll(s, 0.0, tx);
        });
        rt.frame(0.1);
    }
}

/// Wait for all visible images to render and the window to become idle.
fn rest(rt: &mut Runtime<App>, rx: &Receiver<()>) {
    loop {
        wait(rt, rx, |s| {
            let ids: Vec<u64> = s
                .halves
                .iter()
                .filter_map(Half::shown)
                .map(|t| t.id)
                .collect();
            let is_settled = |i: &mut ImageView| i.is_settled();
            ids.into_iter()
                .all(|id| s.image_in(id).is_none_or(is_settled))
        });
        if rx.recv_timeout(Duration::from_millis(300)).is_err() {
            return;
        }
        rt.update(|s, tx| {
            poll(s, 0.0, tx);
        });
    }
}

fn picture(rt: &Runtime<App>, name: &str) -> [f32; 4] {
    rt.find_by_role("img", name).expect("the picture").rect
}

fn zoom(rt: &mut Runtime<App>) -> Option<f32> {
    shown(&mut rt.state).view_place().zoom
}

/// Pixel dimensions of the full image and whether a separate region is available.
fn pixels(rt: &mut Runtime<App>) -> ((u32, u32), bool) {
    let (_, _, [whole, part]) = shown(&mut rt.state).state();
    match whole.unwrap().area {
        Area::Whole(w, h) => ((w, h), part.is_some()),
        Area::Part { .. } => panic!("not the whole picture"),
    }
}

fn write(at: &Path, w: u32, h: u32) {
    std::fs::write(at, files::png(w, h)).unwrap();
}

#[test]
fn an_image_opens_fitted_and_zooms_around_the_pointer() {
    let dir = TempDir::new("image");
    write(&dir.0.join("그림 1.PNG"), 2000, 1000);
    let (mut rt, rx) = begin_with(&dir, &["그림 1.PNG"]);
    rest(&mut rt, &rx);
    assert!(shows(&rt, "2000 × 1000"));
    let [x, y, w, h] = picture(&rt, "그림 1.PNG");
    assert_eq!((x, w, h), (12.0, 876.0, 438.0));
    assert_eq!(
        (zoom(&mut rt), pixels(&mut rt)),
        (None, ((876, 438), false))
    );
    assert!(shows(&rt, "44%"));

    // The point under the pointer stays where it is.
    let at = (x + w * 0.75, y + h * 0.5);
    for _ in 0..4 {
        ctrl_wheel(&mut rt, at.0, at.1, 1.0);
    }
    assert_eq!(zoom(&mut rt), Some(0.9));
    let [x, y, w, h] = picture(&rt, "그림 1.PNG");
    assert_eq!((w, h), (1800.0, 900.0));
    assert!((x + w * 0.75 - at.0).abs() < 1.5 && (y + h * 0.5 - at.1).abs() < 1.5);
    rest(&mut rt, &rx);
    assert_eq!(pixels(&mut rt), ((1800, 900), false));

    // Dragging pans the image within its margins.
    let before = picture(&rt, "그림 1.PNG");
    rt.pointer_move(400.0, 300.0);
    rt.pointer_down(400.0, 300.0);
    rt.pointer_move(300.0, 320.0);
    rt.frame(0.1);
    rt.pointer_up(300.0, 320.0);
    rt.frame(0.1);
    rt.frame(0.1);
    let after = picture(&rt, "그림 1.PNG");
    assert_eq!((after[0] - before[0], after[1] - before[1]), (-100.0, 20.0));
    rt.wheel(400.0, 300.0, -5000.0);
    rt.frame(0.1);
    let end = picture(&rt, "그림 1.PNG");
    assert_eq!(end[1] + end[3], 600.0 - 12.0);

    press(&mut rt, Key::Command('0'));
    assert_eq!(zoom(&mut rt), None);
    assert_eq!(picture(&rt, "그림 1.PNG")[2], 876.0);
    press(&mut rt, Key::Command('='));
    assert_eq!(zoom(&mut rt), Some(0.5));
    press(&mut rt, Key::Command('-'));
    assert_eq!(zoom(&mut rt), Some(0.33));
    rt.click_by_role("button", "원본 크기");
    rt.frame(0.1);
    assert_eq!(zoom(&mut rt), Some(1.0));
}

#[test]
fn a_large_image_keeps_only_a_small_one_and_the_part_on_screen() {
    let dir = TempDir::new("large image");
    // The full image needs 41 MiB at this resolution.
    write(&dir.0.join("a.png"), 4500, 2400);
    let (mut rt, rx) = begin_with(&dir, &["a.png"]);
    rest(&mut rt, &rx);
    assert!(!pixels(&mut rt).1);
    rt.click_by_role("button", "원본 크기");
    rest(&mut rt, &rx);
    assert_eq!(pixels(&mut rt), ((900, 480), true));
    let part = |rt: &mut Runtime<App>| match shown(&mut rt.state).state().2[1].unwrap().area {
        Area::Part { of, at } => {
            assert_eq!(of, (4500, 2400));
            at
        }
        Area::Whole(..) => panic!("not a part"),
    };
    let before = part(&mut rt);
    assert!(before[2] < 2000 && before[3] < 1500, "{before:?}");
    // A short pan reuses the cached pixels.
    rt.wheel(400.0, 300.0, -100.0);
    rest(&mut rt, &rx);
    assert_eq!(part(&mut rt), before);
    rt.wheel(400.0, 300.0, -1500.0);
    rest(&mut rt, &rx);
    assert!(part(&mut rt)[1] > before[1]);
    assert!(!shows(&rt, language::reduced()));
}

#[test]
fn an_image_is_drawn_again_only_after_a_change() {
    let dir = TempDir::new("image change");
    let path = dir.0.join("a.png");
    write(&path, 300, 200);
    let (mut rt, rx) = begin_with(&dir, &["a.png"]);
    rest(&mut rt, &rx);
    assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());

    // Test both an in-place write and a file replacement.
    write(&path, 200, 300);
    wait(&mut rt, &rx, |s| {
        s.here().shown().is_some_and(is_size((200.0, 300.0)))
    });
    let new = dir.0.join("a.tmp");
    write(&new, 120, 90);
    std::fs::rename(&new, &path).unwrap();
    wait(&mut rt, &rx, |s| {
        s.here().shown().is_some_and(is_size((120.0, 90.0)))
    });
    std::fs::remove_file(&path).unwrap();
    rest(&mut rt, &rx);
    // Keep the previous image visible while the file is missing.
    assert_eq!(pixels(&mut rt).0, (120, 90));
    write(&path, 50, 40);
    wait(&mut rt, &rx, |s| {
        s.here().shown().is_some_and(is_size((50.0, 40.0)))
    });
}

fn is_size(size: (f32, f32)) -> impl Fn(&Tab) -> bool {
    move |tab| match &tab.viewer {
        Some(Viewer::Image(i)) => i.state().0.is_some_and(|info| info.size == size),
        _ => false,
    }
}

#[test]
fn hidden_images_hold_no_pixels() {
    let dir = TempDir::new("image tabs");
    write(&dir.0.join("a.png"), 300, 200);
    std::fs::write(dir.0.join("b.gif"), files::gif(2)).unwrap();
    let (mut rt, rx) = begin_with(&dir, &["a.png", "b.gif"]);
    rest(&mut rt, &rx);
    // The first tab has never been visible.
    let viewers = |s: &App| -> Vec<Option<bool>> {
        let drawn = |t: &Tab| match &t.viewer {
            Some(Viewer::Image(i)) => Some(i.is_drawn()),
            _ => None,
        };
        s.tabs().map(drawn).collect()
    };
    assert_eq!(viewers(&rt.state), [None, Some(true)]);
    rt.update(|s, tx| s.activate(0, 0, tx));
    rest(&mut rt, &rx);
    assert_eq!(viewers(&rt.state), [Some(true), Some(false)]);
    // Switch tabs twice in quick succession. Late results must stay in the original tab.
    for i in [1, 0, 1, 0, 1] {
        rt.update(|s, tx| s.activate(0, i, tx));
        rt.frame(0.1);
    }
    rest(&mut rt, &rx);
    assert_eq!(viewers(&rt.state), [Some(false), Some(true)]);
    assert!(shows(&rt, "16 × 8"));
}

const GRAPH: &str = "<text x=\"5\" y=\"20\">시간</text>\n<circle cx=\"50\" cy=\"50\" r=\"9\"/>";

#[test]
fn an_svg_file_has_a_picture_and_a_source() {
    let dir = TempDir::new("svg views");
    let path = dir.0.join("그래프.SVG");
    std::fs::write(&path, svg((100, 80), GRAPH)).unwrap();
    let (mut rt, rx) = begin_with(&dir, &["그래프.SVG"]);
    rest(&mut rt, &rx);
    assert!(shows(&rt, "100 × 80") && !shows(&rt, "글꼴 크기"));
    for _ in 0..3 {
        press(&mut rt, Key::Command('='));
    }
    let before = shown(&mut rt.state).view_place();
    assert!(before.zoom.is_some());

    // Search switches to source view, as in Markdown.
    press(&mut rt, Key::Command('f'));
    let id = rt.state.here().shown().unwrap().id;
    assert!(rt.state.image_in(id).is_none());
    assert!(rt.state.text_in(id).unwrap().is_searching());
    rest(&mut rt, &rx);
    // Zooming in source view changes the font size without affecting the preview.
    press(&mut rt, Key::Command('='));
    rt.click_by_role("button", "그림으로 보기");
    rest(&mut rt, &rx);
    assert_eq!(shown(&mut rt.state).view_place(), before);
    assert!(shown(&mut rt.state).is_drawn());

    // The source remains accessible even if the SVG is malformed.
    std::fs::write(&path, "<svg><g>\n").unwrap();
    wait(&mut rt, &rx, |s| shown(s).state().1.is_some());
    rt.click_by_role("button", "원문 보기");
    rt.frame(0.1);
    assert_eq!(
        rt.state.shown_text(id).unwrap().line_text(0),
        Some("<svg><g>")
    );
}

#[test]
fn both_views_of_an_svg_file_follow_its_changes() {
    let dir = TempDir::new("svg halves");
    let path = dir.0.join("a.svg");
    std::fs::write(&path, svg((100, 80), GRAPH)).unwrap();
    let (mut rt, rx) = begin_with(&dir, &["a.svg"]);
    rest(&mut rt, &rx);
    let left = rt.state.here().shown().unwrap().id;
    rt.update(|s, tx| s.copy_tab(left, tx));
    rest(&mut rt, &rx);
    let right = rt.state.here().shown().unwrap().id;
    assert_ne!(left, right);
    rt.update(|s, tx| s.text_in(left).unwrap().open_search(tx));
    rt.update(|s, tx| s.step(right, Step::Larger, None, tx));
    rest(&mut rt, &rx);
    assert!(rt.state.image_in(left).is_none());
    assert!(rt.state.image_in(right).unwrap().is_drawn());

    std::fs::write(&path, svg((60, 40), "<g/>\n<!-- 새 줄 -->\n")).unwrap();
    wait(&mut rt, &rx, |s| {
        let info = s.image_in(right).unwrap().state().0;
        let has_picture = info.unwrap().size == (60.0, 40.0);
        has_picture && s.text_in(left).unwrap().lines() == 3
    });
}

#[test]
fn a_new_start_shows_pictures_as_they_were() {
    let dir = TempDir::new("image session");
    write(&dir.0.join("a.png"), 2000, 1000);
    std::fs::write(dir.0.join("b.svg"), svg((100, 80), GRAPH)).unwrap();
    let (mut rt, rx) = begin_with(&dir, &["b.svg", "a.png"]);
    rest(&mut rt, &rx);
    rt.update(|s, tx| shown(s).choose("300", tx));
    rt.frame(0.1);
    rt.wheel(400.0, 300.0, -700.0);
    rest(&mut rt, &rx);
    let place = shown(&mut rt.state).view_place();
    assert!(place.y > 0.55, "{place:?}");
    rt.update(|s, tx| s.activate(0, 0, tx));
    rest(&mut rt, &rx);
    press(&mut rt, Key::Command('f'));
    rest(&mut rt, &rx);
    rt.update(windows::on_quit);
    drop(rt);

    let (mut rt, rx) = begin_with(&dir, &[]);
    rest(&mut rt, &rx);
    let id = rt.state.here().shown().unwrap().id;
    // The tab was in SVG source view.
    assert!(rt.state.image_in(id).is_none());
    assert_eq!(rt.state.text_in(id).unwrap().lines(), 2);
    rt.update(|s, tx| s.activate(0, 1, tx));
    rest(&mut rt, &rx);
    let View { zoom, x, y } = shown(&mut rt.state).view_place();
    assert_eq!(zoom, place.zoom);
    assert!((x - place.x).abs() < 1e-3 && (y - place.y).abs() < 1e-3);
}

#[test]
fn a_larger_window_does_not_lose_the_place() {
    let dir = TempDir::new("image window");
    write(&dir.0.join("a.png"), 1000, 700);
    let (mut rt, rx) = begin_with(&dir, &["a.png"]);
    rest(&mut rt, &rx);
    rt.update(|s, tx| shown(s).choose("100", tx));
    rt.frame(0.1);
    rt.wheel(400.0, 300.0, 700.0);
    rt.wheel(400.0, 300.0, -120.0);
    rest(&mut rt, &rx);
    let place = shown(&mut rt.state).view_place();
    let before = picture(&rt, "a.png");
    // The larger window fits the full image height but still allows horizontal panning.
    let resize = |rt: &mut Runtime<App>, height: f32| {
        rt.set_viewport((900.0, height), 1.0);
        // The first frame updates the viewport size.
        rt.frame(0.1);
        rest(rt, &rx);
    };
    resize(&mut rt, 1000.0);
    assert_eq!(shown(&mut rt.state).view_place(), place);
    rt.pointer_move(400.0, 300.0);
    rt.pointer_down(400.0, 300.0);
    rt.pointer_move(360.0, 300.0);
    rt.frame(0.1);
    rt.pointer_up(360.0, 300.0);
    rt.frame(0.1);
    resize(&mut rt, 600.0);
    let now = shown(&mut rt.state).view_place();
    assert!(now.x > place.x + 0.03 && now.y == place.y, "{now:?}");
    assert_eq!(picture(&rt, "a.png")[1], before[1]);
}

#[test]
fn a_note_tells_about_fewer_pixels_only_when_no_more_are_coming() {
    let dir = TempDir::new("image note");
    std::fs::write(dir.0.join("a.svg"), svg((400, 300), GRAPH)).unwrap();
    let (mut rt, rx) = begin_with(&dir, &["a.svg"]);
    rest(&mut rt, &rx);
    rt.update(|s, tx| shown(s).choose("400", tx));
    rt.frame(0.1);
    assert!(!shown(&mut rt.state).is_settled());
    assert!(!shows(&rt, language::reduced()));
    rest(&mut rt, &rx);
    assert!(!shows(&rt, language::reduced()));
}

#[test]
#[ignore = "needs a server"]
fn server_images_follow_their_changes() {
    let server = crate::server_tests::Server::alone();
    server.write("a.png", &files::png(40, 20));
    server.write("그래프.svg", svg((100, 80), GRAPH).as_bytes());
    let dir = TempDir::new("server images");
    let paths = vec![server.at("a.png"), server.at("그래프.svg")];
    let (mut rt, rx) = begin(&dir.0.join("session.json"), paths);
    rest(&mut rt, &rx);
    assert!(shows(&rt, "100 × 80"));
    let has = |size| move |s: &mut App| shown(s).state().0.is_some_and(|i| i.size == size);
    server.write("그래프.svg", svg((60, 40), "<g/>").as_bytes());
    wait(&mut rt, &rx, has((60.0, 40.0)));
    rt.update(|s, tx| s.activate(0, 0, tx));
    rest(&mut rt, &rx);
    assert!(shows(&rt, "40 × 20"));
    server.write("a.png", &files::bmp(30, 50));
    wait(&mut rt, &rx, has((30.0, 50.0)));
}

/// Images reload after reconnection even if the user switches tabs while offline.
#[test]
#[ignore = "needs a server"]
fn server_pictures_in_a_note_return_after_reconnecting() {
    let server = crate::server_tests::Server::alone();
    server.write("a.png", &files::png(40, 20));
    server.write("note.md", b"# note\n\n![](a.png)\n");
    let dir = TempDir::new("server note");
    let local = dir.0.join("b.txt");
    std::fs::write(&local, "b").unwrap();
    let paths = vec![server.at("note.md"), Location::Local(local)];
    let (mut rt, rx) = begin(&dir.0.join("session.json"), paths);
    rt.update(|s, tx| s.activate(0, 0, tx));
    let note = |s: &mut App| {
        let note = s.text_in(s.here().shown().unwrap().id).unwrap();
        note.rendered().map(|r| r.loaded()).unwrap_or_default()
    };
    // Wait for the first file report and the image before cutting the connection.
    wait(&mut rt, &rx, |s| {
        let (connection, pictures) = note(s);
        connection > 0 && pictures == [Some(true)]
    });

    let cut_off = ["a.png", "note.md"].map(|name| format!("{}/{name}", server.folder));
    *crate::ssh::CUT_OFF.lock().unwrap() = cut_off.to_vec();
    let find = format!("pgrep -f -- 'python3 -c .*{}'", server.folder);
    server.run(&format!(
        "for p in $({find}); do [ $p = $$ ] || kill $p; done"
    ));
    for tab in [1, 0] {
        rt.update(|s, tx| s.activate(0, tab, tx));
        // The first few frames can still show the previous tab.
        for _ in 0..4 {
            rt.frame(0.1);
        }
    }
    wait(&mut rt, &rx, |s| note(s).1 == [Some(false)]);

    crate::ssh::CUT_OFF.lock().unwrap().clear();
    wait(&mut rt, &rx, |s| note(s).1 == [Some(true)]);
}
