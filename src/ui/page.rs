//! What is on the panel: the fixed header (earbuds, batteries, connection, tabs) and the open
//! tab's cards, which scroll under it. Without a paired pair, the searching screen.

use tiny_skia::Shader;

use super::rows::Row;
use super::widgets::{battery, mode_icon, section_title};
use super::{Action, HEIGHT, Install, Level, Tab, Ui, WIDTH};
use crate::device::{Channel, Control, DEFAULT_NAME, DeviceState, NoiseMode, Toggle};
use crate::i18n::{t, tf};
use crate::render::painter::Painter;
use crate::render::{color, icons, shapes, theme};
use crate::update::{self, Status};

/// Where the content starts under each header.
const CONTENT_Y: f32 = 280.0;
const SEARCHING_Y: f32 = 258.0;

pub(super) const TABS: [(Tab, &str, &str); 3] = [
    (Tab::Sound, "tab.sound", icons::SOUND),
    (Tab::Controls, "tab.controls", icons::TOUCH),
    (Tab::Settings, "tab.settings", icons::SLIDERS),
];

/// Why the earbuds' controls cannot be changed now.
fn reason(state: &DeviceState) -> Option<String> {
    let key = match state.channel {
        _ if !state.connected => "not_connected",
        Channel::Open => return None,
        Channel::Idle | Channel::Connecting => "connecting",
        Channel::Unavailable(r) => r.key(),
    };
    Some(t(&format!("channel.{key}")))
}

impl Ui {
    pub(super) fn draw_page(&mut self, p: &mut Painter) {
        self.w = WIDTH;
        let state = self.state.clone();
        let paired = state.address.is_some();
        let top = if paired { CONTENT_Y } else { SEARCHING_Y };

        // the content first, then the header over what scrolled (only when scrolled, or the cover
        // would cut the top of the first card)
        self.clip_top = top - 8.0;
        let start = top - self.scroll;
        let end = self.content(p, start, &state);
        // (the last card leaves 16 px under it)
        self.scroll_max = (end - start + top - HEIGHT).max(0.0);
        self.scroll = self.scroll.min(self.scroll_max);
        self.clip_top = 0.0;
        if self.scroll > 0.5 {
            let edge = top - 8.0;
            p.fill(&shapes::rounded_rect(0.0, -40.0, WIDTH, edge + 40.0, 0.0), Shader::SolidColor(color(theme().panel, 1.0)));
            let fade = [(0.0, color(theme().panel, 1.0)), (1.0, color(theme().panel, 0.0))];
            p.fill(&shapes::rounded_rect(0.0, edge, WIDTH, 12.0, 0.0), shapes::linear(0.0, edge, 0.0, edge + 12.0, &fade));
        }

        if paired { self.header(p, &state) } else { self.searching(p) }
    }

    /// The open tab; without a paired pair, what works without one. Returns where it ended.
    pub(super) fn content(&mut self, p: &mut Painter, y: f32, state: &DeviceState) -> f32 {
        match self.tab {
            _ if state.address.is_none() => {
                let y = self.background_card(p, y, state);
                self.app_card(p, y)
            }
            Tab::Sound => self.sound_tab(p, y, state),
            Tab::Controls => self.controls_tab(p, y, state),
            Tab::Settings => self.settings_tab(p, y, state),
        }
    }

    fn searching(&mut self, p: &mut Painter) {
        let (cx, cy) = (WIDTH / 2.0, 104.0);
        let time = self.started.elapsed().as_secs_f32();
        for k in 0..3 {
            let f = (time * 0.55 + k as f32 / 3.0).fract();
            p.stroke(&shapes::circle(cx, cy, 54.0 + f * 40.0), Shader::SolidColor(color(theme().blue, (1.0 - f) * 0.45)), 1.5);
        }
        p.buds(cx, cy, 92.0);
        p.text(cx, 216.0, &t("searching.title"), 14.0, true, color(theme().text, 1.0), 0.5);
        p.text_fit(cx, 235.0, &t("searching.hint"), 10.5, WIDTH - 32.0, false, color(theme().text2, 1.0), 0.5);
    }

