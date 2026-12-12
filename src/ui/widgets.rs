//! Small pieces the pages share: section titles, the on/off switch, the battery bar, the
//! segmented control and the grouped card.

use tiny_skia::{Color, Shader, Transform};

use super::{Action, Ui};
use crate::device::{Battery, Cell, NoiseMode, Sound};
use crate::i18n::t;
use crate::render::painter::Painter;
use crate::render::{color, icons, shapes, theme};

/// Title over a group: `y` is the baseline.
pub(super) fn section_title(p: &mut Painter, x: f32, y: f32, txt: &str) {
    p.text(x + 10.0, y, txt, 10.5, true, color(theme().text2, 1.0), 0.0);
}

pub(super) fn mode_icon(m: NoiseMode) -> &'static str {
    match m {
        NoiseMode::Off => icons::OFF,
        NoiseMode::Transparency => icons::AMBIENT,
        NoiseMode::Adaptive => icons::ADAPTIVE,
        NoiseMode::Anc => icons::ANC,
    }
}

pub(super) fn sound_icon(s: Sound) -> &'static str {
    match s {
        Sound::Rain => icons::RAIN,
        Sound::Ocean => icons::OCEAN,
        Sound::Stream => icons::STREAM,
        Sound::BalancedNoise => icons::NOISE_EVEN,
        Sound::BrightNoise => icons::NOISE_HIGH,
        Sound::DarkNoise => icons::NOISE_LOW,
    }
}

/// The little battery and its level, from `x`, centered on `y`; returns its width.
pub(super) fn battery_level(p: &mut Painter, x: f32, y: f32, cell: Option<Cell>, exact: bool) -> f32 {
    let th = theme();
    let text = level_text(cell, exact);
    p.stroke(&shapes::rounded_rect(x + 0.5, y - 5.5, 19.0, 11.0, 3.5), Shader::SolidColor(color(th.text2, 0.7)), 1.0);
    p.fill(&shapes::rounded_rect(x + 20.6, y - 2.0, 1.6, 4.0, 0.8), Shader::SolidColor(color(th.text2, 0.7)));
    if let Some(c) = cell {
        let full = if c.level <= 20 && !c.charging { th.red } else { th.green };
        let w = (16.0 * c.level.min(100) as f32 / 100.0).max(2.0);
        p.fill(&shapes::rounded_rect(x + 2.0, y - 4.0, w, 8.0, 2.0f32.min(w / 2.0)), Shader::SolidColor(color(full, 1.0)));
        if c.charging {
            p.fill_with(&shapes::svg_path(icons::BOLT), Shader::SolidColor(color(th.text, 1.0)), Transform::from_row(0.5, 0.0, 0.0, 0.5, x + 4.0, y - 6.0));
        }
    }
    p.text(x + 25.0, y + 4.6, &text, 11.0, true, color(th.text, 1.0), 0.0);
    25.0 + p.measure(&text, 11.0, true)
}

/// The broadcast only says it in steps of 10%: "~".
fn level_text(cell: Option<Cell>, exact: bool) -> String {
    cell.map_or("—".to_string(), |c| format!("{}{}%", if exact { "" } else { "~" }, c.level))
}

/// The parts that are known, in words: "Left ~90% · Right ~80%".
pub fn battery_text(b: &Battery, exact: bool) -> String {
    let parts = [("battery.left", b.left), ("battery.right", b.right), ("battery.case", b.case)];
    let parts: Vec<_> = parts.into_iter().filter(|(_, c)| c.is_some()).map(|(key, c)| format!("{} {}", t(key), level_text(c, exact))).collect();
    parts.join(" · ")
}

/// `battery_level` centered at `cx`, the label under it.
pub(super) fn battery(p: &mut Painter, cx: f32, y: f32, label: &str, cell: Option<Cell>, exact: bool) {
    let w = 25.0 + p.measure(&level_text(cell, exact), 11.0, true);
    battery_level(p, cx - w / 2.0, y, cell, exact);
    p.text(cx, y + 20.5, label, 9.5, false, color(theme().text2, 1.0), 0.5);
}

/// `a` → `b` by `t`.
fn mix(a: u32, b: u32, t: f32) -> Color {
    let (a, b) = (color(a, 1.0), color(b, 1.0));
    let l = |x: f32, y: f32| x + (y - x) * t.clamp(0.0, 1.0);
    Color::from_rgba(l(a.red(), b.red()), l(a.green(), b.green()), l(a.blue(), b.blue()), 1.0).unwrap()
}

