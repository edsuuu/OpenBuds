//! Installs the app for the current user (no admin): copies this exe to
//! %LOCALAPPDATA%\Programs\OpenBuds, with shortcuts, autostart and an entry in Windows' Installed
//! apps; `uninstall` takes exactly that away and keeps the settings in %APPDATA%.

use std::ffi::c_void;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, WIN32_ERROR};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, REG_SZ, REG_VALUE_TYPE, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegDeleteKeyW,
    RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    ShellLink,
};
use windows::core::{GUID, HSTRING, Interface, PWSTR};

use crate::device::APP_NAME;
use crate::update::{self, CREATE_NO_WINDOW, new_file, old_file};

/// Everything an install touches; the tests point it elsewhere. Keys are under HKCU.
pub(crate) struct Layout {
    pub exe: PathBuf,
    pub start_menu: PathBuf,
    pub desktop: PathBuf,
    pub run_key: String,
    pub uninstall_key: String,
}

fn known_folder(id: &GUID) -> Result<PathBuf, String> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(|e| e.to_string())?;
        let folder = PathBuf::from(std::ffi::OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0 as *const c_void));
        Ok(folder)
    }
}

impl Layout {
    fn real() -> Result<Layout, String> {
        let link = format!("{APP_NAME}.lnk");
        Ok(Layout {
            exe: known_folder(&FOLDERID_LocalAppData)?.join("Programs").join(APP_NAME).join(format!("{APP_NAME}.exe")),
            start_menu: known_folder(&FOLDERID_Programs)?.join(&link),
            desktop: known_folder(&FOLDERID_Desktop)?.join(&link),
            run_key: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
            uninstall_key: format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{APP_NAME}"),
        })
    }

    fn dir(&self) -> &Path {
        self.exe.parent().unwrap()
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn is_current(exe: &Path) -> bool {
    std::env::current_exe().is_ok_and(|e| same_file(&e, exe))
}

// --- registry ---

fn check(e: WIN32_ERROR) -> Result<(), String> {
    e.ok().map_err(|e| e.to_string())
}

/// Already gone counts as removed.
fn check_removed(e: WIN32_ERROR) -> Result<(), String> {
    if e == ERROR_FILE_NOT_FOUND { Ok(()) } else { check(e) }
}

fn set_value(key: &str, name: &str, kind: REG_VALUE_TYPE, data: *const c_void, len: usize) -> Result<(), String> {
    check(unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), kind.0, Some(data), len as u32)
    })
}

fn set_text(key: &str, name: &str, text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    set_value(key, name, REG_SZ, wide.as_ptr().cast(), wide.len() * 2)
}

fn set_number(key: &str, name: &str, n: u32) -> Result<(), String> {
    set_value(key, name, REG_DWORD, (&raw const n).cast(), 4)
}

pub(crate) fn get_text(key: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = size_of_val(&buf) as u32;
    let e = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    (e == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
}

/// Only a key without subkeys: this never deletes a tree.
pub(crate) fn delete_key(key: &str) -> Result<(), String> {
    check_removed(unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(key)) })
}

// --- files and processes ---

fn create_shortcut(link: &Path, exe: &Path) -> Result<(), String> {
    unsafe {
        // fails when the thread already has COM in another mode, which serves as well
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        (|| {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shell.SetPath(&HSTRING::from(exe))?;
            shell.SetArguments(&HSTRING::from("--open"))?;
            shell.SetIconLocation(&HSTRING::from(exe), 0)?;
            if let Some(dir) = exe.parent() {
                shell.SetWorkingDirectory(&HSTRING::from(dir))?;
            }
            shell.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)
        })()
        .map_err(|e: windows::core::Error| e.to_string())
    }
}

fn remove_file(file: &Path) -> Result<(), String> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", file.display())),
        _ => Ok(()),
    }
}

unsafe fn image_of(process: HANDLE) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
    Some(std::ffi::OsString::from_wide(&buf[..len as usize]).into())
}

/// Ends the other processes running this very file, so it can be replaced or deleted.
fn stop_others(exe: &Path) {
    let Some(name) = exe.file_name().map(|n| n.to_string_lossy().into_owned()) else { return };
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry);
        while more.is_ok() {
            let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let matches = String::from_utf16_lossy(&entry.szExeFile[..end]).eq_ignore_ascii_case(&name);
            let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
            if matches
                && entry.th32ProcessID != std::process::id()
                && let Ok(process) = OpenProcess(access, false, entry.th32ProcessID)
            {
                if image_of(process).is_some_and(|p| same_file(&p, exe)) && TerminateProcess(process, 0).is_ok() {
                    WaitForSingleObject(process, 3000);
                }
                let _ = CloseHandle(process);
            }
            more = Process32NextW(list, &mut entry);
        }
        let _ = CloseHandle(list);
    }
}

