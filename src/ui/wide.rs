//! The normal window: a menu at the left, the earbuds in a card at the top with their batteries and
//! the connection, and the open page scrolling under it.

use tiny_skia::Shader;

use super::page::TABS;
use super::widgets::battery_level;
use super::{Action, SIDE, Ui, WINDOW};
use crate::device::{APP_NAME, DEFAULT_NAME};
use crate::i18n::t;
use crate::render::painter::Painter;
use crate::render::{color, icons, shapes, theme};

/// Where the page starts.
const TOP: f32 = 146.0;

impl Ui {
    pub(super) fn draw_window(&mut self, p: &mut Painter) {
        let state = self.state.clone();
        self.w = WINDOW.0 - SIDE;
        let (x, h) = (p.dx, WINDOW.1);

        // the page first, then the header over what scrolled
        p.dx = x + SIDE;
        self.clip_top = TOP - 8.0;
        let start = TOP - self.scroll;
        let end = self.content(p, start, &state);
        self.scroll_max = (end - start + TOP - h).max(0.0);
        self.scroll = self.scroll.min(self.scroll_max);
        self.clip_top = 0.0;
        if self.scroll > 0.5 {
            let panel = theme().panel;
            p.fill(&shapes::rounded_rect(0.0, -40.0, self.w, TOP + 32.0, 0.0), Shader::SolidColor(color(panel, 1.0)));
            let fade = [(0.0, color(panel, 1.0)), (1.0, color(panel, 0.0))];
            p.fill(&shapes::rounded_rect(0.0, TOP - 8.0, self.w, 12.0, 0.0), shapes::linear(0.0, TOP - 8.0, 0.0, TOP + 4.0, &fade));
        }
        if self.scroll_max > 0.0 {
            let room = h - TOP - 12.0;
            let len = room * room / (room + self.scroll_max);
            let y = TOP + (room - len) * self.scroll / self.scroll_max;
            p.fill(&shapes::rounded_rect(self.w - 8.0, y, 4.0, len, 2.0), Shader::SolidColor(color(theme().text2, 0.45)));
        }
        self.device_card(p);
        self.window_button(p, self.w - 64.0, Action::Minimize, icons::MINIMIZE);
        self.window_button(p, self.w - 26.0, Action::Close, icons::CLOSE);
        p.dx = x;
        self.menu(p);
    }

    fn menu(&mut self, p: &mut Painter) {
        p.text(22.0, 30.0, APP_NAME, 12.0, true, color(theme().text, 1.0), 0.0);
        let mut y = 56.0;
        for (tab, key, icon) in TABS {
            self.menu_item(p, y, Action::Tab(tab), self.tab == tab, icon, &t(key));
            y += 44.0;
        }
        self.menu_item(p, WINDOW.1 - 52.0, Action::Quit, false, icons::OFF, &t("app.quit"));
    }

    fn menu_item(&mut self, p: &mut Painter, y: f32, a: Action, on: bool, icon: &str, label: &str) {
        let (x, w, h) = (10.0, SIDE - 20.0, 38.0);
        self.target(p, x, y, w, h, a);
        let hover = self.glass(a).hover;
        let on = self.active(a, on);
        let (fill, alpha) = theme().fill;
        p.fill(&shapes::rounded_rect(x, y, w, h, 8.0), Shader::SolidColor(color(fill, alpha * on.max(0.5 * hover))));
        if on > 0.01 {
            // the mark of the open page grows from its middle
            p.fill(&shapes::rounded_rect(x, y + h / 2.0 - 9.0 * on, 3.0, 18.0 * on, 1.5), Shader::SolidColor(color(theme().blue, on)));
        }
        p.icon(icon, x + 24.0, y + h / 2.0, 18.0, color(theme().blue, 1.0), 1.7);
        p.text_fit(x + 44.0, y + h / 2.0 + 5.0, label, 12.0, w - 52.0, false, color(theme().text, 1.0), 0.0);
    }

    fn device_card(&mut self, p: &mut Painter) {
        let state = self.state.clone();
        let (y, h, th) = (46.0, 84.0, theme());
        p.fill(&shapes::rounded_rect(16.0, y, self.w - 32.0, h, 14.0), Shader::SolidColor(color(th.card, 1.0)));
        p.pair(64.0, y + h / 2.0, 0.95);
        if state.address.is_none() {
            p.text(118.0, y + 37.0, &t("searching.title"), 14.0, true, color(th.text, 1.0), 0.0);
            p.text_fit(118.0, y + 59.0, &t("searching.hint"), 10.5, self.w - 150.0, false, color(th.text2, 1.0), 0.0);
            return;
        }
        let name = if state.name.is_empty() { DEFAULT_NAME } else { &state.name };
        p.text_fit(118.0, y + 36.0, name, 14.0, self.w - 330.0, true, color(th.text, 1.0), 0.0);
        let b = state.battery.unwrap_or_default();
        let mut x = 118.0;
        for (label, cell) in [("battery.left", b.left), ("battery.right", b.right), ("battery.case", state.case())] {
            let label = t(label);
            p.text(x, y + 61.0, &label, 10.5, false, color(th.text2, 1.0), 0.0);
            x += p.measure(&label, 10.5, false) + 7.0;
            x += battery_level(p, x, y + 56.5, cell, state.battery_exact) + 18.0;
        }

        let a = Action::Connection;
        let (bw, bh) = (164.0, 36.0);
        let (bx, by) = (self.w - 32.0 - bw, y + (h - bh) / 2.0);
        self.target(p, bx, by, bw, bh, a);
        let mut g = self.glass(a);
        g.on = self.active(a, !state.connected);
        p.glass(bx, by, bw, bh, 9.0, g);
        let c = if state.connected { th.blue } else { 0xFFFFFF };
        p.text_fit(bx + bw / 2.0, by + 22.5, &t(self.connection_key()), 11.5, bw - 16.0, true, color(c, 1.0), 0.5);
    }

    pub(super) fn window_button(&mut self, p: &mut Painter, cx: f32, a: Action, icon: &str) {
        let cy = 22.0;
        self.target(p, cx - 19.0, cy - 16.0, 38.0, 32.0, a);
        let g = self.glass(a);
        if g.hover > 0.01 {
            let (c, alpha) = if a == Action::Close { (theme().red, 1.0) } else { theme().fill };
            p.fill(&shapes::rounded_rect(cx - 17.0, cy - 14.0, 34.0, 28.0, 6.0), Shader::SolidColor(color(c, alpha * g.hover)));
        }
        p.icon(icon, cx, cy, 15.0, color(theme().text, 0.85), 1.4);
    }
}
