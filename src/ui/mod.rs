//! The panel: the earbuds' page (sound, controls, settings), or the searching screen until a pair
//! is found. Immediate mode: every frame draws everything and records where each clickable thing
//! is. Coordinates are logical px of the panel.

mod card;
mod page;
mod wide;
mod rows;
mod widgets;

pub use widgets::battery_text;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tiny_skia::{Color, FillRule, Mask, Pixmap, Shader};

use crate::device::{Background, Command, Control, DeviceState, NoiseMode, OFF, ON, Options, Sound, Toggle};
use crate::render::fonts::Fonts;
use crate::render::painter::{Glass, Painter};
use crate::render::{color, shapes, theme};
use crate::update;

/// Panel size (logical px) and the room between it and the taskbar.
pub const WIDTH: f32 = 384.0;
pub const HEIGHT: f32 = 700.0;
pub const GAP: f32 = 12.0;
/// Everything on screen this much bigger than the layout: the main text comes out at 16 px.
pub const ZOOM: f32 = 1.18;
/// The window is dragged by anything above this.
const TITLE_BAR: f32 = 128.0;
const RADIUS: f32 = 22.0;
/// The normal window: the menu on its left side, and all of it.
const SIDE: f32 = 208.0;
const WINDOW: (f32, f32) = (940.0, 640.0);
/// The card shown when the case opens.
const CARD: (f32, f32) = (320.0, 236.0);
/// "Connecting…" gives up after this long without an answer.
const PENDING: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tab {
    Sound,
    Controls,
    Settings,
}

/// What a slider sets (0–100).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Level {
    Control(Control),
    Background,
    Connect,
}

/// What a click does; also the key of the control's hover/press animation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Action {
    /// Connects to or disconnects from this PC.
    Connection,
    Tab(Tab),
    Mode(NoiseMode),
    /// This mode in or out of the stem's press-and-hold cycle.
    Cycle(NoiseMode),
    /// An on/off control.
    Toggle(Control),
    Choose(Control, u8),
    Slider(Level),
    Option(Toggle),
    CallMode,
    Background,
    Sound(Sound),
    Install,
    Autostart,
    AutoUpdate,
    CheckUpdate,
    InstallUpdate,
    Minimize,
    Close,
    Quit,
}

/// What the app itself (not the earbuds) is asked to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AppRequest {
    /// The window's own buttons.
    Minimize,
    Close,
    Quit,
    Install,
    Autostart(bool),
    AutoUpdate(bool),
    Check,
    InstallUpdate,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Install {
    #[default]
    Idle,
    Running,
    Failed,
}

/// The app's own state, as the settings show it; `app` keeps it current.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct AppView {
    pub installed: bool,
    pub install: Install,
    pub autostart: bool,
    pub auto_update: bool,
    /// This copy may replace itself.
    pub can_update: bool,
    pub update: update::Status,
    /// Another program already uses the shortcut.
    pub hotkey_taken: bool,
}

struct Target {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    action: Action,
}

impl Target {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// [hover, press, on, on target] of a control.
type Anim = [f32; 4];

pub struct Ui {
    state: DeviceState,
    pub app: AppView,
    pub app_request: Option<AppRequest>,
    /// The bar is on top (GNOME): the panel hangs from the top of the frame.
    pub tip_on_top: bool,
    /// Shown as a normal window, with its buttons, instead of coming out of the tray.
    pub windowed: bool,
    /// Only the card shown when the case opens.
    pub popup: bool,
    tab: Tab,
    /// Asked to connect (`true`) or disconnect, and when: shown until it happens.
    pending: Option<(bool, Instant)>,
    pointer: Option<(f32, f32)>,
    pressed: Option<Action>,
    targets: Vec<Target>,
    anim: HashMap<Action, Anim>,
    /// How far the content scrolled, and how far it can.
    scroll: f32,
    scroll_max: f32,
    /// The slider being dragged and its value under the pointer.
    slider: Option<(Level, u8)>,
    /// Where that slider's track starts and how long it is.
    track: (f32, f32),
    /// Width of the page the rows are in: the panel, or the window beside its menu.
    w: f32,
    /// Clicks on the content only count below this y (what scrolled under the header is hidden).
    clip_top: f32,
    started: Instant,
}

fn approach(v: &mut f32, target: f32, dt: f32, speed: f32) -> bool {
    *v += (target - *v) * (1.0 - (-dt * speed).exp());
    if (target - *v).abs() < 0.003 {
        *v = target;
        return false;
    }
    true
}

impl Ui {
    pub fn new() -> Ui {
        Ui {
            state: DeviceState::default(),
            app: AppView::default(),
            app_request: None,
            tip_on_top: false,
            windowed: false,
            popup: false,
            tab: Tab::Sound,
            pending: None,
            pointer: None,
            pressed: None,
            targets: vec![],
            anim: HashMap::new(),
            scroll: 0.0,
            scroll_max: 0.0,
            slider: None,
            track: (0.0, 1.0),
            w: WIDTH,
            clip_top: 0.0,
            started: Instant::now(),
        }
    }

