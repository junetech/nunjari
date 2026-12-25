//! Opens a file in the program that Windows opens text files with.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use crate::app::Wake;

/// Asks Windows on a thread of its own, because the answer can take a while. What arrives says why
/// the file was not opened.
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

/// Opens a file as if its name ended with `.txt`. A computer can have no program for `.json`, and
/// the one for `.txt` can be an app from the Store, which has no command to run.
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
    // SAFETY: `info` has its own size, and its strings end with a zero and outlive the call. COM is
    // started and ended on this thread, which nothing else uses.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let opened = ShellExecuteExW(&mut info);
        CoUninitialize();
        opened
    }
}

/// What tests would have opened.
#[cfg(test)]
pub static OPENED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn open(file: &Path) -> std::io::Result<()> {
    std::fs::metadata(file)?;
    OPENED.lock().unwrap().push(file.to_owned());
    Ok(())
}
