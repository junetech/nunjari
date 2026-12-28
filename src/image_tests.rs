use super::*;

fn info(size: (f32, f32), is_drawing: bool) -> Info {
    Info {
        version: 1,
        size,
        is_drawing,
        has_parts: true,
        lacks: Lacks::default(),
    }
}

#[test]
fn a_picture_fits_into_the_window() {
    let fit =
        |size, is_drawing, scale| Frame::new(&info(size, is_drawing), None, (824.0, 624.0), scale);
    // The margins are 12 points, and nothing is left to scroll.
    let frame = fit((1600.0, 900.0), false, 1.0);
    assert_eq!((frame.size, frame.at), ((800, 450), (12, 87)));
    assert_eq!(frame.content, (824, 624));
    let frame = fit((900.0, 1600.0), false, 1.0);
    assert_eq!(frame.size, (338, 600));
    // On a display at 150% the window has more pixels, and they are all used.
    assert_eq!(fit((1600.0, 900.0), false, 1.5).size, (1200, 675));
    // A small image keeps its size: one pixel of it is one pixel of the screen.
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let frame = fit((100.0, 50.0), false, scale);
        assert_eq!((frame.size, frame.factor), ((100, 50), 1.0));
    }
    // A drawing has no pixels of its own and fills the window, but not without limit.
    assert_eq!(fit((400.0, 100.0), true, 1.0).size, (800, 200));
    assert_eq!(fit((16.0, 16.0), true, 1.5).size, (192, 192));
    // A window without room.
    let none = Frame::new(&info((9.0, 9.0), false), None, (5.0, 5.0), 1.0);
    assert_eq!(none.size, (1, 1));
}

#[test]
fn a_zoom_of_100_percent_is_defined_by_the_kind_of_picture() {
    for scale in [1.0, 1.25, 1.5] {
        let at = |is_drawing, zoom| {
            let info = info((200.0, 100.0), is_drawing);
            Frame::new(&info, Some(zoom), (400.0, 300.0), scale).size
        };
        // Pixels of the screen for an image, and points for a drawing.
        assert_eq!(at(false, 1.0), (200, 100));
        assert_eq!(at(false, 2.0), (400, 200));
        let points = |p: f32| (p * scale).round() as u32;
        assert_eq!(at(true, 1.0), (points(200.0), points(100.0)));
    }
}

#[test]
fn a_position_leads_to_the_same_share() {
    let frame = Frame::new(
        &info((500.0, 300.0), false),
        Some(4.0),
        (400.0, 300.0),
        1.25,
    );
    for share in [(0.0, 0.0), (0.3, 0.9), (1.0, 1.0)] {
        let (x, y) = frame.position(share);
        let back = frame.share(x, y);
        assert!((back.0 - share.0).abs() < 1e-4 && (back.1 - share.1).abs() < 1e-4);
    }
}

#[test]
fn the_part_on_screen_has_room_around_it() {
    let frame = Frame::new(
        &info((5000.0, 3000.0), false),
        Some(2.0),
        (800.0, 600.0),
        1.0,
    );
    assert_eq!(frame.shown((0.0, 0.0), (800.0, 600.0)), [0, 0, 788, 588]);
    let shown = frame.shown((3012.0, 2012.0), (800.0, 600.0));
    assert_eq!(shown, [3000, 2000, 800, 600]);
    let end = frame.shown((1e9, 1e9), (800.0, 600.0));
    assert_eq!(end, [9999, 5999, 1, 1]);

    let size = frame.size;
    assert_eq!(
        around(shown, size, 8192, 32 << 20),
        [2600, 1700, 1600, 1200]
    );
    assert_eq!(
        around([0, 0, 800, 600], size, 8192, 32 << 20),
        [0, 0, 1200, 900]
    );
    // Less room if there is less memory, and none at all if the part is too large already.
    assert_eq!(
        around(shown, size, 8192, 1000 * 750 * 4),
        [2900, 1925, 1000, 750]
    );
    assert_eq!(around(shown, size, 8192, 9), shown);
    assert_eq!(around(shown, size, 700, u64::MAX), [3000, 1950, 700, 700]);
    assert!(covers([2600, 1700, 1600, 1200], shown));
    assert!(!covers([2600, 1700, 1100, 1200], shown));
}

#[test]
fn the_bar_tells_what_a_preview_lacks() {
    assert_eq!(lacks(&Lacks::default()), None);
    let some = Lacks {
        files: 2,
        letters: ('ㄱ'..='ㅎ').collect(),
        ..Lacks::default()
    };
    let text = lacks(&some).unwrap();
    assert!(text.contains("2") && text.contains("ㄱㄲㄳㄴㄵ)"), "{text}");
}