    /// What `draw` needs, in logical px.
    pub fn size(&self) -> (f32, f32) {
        if self.popup {
            CARD
        } else if self.windowed {
            WINDOW
        } else {
            (WIDTH, HEIGHT + GAP)
        }
    }

    pub fn update(&mut self, state: DeviceState) {
        if self.state.address != state.address {
            self.scroll = 0.0;
        }
        self.state = state;
        if self.pending.is_some_and(|(on, _)| on == self.state.connected) {
            self.pending = None;
        }
        // news during a drag must not pull the knob away from the pointer
        if let Some((level, value)) = self.slider {
            self.set_level(level, value);
        }
    }

    pub fn state(&self) -> &DeviceState {
        &self.state
    }

    /// Asked to connect (`true`) or disconnect, here or elsewhere: shown until it happens.
    pub fn asked(&mut self, connect: bool) {
        self.pending = Some((connect, Instant::now()));
    }

    /// The tray's menu.
    pub fn choose_mode(&mut self, m: NoiseMode) -> Option<Command> {
        if self.state.controllable() { self.act(Action::Mode(m)) } else { None }
    }

    /// When the panel opens: back at the top.
    pub fn settle(&mut self) {
        self.scroll = 0.0;
    }

    /// For `--snapshot`: shows a tab from its top.
    pub fn preview(&mut self, tab: Tab) {
        (self.tab, self.scroll) = (tab, 0.0);
    }

