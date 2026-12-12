//! When to speak up: the case was opened, an earbud is running low, the connection changed. Only
//! decisions, no Windows.

use std::time::{Duration, Instant};

use crate::device::{BLE_FORGET_SECS, Battery, Broadcast, Cell, Event};

/// Notices the case being opened, once per opening.
#[derive(Default)]
pub struct CaseWatch {
    /// This opening was already told.
    told: bool,
    in_case: u8,
    /// When an earbud in the case was last heard of.
    inside_at: Option<Instant>,
}

impl CaseWatch {
    /// Takes every broadcast; `true` = show the card.
    ///
    /// The main sign does not need the lid: an earbud in the case, and the case's level, heard after
    /// a while without (silence, or both being worn). The lid, whose meaning is inferred from other
    /// models, and an earbud taken out only add the openings that happen while the case is being heard.
    pub fn see(&mut self, b: &Broadcast, now: Instant) -> bool {
        let fresh = self.inside_at.is_none_or(|t| now - t >= Duration::from_secs(BLE_FORGET_SECS));
        let before = std::mem::replace(&mut self.in_case, b.in_case);
        let inside = b.in_case > 0 && b.battery.case.is_some();
        if inside {
            self.inside_at = Some(now);
        }
        let arrived = fresh && inside;
        // one at a time: from two to none in one step is somebody else's pair, also in reach
        let taken_out = !fresh && b.in_case + 1 == before;
        if b.lid_open == Some(false) {
            self.told = false;
        }
        let tell = arrived || (!self.told && (b.lid_open == Some(true) || taken_out));
        self.told |= tell;
        tell
    }
}

/// How long an earbud's level is kept when the broadcasts stop saying it: it comes and goes.
const KEEP_LEVEL: Duration = Duration::from_secs(15);

#[derive(Default)]
pub struct Levels([Option<(Cell, Instant)>; 2]);

impl Levels {
    /// The broadcast's battery with the gaps filled in.
    pub fn steady(&mut self, b: Battery, now: Instant) -> Battery {
        let mut keep = |k: usize, cell: Option<Cell>| {
            if let Some(c) = cell {
                self.0[k] = Some((c, now));
            }
            self.0[k].filter(|(_, at)| now - *at < KEEP_LEVEL).map(|(c, _)| c)
        };
        Battery { left: keep(0, b.left), right: keep(1, b.right), case: b.case }
    }
}

/// At this level or below an earbud is low; it must charge, or be well above, to be told again.
const LOW: u8 = 20;
const FINE: u8 = 40;

#[derive(Default)]
pub struct LowBattery {
    told: [bool; 2],
}

impl LowBattery {
    /// The earbuds that just got low, once per discharge.
    pub fn see(&mut self, b: Battery) -> Option<Battery> {
        let mut news = |k: usize, cell: Option<Cell>| {
            let c = cell?;
            if c.charging || c.level >= FINE {
                self.told[k] = false;
            }
            let low = !c.charging && c.level <= LOW;
            (low && !std::mem::replace(&mut self.told[k], true)).then_some(c)
        };
        let low = Battery { left: news(0, b.left), right: news(1, b.right), case: None };
        (!low.is_empty()).then_some(low)
    }
}

/// Tells the connections nobody asked for: Windows and the earbuds also connect by themselves.
#[derive(Default)]
pub struct Invited {
    clicked: Option<Instant>,
    /// Whether the earbuds were connected, and whether that was wanted.
    connected: Option<bool>,
    wanted: bool,
    lost: Option<Instant>,
}

impl Invited {
    /// How long a connection may take after the click.
    const CLICK: Duration = Duration::from_secs(30);
    /// A wanted connection that drops may come back by itself within this time.
    const DROP: Duration = Duration::from_secs(20);

    pub fn click(&mut self, connect: bool, now: Instant) {
        self.clicked = connect.then_some(now);
        self.wanted = connect;
        self.lost = None;
    }

    /// `true` when the earbuds just connected and nobody asked. `just_logged_on` decides about
    /// those already connected when the app starts: later on they are in use.
    pub fn intruded(&mut self, e: &Event, just_logged_on: impl Fn() -> bool, now: Instant) -> bool {
        let Event::Connected(on) = e else {
            if let Event::Paired(_) = e {
                self.connected = None;
            }
            return false;
        };
        let was = self.connected.replace(*on);
        if was == Some(*on) {
            return false;
        }
        if !on {
            self.lost = (was.is_some() && self.wanted).then_some(now);
            return false;
        }
        let recent = |t: Option<Instant>, limit| t.is_some_and(|t| now.duration_since(t) < limit);
        self.wanted = recent(self.clicked, Self::CLICK) || recent(self.lost, Self::DROP) || (was.is_none() && !just_logged_on());
        !self.wanted
    }
}

/// Tells a real connection or disconnection from the state the watcher reports when it starts.
#[derive(Default)]
pub struct Connection(Option<bool>);

