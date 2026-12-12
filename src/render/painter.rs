//! `Painter`: draws in logical px with the monitor scale and the page offset applied.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, Pixmap, Shader, Stroke, Transform,
};

use super::fonts::Fonts;
use super::shapes::{rounded_rect, svg_path};
use super::{color, theme};

/// Sizes are like CSS px, a bit enlarged: `PxScale` is the line height, about 1.33× the font size in Segoe UI.
const TEXT_SCALE: f32 = 1.5;

/// Animation state of a glass button.
#[derive(Clone, Copy, Default)]
pub struct Glass {
    pub hover: f32,
    pub press: f32,
    pub on: f32,
}

pub struct Painter<'a> {
    pub pm: &'a mut Pixmap,
    pub scale: f32,
    pub dx: f32,
    pub dy: f32,
    /// Opacity of everything drawn (disabled groups).
    pub alpha: f32,
    pub fonts: &'a Fonts,
}

impl Painter<'_> {
    pub fn transform(&self) -> Transform {
        Transform::from_row(self.scale, 0.0, 0.0, self.scale, self.dx * self.scale, self.dy * self.scale)
    }

    fn paint(&self, mut shader: Shader<'static>) -> Paint<'static> {
        shader.apply_opacity(self.alpha);
        Paint { shader, anti_alias: true, ..Default::default() }
    }

    pub fn fill(&mut self, path: &Path, shader: Shader<'static>) {
        self.fill_with(path, shader, Transform::identity());
    }

    pub fn fill_with(&mut self, path: &Path, shader: Shader<'static>, local: Transform) {
        let (paint, t) = (self.paint(shader), self.transform().pre_concat(local));
        self.pm.fill_path(path, &paint, FillRule::Winding, t, None);
    }

    pub fn stroke(&mut self, path: &Path, shader: Shader<'static>, width: f32) {
        self.stroke_with(path, shader, width, Transform::identity());
    }

    pub fn stroke_with(&mut self, path: &Path, shader: Shader<'static>, width: f32, local: Transform) {
        let st = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        let (paint, t) = (self.paint(shader), self.transform().pre_concat(local));
        self.pm.stroke_path(path, &paint, &st, t, None);
    }

    fn font(&self, bold: bool) -> &FontVec {
        if bold { &self.fonts.bold } else { &self.fonts.regular }
    }

    pub fn measure(&self, txt: &str, size: f32, bold: bool) -> f32 {
        let f = self.font(bold).as_scaled(PxScale::from(size * TEXT_SCALE));
        let mut w = 0.0;
        let mut prev = None;
        for ch in txt.chars() {
            let g = f.glyph_id(ch);
            if let Some(a) = prev {
                w += f.kern(a, g);
            }
            w += f.h_advance(g);
            prev = Some(g);
        }
        w
    }

    /// Writes with the baseline at `y`; `anchor` 0 = left, 0.5 = center, 1 = right.
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, x: f32, y: f32, txt: &str, size: f32, bold: bool, c: Color, anchor: f32) {
        let x = x - self.measure(txt, size, bold) * anchor;
        let s = self.scale;
        let fonts = self.fonts; // out of `self`, so the pixmap can be written
        let f = if bold { &fonts.bold } else { &fonts.regular }.as_scaled(PxScale::from(size * TEXT_SCALE * s));
        let (pw, ph) = (self.pm.width() as i32, self.pm.height() as i32);
        let a = c.alpha() * self.alpha;
        let (r, g, b) = (c.red() * a, c.green() * a, c.blue() * a);
        // on whole pixels: without hinting, a baseline in the middle of a pixel blurs everything
        let mut caret = ((x + self.dx) * s).round();
        let base = ((y + self.dy) * s).round();
        let mut prev = None;
        let mut glyphs = vec![];
        for ch in txt.chars() {
            let id = f.glyph_id(ch);
            if let Some(p) = prev {
                caret += f.kern(p, id);
            }
            glyphs.push(id.with_scale_and_position(f.scale(), point(caret, base)));
            caret += f.h_advance(id);
            prev = Some(id);
        }
        // blending happens in sRGB: light text on dark comes out thin and faded unless the coverage is corrected
        let gamma = if c.red() + c.green() + c.blue() > 1.2 { 0.7 } else { 0.9 };
        let data = self.pm.data_mut();
        for gl in glyphs {
            let Some(o) = f.outline_glyph(gl) else { continue };
            let bb = o.px_bounds();
            o.draw(|gx, gy, cover| {
                let (px, py) = (bb.min.x as i32 + gx as i32, bb.min.y as i32 + gy as i32);
                if px < 0 || py < 0 || px >= pw || py >= ph {
                    return;
                }
                let i = (py * pw + px) as usize * 4;
                let k = cover.min(1.0).powf(gamma);
                let src = [r * k, g * k, b * k, a * k];
                for (j, s) in src.iter().enumerate() {
                    let d = data[i + j] as f32 / 255.0;
                    data[i + j] = ((s + d * (1.0 - src[3])) * 255.0 + 0.5).min(255.0) as u8;
                }
            });
        }
    }

    /// `text`, shrunk to fit in `max_w` when it is wider.
    #[allow(clippy::too_many_arguments)]
    pub fn text_fit(&mut self, x: f32, y: f32, txt: &str, size: f32, max_w: f32, bold: bool, c: Color, anchor: f32) {
        let w = self.measure(txt, size, bold);
        let size = if w > max_w && max_w > 0.0 { size * max_w / w } else { size };
        self.text(x, y, txt, size, bold, c, anchor);
    }

    /// `txt` broken into lines at most `max_w` wide.
    pub fn wrap(&self, txt: &str, size: f32, max_w: f32) -> Vec<String> {
        let mut lines = vec![String::new()];
        for word in txt.split(' ') {
            let last = lines.last_mut().unwrap();
            let longer = if last.is_empty() { word.to_string() } else { format!("{last} {word}") };
            if last.is_empty() || self.measure(&longer, size, false) <= max_w {
                *last = longer;
            } else {
                lines.push(word.to_string());
            }
        }
        lines
    }

    /// A button: gray, blue when on; it dims a little when pressed, like on iOS.
    pub fn glass(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, g: Glass) {
        let shape = rounded_rect(x, y, w, h, r);
        let (fill, a) = theme().fill;
        self.fill(&shape, Shader::SolidColor(color(fill, a * (1.0 + 0.35 * g.hover + 0.5 * g.press))));
        if g.on > 0.0 {
            self.fill(&shape, Shader::SolidColor(color(theme().blue, g.on)));
            self.fill(&shape, Shader::SolidColor(color(0, g.on * (0.06 * g.hover + 0.14 * g.press))));
        }
    }

    /// 24×24 stroke icon centered at (cx, cy), `size` px.
    pub fn icon(&mut self, d: &str, cx: f32, cy: f32, size: f32, c: Color, width: f32) {
        let k = size / 24.0;
        let local = Transform::from_row(k, 0.0, 0.0, k, cx - 12.0 * k, cy - 12.0 * k);
        self.stroke_with(&svg_path(d), Shader::SolidColor(c), width / k, local);
    }
}
