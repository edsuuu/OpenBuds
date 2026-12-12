//! AAP packets: the fixed ones we send, `control` to write a setting, `parse` to read what comes in.
use crate::device::{AapEvent, Battery, Cell, Control, Info};

pub const HANDSHAKE: &[u8] = &[0, 0, 4, 0, 1, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
pub const FEATURES: &[u8] = &[4, 0, 4, 0, 0x4D, 0, 0xFF, 0, 0, 0, 0, 0, 0, 0];
pub const NOTIFICATIONS: &[u8] = &[4, 0, 4, 0, 0x0F, 0, 0xFF, 0xFF, 0xFF, 0xFF];

const HEADER: [u8; 4] = [4, 0, 4, 0];

pub fn control(c: Control, value: u8) -> Vec<u8> {
    // the tone volume carries a second data byte
    let data2 = if c == Control::ToneVolume { 0x50 } else { 0 };
    vec![4, 0, 4, 0, 0x09, 0, c.id(), value, data2, 0, 0]
}

/// Never panics: short, malformed or unknown packets give an empty list.
pub fn parse(p: &[u8]) -> Vec<AapEvent> {
    let Some(body) = p.strip_prefix(&HEADER) else { return vec![] };
    let [op, 0, rest @ ..] = body else { return vec![] };
    match (*op, rest) {
        (0x04, [n, entries @ ..]) => {
            let mut b = Battery::default();
            for e in entries.chunks_exact(5).take(*n as usize) {
                let charging = match e[3] {
                    1 | 5 => true,
                    2 => false,
                    _ => continue, // 4 = disconnected
                };
                let cell = Some(Cell { level: e[2].min(100), charging });
                match e[0] {
                    0x02 => b.right = cell,
                    0x04 => b.left = cell,
                    0x08 => b.case = cell,
                    _ => {}
                }
            }
            if b.is_empty() { vec![] } else { vec![AapEvent::Battery(b)] }
        }
        // 0 = in the ear; 4 = moving, which says nothing yet
        (0x06, [a, b, ..]) if *a != 4 && *b != 4 => vec![AapEvent::InEar([*a == 0, *b == 0])],
        (0x09, [id, value, ..]) => Control::from_id(*id).map(|c| AapEvent::Control(c, *value)).into_iter().collect(),
        (0x1D, [_, _, _, _, _, strings @ ..]) => {
            let mut f = strings.split(|&b| b == 0).map(|s| String::from_utf8_lossy(s).into_owned());
            vec![AapEvent::Info(Info {
                name: f.next().unwrap_or_default(),
                model: f.next().unwrap_or_default(),
                maker: f.next().unwrap_or_default(),
                serial: f.next().unwrap_or_default(),
                firmware: f.next().unwrap_or_default(),
            })]
        }
        _ => vec![],
    }
}
