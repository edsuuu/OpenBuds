//! Updates the app from its GitHub releases: the latest tag against this build's version, then
//! that release's exe, checked against its SHA-256, swapped in by rename. Downloads with the
//! system's curl (Windows 10+ ships it), so there is no HTTP crate.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

use crate::device::APP_NAME;
use crate::install;

const REPO: &str = "edsuuu/OpenBuds";
const ASSET: &str = "OpenBuds.exe";
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Updating, as the panel shows it.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    /// A newer version, not installed (automatic updates off, or not the installed copy).
    Available(String),
    Installing(String),
    Failed,
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub(crate) fn newer(latest: &str, current: &str) -> bool {
    // trailing zeros dropped: 1.0 and 1.0.0 are the same version
    let parse = |v: &str| {
        let mut n: Vec<u32> = v.split('.').map(|n| n.parse().unwrap_or(0)).collect();
        while n.last() == Some(&0) {
            n.pop();
        }
        n
    };
    parse(latest) > parse(current)
}

/// The version in the last redirect of these headers: /releases/latest goes to
/// /releases/tag/v<version>, or to /releases while there is none (`None`). No redirect at all
/// (offline, or no such repository) is an error.
pub(crate) fn version_in(headers: &str) -> Result<Option<String>, String> {
    let location =
        headers.lines().filter(|l| l.to_ascii_lowercase().starts_with("location:")).last().ok_or("no release page")?;
    let version = location.trim().rsplit_once("/tag/v").map(|(_, v)| v);
    // it goes into a URL: digits and dots only
    Ok(version.filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.')).map(str::to_string))
}

fn curl(max_secs: u32) -> Command {
    // full path: a plain name would be looked up next to this exe first (e.g. in Downloads)
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut c = Command::new(Path::new(&root).join(r"System32\curl.exe"));
    c.creation_flags(CREATE_NO_WINDOW);
    c.args(["-sL", "--proto", "=https", "--connect-timeout", "10", "--max-time", &max_secs.to_string()]);
    c
}

fn output(c: &mut Command) -> Result<String, String> {
    let out = c.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("curl: {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn latest() -> Result<Option<String>, String> {
    version_in(&output(curl(30).args(["-I", &format!("https://github.com/{REPO}/releases/latest")]))?)
}

pub(crate) fn sha256(data: &[u8]) -> Result<String, String> {
    let mut hash = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) };
    status.ok().map_err(|e| e.to_string())?;
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

fn is_pe(data: &[u8]) -> bool {
    let Some(at) = data.get(0x3C..0x40) else { return false };
    let at = u32::from_le_bytes(at.try_into().unwrap()) as usize;
    data.starts_with(b"MZ") && data.get(at..).is_some_and(|d| d.starts_with(b"PE\0\0"))
}

/// Whether `exe` is a program with the hash in `sums` ("<hex>  <name>", as sha256sum writes it).
pub(crate) fn verify(exe: &[u8], sums: &str) -> Result<(), String> {
    let expected = sums.trim_start_matches('\u{feff}').split_whitespace().next().unwrap_or_default();
    if !sha256(exe)?.eq_ignore_ascii_case(expected) {
        return Err("SHA-256 does not match".into());
    }
    if !is_pe(exe) {
        return Err("not a Windows program".into());
    }
    Ok(())
}

pub(crate) fn old_file(exe: &Path) -> PathBuf {
    exe.with_extension("old")
}

pub(crate) fn new_file(exe: &Path) -> PathBuf {
    exe.with_extension("new")
}

/// Moves `new` into the place of `exe`. A running exe cannot be overwritten, but it can be renamed
/// (`clean_up` removes it later). On failure the old one goes back.
pub(crate) fn swap(exe: &Path, new: &Path) -> Result<(), String> {
    let old = old_file(exe);
    let had_old = exe.exists();
    if had_old {
        std::fs::rename(exe, &old).map_err(|e| e.to_string())?;
    }
    std::fs::rename(new, exe).map_err(|e| {
        if had_old {
            let _ = std::fs::rename(&old, exe);
        }
        e.to_string()
    })
}

/// Downloads that version beside the installed exe, checks it and swaps it in.
fn download(version: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = new_file(&exe);
    let url = format!("https://github.com/{REPO}/releases/download/v{version}/{ASSET}");
    let result = (|| {
        let sums = output(curl(30).args(["-f", &format!("{url}.sha256")]))?;
        output(curl(600).args(["-f", "-o"]).arg(&new).arg(&url))?;
        verify(&std::fs::read(&new).map_err(|e| e.to_string())?, &sums)?;
        swap(&exe, &new)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result
}

/// Only the installed copy replaces itself, never a build in `target` or a loose download.
pub fn can_install() -> bool {
    install::is_installed()
}

/// Looks for a newer release on its own thread and, with `install`, puts it in place and calls
/// `restart`. A check already running goes on alone.
pub fn check(install: bool, emit: impl Fn(Status) + Send + 'static, restart: impl FnOnce() + Send + 'static) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(move || {
        emit(Status::Checking);
        let done = match latest() {
            Ok(Some(v)) if newer(&v, current()) => {
                if install && can_install() {
                    emit(Status::Installing(v.clone()));
                    download(&v).map(|()| None)
                } else {
                    Ok(Some(Status::Available(v)))
                }
            }
            Ok(_) => Ok(Some(Status::UpToDate)),
            Err(e) => Err(e),
        };
        BUSY.store(false, Ordering::Release);
        match done {
            Ok(None) => restart(),
            Ok(Some(status)) => emit(status),
            Err(e) => {
                crate::device::debug("update", e);
                emit(Status::Failed);
            }
        }
    });
}

/// Removes what the last update left, and shows the new version in Windows' Installed apps.
pub fn clean_up() {
    let Ok(exe) = std::env::current_exe() else { return };
    if !install::is_installed() {
        return;
    }
    let _ = std::fs::remove_file(new_file(&exe));
    let old = old_file(&exe);
    if old.exists() {
        // the old process may still be exiting
        for _ in 0..10 {
            if std::fs::remove_file(&old).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        install::sync_version();
    }
}

/// Starts the new exe (it has this one's path) and exits.
pub fn restart() -> ! {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).spawn();
    }
    std::process::exit(0)
}

fn settings() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(APP_NAME).join("update.toml"))
}

pub(crate) fn auto_in(file: &Path) -> bool {
    let table = std::fs::read_to_string(file).ok().and_then(|s| s.parse::<toml::Table>().ok());
    table.and_then(|t| t.get("auto")?.as_bool()).unwrap_or(true)
}

pub(crate) fn set_auto_in(file: &Path, on: bool) {
    let _ = file.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(file, format!("auto = {on}\n"));
}

/// Whether updates install by themselves (on by default).
pub fn auto() -> bool {
    settings().is_none_or(|f| auto_in(&f))
}

pub fn set_auto(on: bool) {
    if let Some(f) = settings() {
        set_auto_in(&f, on);
    }
}
