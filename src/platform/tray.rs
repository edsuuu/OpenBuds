//! Tray icon, there for as long as the app runs: tray-icon on Windows, ksni (StatusNotifierItem, no GTK) on Linux.
//! Left click opens the panel out of the icon; the right-click menu connects, changes the noise mode,
//! opens the window and quits.

use std::sync::Mutex;

use winit::event_loop::EventLoopProxy;

use super::Anchor;
use crate::app::AppEvent;
use crate::device::{APP_NAME, Battery, DeviceState, NoiseMode};
use crate::i18n::t;
use crate::ui::battery_text;

/// What the icon and its menu show.
#[derive(Clone, PartialEq, Debug)]
pub struct View {
    tooltip: String,
    /// The connection item; `None` = no earbuds paired.
    connection: Option<String>,
    /// The noise modes can be changed.
    live: bool,
    mode: Option<NoiseMode>,
}

impl View {
    pub fn new(state: &DeviceState, connection_key: &str) -> View {
        let paired = state.address.is_some();
        let mut lines = vec![APP_NAME.to_string()];
        if paired {
            lines[0] += &format!(" · {}", t(if state.connected { "device.connected" } else { "device.disconnected" }));
            let b = Battery { case: state.case(), ..state.battery.unwrap_or_default() };
            lines.extend((!b.is_empty()).then(|| battery_text(&b, state.battery_exact)));
        }
        View {
            tooltip: lines.join("\n"),
            connection: paired.then(|| t(connection_key)),
            live: state.controllable(),
            mode: state.mode(),
        }
    }
}

/// The system's headphones icon, white or black against the taskbar, straight RGBA.
#[cfg(windows)]
fn pixels(size: u32) -> Option<Vec<u8>> {
    let c = if super::light_theme("SystemUsesLightTheme") { 0 } else { 255 };
    Some(super::headphones_icon(size)?.into_iter().flat_map(|a| [c, c, c, a]).collect())
}

#[cfg(windows)]
pub struct Handle {
    icon: tray_icon::TrayIcon,
    connection: tray_icon::menu::MenuItem,
    modes: [tray_icon::menu::CheckMenuItem; 4],
    shown: Option<View>,
}

#[cfg(windows)]
impl Handle {
    pub fn sync(&mut self, v: View) {
        if self.shown.as_ref() == Some(&v) {
            return;
        }
        let _ = self.icon.set_tooltip(Some(&v.tooltip));
        self.connection.set_enabled(v.connection.is_some());
        self.connection.set_text(v.connection.clone().unwrap_or_else(|| t("device.connect")));
        for (item, m) in self.modes.iter().zip(NoiseMode::ALL) {
            item.set_enabled(v.live);
            item.set_checked(v.mode == Some(m));
        }
        self.shown = Some(v);
    }

    /// A click checks the item by itself: the next `sync` puts every mark right.
    pub fn clicked(&mut self) {
        self.shown = None;
    }

    /// A Windows notification, silent.
    pub fn notify(&self, title: &str, text: &str) {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::{
            NIF_INFO, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
        };
        let mut n = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(self.icon.window_handle()),
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME,
            ..Default::default()
        };
        // the last one stays 0, the end of the text
        n.szInfoTitle[..63].iter_mut().zip(title.encode_utf16()).for_each(|(d, c)| *d = c);
        n.szInfo[..255].iter_mut().zip(text.encode_utf16()).for_each(|(d, c)| *d = c);
        // tray-icon does not tell the number it gave the icon: 1, or a little more if creating it was retried
        let shown = (1..=100).any(|id| {
            n.uID = id;
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &n) }.as_bool()
        });
        crate::device::debug("tray", format!("notification {title:?} {text:?}: {shown}"));
    }
}

#[cfg(windows)]
pub fn create(proxy: EventLoopProxy<AppEvent>) -> Option<Handle> {
    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let menu = Menu::new();
    let (open, quit) = (MenuItem::new(t("app.open"), true, None), MenuItem::new(t("app.quit"), true, None));
    let connection = MenuItem::new(t("device.connect"), false, None);
    let modes = NoiseMode::ALL.map(|m| CheckMenuItem::new(t(&format!("noise.{}", m.key())), false, false, None));
    let line = PredefinedMenuItem::separator;
    menu.append_items(&[&connection, &line(), &modes[0], &modes[1], &modes[2], &modes[3], &line(), &open, &quit]).ok()?;
    let (open_id, quit_id, connection_id) = (open.id().clone(), quit.id().clone(), connection.id().clone());
    let mode_ids = modes.each_ref().map(|m| m.id().clone());
    let tx = Mutex::new(proxy.clone());
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        let ev = if e.id == quit_id {
            AppEvent::Quit
        } else if e.id == open_id {
            AppEvent::Show
        } else if e.id == connection_id {
            AppEvent::ToggleConnection
        } else if let Some(k) = mode_ids.iter().position(|id| e.id == *id) {
            AppEvent::Mode(NoiseMode::ALL[k])
        } else {
            return;
        };
        let _ = tx.lock().unwrap().send_event(ev);
    }));
    let tx = Mutex::new(proxy);
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click { rect, button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            let _ = tx.lock().unwrap().send_event(AppEvent::Open(anchor(Some(rect))));
        }
    }));
    let icon = tray_icon::Icon::from_rgba(pixels(32)?, 32, 32).ok()?;
    let icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip(APP_NAME)
        .with_icon(icon)
        .build()
        .ok()?;
    Some(Handle { icon, connection, modes, shown: None })
}

