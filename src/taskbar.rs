//! Let the user open another window by middle-clicking the taskbar icon.
//!
//! On a middle click, Windows 11 starts a new copy only if the app has a Start menu shortcut or
//! its window gives both an app ID and a command to run. Nunjari has no installer to create the
//! shortcut.

use rune::WindowHandle;
use rune::raw_window_handle::RawWindowHandle;
use windows::Win32::Foundation::{HWND, PROPERTYKEY};
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand,
    PKEY_AppUserModel_RelaunchDisplayNameResource,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::core::Result;

const PROPERTIES: [PROPERTYKEY; 3] = [
    PKEY_AppUserModel_RelaunchCommand,
    PKEY_AppUserModel_RelaunchDisplayNameResource,
    PKEY_AppUserModel_ID,
];

/// Tell Windows how to start Nunjari again.
pub fn set_command(window: &WindowHandle) {
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let program = program.to_string_lossy();
    // Windows uses the path as the ID of an app without one. With any other ID, the windows would
    // not join an icon that the user has pinned.
    let values = [&format!("\"{program}\""), "Nunjari", &program];
    with_window(window, |window| write(window, values.map(Into::into)));
}

/// Windows frees the properties only if they are removed before the window closes.
pub fn clear_command(window: &WindowHandle) {
    with_window(window, |window| write(window, Default::default()));
}

/// Ignore errors: only the middle click depends on the properties.
fn with_window(window: &WindowHandle, write: impl FnOnce(HWND) -> Result<()>) {
    let _ = window.with_raw_handle(|handle| {
        if let RawWindowHandle::Win32(handle) = handle.as_raw() {
            let _ = write(HWND(handle.hwnd.get() as *mut _));
        }
    });
}

#[allow(unsafe_code)]
fn write(window: HWND, values: [PROPVARIANT; 3]) -> Result<()> {
    // SAFETY: The caller keeps the window alive. The property store copies the values.
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(window)?;
        for (key, value) in PROPERTIES.iter().zip(&values) {
            store.SetValue(key, value)?;
        }
        store.Commit()
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WINDOW_STYLE,
    };
    use windows::core::w;

    use super::*;

    #[test]
    #[allow(unsafe_code)]
    fn the_window_keeps_the_properties_until_they_are_cleared() {
        // SAFETY: The window belongs to this thread and outlives every use of its handle.
        unsafe {
            let (none, style) = (WINDOW_EX_STYLE::default(), WINDOW_STYLE::default());
            let window = CreateWindowExW(
                none,
                w!("STATIC"),
                None,
                style,
                0,
                0,
                9,
                9,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let read = || {
                let store: IPropertyStore = SHGetPropertyStoreForWindow(window).unwrap();
                PROPERTIES.map(|key| store.GetValue(&key).unwrap().to_string())
            };
            let values = [r#""C:\a b\nunj.exe""#, "눈자리", r"C:\a b\nunj.exe"];
            write(window, values.map(Into::into)).unwrap();
            assert_eq!(read(), values);
            write(window, Default::default()).unwrap();
            assert_eq!(read(), [""; 3]);
            DestroyWindow(window).unwrap();
        }
    }
}
