//! The paired AirPods Pro 3 and whether they are connected to this PC.
use std::sync::Arc;

use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice};
use windows::Foundation::TypedEventHandler;
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, Ref, w};

use crate::device::{DEFAULT_NAME, NAME_SUFFIX, PRODUCT_ID, Paired, VENDOR_ID, debug, parse_address};

/// The registry knows the model but also keeps devices that were removed, so WinRT has the last word.
pub fn find() -> Option<Paired> {
    candidates().into_iter().find(|p| is_paired(p.address))
}

/// Registry entries of the supported model, paired or not.
pub fn candidates() -> Vec<Paired> {
    let mut found = Vec::new();
    unsafe {
        let mut root = HKEY::default();
        let path = w!(r"SYSTEM\CurrentControlSet\Services\BTHPORT\Parameters\Devices");
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, path, None, KEY_READ, &mut root).is_err() {
            return found;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(root, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            let key = String::from_utf16_lossy(&name[..len as usize]);
            let sub = HSTRING::from(&key);
            if dword(root, &sub, w!("VID")) == Some(VENDOR_ID as u32)
                && dword(root, &sub, w!("PID")) == Some(PRODUCT_ID as u32)
                && let Some(address) = parse_address(&key)
            {
                found.push(Paired { address, name: clean_name(&bytes(root, &sub, w!("Name"))) });
            }
        }
        let _ = RegCloseKey(root);
    }
    found
}

pub fn is_paired(address: u64) -> bool {
    let paired = || BluetoothDevice::FromBluetoothAddressAsync(address)?.join()?.DeviceInformation()?.Pairing()?.IsPaired();
    paired().unwrap_or_else(|e| {
        debug("paired", e);
        false
    })
}

pub fn clean_name(raw: &[u8]) -> String {
    let name = String::from_utf8_lossy(raw);
    let name = name.trim_end_matches('\0');
    let name = name.strip_suffix(NAME_SUFFIX).unwrap_or(name).trim();
    if name.is_empty() { DEFAULT_NAME.into() } else { name.into() }
}

fn dword(key: HKEY, sub: &HSTRING, value: PCWSTR) -> Option<u32> {
    let (mut v, mut len) = (0u32, 4u32);
    unsafe { RegGetValueW(key, sub, value, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut len)) }
        .is_ok()
        .then_some(v)
}

fn bytes(key: HKEY, sub: &HSTRING, value: PCWSTR) -> Vec<u8> {
    let mut buf = vec![0u8; 512];
    let mut len = buf.len() as u32;
    let r = unsafe { RegGetValueW(key, sub, value, RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as _), Some(&mut len)) };
    buf.truncate(if r.is_ok() { len as usize } else { 0 });
    buf
}

/// Stops when dropped.
pub struct Watch {
    device: BluetoothDevice,
    token: i64,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.device.RemoveConnectionStatusChanged(self.token);
    }
}

/// Calls `emit` with the current connection state, then on every change.
pub fn watch(address: u64, emit: impl Fn(bool) + Send + Sync + 'static) -> Option<Watch> {
    let emit = Arc::new(emit);
    let device = BluetoothDevice::FromBluetoothAddressAsync(address).ok()?.join().ok()?;
    let changed = emit.clone();
    let token = device
        .ConnectionStatusChanged(&TypedEventHandler::new(move |d: Ref<BluetoothDevice>, _| {
            if let Some(d) = d.as_ref() {
                changed(is_connected(d));
            }
            Ok(())
        }))
        .ok()?;
    emit(is_connected(&device));
    Some(Watch { device, token })
}

fn is_connected(d: &BluetoothDevice) -> bool {
    d.ConnectionStatus().is_ok_and(|s| s == BluetoothConnectionStatus::Connected)
}
