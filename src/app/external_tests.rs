//! Test link confirmation before opening a browser or mail app.
//! Rune records the requests in these tests, so no other program starts.

use rune::{CopyError, ElementInfo, Key, KeyEvent, Mods, OpenUrlError, Runtime};

use super::compat_tests::{both, save};
use super::gfm_tests::{click, click_on, find};
use super::heading_tests::{document_in, open, rest};
use super::reference_tests::{absolute, ctrl_c, ctrl_shift_c, select};
use super::tests::{copied, names, press, shows};
use super::*;
use crate::markdown::Rendered;
use crate::render::tests::TempDir;

const BROWSER: &str = "이 주소를 브라우저에서 열까요?";
const MAIL: &str = "이 주소로 메일을 작성할까요?";
const OPEN_BROWSER: &str = "브라우저에서 열기";
const OPEN_MAIL: &str = "메일 앱 열기";
const COPY_ADDRESS: &str = "주소 복사";
const CANCEL: &str = "취소";

/// The visible elements of the dialog.
fn dialog(rt: &Runtime<App>) -> Vec<ElementInfo> {
    let mut all = rt.elements();
    all.retain(|e| e.path.contains("/external/") && !e.exiting);
    all
}

/// Dialog text in reading order, or an empty list if the dialog is closed.
pub(super) fn asked(rt: &Runtime<App>) -> Vec<String> {
    dialog(rt).into_iter().filter_map(|e| e.text).collect()
}

#[track_caller]
fn button(rt: &Runtime<App>, label: &str) -> [f32; 4] {
    let mut all = dialog(rt).into_iter();
    let found = all.find(|e| e.role == "button" && e.label.as_deref() == Some(label));
    found.unwrap_or_else(|| panic!("No {label}")).rect
}

/// Click a button of the dialog, long enough after the last click.
#[track_caller]
pub(super) fn choose(rt: &mut Runtime<App>, label: &str) {
    rest(rt);
    click_on(rt, button(rt, label));
}

/// The label of the button with the focus.
fn focused(rt: &Runtime<App>) -> Option<String> {
    dialog(rt).into_iter().find(|e| e.focused)?.label
}

/// Check that no URL or clipboard request was sent.
#[track_caller]
pub(super) fn nothing_happened(rt: &mut Runtime<App>) {
    assert_eq!(rt.take_url_requests(), [""; 0]);
    assert_eq!(copied(rt), None);
}

/// Take the text that the dialog copies and report the result to it.
#[track_caller]
pub(super) fn finish_copy(rt: &mut Runtime<App>, result: Result<(), CopyError>) -> String {
    let write = rt.take_copy_request().expect("a copy");
    assert!(rt.complete_copy(write.id().unwrap(), result));
    rest(rt);
    write.content().text().to_owned()
}

/// Click a button that opens the address, and hold the request. The returned function reports the
/// result to the callback of the request. Rune holds requests for some windows, so no program
/// starts.
#[track_caller]
fn hold_opening(
    rt: &mut Runtime<App>,
    label: &str,
    uri: &str,
) -> impl FnOnce(&mut Runtime<App>, Result<(), OpenUrlError>) + use<> {
    let host = &mut rt.core_mut().host;
    (host.defer_open_urls, host.open_urls_natively) = (true, true);
    choose(rt, label);
    let host = &mut rt.core_mut().host;
    let mut held = host.take_pending_open_urls();
    (host.defer_open_urls, host.open_urls_natively) = (false, false);
    assert_eq!(held.len(), 1, "{label}");
    let request = held.remove(0);
    assert_eq!(request.url, uri);
    let report = request.opened.and_then(|o| o.take()).unwrap();
    move |rt, result| {
        rt.core_mut().url_opened(report, result);
        rest(rt);
    }
}

fn middle([x, y, w, h]: [f32; 4]) -> (f32, f32) {
    (x + w / 2.0, y + h / 2.0)
}

/// Click without a wait, so that another click can follow within the time of a double click.
fn quick_click(rt: &mut Runtime<App>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
}

fn ctrl(c: char) -> KeyEvent {
    let mut key = KeyEvent::from(Key::Command(c));
    key.mods = Mods::CTRL;
    key
}

/// Read the document again as if it came from a server. This needs no connection.
fn move_to_server(rt: &mut Runtime<App>, text: &str) {
    let at = Location::parse("server:/논문/a.md".as_ref(), None);
    let wake = rt.state.wake.clone().unwrap();
    let tab = rt.state.here().shown().unwrap().id;
    let mut document = Rendered::new(&at, tab, wake, &Place::Start);
    document.set_source(text);
    *document_in(rt, tab) = document;
    rt.state.halves[0].tabs[0].path = at;
    rt.update(|_, _| {});
    rest(rt);
}