    /// Name, earbuds, batteries and the connection button, in `self.w`.
    pub(super) fn device(&mut self, p: &mut Painter, state: &DeviceState) {
        let w = self.w;
        let name = if state.name.is_empty() { DEFAULT_NAME } else { &state.name };
        p.text_fit(w / 2.0, 30.0, name, 16.0, w - 96.0, true, color(theme().text, 1.0), 0.5);
        let status = t(if state.connected { "device.connected" } else { "device.disconnected" });
        p.text(w / 2.0, 48.0, &status, 10.5, false, color(theme().text2, 1.0), 0.5);

        // the earbuds and the case, each over its battery (known without a connection too, from the broadcast)
        let x = (w - WIDTH) / 2.0;
        p.pair(x + 130.0, 95.0, 1.4);
        p.case(x + 284.0, 104.0, 1.4);
        let b = state.battery.unwrap_or_default();
        for (cx, label, cell) in [(88.0, "battery.left", b.left), (172.0, "battery.right", b.right), (284.0, "battery.case", state.case())] {
            battery(p, x + cx, 147.0, &t(label), cell, state.battery_exact);
        }

        let (a, y) = (Action::Connection, 182.0);
        self.target(p, 16.0, y, w - 32.0, 36.0, a);
        let mut g = self.glass(a);
        g.on = self.active(a, !state.connected);
        p.glass(16.0, y, w - 32.0, 36.0, 12.0, g);
        let key = self.connection_key();
        let c = if state.connected { theme().blue } else { 0xFFFFFF };
        p.text(w / 2.0, y + 22.5, &t(key), 12.0, true, color(c, 1.0), 0.5);
    }

    fn header(&mut self, p: &mut Painter, state: &DeviceState) {
        self.device(p, state);
        let items = TABS.map(|(tab, ..)| (Action::Tab(tab), self.tab == tab));
        self.segmented(p, 16.0, 230.0, WIDTH - 32.0, 32.0, &items, true, |p, k, cx, cy, c| {
            let label = t(TABS[k].1);
            let x = cx - (19.0 + p.measure(&label, 11.0, false)) / 2.0;
            p.icon(TABS[k].2, x + 7.0, cy, 14.0, c, 1.7);
            p.text(x + 19.0, cy + 4.0, &label, 11.0, false, c, 0.0);
        });
    }

