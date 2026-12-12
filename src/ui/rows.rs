//! A card and its rows: switch, choice, slider, the stem's modes, the background sounds, info and
//! button. A disabled row is dimmed and takes no clicks.

use tiny_skia::Shader;

use super::widgets::{mode_icon, section_title, sound_icon};
use super::{Action, Level, TRACK, Ui, WIDTH};
use crate::device::{Control, DeviceState, NoiseMode, Sound};
use crate::i18n::{maybe, t};
use crate::render::painter::Painter;
use crate::render::{color, shapes, theme};

/// Labels are `setting.<key>`, with an optional `setting.<key>_hint` under them.
pub(super) enum Row<'a> {
    Switch { action: Action, key: &'a str, on: bool, live: bool },
    /// `options` = (value, `option.<key>`).
    Choice { control: Control, key: &'a str, options: &'a [(u8, &'a str)], value: Option<u8>, live: bool },
    /// `text` in place of the percentage.
    Slider { level: Level, key: &'a str, value: Option<u8>, text: Option<String>, live: bool },
    Cycle,
    Sounds(Sound),
    /// `key` is the whole label key.
    Info { key: &'a str, value: &'a str },
    Button { text: String, color: u32, action: Option<Action> },
}

/// Room for a row's text: the whole row, or what the switch leaves.
const FULL: f32 = WIDTH - 60.0;
const BESIDE_SWITCH: f32 = WIDTH - 60.0 - 50.0;
/// The cells of `Cycle` and `Sounds`.
const CELL: f32 = 60.0;
const CELL_GAP: f32 = 7.0;

impl<'a> Row<'a> {
    /// An on/off control of the earbuds: live when they can be reached and told its value.
    pub(super) fn toggle(state: &DeviceState, c: Control, key: &'a str) -> Row<'a> {
        let on = state.is_on(c);
        Row::Switch { action: Action::Toggle(c), key, on: on == Some(true), live: state.controllable() && on.is_some() }
    }

    pub(super) fn choice(state: &DeviceState, control: Control, key: &'a str, options: &'a [(u8, &'a str)]) -> Row<'a> {
        let value = state.get(control);
        Row::Choice { control, key, options, value, live: state.controllable() && value.is_some() }
    }

    fn height(&self, p: &Painter) -> f32 {
        match self {
            Row::Switch { key, .. } => title_height(p, key, BESIDE_SWITCH),
            Row::Choice { key, .. } => title_height(p, key, FULL) + 38.0,
            Row::Slider { .. } => 66.0,
            Row::Cycle => title_height(p, "stem_cycle", FULL) + CELL + 14.0,
            Row::Sounds(_) => 2.0 * CELL + CELL_GAP + 24.0,
            Row::Info { .. } => 48.0,
            Row::Button { .. } => 50.0,
        }
    }
}

fn hint_lines(p: &Painter, key: &str, room: f32) -> Vec<String> {
    maybe(&format!("setting.{key}_hint")).map_or(vec![], |h| p.wrap(&h, 10.0, room))
}

fn title_height(p: &Painter, key: &str, room: f32) -> f32 {
    match hint_lines(p, key, room).len() {
        0 => 50.0,
        n => 41.0 + 16.0 * n as f32,
    }
}

/// Label, and its hint under it.
fn title(p: &mut Painter, key: &str, y: f32, room: f32) {
    let lines = hint_lines(p, key, room);
    let top = if lines.is_empty() { 30.0 } else { 24.0 };
    p.text_fit(30.0, y + top, &t(&format!("setting.{key}")), 12.0, room, false, color(theme().text, 1.0), 0.0);
    for (k, line) in lines.iter().enumerate() {
        p.text(30.0, y + 41.5 + 16.0 * k as f32, line, 10.0, false, color(theme().text2, 1.0), 0.0);
    }
}

impl Ui {
    /// A card from `y`, under its title; returns where the next one starts.
    pub(super) fn card(&mut self, p: &mut Painter, mut y: f32, section: Option<&str>, rows: &[Row]) -> f32 {
        if let Some(key) = section {
            section_title(p, 20.0, y + 8.0, &t(key));
            y += 18.0;
        }
        let heights: Vec<_> =
            rows.iter().map(|r| (r.height(p), if let Row::Button { action, .. } = r { *action } else { None })).collect();
        self.group(p, y, &heights);
        for (row, (h, _)) in rows.iter().zip(heights) {
            self.row(p, row, y, h);
            p.alpha = 1.0;
            y += h;
        }
        y + 16.0
    }

    fn row(&mut self, p: &mut Painter, row: &Row, y: f32, h: f32) {
        let dim = |live: bool| if live { 1.0 } else { 0.4 };
        match row {
            Row::Switch { action, key, on, live } => {
                p.alpha = dim(*live);
                title(p, key, y, BESIDE_SWITCH);
                self.switch(p, WIDTH - 76.0, y + h / 2.0 - 14.0, *on, *live, *action);
            }
            Row::Choice { control, key, options, value, live } => {
                p.alpha = dim(*live);
                title(p, key, y, FULL);
                let items: Vec<_> = options.iter().map(|(v, _)| (Action::Choose(*control, *v), *value == Some(*v))).collect();
                let room = (FULL - 6.0) / items.len() as f32 - 10.0;
                self.segmented(p, 30.0, y + h - 44.0, FULL, 30.0, &items, *live, |p, k, cx, cy, c| {
                    p.text_fit(cx, cy + 4.0, &t(&format!("option.{}", options[k].1)), 11.0, room, false, c, 0.5)
                });
            }
            Row::Slider { level, key, value, text, live } => {
                p.alpha = dim(*live);
                let text = text.clone().unwrap_or_else(|| value.map_or("—".to_string(), |n| format!("{n}%")));
                let w = p.measure(&text, 11.0, false);
                p.text_fit(30.0, y + 24.0, &t(&format!("setting.{key}")), 12.0, FULL - w - 10.0, false, color(theme().text, 1.0), 0.0);
                p.text(WIDTH - 30.0, y + 24.0, &text, 11.0, false, color(theme().text2, 1.0), 1.0);
                self.slider(p, *level, value.unwrap_or_default(), y + 46.0, *live);
            }
            Row::Cycle => {
                let live = self.state.controllable() && self.state.get(Control::StemCycle).is_some();
                p.alpha = dim(live);
                title(p, "stem_cycle", y, FULL);
                let cycle = self.cycle();
                let w = (FULL - 3.0 * CELL_GAP) / 4.0;
                for (k, m) in NoiseMode::ALL.into_iter().enumerate() {
                    let live = live && self.cycle_allows(m);
                    p.alpha = dim(live);
                    let at = (30.0 + k as f32 * (w + CELL_GAP), y + h - CELL - 14.0, w);
                    self.cell(p, at, live, cycle.contains(&m), Action::Cycle(m), mode_icon(m), &t(&format!("noise.{}", m.key())));
                }
            }
            Row::Sounds(selected) => {
                let w = (FULL - 2.0 * CELL_GAP) / 3.0;
                for (k, s) in Sound::ALL.into_iter().enumerate() {
                    let at = (30.0 + (k % 3) as f32 * (w + CELL_GAP), y + 12.0 + (k / 3) as f32 * (CELL + CELL_GAP), w);
                    self.cell(p, at, true, s == *selected, Action::Sound(s), sound_icon(s), &t(&format!("background.{}", s.key())));
                }
            }
            Row::Info { key, value } => {
                let label = t(key);
                p.text(30.0, y + 29.0, &label, 12.0, false, color(theme().text2, 1.0), 0.0);
                let room = FULL - p.measure(&label, 12.0, false) - 12.0;
                p.text_fit(WIDTH - 30.0, y + 29.0, value, 12.0, room, true, color(theme().text, 1.0), 1.0);
            }
            Row::Button { text, color: c, action } => {
                p.text_fit(WIDTH / 2.0, y + 30.0, text, 12.0, FULL, action.is_some(), color(*c, 1.0), 0.5);
            }
        }
    }

    /// A button with an icon over its label; `at` = (x, y, width).
    #[allow(clippy::too_many_arguments)]
    fn cell(&mut self, p: &mut Painter, at: (f32, f32, f32), live: bool, on: bool, a: Action, icon: &str, label: &str) {
        let (x, y, w) = at;
        if live {
            self.target(p, x, y, w, CELL, a);
        }
        let mut g = self.glass(a);
        g.on = self.active(a, on);
        p.glass(x, y, w, CELL, 12.0, g);
        let c = color(if on { 0xFFFFFF } else { theme().text2 }, 1.0);
        p.icon(icon, x + w / 2.0, y + 20.0, 18.0, c, 1.7);
        p.text_fit(x + w / 2.0, y + 47.0, label, 9.5, w - 6.0, false, c, 0.5);
    }

    /// 0–100 along the row, its track centered at `y`.
    fn slider(&mut self, p: &mut Painter, level: Level, value: u8, y: f32, live: bool) {
        let (x0, x1) = TRACK;
        let a = Action::Slider(level);
        if live {
            self.target(p, x0 - 14.0, y - 16.0, x1 - x0 + 28.0, 32.0, a);
        }
        let kx = x0 + value.min(100) as f32 / 100.0 * (x1 - x0);
        p.fill(&shapes::rounded_rect(x0, y - 2.0, x1 - x0, 4.0, 2.0), Shader::SolidColor(color(theme().fill.0, theme().fill.1)));
        if kx > x0 {
            p.fill(&shapes::rounded_rect(x0, y - 2.0, kx - x0, 4.0, 2.0), Shader::SolidColor(color(theme().blue, 1.0)));
        }
        let r = 10.0 + self.glass(a).hover;
        p.fill(&shapes::circle(kx, y + 0.4, r + 0.6), Shader::SolidColor(color(0, 0.10)));
        p.fill(&shapes::circle(kx, y + 1.2, r), Shader::SolidColor(color(0, 0.16)));
        p.fill(&shapes::circle(kx, y, r), Shader::SolidColor(color(0xFFFFFF, 1.0)));
    }
}
