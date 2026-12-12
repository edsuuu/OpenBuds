//! The proximity broadcasts the AirPods send over BLE: battery and ear state, no connection needed.
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher, BluetoothLEAdvertisementWatcherStatus,
    BluetoothLEScanningMode,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::DataReader;
use windows::core::Ref;

use crate::device::{
    BLE_FORGET_SECS, BLE_MIN_RSSI, BLE_PAYLOAD_LEN, BLE_PREFIX, Battery, Broadcast, Cell, PRODUCT_ID, VENDOR_ID, debug, hex,
};

/// The manufacturer data after the company id; `None` = another kind of message or another model.
pub fn parse(data: &[u8]) -> Option<Broadcast> {
    if data.len() != BLE_PAYLOAD_LEN || data[..2] != BLE_PREFIX || data[2] != 0x01 || data[3..5] != PRODUCT_ID.to_le_bytes() {
        return None;
    }
    let (status, buds, rest) = (data[5], data[6], data[7]);
    // a nibble is tens of percent; 15 = absent
    let cell = |nibble: u8, charging_bit: u8| {
        (nibble <= 10).then(|| Cell { level: nibble * 10, charging: (rest >> 4) & charging_bit != 0 })
    };
    let (first, second) = (cell(buds & 0x0F, 1), cell(buds >> 4, 2));
    let (left, right) = if status & 0x20 != 0 { (first, second) } else { (second, first) };
    Some(Broadcast {
        battery: Battery { left, right, case: cell(rest & 0x0F, 4) },
        in_ear: [status & 0x02 != 0, status & 0x08 != 0],
        both_in_case: status & 0x04 != 0,
    })
}

/// Stops when dropped.
pub struct Watch {
    watcher: BluetoothLEAdvertisementWatcher,
    token: i64,
    _stop: Sender<()>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.watcher.RemoveReceived(self.token);
        let _ = self.watcher.Stop();
    }
}

/// Calls `emit` with every broadcast of this model that is near enough, and once with `None` after
/// [`BLE_FORGET_SECS`] of silence. The sender is not checked: its address is random and rotates.
pub fn watch(emit: impl Fn(Option<Broadcast>) + Send + Sync + 'static) -> Option<Watch> {
    let emit = Arc::new(emit);
    let last = Arc::new(Mutex::new(None::<Instant>));
    let watcher = BluetoothLEAdvertisementWatcher::new().ok()?;
    watcher.SetScanningMode(BluetoothLEScanningMode::Passive).ok()?;
    let (near, heard) = (emit.clone(), last.clone());
    let received = move |_: Ref<_>, args: Ref<BluetoothLEAdvertisementReceivedEventArgs>| {
        let Some(args) = args.as_ref() else { return Ok(()) };
        let rssi = args.RawSignalStrengthInDBm()?;
        for m in args.Advertisement()?.GetManufacturerDataByCompanyId(VENDOR_ID)? {
            let buffer = m.Data()?;
            let mut data = vec![0u8; buffer.Length()? as usize];
            DataReader::FromBuffer(&buffer)?.ReadBytes(&mut data)?;
            if data.starts_with(&BLE_PREFIX) {
                debug("ble", format!("{rssi} dBm {}", hex(&data)));
            }
            if rssi >= BLE_MIN_RSSI
                && let Some(b) = parse(&data)
            {
                *heard.lock().unwrap() = Some(Instant::now());
                near(Some(b));
            }
        }
        Ok(())
    };
    let token = watcher.Received(&TypedEventHandler::new(received)).ok()?;
    let _ = watcher.Start();

    let (stop, stopped) = channel::<()>();
    let w = watcher.clone();
    std::thread::spawn(move || {
        while stopped.recv_timeout(Duration::from_secs(2)) == Err(RecvTimeoutError::Timeout) {
            let silent = last.lock().unwrap().take_if(|t| t.elapsed().as_secs() >= BLE_FORGET_SECS).is_some();
            if silent {
                emit(None);
            }
            // Windows stops the watcher when Bluetooth is turned off
            if let Ok(BluetoothLEAdvertisementWatcherStatus::Stopped | BluetoothLEAdvertisementWatcherStatus::Aborted) = w.Status() {
                let _ = w.Start();
            }
        }
        let _ = w.Stop();
    });
    Some(Watch { watcher, token, _stop: stop })
}
