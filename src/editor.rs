//! Open the settings file with the Windows app associated with `.txt` files.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use crate::app::Wake;

/// Start the editor on a worker thread to keep the window responsive. Report launch errors through
/// the receiver.
pub fn start(file: PathBuf, wake: Wake) -> std::io::Result<Receiver<String>> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("editor".into())
        .spawn(move || {
            if let Err(e) = open(&file)
                && tx.send(e.to_string()).is_ok()
            {
                wake();
            }
        })?;
    Ok(rx)
}

/// Use the `.txt` file association because some systems have no default app for `.json` files.
/// Let the shell launch the associated app even if it has no command-line alias.
#[cfg(not(test))]
#[allow(unsafe_code)]
fn open(file: &Path) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::{
        SEE_MASK_CLASSNAME, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
        ShellExecuteExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};

    let file = HSTRING::from(file.as_os_str());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_CLASSNAME | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpFile: PCWSTR(file.as_ptr()),
        lpClass: w!(".txt"),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `cbSize` matches the structure size. Both strings are null-terminated and remain
    // valid throughout the call. This worker thread initializes and uninitializes COM.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let opened = ShellExecuteExW(&mut info);
        CoUninitialize();
        opened
    }
}

/// Paths the test editor received instead of launching an external app.
#[cfg(test)]
pub static OPENED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn open(file: &Path) -> std::io::Result<()> {
    std::fs::metadata(file)?;
    OPENED.lock().unwrap().push(file.to_owned());
    Ok(())
}