impl Ui {
    /// On/off switch; (`x`, `y`) is the top-left of its 54×36 click area.
    pub(super) fn switch(&mut self, p: &mut Painter, x: f32, y: f32, on: bool, enabled: bool, action: Action) {
        if enabled {
            self.target(p, x - 4.0, y - 4.0, 54.0, 36.0, action);
        }
        let mut g = self.glass(action);
        g.on = self.active(action, on);
        // 40×24, against the right edge and centered on the click area's row
        let (x, y) = (x + 6.0, y + 2.0);
        let track = shapes::rounded_rect(x, y, 40.0, 24.0, 12.0);
        let (fill, a) = theme().fill;
        p.fill(&track, Shader::SolidColor(color(fill, a)));
        if g.on > 0.0 {
            p.fill(&track, Shader::SolidColor(color(theme().green, g.on)));
        }
        // the knob stretches while pressed
        let w = 20.0 + 4.0 * g.press;
        let kx = x + 2.0 + g.on * (36.0 - w);
        p.fill(&shapes::rounded_rect(kx, y + 2.8, w, 20.0, 10.0), Shader::SolidColor(color(0, 0.18)));
        p.fill(&shapes::rounded_rect(kx, y + 2.0, w, 20.0, 10.0), Shader::SolidColor(color(0xFFFFFF, 1.0)));
    }

    /// Segmented control: a gray track and one pill that slides to the selected segment (it sits
    /// where the segments' animated "on" values put it). `draw(p, k, cx, cy, color)` fills segment k.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn segmented(
        &mut self,
        p: &mut Painter,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        items: &[(Action, bool)],
        live: bool,
        mut draw: impl FnMut(&mut Painter, usize, f32, f32, Color),
    ) {
        let th = theme();
        p.fill(&shapes::rounded_rect(x, y, w, h, 9.0), Shader::SolidColor(color(th.fill.0, th.fill.1)));
        let sw = (w - 4.0) / items.len() as f32;
        let seg = |k: f32, dy: f32| shapes::rounded_rect(x + 2.0 + k * sw, y + 2.0 + dy, sw, h - 4.0, 7.0);
        let mut ons = vec![];
        for (k, &(a, selected)) in items.iter().enumerate() {
            if live {
                self.target(p, x + 2.0 + k as f32 * sw, y, sw, h, a);
            }
            let hover = self.glass(a).hover;
            if hover > 0.01 {
                p.fill(&seg(k as f32, 0.0), Shader::SolidColor(color(th.fill.0, 0.5 * th.fill.1 * hover)));
            }
            ons.push(self.active(a, selected));
        }
        let total: f32 = ons.iter().sum();
        if total > 0.01 {
            let k = ons.iter().enumerate().map(|(k, on)| k as f32 * on).sum::<f32>() / total;
            let a = total.min(1.0);
            p.fill(&seg(k, 0.8), Shader::SolidColor(color(0, 0.14 * a)));
            p.fill(&seg(k, 0.0), Shader::SolidColor(color(th.thumb, a)));
        }
        for (k, on) in ons.into_iter().enumerate() {
            draw(p, k, x + 2.0 + (k as f32 + 0.5) * sw, y + h / 2.0, mix(th.text2, th.text, on));
        }
    }

    /// Card holding rows (a grouped list): the background, hairlines between the rows and, for rows
    /// that are a button, the click area and a hover pill. `rows` = (height, action).
    pub(super) fn group(&mut self, p: &mut Painter, y: f32, rows: &[(f32, Option<Action>)]) {
        let h: f32 = rows.iter().map(|r| r.0).sum();
        let th = theme();
        p.fill(&shapes::rounded_rect(16.0, y, self.w - 32.0, h, 14.0), Shader::SolidColor(color(th.card, 1.0)));
        let mut ry = y;
        for (k, &(rh, a)) in rows.iter().enumerate() {
            if let Some(a) = a {
                self.target(p, 16.0, ry, self.w - 32.0, rh, a);
                let hover = self.glass(a).hover;
                if hover > 0.01 {
                    p.fill(&shapes::rounded_rect(19.0, ry + 3.0, self.w - 38.0, rh - 6.0, 11.0), Shader::SolidColor(color(th.fill.0, 0.5 * th.fill.1 * hover)));
                }
            }
            if k > 0 {
                p.fill(&shapes::rounded_rect(30.0, ry - 0.5, self.w - 46.0, 0.8, 0.0), Shader::SolidColor(color(th.separator.0, th.separator.1)));
            }
            ry += rh;
        }
    }
}
