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
    use std::time::{Duration, Instant};

    use super::device::{Battery, Cell, Options, Sound, Toggle};
    use super::system::media::{Action, AutoPause};
    use super::system::{ble, paired, prefs};

    fn payload(status: u8, buds: u8, rest: u8) -> Vec<u8> {
        payload_with_lid(status, buds, rest, 0)
    }

    fn payload_with_lid(status: u8, buds: u8, rest: u8, lid: u8) -> Vec<u8> {
        let mut p = vec![0x07, 0x19, 0x01, 0x27, 0x20, status, buds, rest, lid];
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
        assert_eq!((b.in_ear, b.in_case), ([true, false], 0));
        // right is first
        let b = ble::parse(&payload(0x04, 0x9A, 0x65)).unwrap();
        assert_eq!(b.battery, Battery { left: cell(90, true), right: cell(100, false), case: cell(50, true) });
        assert_eq!((b.in_ear, b.in_case), ([false, false], 2));
        // absent parts
        let b = ble::parse(&payload(0x2A, 0xF7, 0x0F)).unwrap();
        assert_eq!(b.battery, Battery { left: cell(70, false), right: None, case: None });
        assert_eq!(b.in_ear, [true, true]);
        // heard from real ones, both worn (the encrypted tail is left out)
        let b = ble::parse(&payload(0x0B, 0xAA, 0x8F)).unwrap();
        assert_eq!(b.battery, Battery { left: cell(100, false), right: cell(100, false), case: None });
        assert_eq!((b.in_ear, b.in_case), ([true, true], 0));
    }

    #[test]
    fn the_lid_is_only_read_from_inside_the_case() {
        let read = |status, lid| ble::parse(&payload_with_lid(status, 0x99, 0x18, lid)).map(|b| (b.in_case, b.lid_open)).unwrap();
        // both in the case, from the right and from the left one
        assert_eq!(read(0x55, 0x31), (2, Some(true)));
        assert_eq!(read(0x75, 0x31), (2, Some(true)));
        assert_eq!(read(0x55, 0x39), (2, Some(false)));
        assert_eq!(read(0x55, 0x38), (2, Some(false)));
        // one out: the one inside knows, the other does not
        assert_eq!(read(0x51, 0x31), (1, Some(true)));
        assert_eq!(read(0x71, 0x38), (1, Some(false)));
        assert_eq!(read(0x31, 0x01), (1, None));
        // heard from real ones, both worn
        assert_eq!(read(0x0B, 0x11), (0, None));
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
        let (mut a, start) = (AutoPause::new(), Instant::now());
        let mut at = |second, in_ear| a.decide(in_ear, start + Duration::from_secs(second));
        assert_eq!(at(0, [false, false]), None);
        assert_eq!(at(1, [true, false]), None);
        assert_eq!(at(2, [true, true]), None);
        assert_eq!(at(3, [false, true]), Some(Action::Pause));
        assert_eq!(at(4, [true, false]), None);
        // one out for long is still listening
        assert_eq!(at(99, [true, true]), Some(Action::Play));
        assert_eq!(at(100, [true, false]), Some(Action::Pause));
        assert_eq!(at(101, [false, false]), Some(Action::Pause));
        assert_eq!(at(161, [false, true]), Some(Action::Play));
        assert_eq!(at(162, [true, true]), None);
        // both out for more than a minute
        assert_eq!(at(200, [false, false]), Some(Action::Pause));
        assert_eq!(at(230, [false, false]), None);
        assert_eq!(at(261, [true, true]), Some(Action::Forget));
        assert_eq!(at(262, [true, false]), Some(Action::Pause));
        assert_eq!(at(263, [true, true]), Some(Action::Play));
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
        let mut options = Options::default().with(Toggle::Hotkey, true).with(Toggle::CaseCard, false);
        options.connect_volume = 35;
        let p = prefs::Prefs { options, sound: Sound::DarkNoise, volume: 70, case: Some((0x0011_2233_4455, 80)) };
        prefs::save_to(&path, &p).unwrap();
        assert_eq!(prefs::load_from(&path), p);
        // the file of an older version, and wrong values
        std::fs::write(&path, "auto_pause = true\nsound = \"x\"\nvolume = 900\ncase = 50\n").unwrap();
        let options = Options::default().with(Toggle::AutoPause, true);
        assert_eq!(prefs::load_from(&path), prefs::Prefs { options, volume: 100, ..Default::default() });
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
