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

/// Seconds since the user logged on to Windows.
pub fn logged_on_for() -> Option<u64> {
    use windows::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOW, WTSQuerySessionInformationW, WTSSessionInfo,
    };
    let (mut data, mut size) = (windows::core::PWSTR::null(), 0);
    unsafe {
        WTSQuerySessionInformationW(Some(WTS_CURRENT_SERVER_HANDLE), WTS_CURRENT_SESSION, WTSSessionInfo, &mut data, &mut size).ok()?;
        let info = (size as usize >= size_of::<WTSINFOW>()).then(|| data.0.cast::<WTSINFOW>().read_unaligned());
        WTSFreeMemory(data.0.cast());
        info.map(|i| (i.CurrentTime - i.LogonTime).max(0) as u64 / 10_000_000)
    }
}
