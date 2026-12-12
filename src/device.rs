//! The shared contract: what the app knows about the one pair of earbuds it controls (AirPods
//! Pro 3) and what it can ask of them. Every module talks through these types; nothing here
//! touches Windows, so it compiles and tests anywhere.
//!
//! Flow: `system` and `aap` produce [`Event`]s → `link` folds them with [`DeviceState::apply`]
//! and hands the whole [`DeviceState`] to the UI → the UI answers with [`Command`]s.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// Display name, and the folder under `%APPDATA%`.
pub const APP_NAME: &str = "OpenBuds";
/// Bluetooth vendor (also the BLE company id) and product of the only supported model.
pub const VENDOR_ID: u16 = 0x004C;
pub const PRODUCT_ID: u16 = 0x2027;
/// Windows appends this to the paired name.
pub const NAME_SUFFIX: &str = " - Find My";
/// Shown until the earbuds say their own name.
pub const DEFAULT_NAME: &str = "AirPods Pro";

/// BLE broadcasts weaker than this are someone else's; none for this long = out of reach.
pub const BLE_MIN_RSSI: i16 = -75;
pub const BLE_FORGET_SECS: u64 = 30;
/// Manufacturer data of a proximity broadcast: this long, starting with these two bytes.
pub const BLE_PAYLOAD_LEN: usize = 27;
pub const BLE_PREFIX: [u8; 2] = [0x07, 0x19];

/// The optional bridge to the control channel (a separate app; IPC only).
pub const BRIDGE_PIPE: &str = r"\\.\pipe\WPods.Aap";
/// Error codes of the bridge's open reply (`02` + u32 LE).
pub const BRIDGE_OPEN: u32 = 0;
pub const BRIDGE_BUSY: u32 = 170;
pub const BRIDGE_NOT_CONNECTED: u32 = 1167;

/// Hands-Free service class (0000111E-0000-1000-8000-00805F9B34FB): Windows' "call mode" of the
/// earbuds. The only service the app ever enables or disables, and only for [`Paired::address`].
pub const HANDSFREE_UUID: u128 = 0x0000111E_0000_1000_8000_00805F9B34FB;
/// `--call-mode on|off`: the elevated relaunch that applies only that change and exits.
pub const CALL_MODE_FLAG: &str = "--call-mode";

/// Values of the on/off controls (`OneBudAnc` is verified; the others assumed the same).
pub const ON: u8 = 1;
pub const OFF: u8 = 2;

/// `--debug`: log every Bluetooth event and packet to stderr.
pub static DEBUG: AtomicBool = AtomicBool::new(false);

pub fn debug(tag: &str, msg: impl std::fmt::Display) {
    if DEBUG.load(Ordering::Relaxed) {
        eprintln!("[{tag}] {msg}");
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
}

/// `aabbccddeeff` (as in the registry and in audio endpoint ids) ↔ the 48-bit address.
pub fn address_hex(address: u64) -> String {
    format!("{address:012x}")
}

pub fn parse_address(hex: &str) -> Option<u64> {
    (hex.len() == 12).then(|| u64::from_str_radix(hex, 16).ok()).flatten()
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NoiseMode {
    Off,
    Anc,
    Transparency,
    Adaptive,
}

impl NoiseMode {
    /// The order they are shown in.
    pub const ALL: [NoiseMode; 4] = [NoiseMode::Off, NoiseMode::Transparency, NoiseMode::Adaptive, NoiseMode::Anc];

    /// Label key suffix: `noise.<key>`.
    pub fn key(self) -> &'static str {
        match self {
            NoiseMode::Off => "off",
            NoiseMode::Anc => "anc",
            NoiseMode::Transparency => "transparency",
            NoiseMode::Adaptive => "adaptive",
        }
    }

    /// Value of [`Control::Mode`].
    pub fn value(self) -> u8 {
        match self {
            NoiseMode::Off => 1,
            NoiseMode::Anc => 2,
            NoiseMode::Transparency => 3,
            NoiseMode::Adaptive => 4,
        }
    }

    pub fn from_value(v: u8) -> Option<NoiseMode> {
        NoiseMode::ALL.into_iter().find(|m| m.value() == v)
    }

    /// Its bit in [`Control::StemCycle`] (at least two bits must stay set).
    pub fn cycle_bit(self) -> u8 {
        1 << (self.value() - 1)
    }
}

/// One setting of the control channel: a one-byte id and a one-byte value.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Control {
    /// 0 auto, 1 right, 2 left.
    Mic,
    /// [`NoiseMode::value`]. Choosing Off needs `AllowOff = ON` sent first (`aap` does it).
    Mode,
    /// 0–2.
    PressSpeed,
    /// 0–2.
    HoldDuration,
    /// Bitmask of [`NoiseMode::cycle_bit`].
    StemCycle,
    /// ON / OFF.
    OneBudAnc,
    /// 0–100.
    ToneVolume,
    /// ON / OFF.
    PersonalizedVolume,
    /// ON / OFF.
    ConversationAwareness,
    /// 0–100, more = more isolation; only means something in adaptive mode.
    AdaptiveStrength,
    /// ON / OFF: whether Off is among the modes.
    AllowOff,
    /// ON / OFF: swipe the stem to change the volume.
    VolumeSwipe,
    /// 0-2: default, longer, longest wait between swipes.
    VolumeSwipeInterval,
    /// ON / OFF: the case's charging sounds.
    CaseSounds,
    /// ON / OFF: pause the media when the wearer falls asleep.
    SleepPause,
    /// ON / OFF: connect by themselves to the last device.
    AutoConnect,
}

