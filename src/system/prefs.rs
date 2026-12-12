//! The local options, in `%APPDATA%\OpenBuds\prefs.toml`.
use std::path::{Path, PathBuf};

use crate::device::{APP_NAME, Background, Sound, debug};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Prefs {
    pub auto_pause: bool,
    pub sound: Sound,
    /// 0-100.
    pub volume: u8,
}

impl Default for Prefs {
    fn default() -> Prefs {
        let b = Background::default();
        Prefs { auto_pause: false, sound: b.sound, volume: b.volume }
    }
}

pub fn load() -> Prefs {
    path().map(|p| load_from(&p)).unwrap_or_default()
}

pub fn save(p: &Prefs) {
    if let Some(Err(e)) = path().map(|path| save_to(&path, p)) {
        debug("prefs", e);
    }
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(APP_NAME).join("prefs.toml"))
}

/// Anything missing or wrong keeps its default.
pub fn load_from(path: &Path) -> Prefs {
    let mut p = Prefs::default();
    let table: toml::Table = std::fs::read_to_string(path).unwrap_or_default().parse().unwrap_or_default();
    if let Some(v) = table.get("auto_pause").and_then(|v| v.as_bool()) {
        p.auto_pause = v;
    }
    if let Some(v) = table.get("sound").and_then(|v| v.as_str()) {
        p.sound = Sound::ALL.into_iter().find(|s| s.key() == v).unwrap_or(p.sound);
    }
    if let Some(v) = table.get("volume").and_then(|v| v.as_integer()) {
        p.volume = v.clamp(0, 100) as u8;
    }
    p
}

pub fn save_to(path: &Path, p: &Prefs) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, format!("auto_pause = {}\nsound = \"{}\"\nvolume = {}\n", p.auto_pause, p.sound.key(), p.volume))
}
