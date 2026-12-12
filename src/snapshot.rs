//! `--snapshot <dir>`: renders every screen with made-up states to PNGs, no window and no Bluetooth
//! (to check the look). The language is the one of `--lang`.

use tiny_skia::{IntSize, Pixmap};

use crate::device::{Background, Battery, Cell, Channel, Control, DeviceState, Info, NoiseMode, OFF, ON, Options, Reason, Sound, Toggle};
use crate::i18n::t;
use crate::render::fonts::Fonts;
use crate::render::set_light;
use crate::render::genie::genie;
use crate::render::painter::Painter;
use crate::render::shapes::{accent, rounded_rect};
use crate::ui::{self, AppView, Tab, Ui};
use crate::update::Status;

fn cell(level: u8, charging: bool) -> Option<Cell> {
    Some(Cell { level, charging })
}

/// Connected, with the control channel open and every control known.
fn open_state() -> DeviceState {
    DeviceState {
        address: Some(1),
        name: "AirPods Pro".into(),
        connected: true,
        battery: Some(Battery { left: cell(96, false), right: cell(100, false), case: cell(40, true) }),
        battery_exact: true,
        in_ear: Some([true, true]),
        channel: Channel::Open,
        controls: [
            (Control::Mic, 0),
            (Control::Mode, NoiseMode::Anc.value()),
            (Control::PressSpeed, 0),
            (Control::HoldDuration, 1),
            (Control::StemCycle, NoiseMode::Anc.cycle_bit() | NoiseMode::Transparency.cycle_bit()),
            (Control::OneBudAnc, ON),
            (Control::ToneVolume, 80),
            (Control::PersonalizedVolume, OFF),
            (Control::ConversationAwareness, ON),
            (Control::AdaptiveStrength, 50),
            (Control::AllowOff, OFF),
            (Control::VolumeSwipe, ON),
            (Control::VolumeSwipeInterval, 0),
            (Control::CaseSounds, ON),
            (Control::SleepPause, OFF),
            (Control::AutoConnect, ON),
        ]
        .into(),
        // stand-ins, not a real pair's
        info: Some(Info {
            name: "AirPods Pro".into(),
            model: "A0000".into(),
            maker: String::new(),
            serial: "SN0000DEMO".into(),
            firmware: "8A000".into(),
        }),
        options: Options::default().with(Toggle::AutoPause, true),
        call_mode: Some(true),
        last_case: None,
        background: Background::default(),
    }
}

