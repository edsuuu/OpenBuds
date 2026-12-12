//! Windows' call mode of the earbuds: the Hands-Free service, the only one touched here.
use windows::Win32::Devices::Bluetooth::{
    BLUETOOTH_ADDRESS, BLUETOOTH_ADDRESS_0, BLUETOOTH_DEVICE_INFO, BLUETOOTH_FIND_RADIO_PARAMS, BLUETOOTH_SERVICE_DISABLE,
    BLUETOOTH_SERVICE_ENABLE, BluetoothEnumerateInstalledServices, BluetoothFindFirstRadio, BluetoothFindNextRadio,
    BluetoothFindRadioClose, BluetoothGetDeviceInfo, BluetoothSetServiceState,
};
use windows::Win32::Foundation::{
    CloseHandle, E_ACCESSDENIED, ERROR_ACCESS_DENIED, ERROR_MORE_DATA, ERROR_NOT_FOUND, ERROR_SUCCESS, HANDLE,
};
use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{GUID, HSTRING, PCWSTR, w};

use super::Com;
use crate::device::{CALL_MODE_FLAG, HANDSFREE_UUID, debug};

const HANDSFREE: GUID = GUID::from_u128(HANDSFREE_UUID);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    AccessDenied,
    Other(u32),
}

/// `None` = no radio is paired with the device, or Windows did not answer.
pub fn get(address: u64) -> Option<bool> {
    with_device(address, enabled)?
}

/// Blocks while Windows installs or removes the driver. Usually needs an elevated process.
pub fn set(address: u64, on: bool) -> Result<(), Error> {
    let flag = if on { BLUETOOTH_SERVICE_ENABLE } else { BLUETOOTH_SERVICE_DISABLE };
    with_device(address, |radio, info| {
        if enabled(radio, info) == Some(on) {
            return Ok(());
        }
        let code = unsafe { BluetoothSetServiceState(Some(radio), info, &HANDSFREE, flag) };
        debug("call_mode", format!("set {on}: {code:#x}"));
        match code {
            0 => Ok(()),
            c if c == ERROR_ACCESS_DENIED.0 || c == E_ACCESSDENIED.0 as u32 => Err(Error::AccessDenied),
            // asking for the state it is already in is also an error
            _ if enabled(radio, info) == Some(on) => Ok(()),
            c => Err(Error::Other(c)),
        }
    })
    .unwrap_or(Err(Error::Other(ERROR_NOT_FOUND.0)))
}

/// Runs this same program as administrator for that one change; `false` = declined or failed.
pub fn set_elevated(on: bool) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let _com = Com::new(COINIT_APARTMENTTHREADED);
    let exe = HSTRING::from(exe.as_path());
    let args = HSTRING::from(format!("{CALL_MODE_FLAG} {}", if on { "on" } else { "off" }));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info).is_err() || info.hProcess.is_invalid() {
            return false;
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        code == 0
    }
}

fn enabled(radio: HANDLE, info: &BLUETOOTH_DEVICE_INFO) -> Option<bool> {
    let mut services = vec![GUID::zeroed(); 32];
    loop {
        let mut n = services.len() as u32;
        let code = unsafe { BluetoothEnumerateInstalledServices(Some(radio), info, &mut n, Some(services.as_mut_ptr())) };
        if code == ERROR_SUCCESS.0 {
            return Some(services[..n as usize].contains(&HANDSFREE));
        } else if code == ERROR_NOT_FOUND.0 {
            return Some(false);
        } else if code != ERROR_MORE_DATA.0 || services.len() >= 1024 {
            debug("call_mode", format!("services: {code:#x}"));
            return None;
        }
        services.resize((n as usize).max(services.len() * 2), GUID::zeroed());
    }
}

/// Runs `f` on the first radio paired with the device.
fn with_device<T>(address: u64, f: impl Fn(HANDLE, &BLUETOOTH_DEVICE_INFO) -> T) -> Option<T> {
    let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
    let mut radio = HANDLE::default();
    let mut result = None;
    unsafe {
        let find = BluetoothFindFirstRadio(&params, &mut radio).ok()?;
        loop {
            let mut info = BLUETOOTH_DEVICE_INFO {
                dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
                Address: BLUETOOTH_ADDRESS { Anonymous: BLUETOOTH_ADDRESS_0 { ullLong: address } },
                ..Default::default()
            };
            let code = BluetoothGetDeviceInfo(Some(radio), &mut info);
            let (known, paired) = (info.fRemembered.as_bool(), info.fAuthenticated.as_bool());
            debug("call_mode", format!("radio: {code:#x} remembered={known} authenticated={paired}"));
            if code == ERROR_SUCCESS.0 && paired {
                result = Some(f(radio, &info));
            }
            let _ = CloseHandle(radio);
            if result.is_some() || BluetoothFindNextRadio(find, &mut radio).is_err() {
                break;
            }
        }
        let _ = BluetoothFindRadioClose(find);
    }
    result
}
