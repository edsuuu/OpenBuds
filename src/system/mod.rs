//! Everything the app does through Windows itself: pairing, BLE broadcasts, audio endpoints, media.
pub mod audio;
pub mod ble;
pub mod call_mode;
pub mod media;
pub mod paired;
pub mod prefs;

use windows::Win32::System::Com::{COINIT, CoInitializeEx, CoUninitialize};

/// COM on the current thread for as long as it lives.
struct Com(bool);

impl Com {
    fn new(apartment: COINIT) -> Com {
        Com(unsafe { CoInitializeEx(None, apartment) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}
