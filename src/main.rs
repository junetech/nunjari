//! Nunjari: a read-only document viewer.
// Only launching the external editor and attaching to a console need unsafe code.
#![deny(unsafe_code)]
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod about;
mod app;
mod changes;
mod choice;
mod document;
mod editor;
mod files;
mod folder;
mod fonts;
mod language;
mod layout;
mod look;
mod markdown;
mod pdf;
mod reference;
mod render;
mod search;
#[cfg(test)]
mod server_tests;
mod servers;
mod session;
mod settings;
mod source;
mod ssh;
mod synctex;
mod text;
mod watch;
mod words;
mod worktree;

use std::cell::OnceCell;
use std::rc::Rc;

use rune::AppSpec;

use crate::source::Location;

const SIZE: (f32, f32) = (900.0, 1000.0);

fn command_error(message: &str, detail: &str) -> String {
    let detail = detail.trim();
    if detail.is_empty() {
        format!("{message}.")
    } else {
        format!("{message}: {detail}")
    }
}

// Rune loads both title bar and taskbar icons when it creates the window.
// Windows can use a different theme for the taskbar than for app content.
fn icon_resource() -> u16 {
    let light = windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|key| {
            key.get_u32("SystemUsesLightTheme")
                .or_else(|_| key.get_u32("AppsUseLightTheme"))
        });
    match light {
        Ok(0) => 2, // Dark C
        _ => 1,     // Light
    }
}

fn main() -> std::io::Result<()> {
    let mut start = std::env::args_os().skip(1).peekable();
    // Handle the sole option before Rune can forward it as a file to another instance.
    if start.len() == 1 && start.peek().is_some_and(|arg| arg == "--version") {
        return about::print_version();
    }
    if !rune::single_instance("nunjari") {
        return Ok(());
    }
    rune::set_app_icon_resource(icon_resource());
    let start = start.map(|a| Location::parse(&a, None)).collect();
    let window = Rc::new(OnceCell::new());
    let later = window.clone();
    let session = session::file();
    let settings = settings::file().map(settings::Store::open);
    let state = app::App::new(session, settings, start);
    let scheme = state.settings().theme.scheme();
    // Rune requires font family names that remain valid for the lifetime of the app.
    let (text, code) = state.settings().families();
    let app = AppSpec {
        families: (text.leak(), code.leak()),
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(app::on_key),
        ..AppSpec::without_init("Nunjari", SIZE, app::view)
    }
    .with_state(state)
    .on_key_capture(app::on_key_capture)
    .color_scheme(scheme)
    .font_smoothing(look::SMOOTHING)
    .on_quit(app::on_quit)
    .on_open_args(move |s, launch, tx| {
        app::on_open_args(s, launch, tx);
        if let Some(window) = later.get() {
            rune::AppHandle::open(window);
        }
    });
    let _ = window.set(app.handle());
    app.run();
    Ok(())
}