pub fn run(dir: &str, s: f32) {
    let fonts = Fonts::load();
    let (w, h) = ((ui::WIDTH * s).round() as u32, ((ui::HEIGHT + ui::GAP) * s).round() as u32);
    let mut panel = Pixmap::new(w, h).unwrap();
    let save = |pm: &Pixmap, name: &str| {
        pm.save_png(format!("{dir}/{name}.png")).unwrap_or_else(|e| panic!("{}: {e}", t("error.snapshot")));
    };
    let _ = std::fs::create_dir_all(dir);

    let open = open_state();
    let no_channel = DeviceState {
        channel: Channel::Unavailable(Reason::NoBridge),
        controls: Default::default(),
        info: None,
        battery: Some(Battery { left: cell(100, false), right: cell(90, false), case: None }),
        battery_exact: false,
        ..open.clone()
    };
    let disconnected = DeviceState { connected: false, channel: Channel::Idle, ..no_channel.clone() };
    let in_case = Battery { left: cell(90, true), right: cell(20, false), case: cell(60, false) };
    let opened = DeviceState { battery: Some(in_case), ..disconnected.clone() };
    let searching = DeviceState::default();
    let mut adaptive = open.clone();
    adaptive.controls.insert(Control::Mode, NoiseMode::Adaptive.value());
    adaptive.background = Background { on: true, sound: Sound::Ocean, volume: 65 };
    let background = DeviceState { background: adaptive.background, ..no_channel.clone() };
    let installed = AppView { installed: true, autostart: true, auto_update: true, can_update: true, ..Default::default() };
    let new_version = AppView { update: Status::Available("0.2.0".into()), ..installed.clone() };
    let portable = AppView::default();

    // (name, state, app, tab, scrolled by)
    const END: f32 = 10_000.0;
    let screens = [
        ("searching", &searching, &portable, Tab::Sound, 0.0),
        ("searching_end", &searching, &portable, Tab::Sound, END),
        ("disconnected", &disconnected, &installed, Tab::Sound, 0.0),
        ("sound", &open, &installed, Tab::Sound, 0.0),
        ("window", &open, &installed, Tab::Sound, 0.0),
        ("window_background", &background, &installed, Tab::Sound, END),
        ("window_controls", &open, &installed, Tab::Controls, 0.0),
        ("window_settings", &no_channel, &installed, Tab::Settings, 0.0),
        ("window_no_channel", &no_channel, &installed, Tab::Sound, 0.0),
        ("window_searching", &searching, &installed, Tab::Sound, 0.0),
        ("sound_adaptive", &adaptive, &installed, Tab::Sound, 0.0),
        ("sound_background", &adaptive, &installed, Tab::Sound, END),
        ("sound_no_channel", &no_channel, &installed, Tab::Sound, 0.0),
        ("sound_no_channel_end", &background, &installed, Tab::Sound, END),
        ("controls", &open, &installed, Tab::Controls, 0.0),
        ("controls_end", &open, &installed, Tab::Controls, END),
        ("controls_no_channel", &no_channel, &installed, Tab::Controls, 0.0),
        ("settings", &open, &installed, Tab::Settings, 0.0),
        ("settings_mid", &open, &installed, Tab::Settings, 400.0),
        ("settings_mid_2", &open, &installed, Tab::Settings, 800.0),
        ("popup", &opened, &installed, Tab::Sound, 0.0),
        ("popup_connected", &no_channel, &installed, Tab::Sound, 0.0),
        ("settings_end", &open, &new_version, Tab::Settings, END),
        ("settings_no_channel", &no_channel, &portable, Tab::Settings, 0.0),
        ("settings_not_installed", &no_channel, &portable, Tab::Settings, END),
    ];
    for (light, (name, state, app, tab, scroll)) in [false, true].into_iter().flat_map(|l| screens.iter().map(move |s| (l, *s))) {
        set_light(light);
        let mut u = Ui::new();
        u.update(state.clone());
        u.app = app.clone();
        u.preview(tab);
        u.windowed = name.starts_with("window");
        u.popup = name.starts_with("popup");
        let (w, h) = u.size();
        let mut pm = Pixmap::new((w * s).round() as u32, (h * s).round() as u32).unwrap();
        // the controls learn their new "on" state while drawing
        for _ in 0..60 {
            u.draw(&mut pm, s, &fonts);
            u.step(1.0 / 60.0);
        }
        u.wheel(scroll);
        u.draw(&mut pm, s, &fonts);
        save(&pm, &format!("{name}{}", if light { "_light" } else { "" }));
    }

    let mut u = Ui::new();
    u.update(open.clone());
    u.draw(&mut panel, s, &fonts);
    let mut out = vec![0u8; (w * h * 4) as usize];
    genie(panel.data(), &mut out, w as usize, h as usize, 0.4, 290.0 * s, 26.0 * s, false);
    save(&Pixmap::from_vec(out, IntSize::from_wh(w, h).unwrap()).unwrap(), "genie");

    // assets/icon.ico is made of these
    for size in [16u32, 32, 48, 256] {
        let mut pm = Pixmap::new(size, size).unwrap();
        let n = size as f32;
        let mut p = Painter { pm: &mut pm, scale: 1.0, dx: 0.0, dy: 0.0, alpha: 1.0, fonts: &fonts };
        p.fill(&rounded_rect(0.0, 0.0, n, n, n * 0.23), accent(0.0, n, 1.0));
        p.buds(n / 2.0, n / 2.0, n * 0.9);
        save(&pm, &format!("icon_{size}"));
    }
}
