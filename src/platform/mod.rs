//! OS glue: putting pixels on screen with per-pixel transparency, the tray icon, and
//! keeping a single copy running.

pub mod hotkey;
pub mod instance;
pub mod surface;
pub mod tray;

/// Point of the bar the panel comes out of, in physical screen px.
#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    pub x: f64,
    pub y: f64,
    /// Bar at the top (GNOME): the panel drops down.
    pub on_top: bool,
}

/// Windows' own "Headphone" glyph as an alpha mask, `size`×`size` (row by row).
/// Linux needs none: its tray asks the icon theme for "audio-headphones" by name.
#[cfg(windows)]
pub fn headphones_icon(size: u32) -> Option<Vec<u8>> {
    use ab_glyph::{Font, FontVec, PxScale};

    // Segoe Fluent Icons (Windows 11), else Segoe MDL2 Assets (Windows 10)
    let data = [r"C:\Windows\Fonts\SegoeIcons.ttf", r"C:\Windows\Fonts\segmdl2.ttf"].into_iter().find_map(|f| std::fs::read(f).ok())?;
    let font = FontVec::try_from_vec(data).ok()?;
    let outline = font.outline_glyph(font.glyph_id('\u{E7F6}').with_scale(PxScale::from(size as f32)))?;
    let b = outline.px_bounds();
    let (dx, dy) = (((size as f32 - b.width()) / 2.0).round() as i32, ((size as f32 - b.height()) / 2.0).round() as i32);
    let mut alpha = vec![0u8; (size * size) as usize];
    outline.draw(|x, y, c| {
        let (x, y) = (x as i32 + dx, y as i32 + dy);
        if (0..size as i32).contains(&x) && (0..size as i32).contains(&y) {
            alpha[(y as u32 * size + x as u32) as usize] = (c * 255.0).round() as u8;
        }
    });
    Some(alpha)
}

/// A game, a video or a presentation takes the whole screen: nothing may come over it.
#[cfg(windows)]
pub fn full_screen() -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect, WS_CAPTION,
    };
    unsafe {
        if let Ok(QUNS_BUSY | QUNS_PRESENTATION_MODE | QUNS_RUNNING_D3D_FULL_SCREEN) = SHQueryUserNotificationState() {
            return true;
        }
        // a borderless game may go unnoticed: a window in use, with no title bar, over a whole monitor
        let w = GetForegroundWindow();
        let (mut r, mut class) = (RECT::default(), [0u16; 32]);
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetWindowRect(w, &mut r).is_err() || !GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
            return false;
        }
        let len = GetClassNameW(w, &mut class) as usize;
        let desktop = ["Progman", "WorkerW"].contains(&String::from_utf16_lossy(&class[..len]).as_str());
        let m = m.rcMonitor;
        let covers = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
        covers && !desktop && GetWindowLongW(w, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0
    }
}

/// Bottom right corner of the main monitor, over the taskbar.
#[cfg(windows)]
pub fn corner() -> Option<(i32, i32)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut r = RECT::default();
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut r).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.ok()?;
    Some((r.right, r.bottom))
}

/// Whether Windows is in its light theme: "AppsUseLightTheme" or, for the taskbar, "SystemUsesLightTheme".
#[cfg(windows)]
pub fn light_theme(value: &str) -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::{HSTRING, w};
    let (mut v, mut len) = (0u32, 4u32);
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key, &HSTRING::from(value), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut len))
    };
    r.is_ok() && v == 1
}

#[cfg(not(windows))]
pub fn light_theme(_: &str) -> bool {
    false
}