/// Try each choice for the only link of a document.
#[track_caller]
fn try_each_choice(rt: &mut Runtime<App>, link: &str, address: &str, uri: &str) {
    let (title, open) = match uri.starts_with("mailto:") {
        true => (MAIL, OPEN_MAIL),
        false => (BROWSER, OPEN_BROWSER),
    };
    let tabs = names(&rt.state);
    let texts = [title, address, open, COPY_ADDRESS, CANCEL];
    let ask = |rt: &mut Runtime<App>| {
        rest(rt);
        click(rt, "link", link);
        assert_eq!(asked(rt), texts, "{link}");
        assert_eq!(focused(rt).as_deref(), Some(CANCEL), "{link}");
        nothing_happened(rt);
    };
    ask(rt);
    choose(rt, CANCEL);
    assert_eq!(asked(rt), [""; 0], "{link}");
    nothing_happened(rt);
    ask(rt);
    press(rt, Key::Escape);
    assert_eq!(asked(rt), [""; 0], "{link}");
    nothing_happened(rt);
    ask(rt);
    choose(rt, COPY_ADDRESS);
    assert_eq!(finish_copy(rt, Ok(())), address);
    assert_eq!(asked(rt), [""; 0], "{link}");
    assert_eq!(rt.state.notice.as_deref(), Some("주소를 복사했습니다."));
    nothing_happened(rt);
    ask(rt);
    assert_eq!(rt.state.notice, None, "{link}");
    choose(rt, open);
    assert_eq!(rt.take_url_requests(), [uri], "{link}");
    assert_eq!(asked(rt), [""; 0], "{link}");
    nothing_happened(rt);
    assert_eq!(rt.state.notice, None, "{link}");
    assert_eq!(names(&rt.state), tabs, "{link}");
}

#[test]
fn a_web_page_opens_only_after_the_user_agrees() {
    let dir = TempDir::new("external-web");
    let long = format!("https://example.org/{}/끝", "가나다/abc".repeat(300));
    for (n, (source, link, address)) in [
        (
            "<https://example.org/a>",
            "https://example.org/a",
            "https://example.org/a",
        ),
        (
            "www.example.org/b",
            "www.example.org/b",
            "http://www.example.org/b",
        ),
        // The text of a link does not hide its destination.
        (
            "[https://example.org](https://example.com/path)",
            "https://example.org",
            "https://example.com/path",
        ),
        (
            "[문서](HTTP://Example.org:8080/a%20b/c?q=1&r=%2F%EA%B0%80#절-%231)",
            "문서",
            "http://Example.org:8080/a%20b/c?q=1&r=%2F%EA%B0%80#절-%231",
        ),
        // Characters that have no visible form.
        (
            "[문서](<https://example.org/a b\u{202e}c\u{200b}>)",
            "문서",
            "https://example.org/a%20b%E2%80%AEc%E2%80%8B",
        ),
        (&format!("[긴 주소]({long})"), "긴 주소", &long),
    ]
    .into_iter()
    .enumerate()
    {
        for (end, text) in both(&format!("앞\n\n{source}\n\n뒤\n")) {
            let (mut rt, _rx) = open(&dir, &format!("{end}-{n}.md"), &text);
            try_each_choice(&mut rt, link, address, address);
            move_to_server(&mut rt, &text);
            try_each_choice(&mut rt, link, address, address);
        }
    }
}

