//! Only one copy runs: a second start asks the first to open its panel, and exits.
//! (Windows only so far: a named mutex and a named event.)

pub use os::{claim, release};

#[cfg(windows)]
mod os {
    use std::sync::atomic::{AtomicIsize, Ordering};

    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject};
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    use windows::core::w;

    static MUTEX: AtomicIsize = AtomicIsize::new(0);

    /// `false`: another copy runs and was told to show itself; this one must exit.
    /// Otherwise `show` runs each time a later copy starts.
    pub fn claim(show: impl Fn() + Send + 'static) -> bool {
        unsafe {
            // the event first: whoever finds the mutex taken can always signal it
            let event = CreateEventW(None, false, false, w!("Local\\OpenBuds.Show"));
            let mutex = CreateMutexW(None, false, w!("Local\\OpenBuds.Running"));
            if GetLastError() == ERROR_ALREADY_EXISTS {
                if let Ok(e) = event {
                    // lets the first copy take the focus, which closes the panel when lost
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                    let _ = SetEvent(e);
                }
                return false;
            }
            if let Ok(m) = mutex {
                MUTEX.store(m.0 as isize, Ordering::Relaxed);
            }
            if let Ok(e) = event {
                let e = e.0 as isize;
                std::thread::spawn(move || {
                    while WaitForSingleObject(HANDLE(e as *mut _), INFINITE) == WAIT_OBJECT_0 {
                        show();
                    }
                });
            }
            true
        }
    }

    /// Before starting another copy to take this one's place: otherwise it would find this one and exit.
    pub fn release() {
        let m = MUTEX.swap(0, Ordering::Relaxed);
        if m != 0 {
            let _ = unsafe { CloseHandle(HANDLE(m as *mut _)) };
        }
    }
}

#[cfg(not(windows))]
mod os {
    pub fn claim(_: impl Fn() + Send + 'static) -> bool {
        true
    }

    pub fn release() {}
}
