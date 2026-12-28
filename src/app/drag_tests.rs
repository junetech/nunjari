//! Tests of a selection dragged past the edge of the window in a PDF.

use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use rune::{Key, Runtime};

use super::tests::{PAGE, copied, on_page, open_pages, press, read_pages};
use super::*;
use crate::render::tests::TempDir;

/// Draws the frame that follows input. Then lets up to `seconds` pass on the program's clock
/// and returns whether the window comes to rest.
fn rests(rt: &mut Runtime<App>, rx: &Receiver<()>, seconds: f64) -> bool {
    let moving = rt.frame(0.0);
    comes_to_rest(rt, rx, moving, seconds)
}

/// As in the real window, a frame is drawn only when a timer, an animation or a worker thread
/// asks for it. `moving`: the last frame left an animation running.
fn comes_to_rest(rt: &mut Runtime<App>, rx: &Receiver<()>, mut moving: bool, seconds: f64) -> bool {
    let end = rt.clock + seconds;
    while rt.clock < end {
        let next = match rt.next_wake() {
            _ if rx.try_iter().count() > 0 => Duration::ZERO,
            _ if moving => Duration::from_millis(16),
            Some(due) => due,
            // The program's clock stands still while the worker threads finish.
            None if rx.recv_timeout(Duration::from_millis(200)).is_ok() => Duration::ZERO,
            None => return true,
        };
        moving = rt.frame(next.as_secs_f64());
    }
    false
}

/// Opens six pages, enlarges them `steps` times and presses the button on the first one.
fn hold(dir: &TempDir, steps: usize) -> (Runtime<App>, Receiver<()>) {
    let (mut rt, rx) = open_pages(dir, &[PAGE; 6]);
    rt.poll = Some(poll);
    for _ in 0..steps {
        press(&mut rt, Key::Command('+'));
    }
    assert!(rests(&mut rt, &rx, 10.0));
    press_at_the_top(&mut rt, &rx);
    (rt, rx)
}