    /// What the connection button says.
    pub fn connection_key(&self) -> &'static str {
        match (self.pending, self.state.connected) {
            (Some((true, _)), _) => "device.connecting",
            (Some((false, _)), _) => "device.disconnecting",
            (None, true) => "device.disconnect",
            (None, false) => "device.connect",
        }
    }

    /// The line saying why the controls under it are disabled; nothing when they are not.
    fn notice(&mut self, p: &mut Painter, y: f32, state: &DeviceState) -> f32 {
        let Some(text) = reason(state) else { return y };
        let lines = p.wrap(&text, 10.5, self.w - 86.0);
        let h = 20.0 + 17.0 * lines.len() as f32;
        p.fill(&shapes::rounded_rect(16.0, y, self.w - 32.0, h, 12.0), Shader::SolidColor(color(theme().card, 1.0)));
        p.icon(icons::WARNING, 36.0, y + h / 2.0, 16.0, color(theme().orange, 1.0), 1.7);
        for (k, line) in lines.iter().enumerate() {
            p.text(54.0, y + 22.5 + 17.0 * k as f32, line, 10.5, false, color(theme().text, 0.9), 0.0);
        }
        y + h + 14.0
    }

    // ---------- the tabs: each draws from `y` and returns where it ended ----------

    fn sound_tab(&mut self, p: &mut Painter, y: f32, state: &DeviceState) -> f32 {
        let live = state.controllable();
        let mut y = self.notice(p, y, state);
        section_title(p, 20.0, y + 8.0, &t("section.noise"));
        p.alpha = if live { 1.0 } else { 0.4 };
        // round buttons, as in the Control Center; the selected one fills with blue
        p.fill(&shapes::rounded_rect(16.0, y + 18.0, self.w - 32.0, 88.0, 14.0), Shader::SolidColor(color(theme().card, 1.0)));
        let w = (self.w - 40.0) / 4.0;
        for (k, m) in NoiseMode::ALL.into_iter().enumerate() {
            let (x, a, on) = (20.0 + k as f32 * w, Action::Mode(m), state.mode() == Some(m));
            if live {
                self.target(p, x, y + 18.0, w, 88.0, a);
            }
            let mut g = self.glass(a);
            g.on = self.active(a, on);
            let (cx, cy, r) = (x + w / 2.0, y + 52.0, 23.0);
            p.glass(cx - r, cy - r, 2.0 * r, 2.0 * r, r, g);
            p.icon(mode_icon(m), cx, cy, 21.0, color(if on { 0xFFFFFF } else { theme().text }, 1.0), 1.7);
            let c = if on { theme().text } else { theme().text2 };
            p.text_fit(cx, y + 93.0, &t(&format!("noise.{}", m.key())), 9.5, w - 4.0, on, color(c, 1.0), 0.5);
        }
        p.alpha = 1.0;
        y += 118.0;
        let strength = state.get(Control::AdaptiveStrength);
        let adaptive = state.mode() == Some(NoiseMode::Adaptive);
        let rows = [
            Row::Slider {
                level: Level::Control(Control::AdaptiveStrength),
                key: "adaptive_strength",
                value: strength,
                text: (live && !adaptive).then(|| t("setting.only_adaptive")),
                live: live && adaptive && strength.is_some(),
            },
            Row::toggle(state, Control::ConversationAwareness, "conversation"),
            Row::toggle(state, Control::PersonalizedVolume, "personalized_volume"),
        ];
        y = self.card(p, y, None, &rows);
        self.background_card(p, y, state)
    }

    /// Made by this PC: always there, with or without the earbuds.
    fn background_card(&mut self, p: &mut Painter, y: f32, state: &DeviceState) -> f32 {
        let b = state.background;
        let rows = [
            Row::Switch { action: Action::Background, key: "background", on: b.on, live: true },
            Row::Sounds(b.sound),
            Row::Slider { level: Level::Background, key: "background_volume", value: Some(b.volume), text: None, live: true },
        ];
        self.card(p, y, Some("section.background"), &rows)
    }

    fn controls_tab(&mut self, p: &mut Painter, y: f32, state: &DeviceState) -> f32 {
        let y = self.notice(p, y, state);
        let stem = [
            Row::Cycle,
            Row::choice(state, Control::PressSpeed, "press_speed", &[(0, "default"), (1, "slower"), (2, "slowest")]),
            Row::choice(state, Control::HoldDuration, "hold_duration", &[(0, "default"), (1, "shorter"), (2, "shortest")]),
        ];
        let y = self.card(p, y, Some("section.stem"), &stem);
        let mut wait = Row::choice(state, Control::VolumeSwipeInterval, "swipe_interval", &[(0, "default"), (1, "longer"), (2, "longest")]);
        if let Row::Choice { live, .. } = &mut wait {
            *live &= state.is_on(Control::VolumeSwipe) == Some(true);
        }
        let y = self.card(p, y, Some("section.swipe"), &[Row::toggle(state, Control::VolumeSwipe, "volume_swipe"), wait]);
        self.card(p, y, Some("section.mic"), &[Row::choice(state, Control::Mic, "mic", &[(0, "auto"), (2, "left"), (1, "right")])])
    }

    fn settings_tab(&mut self, p: &mut Painter, y: f32, state: &DeviceState) -> f32 {
        let options = state.options;
        let option = |t: Toggle| Row::Switch { action: Action::Option(t), key: t.key(), on: options.is(t), live: true };
        let mut local = vec![
            option(Toggle::ConnectAlone),
            option(Toggle::AutoPause),
            option(Toggle::PauseOnDisconnect),
            option(Toggle::ConnectVolume),
            Row::Slider {
                level: Level::Connect,
                key: "connect_volume",
                value: Some(options.connect_volume),
                text: None,
                live: options.is(Toggle::ConnectVolume),
            },
        ];
        if cfg!(windows) {
            let on = state.call_mode;
            local.push(Row::Switch { action: Action::CallMode, key: "call_mode", on: on == Some(true), live: on.is_some() });
        }
        let y = self.card(p, y, Some("section.computer"), &local);
        let mut hotkey = option(Toggle::Hotkey);
        if let Row::Switch { key, .. } = &mut hotkey
            && self.app.hotkey_taken
        {
            *key = "hotkey_taken";
        }
        let y = self.card(p, y, Some("section.notices"), &[option(Toggle::CaseCard), option(Toggle::LowBattery), hotkey]);
        let y = self.notice(p, y, state);
        let volume = state.get(Control::ToneVolume);
        let buds = [
            Row::toggle(state, Control::OneBudAnc, "one_bud_anc"),
            Row::toggle(state, Control::AllowOff, "allow_off"),
            Row::toggle(state, Control::SleepPause, "sleep_pause"),
            Row::toggle(state, Control::AutoConnect, "auto_connect"),
            Row::toggle(state, Control::CaseSounds, "case_sounds"),
            Row::Slider {
                level: Level::Control(Control::ToneVolume),
                key: "tone_volume",
                value: volume,
                text: None,
                live: state.controllable() && volume.is_some(),
            },
        ];
        let mut y = self.card(p, y, Some("section.buds"), &buds);
        if let Some(i) = &state.info {
            let rows: Vec<_> = [("info.model", &i.model), ("info.serial", &i.serial), ("info.firmware", &i.firmware)]
                .into_iter()
                .filter(|(_, v)| !v.is_empty())
                .map(|(key, v)| Row::Info { key, value: v })
                .collect();
            if !rows.is_empty() {
                y = self.card(p, y, Some("section.about"), &rows);
            }
        }
        self.app_card(p, y)
    }

    /// The app itself: installing it, starting with the system, new versions.
    fn app_card(&mut self, p: &mut Painter, y: f32) -> f32 {
        let app = self.app.clone();
        let mut rows = vec![];
        if app.installed {
            rows.push(Row::Switch { action: Action::Autostart, key: "autostart", on: app.autostart, live: true });
            rows.push(Row::Switch { action: Action::AutoUpdate, key: "auto_update", on: app.auto_update, live: true });
            let (text, c, action) = match &app.update {
                Status::Idle => (t("app.check"), theme().blue, Some(Action::CheckUpdate)),
                Status::Checking => (t("app.checking"), theme().text2, None),
                Status::UpToDate => (t("app.up_to_date"), theme().text2, Some(Action::CheckUpdate)),
                Status::Available(v) if app.can_update => (tf("app.install_update", &[("version", v)]), theme().blue, Some(Action::InstallUpdate)),
                Status::Available(v) => (tf("app.available", &[("version", v)]), theme().text2, None),
                Status::Installing(v) => (tf("app.installing_update", &[("version", v)]), theme().text2, None),
                Status::Failed => (t("app.update_failed"), theme().orange, Some(Action::CheckUpdate)),
            };
            rows.push(Row::Button { text, color: c, action });
        } else {
            let (key, c, action) = match app.install {
                Install::Idle => ("app.install", theme().blue, Some(Action::Install)),
                Install::Running => ("app.installing", theme().text2, None),
                Install::Failed => ("app.install_failed", theme().orange, Some(Action::Install)),
            };
            rows.push(Row::Button { text: t(key), color: c, action });
        }
        rows.push(Row::Info { key: "app.version", value: update::current() });
        let y = self.card(p, y, Some("section.app"), &rows);
        p.text_fit(self.w / 2.0, y + 2.0, &t("app.disclaimer"), 9.5, self.w - 40.0, false, color(theme().text3, 1.0), 0.5);
        y + 16.0
    }
}
