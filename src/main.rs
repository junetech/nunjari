//! Natjang: a read-only document viewer.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod changes;
mod document;
mod folder;
mod layout;
mod markdown;
mod pdf;
mod render;
#[cfg(test)]
mod server_tests;
mod source;
mod ssh;
mod text;
mod watch;

use rune::AppSpec;

use crate::source::Location;

const SIZE: (f32, f32) = (900.0, 1000.0);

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

fn main() {
    rune::set_app_icon_resource(icon_resource());
    let start = std::env::args_os().nth(1).map(|a| Location::parse(&a));
    let title = match &start {
        Some(at) => format!("{} - Natjang", at.name()),
        None => "Natjang".to_owned(),
    };
    AppSpec {
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(app::on_key),
        ..AppSpec::without_init(title, SIZE, app::view)
    }
    .with_state(app::App::new(start))
    .run();
}
