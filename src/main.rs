#![windows_subsystem = "windows"]
//! AirPods Pro 3 in the tray: lives in the background and, when the tray icon is clicked, the panel
//! comes out of the taskbar with the genie effect. All drawn on the CPU (tiny-skia), no GPU or WebView.
//!
//! - `app`: window, open/close animation, input. `popup`: the card of the opened case. `ui`: the panel. `render`: drawing.
//! - `link`: ties `system` (Windows), `aap` (the control channel) and `background` (sounds) together.
//! - `device`: the types they share. `alerts`: when to show the card and warn of a low battery. `install` + `update`: the app itself. `i18n` + `locales/`: texts.
//!
//! Flags: `--open` (show the panel at start), `--pinned` (does not close on focus loss),
//! `--snapshot <dir>` (render the screens to PNGs; `--scale 2` for 2×), `--lang <code>` (en, pt-BR),
//! `--debug` (log every Bluetooth event and packet to stderr). Used by the app itself:
//! `--call-mode on|off` (the elevated relaunch) and `--uninstall`. `--install` does what the button does.

mod aap;
mod alerts;
mod app;
mod background;
mod device;
mod i18n;
mod install;
mod link;
mod platform;
mod popup;
mod render;
mod snapshot;
mod system;
mod ui;
mod update;

use std::sync::Mutex;
use std::sync::atomic::Ordering;

use winit::event_loop::EventLoop;

use crate::app::{App, AppEvent};
use crate::device::News;
use crate::i18n::t;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).map(String::as_str);
    if has(device::CALL_MODE_FLAG) {
        std::process::exit(link::call_mode_cli(value(device::CALL_MODE_FLAG)));
    }
    if has("--uninstall") {
        std::process::exit(install::uninstall());
    }
    if has("--install") {
        match install::install(true) {
            Ok(()) => install::relaunch_installed(),
            Err(e) => {
                eprintln!("[install] {e}");
                std::process::exit(1)
            }
        }
    }
    i18n::init(value("--lang"));
    device::DEBUG.store(has("--debug"), Ordering::Relaxed);
    if has("--snapshot") {
        let scale = value("--scale").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        return snapshot::run(value("--snapshot").unwrap_or("."), scale);
    }

    #[allow(unused_mut)]
    let mut builder = EventLoop::<AppEvent>::with_user_event();
    #[cfg(target_os = "linux")]
    {
        // X11 (XWayland too): on pure Wayland a window cannot pick its position
        use winit::platform::x11::EventLoopBuilderExtX11;
        builder.with_x11();
    }
    let event_loop = builder.build().unwrap_or_else(|e| panic!("{}: {e}", t("error.event_loop")));
    let proxy = event_loop.create_proxy();
    let tx = Mutex::new(proxy.clone());
    let show = move || {
        let _ = tx.lock().unwrap().send_event(AppEvent::Show);
    };
    if !platform::instance::claim(show) {
        return;
    }
    update::clean_up();
    let tx = Mutex::new(proxy.clone());
    let link = link::start(move |news| {
        let _ = tx.lock().unwrap().send_event(match news {
            News::State(state) => AppEvent::Device(state),
            News::CaseOpened => AppEvent::CaseOpened,
            News::LowBattery(b) => AppEvent::LowBattery(b),
        });
    });
    let mut app = App::new(proxy, link, ui::Ui::new(), has("--open") || has("--pinned"), has("--pinned"));
    event_loop.run_app(&mut app).unwrap_or_else(|e| panic!("{}: {e}", t("error.event_loop")));
}
