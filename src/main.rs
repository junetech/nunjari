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
mod source;
mod text;
mod watch;

use std::path::PathBuf;

use rune::AppSpec;

const SIZE: (f32, f32) = (900.0, 1000.0);

fn main() {
    // A relative path counts from the current folder.
    let path = std::env::args_os().nth(1).map(|a| {
        let path = PathBuf::from(a);
        std::path::absolute(&path).unwrap_or(path)
    });
    let title = match path.as_ref().and_then(|p| p.file_name()) {
        Some(name) => format!("{} - Natjang", name.to_string_lossy()),
        None => "Natjang".to_owned(),
    };
    AppSpec {
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(app::on_key),
        ..AppSpec::without_init(title, SIZE, app::view)
    }
    .with_state(app::App::new(path))
    .run();
}