#[test]
fn a_mail_link_opens_only_after_the_user_agrees() {
    let dir = TempDir::new("external-mail");
    for (n, (source, link, address, uri)) in [
        (
            "<foo@bar.example.com>",
            "foo@bar.example.com",
            "foo@bar.example.com",
            "mailto:foo@bar.example.com",
        ),
        (
            "[지원팀](mailto:actual@example.com)",
            "지원팀",
            "actual@example.com",
            "mailto:actual@example.com",
        ),
        (
            "[문의](MAILTO:a+b@example.org)",
            "문의",
            "a+b@example.org",
            "mailto:a+b@example.org",
        ),
        // Decode the address once.
        (
            "<a%3Fb@example.org>",
            "a%3Fb@example.org",
            "a%3Fb@example.org",
            "mailto:a%253Fb@example.org",
        ),
        (
            "[문의](mailto:a%3Fb@example.org)",
            "문의",
            "a?b@example.org",
            "mailto:a%3Fb@example.org",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("앞\n\n{source}\n\n뒤\n");
        let (mut rt, _rx) = open(&dir, &format!("{n}.md"), &text);
        try_each_choice(&mut rt, link, address, uri);
        move_to_server(&mut rt, &text);
        try_each_choice(&mut rt, link, address, uri);
    }
}

#[test]
fn a_mail_link_with_other_fields_opens_nothing() {
    let dir = TempDir::new("external-mail-refused");
    for (n, link) in [
        "mailto:a@example.org,b@example.org",
        "mailto:a@example.org?cc=b@example.org",
        "mailto:a@example.org?subject=x",
        "mailto:a@example.org%0D%0ABcc:b@example.org",
        "mailto:a%zz@example.org",
        "mailto:",
    ]
    .into_iter()
    .enumerate()
    {
        let (mut rt, _rx) = open(&dir, &format!("{n}.md"), &format!("[문의]({link})\n"));
        click(&mut rt, "link", "문의");
        assert_eq!(asked(&rt), [""; 0], "{link}");
        assert!(shows(&rt, language::mail_not_supported()), "{link}");
        nothing_happened(&mut rt);
        assert_eq!(rt.state.halves[0].tabs.len(), 1, "{link}");
        press(&mut rt, Key::Escape);
        assert_eq!(rt.state.notice, None);
    }
}

#[test]
fn links_inside_nunjari_need_no_answer() {
    let dir = TempDir::new("external-inside");
    std::fs::write(dir.0.join("b.md"), "다른 글\n").unwrap();
    let text = "[소개](#intro) [파일](b.md) 글[^a] [전화](tel:123) [실행](file:///C:/a.exe) \
                [스크립트](javascript:alert)\n\n[^a]: 설명\n\n# intro\n";
    let (mut rt, _rx) = open(&dir, "a.md", text);
    for link in ["소개", "¹", "↩", "전화", "실행", "스크립트"] {
        click(&mut rt, "link", link);
        assert_eq!(asked(&rt), [""; 0], "{link}");
        assert_eq!(names(&rt.state), ["a.md"], "{link}");
    }
    click(&mut rt, "link", "파일");
    assert_eq!(asked(&rt), [""; 0]);
    assert_eq!(names(&rt.state), ["a.md", "b.md"]);
    assert_eq!(rt.state.notice, None);
    nothing_happened(&mut rt);
    // The button in the About dialog has its own label, so it still opens the page at once.
    rt.update(|s, tx| s.change_look(ABOUT, tx));
    rest(&mut rt);
    rt.click_by_role("button", language::open_repository());
    rest(&mut rt);
    assert_eq!(asked(&rt), [""; 0]);
    assert_eq!(rt.take_url_requests(), [about::REPOSITORY]);
}

const PAGE: &str = "https://example.org/a";
const TEXT: &str = "본문 글자\n\n[문서](https://example.org/a)\n";

#[test]
fn the_keyboard_reaches_only_the_dialog() {
    let dir = TempDir::new("external-keys");
    let (mut rt, _rx) = open(&dir, "a.md", TEXT);
    let body = find(&rt, "text", "본문 글자").path;
    select(&mut rt, &body, 0..6);
    assert_eq!(ctrl_c(&mut rt).as_deref(), Some("본문"));
    rt.update(|s, tx| {
        let id = s.here().shown().unwrap().id;
        s.follow(id, "https://example.org/a", tx);
    });
    rest(&mut rt);
    let texts = asked(&rt);
    assert_eq!(texts.len(), 5);
    // Rune cleared the selection in the document when the dialog appeared.
    assert_eq!(ctrl_c(&mut rt), None);
    assert_eq!(ctrl_shift_c(&mut rt), None);
    for key in [
        ctrl('p'),
        ctrl('f'),
        ctrl('w'),
        ctrl('a'),
        ctrl('+'),
        ctrl('\\'),
        ctrl('c'),
        Key::Function(5).into(),
    ] {
        let name = format!("{key:?}");
        press(&mut rt, key);
        assert_eq!(asked(&rt), texts, "{name}");
        nothing_happened(&mut rt);
        assert_eq!(rt.state.halves.len(), 1, "{name}");
        assert_eq!(names(&rt.state), ["a.md"], "{name}");
    }
    // The focus goes around the three buttons.
    let mut order = vec![focused(&rt).unwrap()];
    for _ in 0..3 {
        press(&mut rt, Key::Tab);
        order.push(focused(&rt).unwrap());
    }
    assert_eq!(order, [CANCEL, OPEN_BROWSER, COPY_ADDRESS, CANCEL]);
    nothing_happened(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(asked(&rt), [""; 0]);
    nothing_happened(&mut rt);
    // The keys work in the document again.
    select(&mut rt, &body, 0..6);
    assert_eq!(ctrl_c(&mut rt).as_deref(), Some("본문"));
    press(&mut rt, Key::Command('p'));
    assert!(matches!(rt.state.panel, Some(Panel::Files(_))));
    press(&mut rt, Key::Escape);
    let ask = |rt: &mut Runtime<App>, tabs: usize| {
        rt.update(|s, tx| {
            let id = s.here().shown().unwrap().id;
            s.follow(id, "https://example.org/a", tx);
        });
        rest(rt);
        for _ in 0..tabs {
            press(rt, Key::Tab);
        }
    };
    ask(&mut rt, 1);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.take_url_requests(), ["https://example.org/a"]);
    ask(&mut rt, 2);
    // Space presses a button too.
    press(&mut rt, Key::Text(" ".to_owned()));
    assert_eq!(finish_copy(&mut rt, Ok(())), "https://example.org/a");
    nothing_happened(&mut rt);
    assert_eq!(asked(&rt), [""; 0]);
}

#[test]
fn repeated_clicks_choose_nothing_and_open_the_page_once() {
    let dir = TempDir::new("external-clicks");
    let (mut rt, _rx) = open(&dir, "a.md", TEXT);
    // Put each button in turn under the second click of a double click.
    let at = middle(find(&rt, "link", "문서").rect);
    for _ in 0..4 {
        quick_click(&mut rt, at);
    }
    assert_eq!(asked(&rt).len(), 5);
    nothing_happened(&mut rt);
    // The clicks outside the dialog change nothing in the document.
    quick_click(&mut rt, (20.0, 580.0));
    assert_eq!(asked(&rt).len(), 5);
    rest(&mut rt);
    let open = middle(button(&rt, OPEN_BROWSER));
    for _ in 0..4 {
        quick_click(&mut rt, open);
    }
    rest(&mut rt);
    assert_eq!(rt.take_url_requests(), ["https://example.org/a"]);
    assert_eq!(asked(&rt), [""; 0]);
    nothing_happened(&mut rt);
}

/// Scroll the document so that the link is behind each button in turn.
#[test]
fn a_double_click_on_a_link_behind_a_button_only_asks() {
    let dir = TempDir::new("external-double");
    let link = ["문서"; 14].join(" ");
    let filler = "채움\n\n".repeat(12);
    let text = format!("{filler}[{link}](https://example.org/a)\n\n{filler}{filler}");
    let (mut rt, _rx) = open(&dir, "a.md", &text);
    click(&mut rt, "link", &link);
    let places = [OPEN_BROWSER, COPY_ADDRESS, CANCEL].map(|label| middle(button(&rt, label)));
    press(&mut rt, Key::Escape);
    for (x, y) in places {
        let [_, top, _, height] = find(&rt, "link", &link).rect;
        rt.wheel(400.0, 300.0, y - top - height / 2.0);
        rest(&mut rt);
        // The pointer moves a little between the clicks. A negative time puts both clicks in one
        // frame. The last value is the time for which the user holds the second click.
        for (from, wait, hold) in [
            ((0.0, 0.0), 0.05, 0.0),
            ((3.0, 2.0), 0.4, 0.0),
            ((-10.0, 6.0), 0.2, 0.0),
            ((-30.0, -6.0), 0.2, 0.0),
            ((0.0, 0.0), -1.0, 0.0),
            ((5.0, 0.0), 0.4, 1.0),
        ] {
            let name = format!("{x}, {y}: {from:?}, {wait}, {hold}");
            let first = (x + from.0, y + from.1);
            let [left, top, width, height] = find(&rt, "link", &link).rect;
            let is_on_link =
                |(x, y): (f32, f32)| left < x && x < left + width && top < y && y < top + height;
            assert!(is_on_link(first) && is_on_link((x, y)), "{name}");
            rt.pointer_move(first.0, first.1);
            rt.pointer_down(first.0, first.1);
            rt.pointer_up(first.0, first.1);
            if wait >= 0.0 {
                rt.frame(0.02);
                rt.frame(wait);
                assert_eq!(asked(&rt).len(), 5, "{name}");
            }
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.frame(0.02);
            rt.frame(hold);
            rt.pointer_up(x, y);
            rt.frame(0.02);
            // A quick third click belongs to the same series.
            if hold == 0.0 {
                quick_click(&mut rt, (x, y));
            }
            rest(&mut rt);
            assert_eq!(asked(&rt).len(), 5, "{name}");
            nothing_happened(&mut rt);
            press(&mut rt, Key::Escape);
            rest(&mut rt);
        }
    }
}

/// The hand drifts to the next button during quick clicks on the link.
#[test]
fn a_series_of_clicks_that_reaches_the_next_button_only_asks() {
    let dir = TempDir::new("external-series");
    let link = ["문서"; 14].join(" ");
    let text = format!("[{link}](https://example.org/a)\n");
    let (mut rt, _rx) = open(&dir, "a.md", &text);
    click(&mut rt, "link", &link);
    let [left, top, width, height] = button(&rt, OPEN_BROWSER);
    let next = button(&rt, COPY_ADDRESS)[0];
    press(&mut rt, Key::Escape);
    // The link is close to the button.
    let link_y = middle(find(&rt, "link", &link).rect).1;
    let (x, y) = (left + width - 4.0, top + height / 2.0);
    let start = rt.clock();
    quick_click(&mut rt, (x, link_y));
    rt.frame(0.28);
    quick_click(&mut rt, (x, y));
    rt.frame(0.28);
    quick_click(&mut rt, (next + 4.0, y));
    assert!(rt.clock() - start > 0.5);
    rest(&mut rt);
    assert_eq!(asked(&rt).len(), 5);
    nothing_happened(&mut rt);
    // The clicks have an end, so the next one counts.
    choose(&mut rt, COPY_ADDRESS);
    assert_eq!(finish_copy(&mut rt, Ok(())), PAGE);
}

/// The user moves the pointer from the link to a button and clicks within the time of a double
/// click.
#[test]
fn the_first_click_on_a_distant_button_counts() {
    let dir = TempDir::new("external-distant");
    let filler = "채움\n\n".repeat(8);
    for (n, (link, open_button)) in [(PAGE, OPEN_BROWSER), ("mailto:a@example.org", OPEN_MAIL)]
        .into_iter()
        .enumerate()
    {
        let text = format!("{filler}[문서]({link})\n");
        let (mut rt, _rx) = open(&dir, &format!("{n}.md"), &text);
        let from = middle(find(&rt, "link", "문서").rect);
        for label in [CANCEL, COPY_ADDRESS, open_button] {
            let start = rt.clock();
            quick_click(&mut rt, from);
            rt.frame(0.02);
            let to = middle(button(&rt, label));
            assert!((to.0 - from.0).hypot(to.1 - from.1) > 100.0, "{label}");
            quick_click(&mut rt, to);
            assert!(rt.clock() - start < 0.2, "{label}");
            if label == COPY_ADDRESS {
                finish_copy(&mut rt, Ok(()));
            }
            rest(&mut rt);
            assert_eq!(asked(&rt), [""; 0], "{link}: {label}");
            let requests = rt.take_url_requests();
            assert_eq!(requests.len(), usize::from(label == open_button), "{link}");
            nothing_happened(&mut rt);
        }
        // A click elsewhere ends the series, so a click at the first place counts too.
        quick_click(&mut rt, from);
        quick_click(&mut rt, (from.0 + 200.0, from.1));
        let cancel = middle(button(&rt, CANCEL));
        quick_click(&mut rt, cancel);
        rest(&mut rt);
        assert_eq!(asked(&rt), [""; 0], "{link}");
    }
}

/// A key and a choice in the menu of a link have no position in the window.
#[test]
fn keys_and_menus_open_the_dialog_without_a_position() {
    let dir = TempDir::new("external-origin");
    let text = "[문서](https://example.org/a)\n\n[지원팀](mailto:a@example.org)\n";
    let (mut rt, _rx) = open(&dir, "a.md", text);
    for (link, open) in [("문서", OPEN_BROWSER), ("지원팀", OPEN_MAIL)] {
        // No click came before, so the first click counts at once.
        rt.focus_by_role("link", link);
        rt.key(Key::Enter.into());
        rt.frame(0.02);
        rt.frame(0.02);
        assert_eq!(focused(&rt).as_deref(), Some(CANCEL), "{link}");
        let place = middle(button(&rt, open));
        quick_click(&mut rt, place);
        rest(&mut rt);
        assert_eq!(rt.take_url_requests().len(), 1, "{link}");
        assert_eq!(asked(&rt), [""; 0], "{link}");
        // The second click of a double click in the menu can be anywhere, so only time helps.
        let (x, y) = middle(find(&rt, "link", link).rect);
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.1);
        rt.resolve_popup(Some("open-link")).expect("the item");
        rt.frame(0.02);
        rt.frame(0.02);
        assert_eq!(focused(&rt).as_deref(), Some(CANCEL), "{link}");
        for label in [open, COPY_ADDRESS, CANCEL] {
            let place = middle(button(&rt, label));
            quick_click(&mut rt, place);
            // Each button is at another place, so start from the menu again.
            rest(&mut rt);
            assert_eq!(asked(&rt).len(), 5, "{link}: {label}");
            nothing_happened(&mut rt);
            press(&mut rt, Key::Escape);
            rt.pointer_move(x, y);
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            rt.frame(0.1);
            rt.resolve_popup(Some("open-link")).expect("the item");
            rt.frame(0.02);
            rt.frame(0.02);
        }
        rest(&mut rt);
        choose(&mut rt, open);
        assert_eq!(rt.take_url_requests().len(), 1, "{link}");
        assert_eq!(asked(&rt), [""; 0], "{link}");
        nothing_happened(&mut rt);
    }
}