impl Control {
    pub const ALL: [Control; 16] = [
        Control::Mic,
        Control::Mode,
        Control::PressSpeed,
        Control::HoldDuration,
        Control::StemCycle,
        Control::OneBudAnc,
        Control::ToneVolume,
        Control::PersonalizedVolume,
        Control::ConversationAwareness,
        Control::AdaptiveStrength,
        Control::AllowOff,
        Control::VolumeSwipe,
        Control::VolumeSwipeInterval,
        Control::CaseSounds,
        Control::SleepPause,
        Control::AutoConnect,
    ];

    pub fn id(self) -> u8 {
        match self {
            Control::Mic => 0x01,
            Control::Mode => 0x0D,
            Control::PressSpeed => 0x17,
            Control::HoldDuration => 0x18,
            Control::StemCycle => 0x1A,
            Control::OneBudAnc => 0x1B,
            Control::ToneVolume => 0x1F,
            Control::PersonalizedVolume => 0x26,
            Control::ConversationAwareness => 0x28,
            Control::AdaptiveStrength => 0x2E,
            Control::AllowOff => 0x34,
            Control::VolumeSwipe => 0x25,
            Control::VolumeSwipeInterval => 0x23,
            Control::CaseSounds => 0x31,
            Control::SleepPause => 0x35,
            Control::AutoConnect => 0x20,
        }
    }

    pub fn from_id(id: u8) -> Option<Control> {
        Control::ALL.into_iter().find(|c| c.id() == id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    /// 0–100. From the BLE broadcast it only comes in steps of 10.
    pub level: u8,
    pub charging: bool,
}

/// `None` = that part is absent (in nobody's reach, or not reported).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Battery {
    pub left: Option<Cell>,
    pub right: Option<Cell>,
    pub case: Option<Cell>,
}

impl Battery {
    pub fn is_empty(&self) -> bool {
        self.left.is_none() && self.right.is_none() && self.case.is_none()
    }
}

/// What one BLE proximity broadcast says (no connection needed).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Broadcast {
    pub battery: Battery,
    /// One per earbud, in no particular order (only the count matters).
    pub in_ear: [bool; 2],
    /// How many earbuds are in the case.
    pub in_case: u8,
    /// Only an earbud in the case knows: `None` when the one that sent this is out.
    pub lid_open: Option<bool>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Info {
    pub name: String,
    pub model: String,
    pub maker: String,
    pub serial: String,
    pub firmware: String,
}

/// Background sounds, made by the app and played on Windows' default output.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Sound {
    #[default]
    Rain,
    Ocean,
    Stream,
    BalancedNoise,
    BrightNoise,
    DarkNoise,
}

impl Sound {
    pub const ALL: [Sound; 6] = [Sound::Rain, Sound::Ocean, Sound::Stream, Sound::BalancedNoise, Sound::BrightNoise, Sound::DarkNoise];

