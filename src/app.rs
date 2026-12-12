//! The tray app: a hidden window that comes out of the taskbar with the genie effect when the
//! tray icon is clicked, and goes back in when it loses focus. Started from a shortcut, the same
//! panel is a normal window instead: in the taskbar, dragged by its header, closed to the tray.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::monitor::MonitorHandle;
use winit::window::{Window, WindowId, WindowLevel};

use crate::device::{APP_NAME, Battery, Command, DeviceState, NoiseMode, Toggle};
use crate::i18n::t;
use crate::link::Link;
use crate::platform::hotkey::Hotkey;
use crate::platform::surface::Surface;
use crate::platform::{self, Anchor, instance, tray};
use crate::popup::Popup;
use crate::render;
use crate::render::fonts::Fonts;
use crate::render::genie::{genie, smooth};
use crate::ui::{self, AppRequest, Ui};
use crate::{install, update};

pub enum AppEvent {
    /// The tray icon or its menu: opens the panel, or closes it when open.
    Open(Option<Anchor>),
    /// The shortcut (another copy was started) or the menu: opens the window.
    Show,
    Quit,
    /// The tray was not there yet: tries again.
    CreateTray,
    Device(DeviceState),
    /// The tray's menu, or the shortcut.
    ToggleConnection,
    Mode(NoiseMode),
    /// Shows the card.
    CaseOpened,
    LowBattery(Battery),
    /// Time to look for a new version.
    CheckVersion,
    Update(update::Status),
    /// A new version is in place: start it.
    Restart,
    /// The app finished copying itself to its folder.
    Installed(Result<(), String>),
}

/// Between looks for a new version.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

/// In the background: looks for a newer release and, with `install`, puts it in place (then the
/// app restarts).
fn check_version(proxy: EventLoopProxy<AppEvent>, install: bool) {
    let restart = proxy.clone();
    std::thread::spawn(move || {
        update::check(
            install,
            move |s| {
                let _ = proxy.send_event(AppEvent::Update(s));
            },
            move || {
                let _ = restart.send_event(AppEvent::Restart);
            },
        );
    });
}

#[derive(Clone, Copy)]
enum Phase {
    Closed,
    Opening(Instant),
    Open,
    Closing(Instant),
}

const OPEN_SECS: f32 = 0.8;
const CLOSE_SECS: f32 = 0.55;

pub struct App {
    proxy: EventLoopProxy<AppEvent>,
    link: Link,
    fonts: Fonts,
    ui: Ui,
    window: Option<Arc<Window>>,
    surface: Option<Surface>,
    tray: Option<tray::Handle>,
    popup: Option<Popup>,
    hotkey: Option<Hotkey>,
    phase: Phase,
    closed_at: Instant,
    scale: f32,
    pos: (i32, i32),
    /// Where the user left the window.
    window_pos: Option<(i32, i32)>,
    /// x of the tray icon inside the window, physical px.
    tip_x: f32,
    frame: Option<Pixmap>,
    warped: Vec<u8>,
    dirty: bool,
    last_step: Instant,
    /// One frame per `period`, a whole number of screen refreshes.
    period: Duration,
    next_frame: Instant,
    open_at_start: bool,
    /// `--pinned`: does not close when it loses focus (for testing).
    pinned: bool,
}