#[test]
fn the_dialog_fits_in_a_narrow_window() {
    let dir = TempDir::new("external-narrow");
    let long = format!("https://example.org/{}", "가나다/abc".repeat(300));
    let (mut rt, _rx) = open_link(&dir, 0, &long);
    for width in [900.0, 480.0, 320.0, 240.0] {
        rt.set_viewport((width, 420.0), 1.0);
        rest(&mut rt);
        let buttons = [OPEN_BROWSER, COPY_ADDRESS, CANCEL].map(|label| button(&rt, label));
        for (n, [x, y, w, h]) in buttons.into_iter().enumerate() {
            assert!(x >= 0.0 && x + w <= width, "{width}: {n}");
            assert!(y >= 0.0 && y + h <= 420.0, "{width}: {n}");
            let is_apart = |[left, top, width, height]: [f32; 4]| {
                x + w <= left || left + width <= x || y + h <= top || top + height <= y
            };
            assert!(buttons[n + 1..].iter().all(|b| is_apart(*b)), "{width}");
        }
        assert_eq!(buttons[0][1] < buttons[2][1], width < 320.0, "{width}");
    }
}

#[test]
fn a_failure_keeps_the_address_and_the_copy_button() {
    let dir = TempDir::new("external-failure");
    // Rune does not pass these addresses to Windows.
    let long = format!("a@{}example.org", "b.".repeat(5000));
    for (n, (link, address, open, problem)) in [
        (
            "https://example.org/{a}".to_owned(),
            "https://example.org/{a}",
            OPEN_BROWSER,
            "브라우저를 열 수 없습니다.",
        ),
        (
            format!("mailto:{long}"),
            long.as_str(),
            OPEN_MAIL,
            "메일 앱을 열 수 없습니다.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (mut rt, _rx) = open_link(&dir, n, &link);
        choose(&mut rt, open);
        assert_eq!(asked(&rt)[1..3], [address, problem]);
        nothing_happened(&mut rt);
        choose(&mut rt, COPY_ADDRESS);
        let failure = Err(CopyError::Failed("busy".into()));
        assert_eq!(finish_copy(&mut rt, failure), address);
        assert_eq!(
            asked(&rt)[1..3],
            [address, "주소를 클립보드에 복사하지 못했습니다."]
        );
        choose(&mut rt, COPY_ADDRESS);
        assert_eq!(finish_copy(&mut rt, Ok(())), address);
        assert_eq!(asked(&rt), [""; 0]);
        nothing_happened(&mut rt);
    }
}

fn blocked() -> Result<(), OpenUrlError> {
    Err(OpenUrlError::Failed("blocked".into()))
}

fn busy() -> Result<(), CopyError> {
    Err(CopyError::Failed("busy".into()))
}

/// Windows reports each result long after the request.
#[test]
fn one_request_waits_at_a_time_and_the_user_can_try_again() {
    let dir = TempDir::new("external-wait");
    for (n, (link, address, open, problem)) in [
        (PAGE, PAGE, OPEN_BROWSER, "브라우저를 열 수 없습니다."),
        (
            "mailto:a@example.org",
            "a@example.org",
            OPEN_MAIL,
            "메일 앱을 열 수 없습니다.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (mut rt, _rx) = open_link(&dir, n, link);
        let texts = asked(&rt);
        // No button starts another request while one waits.
        let try_all = |rt: &mut Runtime<App>| {
            assert_eq!(asked(rt), texts, "{link}");
            for button in [open, COPY_ADDRESS, open] {
                choose(rt, button);
                assert_eq!(asked(rt), texts, "{link}: {button}");
                nothing_happened(rt);
            }
        };
        let report = hold_opening(&mut rt, open, link);
        try_all(&mut rt);
        report(&mut rt, blocked());
        assert_eq!(asked(&rt)[1..3], [address, problem]);
        // A failure to copy replaces the first message, and a new request removes it.
        choose(&mut rt, COPY_ADDRESS);
        let write = rt.take_copy_request().unwrap();
        try_all(&mut rt);
        assert!(rt.complete_copy(write.id().unwrap(), busy()));
        rest(&mut rt);
        let problem = "주소를 클립보드에 복사하지 못했습니다.";
        assert_eq!(asked(&rt)[1..3], [address, problem]);
        let report = hold_opening(&mut rt, open, link);
        try_all(&mut rt);
        report(&mut rt, Ok(()));
        assert_eq!(asked(&rt), [""; 0], "{link}");
        assert_eq!(rt.state.notice, None, "{link}");
        nothing_happened(&mut rt);
    }
}

/// The first dialog is closed before its result comes. The second one asks about the same link.
#[test]
fn a_late_result_changes_no_other_dialog() {
    let dir = TempDir::new("external-late");
    let (mut rt, _rx) = open_link(&dir, 0, PAGE);
    let texts = asked(&rt);
    press(&mut rt, Key::Escape);
    let ask = |rt: &mut Runtime<App>| {
        click(rt, "link", "문서");
        assert_eq!(asked(rt), texts);
    };
    for is_done in [true, false] {
        for (first, second) in [
            (OPEN_BROWSER, None),
            (OPEN_BROWSER, Some(CANCEL)),
            (OPEN_BROWSER, Some(OPEN_BROWSER)),
            (OPEN_BROWSER, Some(COPY_ADDRESS)),
            (COPY_ADDRESS, None),
            (COPY_ADDRESS, Some(CANCEL)),
            (COPY_ADDRESS, Some(OPEN_BROWSER)),
            (COPY_ADDRESS, Some(COPY_ADDRESS)),
        ] {
            let name = format!("{first}, {second:?}, {is_done}");
            // The first dialog.
            ask(&mut rt);
            let mut opening = None;
            let mut copying = None;
            if first == OPEN_BROWSER {
                opening = Some(hold_opening(&mut rt, first, PAGE));
            } else {
                choose(&mut rt, first);
                copying = rt.take_copy_request();
            }
            press(&mut rt, Key::Escape);
            assert_eq!(asked(&rt), [""; 0], "{name}");
            // The second dialog. `None` leaves the document without one, and Cancel means that the
            // user has not chosen anything yet.
            if second.is_some() {
                ask(&mut rt);
            }
            let mut reopening = None;
            let mut recopying = None;
            match second {
                Some(OPEN_BROWSER) => reopening = Some(hold_opening(&mut rt, OPEN_BROWSER, PAGE)),
                Some(COPY_ADDRESS) => {
                    choose(&mut rt, COPY_ADDRESS);
                    recopying = rt.take_copy_request();
                }
                _ => {}
            }
            // The result of the first dialog.
            if let Some(report) = opening {
                report(&mut rt, if is_done { Ok(()) } else { blocked() });
            }
            if let Some(write) = copying {
                let result = if is_done { Ok(()) } else { busy() };
                assert!(rt.complete_copy(write.id().unwrap(), result), "{name}");
                rest(&mut rt);
            }
            assert_eq!(rt.state.notice, None, "{name}");
            if second.is_none() {
                assert_eq!(asked(&rt), [""; 0], "{name}");
                continue;
            }
            assert_eq!(asked(&rt), texts, "{name}");
            // The second dialog still gets its own result.
            if let Some(report) = reopening {
                report(&mut rt, blocked());
                assert_eq!(asked(&rt)[2], "브라우저를 열 수 없습니다.", "{name}");
            }
            if let Some(write) = recopying {
                assert!(rt.complete_copy(write.id().unwrap(), Ok(())));
                rest(&mut rt);
                assert_eq!(asked(&rt), [""; 0], "{name}");
                assert_eq!(rt.state.notice.as_deref(), Some("주소를 복사했습니다."));
                rt.state.notice = None;
            } else {
                press(&mut rt, Key::Escape);
            }
            nothing_happened(&mut rt);
        }
    }
    // Rune reports a failure for the first copy if the second one replaces it before Windows
    // takes it.
    ask(&mut rt);
    choose(&mut rt, COPY_ADDRESS);
    press(&mut rt, Key::Escape);
    ask(&mut rt);
    choose(&mut rt, COPY_ADDRESS);
    assert_eq!(asked(&rt), texts);
    assert_eq!(finish_copy(&mut rt, Ok(())), PAGE);
    assert_eq!(asked(&rt), [""; 0]);
    nothing_happened(&mut rt);
}

fn open_link(dir: &TempDir, n: usize, link: &str) -> (Runtime<App>, Receiver<()>) {
    let (mut rt, rx) = open(dir, &format!("{n}.md"), &format!("[문서](<{link}>)\n"));
    click(&mut rt, "link", "문서");
    (rt, rx)
}

#[test]
fn an_update_of_the_file_does_not_change_the_address() {
    let dir = TempDir::new("external-update");
    let path = dir.0.join("a.md");
    let text = |front: &str, link: &str| format!("{front}\n\n[문서]({link})\n");
    for (link, open_button) in [
        ("https://example.org/a", OPEN_BROWSER),
        ("mailto:a@example.org", OPEN_MAIL),
    ] {
        let (mut rt, rx) = open(&dir, "a.md", &text("처음", link));
        click(&mut rt, "link", "문서");
        let texts = asked(&rt);
        let other = link.replace("example", "other");
        save(&mut rt, &rx, &path, "둘째", &text("둘째", &other));
        assert_eq!(asked(&rt), texts);
        assert_eq!(focused(&rt).as_deref(), Some(CANCEL));
        choose(&mut rt, open_button);
        assert_eq!(rt.take_url_requests(), [link]);
        // The file has no link anymore.
        rest(&mut rt);
        click(&mut rt, "link", "문서");
        let texts = asked(&rt);
        assert!(texts[1].contains("other"));
        save(&mut rt, &rx, &path, "셋째", "셋째\n");
        assert_eq!(asked(&rt), texts);
        choose(&mut rt, COPY_ADDRESS);
        assert_eq!(finish_copy(&mut rt, Ok(())), texts[1]);
        nothing_happened(&mut rt);
    }
}

#[test]
fn the_menu_of_a_link_asks_too() {
    let dir = TempDir::new("external-menu");
    let text = "[문서](https://example.org/a)\n\n[지원팀](mailto:a@example.org)\n\n\
                [여럿](mailto:a@example.org,b@example.org)\n";
    let (mut rt, _rx) = open(&dir, "a.md", text);
    for (link, title) in [
        ("문서", Some(BROWSER)),
        ("지원팀", Some(MAIL)),
        ("여럿", None),
    ] {
        let [x, y, w, h] = find(&rt, "link", link).rect;
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.1);
        rt.resolve_popup(Some("open-link")).expect("the item");
        rest(&mut rt);
        assert_eq!(asked(&rt).first().map(String::as_str), title, "{link}");
        nothing_happened(&mut rt);
        press(&mut rt, Key::Escape);
        assert_eq!(asked(&rt), [""; 0], "{link}");
        rest(&mut rt);
    }
}

#[test]
fn the_dialog_uses_the_chosen_language() {
    let dir = TempDir::new("external-language");
    let text = "[문서](https://example.org/a)\n\n[지원팀](mailto:a@example.org)\n";
    let (mut rt, _rx) = open(&dir, "a.md", text);
    rt.update(|s, tx| s.change_look("language en", tx));
    rest(&mut rt);
    click(&mut rt, "link", "문서");
    let texts = [
        "Open this address in your browser?",
        "https://example.org/a",
        "Open in browser",
        "Copy address",
        "Cancel",
    ];
    assert_eq!(asked(&rt), texts);
    press(&mut rt, Key::Escape);
    click(&mut rt, "link", "지원팀");
    let texts = [
        "Compose an email to this address?",
        "a@example.org",
        "Open mail app",
        "Copy address",
        "Cancel",
    ];
    assert_eq!(asked(&rt), texts);
    choose(&mut rt, "Copy address");
    finish_copy(&mut rt, Ok(()));
    assert!(shows(&rt, "Address copied."));
}

/// Store the document path without recording link destinations in session or settings files.
#[test]
fn the_files_of_nunjari_have_no_address() {
    let dir = TempDir::new("external-files");
    let (mut rt, _rx) = open(&dir, "a.md", TEXT);
    click(&mut rt, "link", "문서");
    choose(&mut rt, OPEN_BROWSER);
    assert_eq!(rt.take_url_requests(), ["https://example.org/a"]);
    click(&mut rt, "link", "문서");
    rt.update(|s, _| s.save());
    let files = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().path());
    let files: Vec<_> = files
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    assert!(!files.is_empty());
    let own = absolute(&dir.0.join("a.md"));
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("example.org"), "{own}: {}", file.display());
    }
}

/// The same steps with a document from a real server.
#[test]
#[ignore = "needs a server"]
fn a_server_document_asks_before_it_opens_a_link() {
    let server = crate::server_tests::Server::new();
    server.write(
        "a.md",
        "[문서](https://example.org/a)\n\n<foo@example.org>\n".as_bytes(),
    );
    let dir = TempDir::new("external-server");
    let store = dir.0.join("session.json");
    let (mut rt, rx) = super::tests::begin(&store, vec![server.at("a.md")]);
    super::tests::until(&mut rt, &rx, super::tests::loaded);
    let page = "https://example.org/a";
    try_each_choice(&mut rt, "문서", page, page);
    let mail = "foo@example.org";
    try_each_choice(&mut rt, mail, mail, &format!("mailto:{mail}"));
}
