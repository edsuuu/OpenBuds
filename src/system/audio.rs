//! Connects and disconnects the earbuds' audio, as the Windows sound settings do, and sets their volume.
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_ContainerId;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_UNPLUGGED, IDeviceTopology, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, eAll, eRender,
};
use windows::Win32::Media::KernelStreaming::{IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0, KSPROPERTY_TYPE_GET};
use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{GUID, HSTRING, Result};

use super::Com;
use crate::device::{address_hex, debug};

const KSPROPSETID_BT_AUDIO: GUID = GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);
const ONESHOT_RECONNECT: u32 = 0;
const ONESHOT_DISCONNECT: u32 = 1;

/// Blocks for as long as the driver takes. Enough that one of the filters accepts it.
pub fn set_connected(address: u64, connect: bool) -> std::result::Result<(), String> {
    let _com = Com::new(COINIT_MULTITHREADED);
    let mut result = Err("no audio endpoint".to_string());
    for id in filters(address).map_err(|e| e.to_string())? {
        match request(&id, if connect { ONESHOT_RECONNECT } else { ONESHOT_DISCONNECT }) {
            Ok(()) => result = Ok(()),
            Err(e) => {
                debug("audio", format!("{id}: {e}"));
                if result.is_err() {
                    result = Err(e.to_string());
                }
            }
        }
    }
    result
}

/// Sets the volume of the earbuds' output (0-100). Blocks: it only shows up a while after they connect.
pub fn set_volume(address: u64, level: u8) -> std::result::Result<(), String> {
    let _com = Com::new(COINIT_MULTITHREADED);
    for _ in 0..20 {
        if let Some(v) = output(address).map_err(|e| e.to_string())? {
            return unsafe { v.SetMasterVolumeLevelScalar(level as f32 / 100.0, std::ptr::null()) }.map_err(|e| e.to_string());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Err("the output did not show up".into())
}

fn output(address: u64) -> Result<Option<IAudioEndpointVolume>> {
    let address = address_hex(address);
    unsafe {
        let devices = enumerator()?.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..devices.GetCount()? {
            let device = devices.Item(i)?;
            if filter_id(&device).is_ok_and(|id| id.contains(&address)) {
                return device.Activate(CLSCTX_ALL, None).map(Some);
            }
        }
    }
    Ok(None)
}

/// The Bluetooth driver filters behind the earbuds' sound and microphone (read only, for the probe).
#[allow(dead_code)]
pub fn endpoints(address: u64) -> std::result::Result<Vec<String>, String> {
    let _com = Com::new(COINIT_MULTITHREADED);
    filters(address).map_err(|e| e.to_string())
}

/// Only the stereo filter's id has the address; the Hands-Free one (seen through the microphone) is
/// found by being part of the same device (container), else it would keep the earbuds connected.
fn filters(address: u64) -> Result<Vec<String>> {
    let address = address_hex(address);
    let mut all = Vec::new();
    unsafe {
        let devices = enumerator()?.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0))?;
        for i in 0..devices.GetCount()? {
            let device = devices.Item(i)?;
            if let Ok(id) = filter_id(&device) {
                all.push((id, container(&device).ok()));
            }
        }
    }
    let own = all.iter().find(|(id, _)| id.contains(&address)).and_then(|(_, c)| *c);
    all.retain(|(id, c)| id.contains(&address) || (own.is_some() && *c == own));
    Ok(all.into_iter().map(|(id, _)| id).collect())
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn filter_id(device: &IMMDevice) -> Result<String> {
    unsafe {
        let id = device.Activate::<IDeviceTopology>(CLSCTX_ALL, None)?.GetConnector(0)?.GetDeviceIdConnectedTo()?;
        let text = String::from_utf16_lossy(id.as_wide()).to_lowercase();
        CoTaskMemFree(Some(id.0 as _));
        Ok(text)
    }
}

fn container(device: &IMMDevice) -> Result<GUID> {
    unsafe { PropVariantToGUID(&device.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_ContainerId)?) }
}

fn request(filter: &str, id: u32) -> Result<()> {
    let property = KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 { Anonymous: KSIDENTIFIER_0_0 { Set: KSPROPSETID_BT_AUDIO, Id: id, Flags: KSPROPERTY_TYPE_GET } },
    };
    let mut returned = 0;
    unsafe {
        let ks: IKsControl = enumerator()?.GetDevice(&HSTRING::from(filter))?.Activate(CLSCTX_ALL, None)?;
        ks.KsProperty(&property, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut returned)
    }
}

/// Cuts the whole Bluetooth link: the control channel alone would keep the earbuds on this PC.
pub fn cut_link(address: u64) -> std::result::Result<(), String> {
    use windows::Win32::Devices::Bluetooth::{BLUETOOTH_FIND_RADIO_PARAMS, BluetoothFindFirstRadio, BluetoothFindRadioClose};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::IO::DeviceIoControl;
    const IOCTL_BTH_DISCONNECT_DEVICE: u32 = 0x41000C;
    unsafe {
        let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
        let mut radio = HANDLE::default();
        let found = BluetoothFindFirstRadio(&params, &mut radio).map_err(|e| e.to_string())?;
        let _ = BluetoothFindRadioClose(found);
        let input = (&raw const address).cast();
        let result = DeviceIoControl(radio, IOCTL_BTH_DISCONNECT_DEVICE, Some(input), 8, None, 0, None, None);
        let _ = CloseHandle(radio);
        result.map_err(|e| e.to_string())
    }
}