/// A running exe cannot delete itself: a hidden cmd keeps trying for a while after this process is
/// gone, then removes the folder if it is empty. Paths go by environment, so cmd never parses them.
pub(crate) fn delete_later(exe: &Path) -> Result<(), String> {
    let dir = exe.parent().ok_or("no folder")?;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let system = Path::new(&root).join("System32");
    Command::new(system.join("cmd.exe"))
        .raw_arg(concat!(
            r#"/d /c "(for /l %i in (1,1,20) do @if exist "%OB_EXE%" ("%OB_PING%" -n 2 127.0.0.1 >nul "#,
            r#"& del /f /q "%OB_EXE%")) & rmdir "%OB_DIR%"""#
        ))
        .env("OB_EXE", exe)
        .env("OB_DIR", dir)
        .env("OB_PING", system.join("ping.exe"))
        .current_dir(&system) // a process inside the folder would keep it from being removed
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// --- install and uninstall ---

pub(crate) fn install_at(l: &Layout, desktop_shortcut: bool) -> Result<(), String> {
    if !is_current(&l.exe) {
        let this = std::env::current_exe().map_err(|e| e.to_string())?;
        std::fs::create_dir_all(l.dir()).map_err(|e| e.to_string())?;
        let new = new_file(&l.exe);
        std::fs::copy(this, &new).map_err(|e| e.to_string())?;
        stop_others(&l.exe);
        update::swap(&l.exe, &new)?;
        let _ = remove_file(&old_file(&l.exe));
    }
    // the uninstall entry first: if a later step fails, the user can still remove the rest
    let (key, exe) = (&l.uninstall_key, l.exe.display());
    set_text(key, "DisplayName", APP_NAME)?;
    set_text(key, "DisplayVersion", update::current())?;
    set_text(key, "DisplayIcon", &format!("\"{exe}\",0"))?;
    set_text(key, "Publisher", "edsuuu")?;
    set_text(key, "InstallLocation", &l.dir().display().to_string())?;
    set_text(key, "UninstallString", &format!("\"{exe}\" --uninstall"))?;
    set_number(key, "NoModify", 1)?;
    set_number(key, "NoRepair", 1)?;
    create_shortcut(&l.start_menu, &l.exe)?;
    if desktop_shortcut {
        create_shortcut(&l.desktop, &l.exe)?;
    }
    set_autostart_at(l, true)
}

pub(crate) fn uninstall_at(l: &Layout) -> Result<(), String> {
    stop_others(&l.exe);
    set_autostart_at(l, false)?;
    for file in [&l.start_menu, &l.desktop, &new_file(&l.exe), &old_file(&l.exe)] {
        remove_file(file)?;
    }
    if is_current(&l.exe) {
        delete_later(&l.exe)?;
    } else {
        remove_file(&l.exe)?;
        let _ = std::fs::remove_dir(l.dir()); // stays if the user keeps something there
    }
    delete_key(&l.uninstall_key) // last: after a failure it can be tried again
}

pub(crate) fn autostart_at(l: &Layout) -> bool {
    get_text(&l.run_key, APP_NAME).is_some()
}

pub(crate) fn set_autostart_at(l: &Layout, on: bool) -> Result<(), String> {
    if !on {
        let (key, name) = (HSTRING::from(&l.run_key), HSTRING::from(APP_NAME));
        return check_removed(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &name) });
    }
    if !l.exe.is_file() {
        return Err(format!("{APP_NAME} is not installed"));
    }
    set_text(&l.run_key, APP_NAME, &format!("\"{}\"", l.exe.display()))
}

/// Whether this exe runs from the install folder.
pub fn is_installed() -> bool {
    Layout::real().is_ok_and(|l| is_current(&l.exe))
}

/// Also over an older copy, running or not.
pub fn install(desktop_shortcut: bool) -> Result<(), String> {
    install_at(&Layout::real()?, desktop_shortcut)
}

/// Starts the installed copy with its panel open and exits this one.
pub fn relaunch_installed() -> ! {
    let started = Layout::real().is_ok_and(|l| Command::new(&l.exe).arg("--open").current_dir(l.dir()).spawn().is_ok());
    std::process::exit(if started { 0 } else { 1 })
}

/// `--uninstall`: the process exit code.
pub fn uninstall() -> i32 {
    match Layout::real().and_then(|l| uninstall_at(&l)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("[uninstall] {e}");
            1
        }
    }
}

pub fn autostart() -> bool {
    Layout::real().is_ok_and(|l| autostart_at(&l))
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    set_autostart_at(&Layout::real()?, on)
}

/// After an update: the version shown in Installed apps.
pub(crate) fn sync_version() {
    if let Ok(l) = Layout::real()
        && get_text(&l.uninstall_key, "DisplayVersion").is_some()
    {
        let _ = set_text(&l.uninstall_key, "DisplayVersion", update::current());
    }
}
