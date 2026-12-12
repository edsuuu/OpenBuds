//! The window of the card shown when the case opens: in the corner over the taskbar, for a moment,
//! never taking the focus nor coming over a full screen.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId, WindowLevel};

use crate::device::{APP_NAME, Command, DeviceState};
use crate::platform::surface::Surface;
use crate::platform::{corner, full_screen, light_theme};
use crate::render;
use crate::render::fonts::Fonts;
use crate::ui::{AppRequest, Ui, ZOOM};

/// How long it stays, also after a click on it.
const STAY: Duration = Duration::from_secs(8);
const FADE: Duration = Duration::from_millis(180);
const FRAME: Duration = Duration::from_millis(16);
/// Between looks for a full screen while it is shown.
const LOOK: Duration = Duration::from_millis(500);

pub struct Popup {
    window: Arc<Window>,
    surface: Surface,
    ui: Ui,
    frame: Pixmap,
    scale: f32,
    pos: (i32, i32),
    /// Shown since and until.
    shown: Option<(Instant, Instant)>,
    dirty: bool,
    last_step: Instant,
}

impl Popup {
    pub fn new(el: &ActiveEventLoop) -> Option<Popup> {
        let attrs = Window::default_attributes()
            .with_title(APP_NAME)
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_active(false)
            .with_window_level(WindowLevel::AlwaysOnTop);
        #[cfg(windows)]
        let attrs = winit::platform::windows::WindowAttributesExtWindows::with_skip_taskbar(attrs, true);
        let window = Arc::new(el.create_window(attrs).ok()?);
        let mut ui = Ui::new();
        ui.popup = true;
        Some(Popup {
            surface: Surface::new(window.clone(), true),
            window,
            ui,
            frame: Pixmap::new(1, 1)?,
            scale: 1.0,
            pos: (0, 0),
            shown: None,
            dirty: false,
            last_step: Instant::now(),
        })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn update(&mut self, state: DeviceState) {
        self.ui.update(state);
        self.dirty = true;
    }

    pub fn asked(&mut self, connect: bool) {
        self.ui.asked(connect);
        self.dirty = true;
    }

    pub fn show(&mut self, el: &ActiveEventLoop, fonts: &Fonts) {
        let monitor = el.primary_monitor().or_else(|| el.available_monitors().next());
        let (Some(monitor), Some((right, bottom)), false) = (monitor, corner(), full_screen()) else { return };
        render::set_light(light_theme("AppsUseLightTheme"));
        self.scale = monitor.scale_factor() as f32 * ZOOM;
        let (w, h) = self.ui.size();
        let (w, h) = ((w * self.scale).round() as u32, (h * self.scale).round() as u32);
        if (self.frame.width(), self.frame.height()) != (w, h) {
            let Some(frame) = Pixmap::new(w, h) else { return };
            self.frame = frame;
        }
        let margin = (12.0 * monitor.scale_factor()).round() as i32;
        self.pos = (right - w as i32 - margin, bottom - h as i32 - margin);
        let now = Instant::now();
        // already there: stays for longer, without fading in again
        self.shown = Some((self.shown.map_or(now, |(since, _)| since), now + STAY));
        self.ui.pointer_left();
        self.last_step = now;
        self.draw(fonts);
        self.surface.show_passive(true);
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            self.surface.show_passive(false);
        }
    }

    fn draw(&mut self, fonts: &Fonts) {
        self.dirty = false;
        self.ui.draw(&mut self.frame, self.scale, fonts);
        self.present();
    }

    fn present(&mut self) {
        let Some((since, until)) = self.shown else { return };
        let now = Instant::now();
        let a = (now - since).min(until.saturating_duration_since(now)).as_secs_f32() / FADE.as_secs_f32();
        let faded: Vec<u8>;
        let pixels = if a < 1.0 {
            faded = self.frame.data().iter().map(|b| (*b as f32 * a) as u8).collect();
            &faded
        } else {
            self.frame.data()
        };
        self.surface.present(pixels, self.frame.width(), self.frame.height(), self.pos.0, self.pos.1, false);
    }

    pub fn event(&mut self, ev: &WindowEvent) -> Vec<Command> {
        self.dirty = true;
        match ev {
            WindowEvent::CursorMoved { position, .. } => self.ui.pointer_moved(position.x as f32 / self.scale, position.y as f32 / self.scale),
            WindowEvent::CursorLeft { .. } => {
                self.ui.pointer_left();
                vec![]
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                let c = if *state == ElementState::Pressed { self.ui.press() } else { self.ui.release() };
                let closed = self.ui.app_request.take() == Some(AppRequest::Close);
                if let Some((_, until)) = &mut self.shown {
                    *until = Instant::now() + if closed { FADE } else { STAY };
                }
                c
            }
            _ => vec![],
        }
    }

    /// Draws what is due; returns when to be called again.
    pub fn tick(&mut self, fonts: &Fonts) -> Option<Instant> {
        let (since, until) = self.shown?;
        let now = Instant::now();
        if now >= until || full_screen() {
            self.hide();
            return None;
        }
        let dt = (now - self.last_step).as_secs_f32().min(0.05);
        self.last_step = now;
        let moving = self.ui.step(dt);
        let fading = now - since < FADE + FRAME || until - now <= FADE;
        if moving || self.dirty {
            self.draw(fonts);
        } else if fading {
            self.present();
        }
        Some(if moving || fading { now + FRAME } else { (now + LOOK).min(until - FADE) })
    }
}
