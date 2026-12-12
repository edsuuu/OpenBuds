//! The card shown for a moment when the case opens: the earbuds, their batteries and the connection.

use super::{Action, CARD, Ui};
use crate::render::icons;
use crate::render::painter::Painter;

impl Ui {
    pub(super) fn draw_card(&mut self, p: &mut Painter) {
        let state = self.state.clone();
        self.w = CARD.0;
        self.device(p, &state);
        self.window_button(p, CARD.0 - 26.0, Action::Close, icons::CLOSE);
    }
}