impl App {
    pub fn new(proxy: EventLoopProxy<AppEvent>, link: Link, mut ui: Ui, open_at_start: bool, pinned: bool) -> App {
        ui.app = ui::AppView {
            installed: install::is_installed(),
            autostart: install::autostart(),
            auto_update: update::auto(),
            can_update: update::can_install(),
            ..Default::default()
        };
        App {
            proxy,
            link,
            fonts: Fonts::load(),
            ui,
            window: None,
            surface: None,
            tray: None,
            popup: None,
            hotkey: None,
            phase: Phase::Closed,
            closed_at: Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now),
            scale: 1.0,
            pos: (0, 0),
            window_pos: None,
            tip_x: 0.0,
            frame: None,
            warped: vec![],
            dirty: false,
            last_step: Instant::now(),
            period: Duration::from_secs_f64(1.0 / 60.0),
            next_frame: Instant::now(),
            open_at_start,
            pinned,
        }
    }

    /// 0 = open … 1 = inside the icon.
    fn progress(&self) -> f32 {
        let x = |t: Instant, secs: f32| (t.elapsed().as_secs_f32() / secs).min(1.0);
        match self.phase {
            // eases in and out: (1 - x)³ did half the motion in the first 85 ms, a jolt
            Phase::Opening(t) => 1.0 - smooth(x(t, OPEN_SECS)),
            Phase::Closing(t) => x(t, CLOSE_SECS).powi(2),
            Phase::Open => 0.0,
            Phase::Closed => 1.0,
        }
    }

    /// As a normal window, or back to it when it is already open.
    fn open_window(&mut self, el: &ActiveEventLoop) {
        let Some(window) = self.window.clone() else { return };
        if self.ui.windowed && matches!(self.phase, Phase::Open) {
            window.set_minimized(false);
            window.focus_window();
            return;
        }
        let Some(monitor) = el.primary_monitor().or_else(|| el.available_monitors().next()) else { return };
        render::set_light(platform::light_theme("AppsUseLightTheme"));
        (self.ui.windowed, self.ui.tip_on_top) = (true, false);
        let (w, h) = self.fit(&monitor);
        let (mp, ms) = (monitor.position(), monitor.size());
        let center = (mp.x + (ms.width as i32 - w as i32) / 2, mp.y + (ms.height as i32 - h as i32) / 2);
        self.pos = self.window_pos.unwrap_or(center);
        self.ui.settle();
        self.phase = Phase::Open;
        self.last_step = Instant::now();
        self.draw(true);
        self.reveal(&window);
    }

    /// Scale and drawing buffers for that monitor; returns the size in physical px.
    fn fit(&mut self, monitor: &MonitorHandle) -> (u32, u32) {
        // at most ~60 frames per second (one takes up to ~18 ms to draw), but a whole number of
        // refreshes: 2 per frame on 120 Hz, 3 on 144 Hz
        let hz = monitor.refresh_rate_millihertz().map_or(60.0, |m| m as f64 / 1000.0);
        self.period = Duration::from_secs_f64((hz / 61.0).ceil() / hz);
        // the system scale, but fitting the screen
        let (width, height) = self.ui.size();
        let s = (monitor.scale_factor() as f32 * ui::ZOOM).min(monitor.size().height as f32 * 0.85 / height).min(monitor.size().width as f32 * 0.95 / width);
        let (w, h) = ((width * s).round() as u32, (height * s).round() as u32);
        self.scale = s;
        if self.frame.as_ref().is_none_or(|p| (p.width(), p.height()) != (w, h)) {
            self.frame = Pixmap::new(w, h);
            self.warped = vec![0; (w * h * 4) as usize];
        }
        (w, h)
    }

    /// Shows the window; only as a normal one it is in the taskbar and lets others over it.
    fn reveal(&mut self, window: &Window) {
        if let Some(p) = &mut self.popup {
            p.hide();
        }
        let windowed = self.ui.windowed;
        window.set_window_level(if windowed { WindowLevel::Normal } else { WindowLevel::AlwaysOnTop });
        window.set_visible(true);
        #[cfg(windows)]
        winit::platform::windows::WindowExtWindows::set_skip_taskbar(window, !windowed);
        window.focus_window();
    }

    fn open(&mut self, el: &ActiveEventLoop, anchor: Option<Anchor>) {
        let Some(window) = self.window.clone() else { return };
        render::set_light(platform::light_theme("AppsUseLightTheme"));
        let contains = |m: &MonitorHandle, a: &Anchor| {
            let (p, s) = (m.position(), m.size());
            a.x >= p.x as f64 && a.x < p.x as f64 + s.width as f64 && a.y >= p.y as f64 - 2.0 && a.y <= p.y as f64 + s.height as f64 + 2.0
        };
        let monitor = anchor
            .and_then(|a| el.available_monitors().find(|m| contains(m, &a)))
            .or_else(|| el.primary_monitor())
            .or_else(|| el.available_monitors().next());
        let Some(monitor) = monitor else { return };
        let (mp, ms, sf) = (monitor.position(), monitor.size(), monitor.scale_factor());
        self.ui.windowed = false;
        let (w, h) = self.fit(&monitor);
        let s = self.scale;
        // no click (--open, the menu): where the icon is; failing that, the corner of the system bar
        let anchor = anchor.or_else(|| self.tray.as_ref().and_then(tray::anchor_now));
        let on_top = !cfg!(windows); // GNOME: bar at the top
        let mut a = anchor.unwrap_or(Anchor {
            x: mp.x as f64 + ms.width as f64 - 160.0 * sf,
            y: mp.y as f64 + if on_top { 0.0 } else { ms.height as f64 - 48.0 * sf },
            on_top,
        });
        if a.on_top {
            // the click on Linux comes from inside the bar: go below it
            a.y = a.y.max(mp.y as f64 + 32.0 * sf);
        }
        let margin = 8.0 * s as f64;
        let x = (a.x - w as f64 / 2.0).clamp(mp.x as f64 + margin, mp.x as f64 + ms.width as f64 - w as f64 - margin);
        let y = if a.on_top { a.y } else { a.y - h as f64 };
        self.pos = (x.round() as i32, y.round() as i32);
        self.tip_x = (a.x - x) as f32;
        self.ui.tip_on_top = a.on_top;
        self.ui.settle();
        self.phase = Phase::Opening(Instant::now());
        self.last_step = Instant::now();
        self.draw(true); // first (empty) frame before showing up
        self.reveal(&window);
    }

    fn close(&mut self) {
        if self.ui.windowed {
            self.phase = Phase::Closed;
            if let Some(w) = &self.window {
                w.set_visible(false);
            }
            return;
        }
        let p = self.progress();
        if matches!(self.phase, Phase::Opening(_) | Phase::Open) {
            // carry on from wherever the opening was
            let t0 = Instant::now().checked_sub(Duration::from_secs_f32(p.sqrt() * CLOSE_SECS)).unwrap_or_else(Instant::now);
            self.phase = Phase::Closing(t0);
            self.closed_at = Instant::now();
            self.last_step = Instant::now(); // idle while open is not a hitch
        }
    }

    /// `ui`: draws the panel again; without it only the genie moves the last drawing (the panel
    /// with a device takes 12–18 ms to draw, more than a 60 Hz frame; the genie 3).
    fn draw(&mut self, ui: bool) {
        let p = self.progress();
        let (Some(frame), Some(surface)) = (self.frame.as_mut(), self.surface.as_mut()) else { return };
        if ui {
            self.ui.draw(frame, self.scale, &self.fonts);
        }
        let (w, h) = (frame.width() as usize, frame.height() as usize);
        genie(frame.data(), &mut self.warped, w, h, p, self.tip_x, 26.0 * self.scale, self.ui.tip_on_top);
        surface.present(&self.warped, w as u32, h as u32, self.pos.0, self.pos.1, self.ui.windowed);
    }

    fn send(&mut self, commands: impl IntoIterator<Item = Command>) {
        for c in commands {
            if let Command::Connect | Command::Disconnect = c {
                let connect = c == Command::Connect;
                self.ui.asked(connect);
                if let Some(p) = &mut self.popup {
                    p.asked(connect);
                }
                self.dirty = true;
            }
            self.link.send(c);
        }
        self.sync_tray();
    }

    fn sync_tray(&mut self) {
        if let Some(t) = &mut self.tray {
            t.sync(tray::View::new(self.ui.state(), self.ui.connection_key()));
        }
    }

    /// Takes or gives back the global shortcut, as the option says.
    fn sync_hotkey(&mut self) {
        let options = self.ui.state().options;
        match (options.is(Toggle::Hotkey), self.hotkey.is_some()) {
            (true, false) => {
                let proxy = self.proxy.clone();
                self.hotkey = Hotkey::register(move || _ = proxy.send_event(AppEvent::ToggleConnection));
                self.ui.app.hotkey_taken = self.hotkey.is_none();
                if self.hotkey.is_none() {
                    self.send([Command::Options(options.with(Toggle::Hotkey, false))]);
                }
            }
            (false, true) => self.hotkey = None,
            _ => {}
        }
    }

    fn create_tray(&mut self) {
        self.tray = tray::create(self.proxy.clone());
        if self.tray.is_none() {
            // started with Windows, before the taskbar was ready
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                let _ = proxy.send_event(AppEvent::CreateTray);
            });
        }
        self.sync_tray();
    }

    /// Takes the icon away, frees the shortcut and lets the next copy in, right before it starts.
    fn make_way(&mut self) {
        (self.tray, self.hotkey) = (None, None);
        instance::release();
    }

    fn run_request(&mut self, r: AppRequest) {
        let view = &mut self.ui.app;
        match r {
            AppRequest::Minimize => {
                if let Some(w) = &self.window {
                    w.set_minimized(true);
                }
            }
            AppRequest::Close => self.close(),
            AppRequest::Quit => {
                let _ = self.proxy.send_event(AppEvent::Quit);
            }
            AppRequest::Check => check_version(self.proxy.clone(), false),
            AppRequest::InstallUpdate => check_version(self.proxy.clone(), true),
            AppRequest::AutoUpdate(on) => {
                update::set_auto(on);
                view.auto_update = update::auto();
            }
            AppRequest::Autostart(on) => {
                if let Err(e) = install::set_autostart(on) {
                    eprintln!("[install] {e}");
                }
                view.autostart = install::autostart();
            }
            AppRequest::Install => {
                view.install = ui::Install::Running;
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    let _ = proxy.send_event(AppEvent::Installed(install::install(true)));
                });
            }
        }
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(APP_NAME)
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_window_level(WindowLevel::AlwaysOnTop);
        // only in the tray
        #[cfg(windows)]
        let attrs = winit::platform::windows::WindowAttributesExtWindows::with_skip_taskbar(attrs, true);
        #[cfg(target_os = "linux")]
        let attrs = {
            use winit::platform::x11::{WindowAttributesExtX11, WindowType};
            attrs.with_transparent(true).with_x11_window_type(vec![WindowType::Utility])
        };
        let window = Arc::new(el.create_window(attrs).unwrap_or_else(|e| panic!("{}: {e}", t("error.window"))));
        self.surface = Some(Surface::new(window.clone(), false));
        self.window = Some(window);
        self.popup = Popup::new(el);
        self.create_tray();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            while proxy.send_event(AppEvent::CheckVersion).is_ok() {
                std::thread::sleep(CHECK_EVERY);
            }
        });
        if self.open_at_start {
            self.open_window(el);
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: AppEvent) {
        match ev {
            AppEvent::Device(state) => {
                if let Some(p) = &mut self.popup {
                    p.update(state.clone());
                }
                self.ui.update(state);
                self.dirty = true;
                self.sync_tray();
                self.sync_hotkey();
            }
            AppEvent::ToggleConnection => {
                let s = self.ui.state();
                if s.address.is_some() {
                    self.send([if s.connected { Command::Disconnect } else { Command::Connect }]);
                }
            }
            AppEvent::Mode(m) => {
                if let Some(t) = &mut self.tray {
                    t.clicked();
                }
                let c = self.ui.choose_mode(m);
                self.dirty = true;
                self.send(c);
            }
            // the panel already shows all of it
            AppEvent::CaseOpened => {
                let panel = !matches!(self.phase, Phase::Closed) && !self.minimized();
                if let (Some(p), false) = (&mut self.popup, panel) {
                    p.show(el, &self.fonts);
                }
            }
            AppEvent::LowBattery(b) => {
                if let Some(tray) = &self.tray {
                    tray.notify(&t("battery.low"), &ui::battery_text(&b, self.ui.state().battery_exact));
                }
            }
            AppEvent::Quit => el.exit(),
            AppEvent::CreateTray => self.create_tray(),
            // a restart would cut the background sounds: then it only says there is a new version
            AppEvent::CheckVersion => {
                check_version(self.proxy.clone(), update::auto() && update::can_install() && !self.ui.state().background.on)
            }
            AppEvent::Update(s) => {
                self.ui.app.update = s;
                self.dirty = true;
            }
            AppEvent::Restart => {
                self.make_way();
                update::restart()
            }
            AppEvent::Installed(Ok(())) => {
                self.make_way();
                install::relaunch_installed()
            }
            AppEvent::Installed(Err(e)) => {
                eprintln!("[install] {e}");
                self.ui.app.install = ui::Install::Failed;
                self.dirty = true;
            }
            AppEvent::Show => {
                self.open_window(el);
            }
            AppEvent::Open(a) => match self.phase {
                Phase::Open if self.ui.windowed => self.open_window(el),
                Phase::Opening(_) | Phase::Open => self.close(),
                // clicking the icon took the focus away and already closed it: closing was the point
                _ if self.closed_at.elapsed() < Duration::from_millis(400) => {}
                _ => self.open(el, a),
            },
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
        if let Some(p) = &mut self.popup
            && p.id() == id
        {
            let c = p.event(&ev);
            return self.send(c);
        }
        match ev {
            WindowEvent::Focused(false) if !self.pinned && !self.ui.windowed => self.close(),
            WindowEvent::CloseRequested => self.close(),
            // dragged (a minimized window is "moved" far off the screen)
            WindowEvent::Moved(p) if self.ui.windowed && p.x > -30_000 => {
                self.pos = (p.x, p.y);
                self.window_pos = Some(self.pos);
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } if self.ui.on_title_bar() => {
                if let Some(w) = &self.window {
                    let _ = w.drag_window();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let c = self.ui.pointer_moved(position.x as f32 / self.scale, position.y as f32 / self.scale);
                self.send(c);
                self.dirty = true;
            }
            WindowEvent::CursorLeft { .. } => {
                self.ui.pointer_left();
                self.dirty = true;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 48.0,
                    MouseScrollDelta::PixelDelta(d) => -d.y as f32 / self.scale,
                };
                self.ui.wheel(dy);
                self.dirty = true;
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                let c = if state == ElementState::Pressed { self.ui.press() } else { self.ui.release() };
                self.send(c);
                if let Some(r) = self.ui.app_request.take() {
                    self.run_request(r);
                }
                self.dirty = true;
            }
            WindowEvent::KeyboardInput {
                event: KeyEvent { logical_key: Key::Named(NamedKey::Escape), state: ElementState::Pressed, .. },
                ..
            } => {
                if !self.ui.windowed {
                    self.close();
                }
            }
            WindowEvent::RedrawRequested => self.dirty = true,
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let popup = self.popup.as_mut().and_then(|p| p.tick(&self.fonts));
        let next = self.tick().into_iter().chain(popup).min();
        el.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

impl App {
    fn minimized(&self) -> bool {
        self.ui.windowed && self.window.as_ref().is_some_and(|w| w.is_minimized() == Some(true))
    }

    /// Draws the panel's frame when it is due; returns when the next one is.
    fn tick(&mut self) -> Option<Instant> {
        if matches!(self.phase, Phase::Closed) {
            return None;
        }
        let now = Instant::now();
        // at the screen's beat: a 14 ms timer on a 60 Hz screen showed some frames twice and skipped others
        if now < self.next_frame {
            return Some(self.next_frame);
        }
        let on_beat = now - self.next_frame < self.period;
        self.next_frame = if on_beat { self.next_frame + self.period } else { now + self.period };
        let gap = now - self.last_step;
        // a hitch pauses the genie instead of skipping a third of it
        if let Phase::Opening(t) | Phase::Closing(t) = &mut self.phase
            && gap > Duration::from_millis(34)
        {
            *t += gap - Duration::from_millis(16);
        }
        let dt = gap.as_secs_f32().min(0.05);
        self.last_step = now;
        let moving = self.ui.step(dt);
        let animating = matches!(self.phase, Phase::Opening(_) | Phase::Closing(_));
        let minimized = self.minimized();
        if !minimized && (animating || moving || self.dirty) {
            let ui = moving || self.dirty;
            self.dirty = false;
            self.draw(ui);
        }
        match self.phase {
            Phase::Opening(t) if t.elapsed().as_secs_f32() >= OPEN_SECS => {
                self.phase = Phase::Open;
                self.dirty = true;
            }
            Phase::Closing(t) if t.elapsed().as_secs_f32() >= CLOSE_SECS => {
                self.phase = Phase::Closed;
                if let Some(w) = &self.window {
                    w.set_visible(false);
                }
            }
            _ => {}
        }
        let busy = !minimized && (animating || moving || self.dirty);
        busy.then_some(self.next_frame)
    }
}