    /// Label key suffix: `background.<key>`; also its name in the prefs.
    pub fn key(self) -> &'static str {
        match self {
            Sound::Rain => "rain",
            Sound::Ocean => "ocean",
            Sound::Stream => "stream",
            Sound::BalancedNoise => "balanced_noise",
            Sound::BrightNoise => "bright_noise",
            Sound::DarkNoise => "dark_noise",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Background {
    /// Never saved: always starts off.
    pub on: bool,
    pub sound: Sound,
    /// 0-100.
    pub volume: u8,
}

impl Default for Background {
    fn default() -> Background {
        Background { on: false, sound: Sound::default(), volume: 50 }
    }
}

/// The on/off options of the app itself.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Toggle {
    /// Let Windows connect the earbuds by itself; off = only a click connects them.
    ConnectAlone,
    /// Pause media when an earbud leaves the ear, resume when it is back.
    AutoPause,
    /// Pause media when the earbuds disconnect from this PC.
    PauseOnDisconnect,
    /// Set [`Options::connect_volume`] when the earbuds connect to this PC.
    ConnectVolume,
    /// The card shown when the case opens.
    CaseCard,
    LowBattery,
    /// The global shortcut that connects and disconnects.
    Hotkey,
}

impl Toggle {
    pub const ALL: [Toggle; 7] = [
        Toggle::ConnectAlone,
        Toggle::AutoPause,
        Toggle::PauseOnDisconnect,
        Toggle::ConnectVolume,
        Toggle::CaseCard,
        Toggle::LowBattery,
        Toggle::Hotkey,
    ];

    /// Label key suffix: `setting.<key>`; also its name in the prefs.
    pub fn key(self) -> &'static str {
        match self {
            Toggle::ConnectAlone => "connect_alone",
            Toggle::AutoPause => "auto_pause",
            Toggle::PauseOnDisconnect => "pause_on_disconnect",
            Toggle::ConnectVolume => "set_volume",
            Toggle::CaseCard => "case_card",
            Toggle::LowBattery => "low_battery",
            Toggle::Hotkey => "hotkey",
        }
    }
}

/// The local options, saved to disk.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Options {
    on: [bool; 7],
    /// 0-100.
    pub connect_volume: u8,
}

impl Default for Options {
    fn default() -> Options {
        let on = Toggle::ALL.map(|t| matches!(t, Toggle::CaseCard | Toggle::LowBattery));
        Options { on, connect_volume: 50 }
    }
}

impl Options {
    pub fn is(&self, t: Toggle) -> bool {
        self.on[t as usize]
    }

    pub fn with(mut self, t: Toggle, on: bool) -> Options {
        self.on[t as usize] = on;
        self
    }
}

/// Why the control channel is not there; the UI shows one line for each (`channel.<key>`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    /// The bridge's pipe does not exist.
    NoBridge,
    /// Another app holds the channel.
    Busy,
    NotConnected,
    /// Any other error code of the bridge, or a broken pipe (0).
    Failed(u32),
}

impl Reason {
    pub fn key(self) -> &'static str {
        match self {
            Reason::NoBridge => "no_bridge",
            Reason::Busy => "busy",
            Reason::NotConnected => "not_connected",
            Reason::Failed(_) => "failed",
        }
    }

    /// From the bridge's open reply; `None` = it opened.
    pub fn from_bridge(code: u32) -> Option<Reason> {
        match code {
            BRIDGE_OPEN => None,
            BRIDGE_BUSY => Some(Reason::Busy),
            BRIDGE_NOT_CONNECTED => Some(Reason::NotConnected),
            other => Some(Reason::Failed(other)),
        }
    }
}

/// The control channel (AAP), the only way to read and change [`Control`]s.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Channel {
    /// Not tried (earbuds not connected to this PC).
    #[default]
    Idle,
    Connecting,
    Open,
    Unavailable(Reason),
}

/// Everything the UI draws from. `link` owns the one true copy and sends it whole on any change.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct DeviceState {
    /// Paired with this PC; `None` = the "searching" screen.
    pub address: Option<u64>,
    /// Paired name without [`NAME_SUFFIX`], then the name the earbuds report.
    pub name: String,
    /// Connected to this PC (Bluetooth classic).
    pub connected: bool,
    pub battery: Option<Battery>,
    /// The battery came from the control channel (1% steps), not from the broadcast (10%).
    pub battery_exact: bool,
    pub in_ear: Option<[bool; 2]>,
    pub channel: Channel,
    /// Last value read of each control; empty unless the channel is open.
    pub controls: BTreeMap<Control, u8>,
    pub info: Option<Info>,
    pub options: Options,
    /// Local: Windows' call mode (Hands-Free) is enabled for the earbuds. Off = stereo sound is
    /// kept in calls but their microphone does not work on this PC. `None` = unknown (switch disabled).
    pub call_mode: Option<bool>,
    /// The case only reports with an earbud inside or its lid open: its last known level (kept
    /// between runs).
    pub last_case: Option<Cell>,
    /// Local: background sounds. Work without the earbuds too.
    pub background: Background,
}