/// Where the icon is now (to open without a click: --open, the menu).
#[cfg(windows)]
pub fn anchor_now(h: &Handle) -> Option<Anchor> {
    anchor(h.icon.rect())
}

/// The panel comes out of the top edge of the taskbar: above the icon, or above the ^ chevron
/// when the icon is hidden in the overflow (then the click comes from inside the overflow window).
#[cfg(windows)]
fn anchor(r: Option<tray_icon::Rect>) -> Option<Anchor> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, GetWindowRect};
    use windows::core::w;
    // the icon area of the taskbar; its first button is the chevron
    let mut area = RECT::default();
    unsafe {
        let bar = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        let icons = FindWindowExW(Some(bar), None, w!("TrayNotifyWnd"), None).ok()?;
        GetWindowRect(icons, &mut area).ok()?;
    }
    let (l, t, r2, b) = (area.left as f64, area.top as f64, area.right as f64, area.bottom as f64);
    let center = r.map(|r| (r.position.x + r.size.width as f64 / 2.0, r.position.y + r.size.height as f64 / 2.0));
    let x = match center {
        Some((x, y)) if x >= l && x < r2 && y >= t && y < b => x,
        _ => l + (b - t) / 3.0, // chevron: 32×48 at 100%
    };
    Some(Anchor { x, y: t, on_top: false })
}

#[cfg(target_os = "linux")]
pub type Handle = ksni::blocking::Handle<Tray>;

#[cfg(target_os = "linux")]
pub fn anchor_now(_: &Handle) -> Option<Anchor> {
    None
}

#[cfg(target_os = "linux")]
pub struct Tray(Mutex<EventLoopProxy<AppEvent>>);

#[cfg(target_os = "linux")]
impl ksni::Tray for Tray {
    fn id(&self) -> String {
        env!("CARGO_PKG_NAME").into()
    }

    fn title(&self) -> String {
        APP_NAME.into()
    }

    /// The icon theme's own headphones.
    fn icon_name(&self) -> String {
        "audio-headphones".into()
    }

    fn activate(&mut self, x: i32, y: i32) {
        // ponytail: the GNOME/KDE panel is at the top or the bottom; the screen half decides.
        let anchor = ((x, y) != (0, 0)).then_some(Anchor { x: x as f64, y: y as f64, on_top: y < 400 });
        let _ = self.0.lock().unwrap().send_event(AppEvent::Open(anchor));
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let item = |label: String, ev: fn() -> AppEvent| {
            StandardItem {
                label,
                activate: Box::new(move |tray: &mut Self| {
                    let _ = tray.0.lock().unwrap().send_event(ev());
                }),
                ..Default::default()
            }
            .into()
        };
        vec![item(t("app.open"), || AppEvent::Open(None)), item(t("app.quit"), || AppEvent::Quit)]
    }
}

#[cfg(target_os = "linux")]
pub fn create(proxy: EventLoopProxy<AppEvent>) -> Option<Handle> {
    use ksni::blocking::TrayMethods;
    Tray(Mutex::new(proxy)).spawn().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{Cell, Channel, Control};

    #[test]
    fn the_view_follows_the_state() {
        crate::i18n::init(Some("pt-BR"));
        let mut s = DeviceState::default();
        let v = View::new(&s, "device.connect");
        assert_eq!((v.tooltip.as_str(), v.connection, v.live, v.mode), ("OpenBuds", None, false, None));

        let cell = |level| Some(Cell { level, charging: false });
        s.address = Some(1);
        s.connected = true;
        s.battery = Some(Battery { left: cell(90), right: cell(80), case: None });
        s.last_case = cell(100);
        let v = View::new(&s, "device.disconnect");
        assert_eq!(v.tooltip, "OpenBuds · Conectado\nEsquerdo ~90% · Direito ~80% · Estojo ~100%");
        assert!(v.tooltip.encode_utf16().count() < 128); // what Windows takes
        assert_eq!((v.connection.as_deref(), v.live), (Some("Desconectar do PC"), false));

        s.channel = Channel::Open;
        s.controls.insert(Control::Mode, NoiseMode::Anc.value());
        let v = View::new(&s, "device.disconnect");
        assert_eq!((v.live, v.mode), (true, Some(NoiseMode::Anc)));
    }
}