fn press_at_the_top(rt: &mut Runtime<App>, rx: &Receiver<()>) {
    let (x, y) = on_page(rt, 1, 0.5, 0.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    assert!(rests(rt, rx, 5.0));
}

/// Where the pages are, and the farthest they can go.
fn place(rt: &Runtime<App>) -> ((f64, f64), (f64, f64)) {
    let at = rt.scroll_offset_f64("document0").expect("the pages");
    (at, rt.scroll_max_f64("document0").expect("the pages"))
}

fn run_poll(rt: &mut Runtime<App>) {
    rt.update(|s, tx| {
        poll(s, 0.0, tx);
    });
}

/// How many of the pages have their text selected.
fn selected(rt: &mut Runtime<App>, rx: &Receiver<()>) -> usize {
    while read_pages(&rt.state) < 6 {
        rx.recv_timeout(Duration::from_secs(20)).expect("text");
        run_poll(rt);
    }
    press(rt, Key::Command('c'));
    copied(rt).map_or(0, |text| text.matches("makespan").count())
}

#[test]
fn a_drag_held_past_the_last_page_lets_the_window_rest() {
    let dir = TempDir::new("drag-end");
    let (mut rt, rx) = hold(&dir, 0);
    rt.pointer_move(700.0, 700.0);
    assert!(!rests(&mut rt, &rx, 0.5), "the pages move");
    let (at, max) = place(&rt);
    assert!(0.0 < at.1 && at.1 < max.1, "{at:?} {max:?}");
    assert!(rests(&mut rt, &rx, 30.0), "a timer goes on at the bottom");
    assert_eq!(place(&rt).0.1, max.1);
    // The button is still down.
    assert_eq!(selected(&mut rt, &rx), 6);

    // The pointer goes to the other side.
    rt.pointer_move(700.0, -100.0);
    assert!(!rests(&mut rt, &rx, 0.5), "the pages move up");
    assert!(rests(&mut rt, &rx, 30.0), "a timer goes on at the top");
    assert_eq!(place(&rt).0.1, 0.0);
    // Over the pages, and out again.
    rt.pointer_move(700.0, 300.0);
    assert!(rests(&mut rt, &rx, 5.0));
    assert_eq!(place(&rt).0.1, 0.0);
    rt.pointer_move(700.0, 700.0);
    assert!(rests(&mut rt, &rx, 30.0));
    assert_eq!(place(&rt).0.1, max.1);
    rt.pointer_up(700.0, 700.0);
    assert!(rests(&mut rt, &rx, 5.0));
    assert_eq!(selected(&mut rt, &rx), 6);
}

/// The worker thread draws the last pages before it reads their text, so the text can arrive
/// long after the pages have stopped.
#[test]
fn text_that_arrives_after_the_pages_stop_is_selected() {
    let dir = TempDir::new("drag-late");
    let (mut rt, rx) = hold(&dir, 0);
    // From here on only the messages of the worker thread run `poll`, and no animation does.
    rt.poll = None;
    rt.pointer_move(700.0, 900.0);
    rt.frame(0.0);
    let max = place(&rt).1;
    rt.update(|_, tx| tx.scroll_to_instant("document0", 0.0, max.1 as f32 - 1.0));
    rt.frame(0.0);
    run_poll(&mut rt);
    rt.frame(0.0);
    assert_eq!(place(&rt).0.1, max.1);
    assert_eq!(selected(&mut rt, &rx), 6);
}

#[test]
fn a_drag_past_a_corner_goes_on_in_the_direction_that_is_left() {
    let dir = TempDir::new("drag-corner");
    let (mut rt, rx) = hold(&dir, 2);
    let max = place(&rt).1;
    assert!(100.0 < max.0 && max.0 < max.1, "{max:?}");
    rt.pointer_move(1100.0, 700.0);
    while place(&rt).0.0 < max.0 {
        assert!(!rests(&mut rt, &rx, 0.1), "{:?}", place(&rt));
    }
    assert!(place(&rt).0.1 < max.1);
    assert!(rests(&mut rt, &rx, 30.0));
    assert_eq!(place(&rt).0, max);
    // Already at the bottom, the pages still go to the left.
    rt.pointer_move(-200.0, 700.0);
    assert!(rests(&mut rt, &rx, 30.0));
    assert_eq!(place(&rt).0, (0.0, max.1));
}

#[test]
fn a_held_drag_goes_on_when_the_pages_can_move_again() {
    let dir = TempDir::new("drag-again");
    let (mut rt, rx) = hold(&dir, 0);
    rt.pointer_move(700.0, 700.0);
    assert!(rests(&mut rt, &rx, 30.0));
    let max = place(&rt).1;
    // The wheel moves them back, also by so little that the same pages stay on screen.
    for by in [3.0, 400.0] {
        rt.wheel(700.0, 300.0, by);
        let moving = rt.frame(0.0);
        assert!(place(&rt).0.1 < max.1);
        assert!(rt.next_wake().is_some(), "the timer starts again");
        assert!(comes_to_rest(&mut rt, &rx, moving, 30.0));
        assert_eq!(place(&rt).0.1, max.1);
    }
    // Larger pages end farther down.
    press(&mut rt, Key::Command('+'));
    assert!(rests(&mut rt, &rx, 30.0));
    let (at, larger) = place(&rt);
    assert!(larger.1 > max.1 + 100.0, "{max:?} {larger:?}");
    assert_eq!(at.1, larger.1);
    assert_eq!(selected(&mut rt, &rx), 6);
}

#[test]
fn a_drag_past_the_edge_ends_with_the_focus_the_capture_or_the_tab() {
    let dir = TempDir::new("drag-ends");
    let (mut rt, rx) = hold(&dir, 0);
    let other = dir.0.join("b.txt");
    std::fs::write(&other, "text\n").unwrap();
    let ends: [fn(&mut Runtime<App>, &Path); 3] = [
        |rt, _| rt.window_focus(false),
        |rt, _| rt.cancel_pointer(),
        |rt, other| {
            rt.update(|s, tx| s.open_file(Location::Local(other.to_owned()), tx));
            rt.frame(0.1);
            rt.update(|s, tx| s.activate(0, 0, tx));
        },
    ];
    for end in ends {
        rt.pointer_move(700.0, 640.0);
        assert!(!rests(&mut rt, &rx, 0.5));
        end(&mut rt, &other);
        assert!(rests(&mut rt, &rx, 5.0));
        let (at, max) = place(&rt);
        assert!(0.0 < at.1 && at.1 < max.1, "{at:?} {max:?}");
        // A new drag works as the first one did.
        rt.window_focus(true);
        rt.pointer_up(700.0, 640.0);
        rt.update(|_, tx| tx.scroll_to_instant("document0", 0.0, 0.0));
        assert!(rests(&mut rt, &rx, 5.0));
        press_at_the_top(&mut rt, &rx);
    }
}

/// While the window is hidden nothing runs. The drag goes on when it is shown again.
#[test]
fn a_held_drag_waits_while_the_window_is_hidden() {
    let dir = TempDir::new("drag-hidden");
    let (mut rt, rx) = hold(&dir, 0);
    rt.pointer_move(700.0, 700.0);
    assert!(!rests(&mut rt, &rx, 0.5));
    rt.set_live_visible(false);
    assert!(rests(&mut rt, &rx, 5.0));
    let (at, max) = place(&rt);
    assert!(at.1 < max.1, "{at:?} {max:?}");
    rt.set_live_visible(true);
    assert!(rests(&mut rt, &rx, 30.0));
    assert_eq!(place(&rt).0.1, max.1);
    assert_eq!(selected(&mut rt, &rx), 6);
}