impl DeviceState {
    pub fn get(&self, c: Control) -> Option<u8> {
        self.controls.get(&c).copied()
    }

    pub fn is_on(&self, c: Control) -> Option<bool> {
        self.get(c).map(|v| v == ON)
    }

    pub fn mode(&self) -> Option<NoiseMode> {
        self.get(Control::Mode).and_then(NoiseMode::from_value)
    }

    fn remember_case(&mut self) {
        if let Some(c) = self.battery.and_then(|b| b.case) {
            self.last_case = Some(Cell { charging: false, ..c });
        }
    }

    /// What to show for the case: its level now, or the last known one.
    pub fn case(&self) -> Option<Cell> {
        self.battery.and_then(|b| b.case).or(self.last_case)
    }

    /// Whether the controls can be changed (else they are drawn disabled).
    pub fn controllable(&self) -> bool {
        self.connected && self.channel == Channel::Open
    }

    /// Folds one event in; `true` when something the UI shows changed.
    pub fn apply(&mut self, ev: Event) -> bool {
        let before = self.clone();
        match ev {
            Event::Paired(None) => self.forget(),
            Event::Paired(Some(p)) => {
                if self.address != Some(p.address) {
                    self.forget();
                }
                self.address = Some(p.address);
                if self.info.is_none() {
                    self.name = p.name;
                }
            }
            Event::Connected(on) => {
                self.connected = on;
                if !on {
                    self.close_channel(Channel::Idle);
                    self.info = None;
                }
            }
            Event::Broadcast(b) => {
                if self.channel != Channel::Open {
                    self.in_ear = b.map(|b| b.in_ear);
                }
                if !self.battery_exact {
                    self.battery = b.map(|b| b.battery).filter(|b| !b.is_empty());
                    self.remember_case();
                }
            }
            Event::Channel(Channel::Open) => self.channel = Channel::Open,
            Event::Channel(c) => self.close_channel(c),
            Event::Aap(AapEvent::Battery(b)) => {
                // the earbuds may report only some of the parts
                let mut all = if self.battery_exact { self.battery.unwrap_or_default() } else { Battery::default() };
                all.left = b.left.or(all.left);
                all.right = b.right.or(all.right);
                all.case = b.case.or(all.case);
                self.battery = Some(all);
                self.battery_exact = true;
                self.remember_case();
            }
            Event::Aap(AapEvent::InEar(e)) => self.in_ear = Some(e),
            Event::Aap(AapEvent::Control(c, v)) => {
                self.controls.insert(c, v);
            }
            Event::Aap(AapEvent::Info(i)) => {
                if !i.name.is_empty() {
                    self.name = i.name.clone();
                }
                self.info = Some(i);
            }
            Event::Options(o) => self.options = o,
            Event::CallMode(on) => self.call_mode = on,
            Event::Background(b) => self.background = b,
        }
        *self != before
    }

    /// Keeps only what is not about the earbuds.
    fn forget(&mut self) {
        *self = DeviceState { options: self.options, background: self.background, ..DeviceState::default() };
    }

    fn close_channel(&mut self, c: Channel) {
        self.channel = c;
        self.controls.clear();
        // the broadcast takes over again
        if self.battery_exact {
            self.battery_exact = false;
            self.battery = None;
        }
    }
}

/// The paired earbuds, from the registry.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Paired {
    pub address: u64,
    /// Without [`NAME_SUFFIX`].
    pub name: String,
}

/// What a decoded control-channel packet says.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AapEvent {
    /// Only the parts in the packet are `Some`.
    Battery(Battery),
    InEar([bool; 2]),
    Control(Control, u8),
    Info(Info),
}

/// Everything that changes a [`DeviceState`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Event {
    /// `system::paired`: found in the registry, or gone from it.
    Paired(Option<Paired>),
    /// `system::paired`: connection to this PC.
    Connected(bool),
    /// `system::ble`: the latest broadcast; `None` after [`BLE_FORGET_SECS`] of silence.
    Broadcast(Option<Broadcast>),
    /// `aap::session`.
    Channel(Channel),
    Aap(AapEvent),
    /// `link`: the local options, as loaded or just changed.
    Options(Options),
    /// `link`: call mode as read from Windows (at pairing and after every change, also a failed
    /// or declined one, so the switch goes back).
    CallMode(Option<bool>),
    /// `link`: as loaded or just changed.
    Background(Background),
}