impl Connection {
    pub fn see(&mut self, e: &Event) -> Option<bool> {
        match e {
            Event::Paired(_) => self.0 = None,
            Event::Connected(on) => return self.0.replace(*on).filter(|was| was != on).map(|_| *on),
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: Option<bool> = Some(true);
    const CLOSED: Option<bool> = Some(false);

    /// Which of the broadcasts (second, earbuds in the case, lid) opened the card.
    fn told(heard: &[(u64, u8, Option<bool>)]) -> Vec<usize> {
        let (mut w, start) = (CaseWatch::default(), Instant::now());
        let mut see = |&(second, in_case, lid_open): &(u64, u8, Option<bool>)| {
            let case = (in_case > 0).then_some(Cell { level: 80, charging: false });
            let b = Broadcast { battery: Battery { case, ..Default::default() }, in_ear: [in_case == 0; 2], in_case, lid_open };
            w.see(&b, start + Duration::from_secs(second))
        };
        heard.iter().enumerate().filter(|(_, h)| see(h)).map(|(k, _)| k).collect()
    }

    #[test]
    fn the_case_after_a_while_is_told_once_whatever_the_lid_says() {
        for lid in [None, OPEN] {
            // opened, one taken out, the other too, worn for long, put away
            let heard = [(0, 2, lid), (1, 2, lid), (9, 1, lid), (10, 1, None), (20, 0, None), (55, 0, None), (60, 1, lid), (61, 2, lid)];
            assert_eq!(told(&heard), [0, 6], "{lid:?}");
            // silence
            assert_eq!(told(&[(0, 2, lid), (29, 2, lid), (60, 2, lid)]), [0, 2], "{lid:?}");
        }
        assert_eq!(told(&[(0, 2, CLOSED), (1, 2, CLOSED)]), [0]);
    }

    #[test]
    fn while_it_is_being_heard_the_lid_or_an_earbud_taken_out_tell() {
        assert_eq!(told(&[(0, 2, OPEN), (1, 2, CLOSED), (2, 2, CLOSED), (5, 2, OPEN), (6, 2, OPEN), (7, 1, OPEN)]), [0, 3]);
        assert_eq!(told(&[(0, 2, OPEN), (1, 2, CLOSED), (9, 1, None), (10, 0, None)]), [0, 2]);
    }

    #[test]
    fn wearing_them_is_not_an_opening() {
        assert_eq!(told(&[(0, 0, None), (1, 0, None), (90, 0, None)]), []);
        // taken out and put back in the same opening
        assert_eq!(told(&[(0, 2, OPEN), (5, 1, OPEN), (6, 0, None), (12, 1, OPEN), (13, 2, OPEN)]), [0]);
        // someone else's closed case, heard between the broadcasts of the pair being worn: at most once
        let mixed: Vec<_> = (0..100).map(|s| if s % 2 == 0 { (s, 2, CLOSED) } else { (s, 0, None) }).collect();
        assert_eq!(told(&mixed), [0]);
    }

    #[test]
    fn a_missing_level_is_kept_for_a_while() {
        let cell = |level| Some(Cell { level, charging: false });
        let (mut l, start) = (Levels::default(), Instant::now());
        let at = |s| start + Duration::from_secs(s);
        let full = Battery { left: cell(90), right: cell(80), case: cell(50) };
        assert_eq!(l.steady(full, at(0)), full);
        assert_eq!(l.steady(Battery { right: cell(70), ..Default::default() }, at(14)), Battery { left: cell(90), right: cell(70), case: None });
        assert_eq!(l.steady(Battery::default(), at(16)), Battery { right: cell(70), ..Default::default() });
        assert_eq!(l.steady(Battery::default(), at(30)), Battery::default());
    }

    #[test]
    fn a_low_earbud_is_told_once_per_discharge() {
        let cell = |level, charging| Some(Cell { level, charging });
        let both = |left, right| Battery { left, right, case: cell(10, false) };
        let mut w = LowBattery::default();
        assert_eq!(w.see(both(cell(30, false), cell(30, false))), None);
        assert_eq!(w.see(both(cell(20, false), cell(30, false))), Some(Battery { left: cell(20, false), ..Default::default() }));
        assert_eq!(w.see(both(cell(10, false), cell(30, false))), None);
        // out of reach, and 21-29% read in steps of 10, are not a charge
        assert_eq!(w.see(both(None, cell(30, false))), None);
        assert_eq!(w.see(both(cell(30, false), cell(30, false))), None);
        assert_eq!(w.see(both(cell(20, false), cell(20, false))), Some(Battery { right: cell(20, false), ..Default::default() }));
        // charging, then low again
        assert_eq!(w.see(both(cell(10, true), None)), None);
        assert_eq!(w.see(both(cell(20, false), None)), Some(Battery { left: cell(20, false), ..Default::default() }));
        assert_eq!(w.see(both(cell(100, false), None)), None);
        assert_eq!(w.see(both(cell(15, false), None)), Some(Battery { left: cell(15, false), ..Default::default() }));
    }

    #[test]
    fn only_a_click_connects() {
        let t = Instant::now();
        let after = |s| t + Duration::from_secs(s);
        let (on, off) = (Event::Connected(true), Event::Connected(false));
        let see = |i: &mut Invited, e: &Event, s| i.intruded(e, || false, after(s));

        assert!(Invited::default().intruded(&on, || true, t), "connected by Windows at logon");
        let mut i = Invited::default();
        assert!(!see(&mut i, &on, 0), "already in use when the app starts");
        assert!(!see(&mut i, &off, 10) && !see(&mut i, &on, 20), "a short drop");
        assert!(!see(&mut i, &off, 30) && see(&mut i, &on, 60), "came back by itself much later");
        assert!(!see(&mut i, &off, 61) && see(&mut i, &on, 62), "insists");
        assert!(!see(&mut i, &off, 63));
        i.click(true, after(70));
        assert!(!see(&mut i, &on, 80));
        i.click(false, after(90));
        assert!(!see(&mut i, &off, 91) && see(&mut i, &on, 92), "back right after the click on Disconnect");
    }

    #[test]
    fn the_first_report_is_not_a_connection() {
        let mut c = Connection::default();
        assert_eq!(c.see(&Event::Connected(true)), None);
        assert_eq!(c.see(&Event::Connected(true)), None);
        assert_eq!(c.see(&Event::Connected(false)), Some(false));
        assert_eq!(c.see(&Event::Connected(true)), Some(true));
        c.see(&Event::Paired(None));
        assert_eq!(c.see(&Event::Connected(true)), None);
    }
}
