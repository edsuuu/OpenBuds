//! The picture of the earbuds: a white pair over their case, drawn from paths (no product photo).

use tiny_skia::{Shader, Transform};

use super::painter::Painter;
use super::shapes::{circle, linear, rounded_rect, svg_path};
use super::color;

/// The right earbud in a 48×62 box: the tip to the right, the stem down.
const TIP: &str = "M31 12 C38 9 46 13 46.5 21 C47 29 40 34 33 32 Z";
const HEAD: &str = "M4 17 C4 7 12 1 22 1 C32 1 39 8 39 18 C39 28 32 34.5 23 35 C20 35.2 17.5 36 17 39 L17 54 C17 58 14.5 60.5 10.7 60.5 C6.8 60.5 4.3 58 4.3 54 Z";

impl Painter<'_> {
    /// Pair and case together, in a `size`×`size` box centered at (cx, cy).
    pub fn buds(&mut self, cx: f32, cy: f32, size: f32) {
        let k = size / 100.0;
        self.pair(cx, cy - 17.0 * k, k);
        self.case(cx, cy + 27.0 * k, k);
    }

    /// The closed case, 46×30 times `k`: body, the line of the lid, the light.
    pub fn case(&mut self, cx: f32, cy: f32, k: f32) {
        let solid = |c: u32, a: f32| Shader::SolidColor(color(c, a));
        let page = Transform::from_row(k, 0.0, 0.0, k, cx - 50.0 * k, cy - 77.0 * k);
        let body = rounded_rect(27.0, 62.0, 46.0, 30.0, 11.0);
        self.fill_with(&body, linear(0.0, 62.0, 0.0, 92.0, &[(0.0, color(0xFFFFFF, 1.0)), (1.0, color(0xD3D6DE, 1.0))]), page);
        self.stroke_with(&body, solid(0, 0.10), 0.6, page);
        self.stroke_with(&svg_path("M27.5 72 H72.5"), solid(0x9A9FAC, 0.8), 0.7, page);
        self.fill_with(&circle(50.0, 78.0, 1.1), solid(0x30D158, 1.0), page);
    }

    /// The earbuds, about 80×52 times `k`: the same one twice, mirrored for the left.
    pub fn pair(&mut self, cx: f32, cy: f32, k: f32) {
        let solid = |c: u32, a: f32| Shader::SolidColor(color(c, a));
        let page = Transform::from_row(k, 0.0, 0.0, k, cx - 50.0 * k, cy - 33.0 * k);
        for side in [1.0, -1.0f32] {
            let bud = page.pre_concat(Transform::from_row(side * 0.84, 0.0, 0.0, 0.84, 50.0, 7.0));
            self.fill_with(&svg_path(TIP), linear(31.0, 0.0, 47.0, 0.0, &[(0.0, color(0x8E94A2, 1.0)), (1.0, color(0xD9DCE3, 1.0))]), bud);
            self.fill_with(&svg_path(HEAD), linear(6.0, 0.0, 34.0, 44.0, &[(0.0, color(0xFFFFFF, 1.0)), (1.0, color(0xD3D6DE, 1.0))]), bud);
            self.stroke_with(&svg_path(HEAD), solid(0, 0.10), 0.6, bud);
            // the dark vent, and the end of the stem
            let vent = bud.pre_concat(Transform::from_row(0.82, -0.57, 0.57, 0.82, 20.0, 12.0));
            self.fill_with(&rounded_rect(-7.5, -2.6, 15.0, 5.2, 2.6), solid(0x2A2C34, 1.0), vent);
            self.stroke_with(&svg_path("M8 58 H13.4"), solid(0x9A9FAC, 1.0), 1.4, bud);
        }
    }
}
