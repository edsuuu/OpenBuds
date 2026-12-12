//! Read-only look at what this PC knows about the AirPods: `cargo run --example probe`.
//! With addresses (12 hex digits) it only says whether each one is paired.
#[path = "../src/device.rs"]
mod device;
#[allow(dead_code)]
#[path = "../src/system/mod.rs"]
mod system;

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use system::{audio, ble, call_mode, paired};

fn main() {
    device::DEBUG.store(true, std::sync::atomic::Ordering::Relaxed);
    let others: Vec<String> = std::env::args().skip(1).collect();
    for a in &others {
        println!("{a}: paired={:?}", device::parse_address(a).map(paired::is_paired));
    }
    if !others.is_empty() {
        return;
    }
    for p in paired::candidates() {
        println!("registry: {} {:?} paired={}", device::address_hex(p.address), p.name, paired::is_paired(p.address));
    }
    let found = paired::find();
    println!("paired: {found:?}");
    let _connection = found.map(|p| {
        println!("call mode: {:?}", call_mode::get(p.address));
        println!("audio filters: {:#?}", audio::endpoints(p.address));
        paired::watch(p.address, |on| println!("connected: {on}"))
    });

    let (tx, rx) = channel();
    let _watch = ble::watch(move |b| _ = tx.send(b)).expect("no BLE");
    println!("listening for 30 s");
    let end = Instant::now() + Duration::from_secs(30);
    let (mut count, mut last) = (0, None);
    while let Ok(b) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        count += 1;
        if last != b {
            println!("{b:?}");
            last = b;
        }
    }
    println!("{count} broadcasts accepted");
}

#[cfg(test)]
mod tests {
    use super::device::{Battery, Cell, Sound};
    use super::system::media::{Action, AutoPause};
    use super::system::{ble, paired, prefs};

    fn payload(status: u8, buds: u8, rest: u8) -> Vec<u8> {
        let mut p = vec![0x07, 0x19, 0x01, 0x27, 0x20, status, buds, rest];
        p.resize(27, 0);
        p
    }

    fn cell(level: u8, charging: bool) -> Option<Cell> {
        Some(Cell { level, charging })
    }

    #[test]
    fn parses_broadcasts() {
        // left is first: low nibble, charging bit 1
        let b = ble::parse(&payload(0x20 | 0x02, 0x9A, 0x15)).unwrap();
        assert_eq!(b.battery, Battery { left: cell(100, true), right: cell(90, false), case: cell(50, false) });
        assert_eq!((b.in_ear, b.both_in_case), ([true, false], false));
        // right is first
        let b = ble::parse(&payload(0x04, 0x9A, 0x65)).unwrap();
        assert_eq!(b.battery, Battery { left: cell(90, true), right: cell(100, false), case: cell(50, true) });
        assert_eq!((b.in_ear, b.both_in_case), ([false, false], true));
        // absent parts
        let b = ble::parse(&payload(0x2A, 0xF7, 0x0F)).unwrap();
        assert_eq!(b.battery, Battery { left: cell(70, false), right: None, case: None });
        assert_eq!(b.in_ear, [true, true]);
        // heard from real ones, both worn (the encrypted tail is left out)
        let b = ble::parse(&payload(0x0B, 0xAA, 0x8F)).unwrap();
        assert_eq!(b.battery, Battery { left: cell(100, false), right: cell(100, false), case: None });
        assert_eq!((b.in_ear, b.both_in_case), ([true, true], false));
    }

    #[test]
    fn refuses_other_messages() {
        let good = payload(0, 0, 0);
        assert!(ble::parse(&good).is_some());
        assert!(ble::parse(&good[..26]).is_none());
        assert!(ble::parse(&[]).is_none());
        for (i, v) in [(0, 0x10), (1, 0x18), (2, 0x00), (3, 0x24)] {
            let mut p = good.clone();
            p[i] = v;
            assert!(ble::parse(&p).is_none(), "byte {i}");
        }
    }

    #[test]
    fn auto_pause_resumes_only_after_a_pause() {
        let mut a = AutoPause::new();
        assert_eq!(a.decide([false, false]), None);
        assert_eq!(a.decide([true, false]), None);
        assert_eq!(a.decide([true, true]), None);
        assert_eq!(a.decide([false, true]), Some(Action::Pause));
        assert_eq!(a.decide([true, false]), None);
        assert_eq!(a.decide([true, true]), Some(Action::Play));
        assert_eq!(a.decide([true, false]), Some(Action::Pause));
        assert_eq!(a.decide([false, false]), Some(Action::Pause));
        assert_eq!(a.decide([false, true]), Some(Action::Play));
        assert_eq!(a.decide([true, true]), None);
    }

    #[test]
    fn names_lose_the_suffix() {
        assert_eq!(paired::clean_name(b"Buds - Find My\0"), "Buds");
        assert_eq!(paired::clean_name(b""), "AirPods Pro");
    }

    #[test]
    fn prefs_round_trip() {
        let path = std::env::temp_dir().join(format!("openbuds-test-{}", std::process::id())).join("prefs.toml");
        assert_eq!(prefs::load_from(&path), prefs::Prefs::default());
        let p = prefs::Prefs { auto_pause: true, sound: Sound::DarkNoise, volume: 70 };
        prefs::save_to(&path, &p).unwrap();
        assert_eq!(prefs::load_from(&path), p);
        std::fs::write(&path, "auto_pause = true\nsound = \"x\"\nvolume = 900\n").unwrap();
        assert_eq!(prefs::load_from(&path), prefs::Prefs { auto_pause: true, sound: Sound::Rain, volume: 100 });
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
