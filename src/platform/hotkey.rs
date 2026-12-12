//! The global shortcut, Ctrl+Alt+Shift+B (Ctrl+Alt alone is AltGr on many keyboards).

use std::sync::mpsc::channel;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, PostThreadMessageW, WM_HOTKEY, WM_QUIT};

/// Gives the shortcut back when dropped.
pub struct Hotkey(u32);

impl Hotkey {
    /// `None` = another program has it.
    pub fn register(pressed: impl Fn() + Send + 'static) -> Option<Hotkey> {
        let (tx, rx) = channel();
        // it belongs to the thread, and ends with it
        std::thread::spawn(move || unsafe {
            let taken = RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, 'B' as u32).is_err();
            let _ = tx.send((!taken).then(|| GetCurrentThreadId()));
            let mut m = MSG::default();
            while !taken && GetMessageW(&mut m, None, 0, 0).0 > 0 {
                if m.message == WM_HOTKEY {
                    pressed();
                }
            }
        });
        rx.recv().ok().flatten().map(Hotkey)
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}
