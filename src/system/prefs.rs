//! The local options, in `%APPDATA%\OpenBuds\prefs.toml`.
use std::path::{Path, PathBuf};

use crate::device::{APP_NAME, Background, Options, Sound, Toggle, address_hex, debug, parse_address};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Prefs {
    pub options: Options,
    pub sound: Sound,
    /// 0-100.
    pub volume: u8,
    /// Address of the earbuds and the last level heard of their case.
    pub case: Option<(u64, u8)>,
}

impl Default for Prefs {
    fn default() -> Prefs {
        let b = Background::default();
        Prefs { options: Options::default(), sound: b.sound, volume: b.volume, case: None }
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
    let level = |key| table.get(key).and_then(|v| v.as_integer()).map(|v| v.clamp(0, 100) as u8);
    for t in Toggle::ALL {
        if let Some(v) = table.get(t.key()).and_then(|v| v.as_bool()) {
            p.options = p.options.with(t, v);
        }
    }
    p.options.connect_volume = level("connect_volume").unwrap_or(p.options.connect_volume);
    if let Some(v) = table.get("sound").and_then(|v| v.as_str()) {
        p.sound = Sound::ALL.into_iter().find(|s| s.key() == v).unwrap_or(p.sound);
    }
    p.volume = level("volume").unwrap_or(p.volume);
    p.case = table.get("case_of").and_then(|v| v.as_str()).and_then(parse_address).zip(level("case"));
    p
}

pub fn save_to(path: &Path, p: &Prefs) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text: String = Toggle::ALL.iter().map(|t| format!("{} = {}\n", t.key(), p.options.is(*t))).collect();
    text += &format!("connect_volume = {}\nsound = \"{}\"\nvolume = {}\n", p.options.connect_volume, p.sound.key(), p.volume);
    if let Some((address, level)) = p.case {
        text += &format!("case_of = \"{}\"\ncase = {level}\n", address_hex(address));
    }
    std::fs::write(path, text)
}
