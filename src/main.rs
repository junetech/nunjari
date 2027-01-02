//! Nunjari: a read-only document viewer.
// We use unsafe code only to launch the external editor, attach to a console, and set
// taskbar properties.
#![deny(unsafe_code)]
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod about;
mod app;
mod changes;
mod choice;
mod decode;
mod document;
mod editor;
mod files;
mod folder;
mod fonts;
mod image;
mod jsonc;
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
mod svg;
mod synctex;
mod taskbar;
mod text;
mod watch;
mod words;
mod worktree;

use crate::source::Location;

fn command_error(message: &str, detail: &str) -> String {
    let detail = detail.trim();
    if detail.is_empty() {
        format!("{message}.")
    } else {
        format!("{message}: {detail}")
    }
}

// Rune loads the title bar and taskbar icons at window creation. Windows can use different themes
// for the taskbar and app content.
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
    let settings = settings::file().map(settings::Store::open);
    app::App::new(session::file(), settings, start)
        .build()
        .run();
    Ok(())
}