/// What `link` tells the app.
#[derive(Clone, PartialEq, Debug)]
pub enum News {
    /// The whole state, at start and on every change.
    State(DeviceState),
    /// The case was just opened.
    CaseOpened,
    /// Only the earbuds that just got low are `Some`.
    LowBattery(Battery),
}

/// What the UI asks of `link`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    /// Connect / disconnect the audio of the earbuds to this PC.
    Connect,
    Disconnect,
    /// Write one control (ignored unless the channel is open). The UI also sets it in its own
    /// copy of the state right away; the earbuds' echo confirms it.
    Set(Control, u8),
    /// All the local options (saved to disk).
    Options(Options),
    /// Enable or disable Windows' call mode for the earbuds. Only ever sent on the user's click;
    /// may raise a UAC prompt for that one change.
    CallMode(bool),
    /// The whole background sound setting.
    Background(Background),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(level: u8) -> Option<Cell> {
        Some(Cell { level, charging: false })
    }

    #[test]
    fn ids_and_addresses_round_trip() {
        for c in Control::ALL {
            assert_eq!(Control::from_id(c.id()), Some(c));
        }
        for m in NoiseMode::ALL {
            assert_eq!(NoiseMode::from_value(m.value()), Some(m));
        }
        assert_eq!(NoiseMode::Adaptive.cycle_bit(), 8);
        assert_eq!(parse_address(&address_hex(0x0011_2233_4455)), Some(0x0011_2233_4455));
        assert_eq!(parse_address("xyz"), None);
        assert_eq!(Reason::from_bridge(170), Some(Reason::Busy));
        assert_eq!(Reason::from_bridge(0), None);
    }

    #[test]
    fn channel_battery_wins_and_goes_away_with_the_channel() {
        let mut s = DeviceState::default();
        assert!(s.apply(Event::Paired(Some(Paired { address: 1, name: "Buds".into() }))));
        assert!(s.apply(Event::Connected(true)));
        let coarse = Broadcast { battery: Battery { left: cell(90), right: cell(90), case: None }, in_ear: [true, true], in_case: 0, lid_open: None };
        assert!(s.apply(Event::Broadcast(Some(coarse))));
        assert!(!s.apply(Event::Broadcast(Some(coarse))));
        assert!(s.apply(Event::Channel(Channel::Open)));
        assert!(s.apply(Event::Aap(AapEvent::Battery(Battery { left: cell(93), right: None, case: None }))));
        assert!(s.apply(Event::Aap(AapEvent::Battery(Battery { left: None, right: cell(94), case: None }))));
        assert_eq!(s.battery, Some(Battery { left: cell(93), right: cell(94), case: None }));
        assert!(!s.apply(Event::Broadcast(Some(coarse))));
        s.apply(Event::Aap(AapEvent::Control(Control::Mode, 4)));
        assert_eq!(s.mode(), Some(NoiseMode::Adaptive));
        assert!(s.controllable());
        s.apply(Event::Channel(Channel::Unavailable(Reason::Busy)));
        assert!(s.controls.is_empty() && s.battery.is_none() && !s.controllable());
        s.apply(Event::Broadcast(Some(coarse)));
        assert_eq!(s.battery, Some(coarse.battery));
        assert_eq!(s.case(), None);
        let in_case = Battery { case: Some(Cell { level: 40, charging: true }), ..coarse.battery };
        s.apply(Event::Broadcast(Some(Broadcast { battery: in_case, ..coarse })));
        assert_eq!(s.case(), in_case.case);
        s.apply(Event::Broadcast(Some(coarse)));
        s.apply(Event::Broadcast(None));
        assert_eq!(s.case(), cell(40));
        let options = Options::default().with(Toggle::AutoPause, true);
        s.apply(Event::Options(options));
        s.apply(Event::Paired(None));
        assert_eq!(s, DeviceState { options, ..DeviceState::default() });
    }

    #[test]
    fn options_start_as_promised() {
        let on: Vec<_> = Toggle::ALL.into_iter().filter(|t| Options::default().is(*t)).collect();
        assert_eq!(on, [Toggle::CaseCard, Toggle::LowBattery]);
        for t in Toggle::ALL {
            assert!(Options::default().with(t, true).is(t) && !Options::default().with(t, false).is(t));
        }
    }
}