    /// Moves the animations forward; tells whether anything is still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        if self.pending.is_some_and(|(_, at)| at.elapsed() > PENDING) {
            self.pending = None;
            return true; // once more, to show it
        }
        let mut moving = false;
        let (hover, pressed) = (self.hovered(), self.pressed);
        if let Some(h) = hover {
            self.anim.entry(h).or_default();
        }
        for (a, v) in self.anim.iter_mut() {
            let h = (hover == Some(*a)) as u8 as f32;
            let p = (pressed == Some(*a) && hover == Some(*a)) as u8 as f32;
            moving |= approach(&mut v[0], h, dt, 16.0);
            moving |= approach(&mut v[1], p, dt, 28.0);
            let on = v[3];
            moving |= approach(&mut v[2], on, dt, 14.0);
        }
        // the searching rings
        moving || self.state.address.is_none() || self.pending.is_some()
    }

    fn hovered(&self) -> Option<Action> {
        if let Some((level, _)) = self.slider {
            return Some(Action::Slider(level));
        }
        let (x, y) = self.pointer?;
        self.targets.iter().rev().find(|t| t.contains(x, y)).map(|t| t.action)
    }

    pub fn pointer_moved(&mut self, x: f32, y: f32) -> Vec<Command> {
        self.pointer = Some((x, y));
        self.drag_slider(x);
        vec![]
    }

    /// Mouse wheel / touchpad, in logical px (positive = content goes up).
    pub fn wheel(&mut self, dy: f32) {
        self.scroll = (self.scroll + dy).clamp(0.0, self.scroll_max);
    }

    pub fn pointer_left(&mut self) {
        self.pointer = None;
    }

    /// The pointer is on the header, off any button: there the window is dragged.
    pub fn on_title_bar(&self) -> bool {
        self.windowed && self.hovered().is_none() && self.pointer.is_some_and(|(_, y)| y < TITLE_BAR)
    }

    pub fn press(&mut self) -> Vec<Command> {
        self.pressed = self.hovered();
        if let (Some(Action::Slider(level)), Some((x, _))) = (self.pressed, self.pointer) {
            self.slider = Some((level, 0));
            self.drag_slider(x);
        }
        vec![]
    }

    pub fn release(&mut self) -> Vec<Command> {
        let pressed = self.pressed.take();
        // a slider sends once, here: every step of the drag would flood the link
        if let Some((level, value)) = self.slider.take() {
            return vec![match level {
                Level::Control(c) => Command::Set(c, value),
                Level::Background => Command::Background(self.state.background),
                Level::Connect => Command::Options(self.state.options),
            }];
        }
        match pressed {
            Some(a) if self.hovered() == Some(a) => self.act(a).into_iter().collect(),
            _ => vec![],
        }
    }

    fn drag_slider(&mut self, x: f32) {
        let Some((level, value)) = &mut self.slider else { return };
        *value = (((x - self.track.0) / self.track.1).clamp(0.0, 1.0) * 100.0).round() as u8;
        let (level, value) = (*level, *value);
        self.set_level(level, value);
    }

    fn set_level(&mut self, level: Level, value: u8) {
        match level {
            Level::Control(c) => {
                self.state.controls.insert(c, value);
            }
            Level::Background => self.state.background.volume = value,
            Level::Connect => self.state.options.connect_volume = value,
        }
    }

    /// The modes in the stem's cycle. Off only counts while it is among the modes.
    fn cycle(&self) -> Vec<NoiseMode> {
        let bits = self.state.get(Control::StemCycle).unwrap_or_default();
        NoiseMode::ALL.into_iter().filter(|m| bits & m.cycle_bit() != 0 && self.cycle_allows(*m)).collect()
    }

    fn cycle_allows(&self, m: NoiseMode) -> bool {
        m != NoiseMode::Off || self.state.is_on(Control::AllowOff) == Some(true)
    }

    /// Shows the change right away (the earbuds' echo confirms it) and asks for it.
    fn set(&mut self, c: Control, value: u8) -> Option<Command> {
        self.state.controls.insert(c, value);
        Some(Command::Set(c, value))
    }

    fn set_background(&mut self, b: Background) -> Option<Command> {
        self.state.background = b;
        Some(Command::Background(b))
    }

    fn act(&mut self, a: Action) -> Option<Command> {
        let background = self.state.background;
        match a {
            Action::Connection => {
                let on = !self.state.connected;
                self.asked(on);
                Some(if on { Command::Connect } else { Command::Disconnect })
            }
            Action::Tab(tab) => {
                (self.tab, self.scroll) = (tab, 0.0);
                None
            }
            Action::Mode(m) => {
                if m == NoiseMode::Off {
                    // `aap` allows it first
                    self.state.controls.insert(Control::AllowOff, ON);
                }
                self.set(Control::Mode, m.value())
            }
            Action::Cycle(m) => {
                let cycle = self.cycle();
                // at least two must stay
                if cycle.contains(&m) && cycle.len() <= 2 {
                    return None;
                }
                let bits = self.state.get(Control::StemCycle)?;
                self.set(Control::StemCycle, bits ^ m.cycle_bit())
            }
            Action::Toggle(c) => {
                let on = self.state.is_on(c)?;
                self.set(c, if on { OFF } else { ON })
            }
            Action::Choose(c, value) => self.set(c, value),
            Action::Slider(_) => None,
            Action::Option(t) => {
                let options: Options = self.state.options;
                self.state.options = options.with(t, !options.is(t));
                Some(Command::Options(self.state.options))
            }
            // the switch waits for Windows: a declined prompt changes nothing, so nothing would
            // come to put it back
            Action::CallMode => self.state.call_mode.map(|on| Command::CallMode(!on)),
            Action::Background => self.set_background(Background { on: !background.on, ..background }),
            Action::Sound(sound) => self.set_background(Background { sound, ..background }),
            Action::Install => self.ask(AppRequest::Install),
            Action::Autostart => self.ask(AppRequest::Autostart(!self.app.autostart)),
            Action::AutoUpdate => self.ask(AppRequest::AutoUpdate(!self.app.auto_update)),
            Action::CheckUpdate => self.ask(AppRequest::Check),
            Action::InstallUpdate => self.ask(AppRequest::InstallUpdate),
            Action::Minimize => self.ask(AppRequest::Minimize),
            Action::Close => self.ask(AppRequest::Close),
            Action::Quit => self.ask(AppRequest::Quit),
        }
    }

    fn ask(&mut self, r: AppRequest) -> Option<Command> {
        self.app_request = Some(r);
        None
    }

    // ---------- drawing ----------

    fn target(&mut self, p: &Painter, x: f32, y: f32, w: f32, h: f32, action: Action) {
        // the part above clip_top is under the header
        let top = y.max(self.clip_top);
        if top < y + h {
            self.targets.push(Target { x: x + p.dx, y: top + p.dy, w, h: y + h - top, action });
        }
    }

    fn glass(&self, a: Action) -> Glass {
        let v = self.anim.get(&a).copied().unwrap_or_default();
        Glass { hover: v[0], press: v[1], on: v[2] }
    }

    /// Animated "on" value of control `a` (the first time it starts in place).
    fn active(&mut self, a: Action, on: bool) -> f32 {
        let target = on as u8 as f32;
        let v = self.anim.entry(a).or_insert([0.0, 0.0, target, target]);
        v[3] = target;
        v[2]
    }

    pub fn draw(&mut self, pm: &mut Pixmap, scale: f32, fonts: &Fonts) {
        pm.fill(Color::TRANSPARENT);
        self.targets.clear();
        let (w, h, r) = match (self.popup, self.windowed) {
            (true, _) => (CARD.0, CARD.1, RADIUS),
            (_, true) => (WINDOW.0, WINDOW.1, 10.0),
            _ => (WIDTH, HEIGHT, RADIUS),
        };
        let outline = shapes::rounded_rect(0.0, 0.0, w, h, r);
        let dy = if self.tip_on_top { GAP } else { 0.0 };
        let mut p = Painter { pm, scale, dx: 0.0, dy, alpha: 1.0, fonts };
        p.fill(&outline, Shader::SolidColor(color(theme().panel, 1.0)));
        match (self.popup, self.windowed) {
            (true, _) => self.draw_card(&mut p),
            (_, true) => self.draw_window(&mut p),
            _ => self.draw_page(&mut p),
        }
        p.stroke(&shapes::rounded_rect(0.5, 0.5, w - 1.0, h - 1.0, r - 0.5), Shader::SolidColor(color(theme().separator.0, theme().separator.1)), 1.0);
        // clips the content at the rounded bottom
        if let Some(mut m) = Mask::new(p.pm.width(), p.pm.height()) {
            m.fill_path(&outline, FillRule::Winding, true, p.transform());
            p.pm.apply_mask(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{Channel, Reason};

    /// Clicks every target of every tab, scrolled through, always from the same state.
    fn click_everything(state: &DeviceState, windowed: bool) -> Vec<Command> {
        let (fonts, mut pm) = (Fonts::load(), Pixmap::new(WINDOW.0 as u32, (HEIGHT + GAP) as u32).unwrap());
        let mut sent = vec![];
        for tab in [Tab::Sound, Tab::Controls, Tab::Settings] {
            for screen in 0..6 {
                let mut spots = vec![(0.0, 0.0)];
                let mut k = 0;
                while k < spots.len() {
                    let mut u = Ui::new();
                    u.windowed = windowed;
                    u.update(state.clone());
                    u.preview(tab);
                    u.draw(&mut pm, 1.0, &fonts);
                    u.wheel(screen as f32 * 300.0);
                    u.draw(&mut pm, 1.0, &fonts);
                    if k == 0 {
                        spots.extend(u.targets.iter().map(|t| (t.x + t.w / 2.0, t.y + t.h / 2.0)));
                    }
                    u.pointer_moved(spots[k].0, spots[k].1);
                    assert!(u.press().is_empty());
                    sent.extend(u.release());
                    k += 1;
                }
            }
        }
        sent
    }

    #[test]
    fn without_the_channel_only_local_options_are_sent() {
        for windowed in [false, true] {
            let state = DeviceState {
                address: Some(1),
                connected: true,
                channel: Channel::Unavailable(Reason::NoBridge),
                call_mode: Some(true),
                ..Default::default()
            };
            let sent = click_everything(&state, windowed);
            assert!(!sent.iter().any(|c| matches!(c, Command::Set(..))), "{sent:?}");
            let options = Options::default();
            let mut expected = vec![Command::Disconnect];
            expected.extend(Toggle::ALL.map(|t| Command::Options(options.with(t, !options.is(t)))));
            if cfg!(windows) {
                expected.push(Command::CallMode(false));
            }
            expected.push(Command::Background(Background { on: true, ..Default::default() }));
            for c in expected {
                assert!(sent.contains(&c), "{c:?}");
            }
            // searching: only the background sounds
            let sent = click_everything(&DeviceState::default(), windowed);
            assert!(!sent.is_empty() && sent.iter().all(|c| matches!(c, Command::Background(_))), "{sent:?}");
        }
    }

    #[test]
    fn the_card_connects_disconnects_and_closes() {
        let (fonts, mut pm) = (Fonts::load(), Pixmap::new(CARD.0 as u32, CARD.1 as u32).unwrap());
        for (connected, command) in [(false, Command::Connect), (true, Command::Disconnect)] {
            let mut u = Ui::new();
            u.popup = true;
            u.update(DeviceState { address: Some(1), connected, ..Default::default() });
            u.draw(&mut pm, 1.0, &fonts);
            let mut click = |a: Action| {
                let t = u.targets.iter().find(|t| t.action == a).unwrap();
                u.pointer_moved(t.x + t.w / 2.0, t.y + t.h / 2.0);
                u.press();
                (u.release(), u.app_request.take())
            };
            assert_eq!(click(Action::Connection), (vec![command], None));
            assert_eq!(click(Action::Close), (vec![], Some(AppRequest::Close)));
            assert_eq!(u.targets.len(), 2);
        }
    }

    #[test]
    fn the_connection_volume_is_set_only_while_it_is_used() {
        let set = |on| {
            let options = Options::default().with(Toggle::ConnectVolume, on);
            let sent = click_everything(&DeviceState { address: Some(1), options, ..Default::default() }, false);
            sent.iter().any(|c| matches!(c, Command::Options(o) if o.connect_volume != options.connect_volume || *o == options))
        };
        assert!(set(true) && !set(false));
    }

    #[test]
    fn with_the_channel_every_control_can_be_set() {
        for windowed in [false, true] {
            let mut state = DeviceState { address: Some(1), connected: true, channel: Channel::Open, ..Default::default() };
            state.controls = Control::ALL.into_iter().map(|c| (c, ON)).collect();
            state.controls.insert(Control::Mode, NoiseMode::Adaptive.value());
            state.controls.insert(Control::StemCycle, 0b1110);
            let sent = click_everything(&state, windowed);
            for c in Control::ALL {
                assert!(sent.iter().any(|s| matches!(s, Command::Set(x, _) if *x == c)), "{c:?}");
            }
        }
    }

    #[test]
    fn the_stem_cycle_keeps_two_modes() {
        let mut u = Ui::new();
        u.state.controls.insert(Control::StemCycle, NoiseMode::Anc.cycle_bit() | NoiseMode::Transparency.cycle_bit());
        assert_eq!(u.act(Action::Cycle(NoiseMode::Anc)), None);
        assert_eq!(u.act(Action::Cycle(NoiseMode::Adaptive)), Some(Command::Set(Control::StemCycle, 0b1110)));
        assert_eq!(u.act(Action::Cycle(NoiseMode::Anc)), Some(Command::Set(Control::StemCycle, 0b1100)));
    }
}
