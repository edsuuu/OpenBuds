//! CPU drawing on top of tiny-skia: shapes, text (ab_glyph), glass buttons, icons and the genie
//! effect. Sizes are logical px; `Painter` applies the monitor scale and the page offset.

pub mod buds;
pub mod fonts;
pub mod genie;
pub mod icons;
pub mod painter;
pub mod shapes;

use std::sync::atomic::{AtomicBool, Ordering};

use tiny_skia::Color;

pub fn color(hex: u32, a: f32) -> Color {
    let c = |s: u32| ((hex >> s) & 0xFF) as f32 / 255.0;
    Color::from_rgba(c(16), c(8), c(0), a.clamp(0.0, 1.0)).unwrap()
}

/// The panel's colors, light or dark like the system. The `f32` beside a color is its opacity.
pub struct Theme {
    pub panel: u32,
    pub card: u32,
    pub text: u32,
    pub text2: u32,
    pub text3: u32,
    /// Tracks, idle buttons.
    pub fill: (u32, f32),
    pub separator: (u32, f32),
    /// The selected segment.
    pub thumb: u32,
    pub blue: u32,
    pub green: u32,
    pub orange: u32,
    pub red: u32,
}

const DARK: Theme = Theme {
    panel: 0x1C1C1E,
    card: 0x2C2C2E,
    text: 0xFFFFFF,
    text2: 0xA1A1A8,
    text3: 0x7C7C82,
    fill: (0x787880, 0.32),
    separator: (0x545458, 0.6),
    thumb: 0x636366,
    blue: 0x0A84FF,
    green: 0x30D158,
    orange: 0xFF9F0A,
    red: 0xFF453A,
};

const LIGHT: Theme = Theme {
    panel: 0xF2F2F7,
    card: 0xFFFFFF,
    text: 0x000000,
    text2: 0x6C6C70,
    text3: 0x8A8A8E,
    fill: (0x787880, 0.16),
    separator: (0x3C3C43, 0.18),
    thumb: 0xFFFFFF,
    blue: 0x007AFF,
    green: 0x34C759,
    orange: 0xF08A00,
    red: 0xFF3B30,
};

static IS_LIGHT: AtomicBool = AtomicBool::new(false);

pub fn set_light(on: bool) {
    IS_LIGHT.store(on, Ordering::Relaxed);
}

pub fn theme() -> &'static Theme {
    if IS_LIGHT.load(Ordering::Relaxed) { &LIGHT } else { &DARK }
}
