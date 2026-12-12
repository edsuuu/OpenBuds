//! Builds install and update on their own and tests them in a temp folder, with a throwaway
//! registry key: nothing is really installed.
#![allow(dead_code)]
#[path = "../src/device.rs"]
mod device;
#[path = "../src/install.rs"]
mod install;
#[path = "../src/update.rs"]
mod update;

fn main() {
    println!("run: cargo test --example install");
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::Duration;

    use crate::install::*;
    use crate::update::*;

    const KEY: &str = r"Software\OpenBudsTest";

    /// Its own temp folder, removed at the end.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Temp {
            let dir = std::env::temp_dir().join(format!("openbuds-test-{name}-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Temp(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct TestKeys;

    impl Drop for TestKeys {
        fn drop(&mut self) {
            for key in [format!(r"{KEY}\Run"), format!(r"{KEY}\Uninstall"), KEY.to_string()] {
                let _ = delete_key(&key);
            }
        }
    }

    #[test]
    fn compares_versions() {
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("0.10.0", "0.9.0"));
        assert!(newer("0.1.0.1", "0.1.0"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("1.0.0", "1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
    }

    #[test]
    fn reads_the_redirect() {
        let page = "https://github.com/edsuuu/OpenBuds/releases";
        let found = format!("HTTP/2 302\r\nlocation: {page}/tag/v0.4.0\r\n\r\nHTTP/2 200\r\n");
        assert_eq!(version_in(&found), Ok(Some("0.4.0".into())));
        let renamed = format!("HTTP/2 301\r\nLocation: {page}/latest\r\n\r\n{found}");
        assert_eq!(version_in(&renamed), Ok(Some("0.4.0".into())));
        assert_eq!(version_in(&format!("HTTP/2 302\r\nlocation: {page}\r\n")), Ok(None));
        assert_eq!(version_in(&format!("HTTP/2 302\r\nlocation: {page}/tag/v1/../../x\r\n")), Ok(None));
        assert!(version_in("HTTP/2 404\r\n\r\n").is_err()); // the repository does not exist
        assert!(version_in("").is_err());
    }

    #[test]
    fn checks_the_download() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256(b"abc").unwrap(), abc);
        assert!(verify(b"abc", abc).is_err()); // right hash, not a program

        let exe = fs::read(std::env::current_exe().unwrap()).unwrap();
        let sum = sha256(&exe).unwrap();
        assert_eq!(verify(&exe, &format!("{}  OpenBuds.exe\r\n", sum.to_uppercase())), Ok(()));
        assert!(verify(&exe, abc).is_err());
        assert!(verify(&exe, "").is_err());
        assert!(verify(&exe[..exe.len() - 1], &sum).is_err());
    }

    #[test]
    fn swaps_and_rolls_back() {
        let tmp = Temp::new("swap");
        let exe = tmp.0.join("OpenBuds.exe");
        let new = new_file(&exe);
        fs::write(&exe, "1").unwrap();
        assert!(swap(&exe, &new).is_err()); // nothing to put in place
        assert_eq!(fs::read_to_string(&exe).unwrap(), "1");
        assert!(!old_file(&exe).exists());

        fs::write(&new, "2").unwrap();
        fs::write(old_file(&exe), "0").unwrap(); // left by an earlier update
        swap(&exe, &new).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "2");
        assert_eq!(fs::read_to_string(old_file(&exe)).unwrap(), "1");
        assert!(!new.exists());
    }

    #[test]
    fn remembers_auto() {
        let tmp = Temp::new("auto");
        let file = tmp.0.join("OpenBuds").join("update.toml");
        assert!(auto_in(&file));
        set_auto_in(&file, false);
        assert!(!auto_in(&file));
        set_auto_in(&file, true);
        assert!(auto_in(&file));
        fs::write(&file, "broken =").unwrap();
        assert!(auto_in(&file));
    }

    #[test]
    fn a_loose_copy_never_updates_itself() {
        assert!(!is_installed() && !can_install());
    }

    /// Not a test: the body of the copy that stays running in `installs_and_uninstalls`.
    #[test]
    #[ignore]
    fn stay_running() {
        std::thread::sleep(Duration::from_secs(30));
    }

    #[test]
    fn installs_and_uninstalls() {
        let tmp = Temp::new("install & co"); // a space and a cmd operator in the path
        let _keys = TestKeys;
        let l = Layout {
            exe: tmp.0.join("app").join("OpenBuds.exe"),
            start_menu: tmp.0.join("start.lnk"),
            desktop: tmp.0.join("desktop.lnk"),
            run_key: format!(r"{KEY}\Run"),
            uninstall_key: format!(r"{KEY}\Uninstall"),
        };
        assert!(set_autostart_at(&l, true).is_err()); // not installed yet

        install_at(&l, false).unwrap();
        assert!(l.exe.is_file() && l.start_menu.is_file() && !l.desktop.exists());
        assert!(autostart_at(&l));
        assert_eq!(get_text(&l.uninstall_key, "DisplayVersion").as_deref(), Some(current()));
        let command = format!("\"{}\" --uninstall", l.exe.display());
        assert_eq!(get_text(&l.uninstall_key, "UninstallString"), Some(command));
        set_autostart_at(&l, false).unwrap();
        assert!(!autostart_at(&l));

        // an update swaps the exe while it runs; the running one is then only renamed
        let run = || Command::new(&l.exe).args(["stay_running", "--ignored"]).spawn().unwrap();
        let mut running = run();
        std::thread::sleep(Duration::from_millis(300));
        fs::copy(&l.exe, new_file(&l.exe)).unwrap();
        swap(&l.exe, &new_file(&l.exe)).unwrap();
        assert!(l.exe.is_file() && running.try_wait().unwrap().is_none());
        running.kill().unwrap();
        running.wait().unwrap();

        // installing over a running copy ends it
        let mut running = run();
        std::thread::sleep(Duration::from_millis(300));
        install_at(&l, true).unwrap();
        assert!(running.try_wait().unwrap().is_some());
        assert!(l.desktop.is_file() && !old_file(&l.exe).exists() && !new_file(&l.exe).exists());

        let mut running = run();
        std::thread::sleep(Duration::from_millis(300));
        let kept = l.exe.with_file_name("mine.txt");
        fs::write(&kept, "").unwrap();
        uninstall_at(&l).unwrap();
        assert!(running.try_wait().unwrap().is_some());
        assert!(!l.exe.exists() && !l.start_menu.exists() && !l.desktop.exists() && kept.exists());
        assert!(!autostart_at(&l) && get_text(&l.uninstall_key, "DisplayName").is_none());
        uninstall_at(&l).unwrap(); // again: nothing left to do
    }

    #[test]
    fn deletes_itself_later() {
        let tmp = Temp::new("later & co");
        let dir = tmp.0.join("app");
        let exe = dir.join("OpenBuds.exe");
        fs::create_dir_all(&dir).unwrap();
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let mut running = Command::new(&exe).args(["stay_running", "--ignored"]).spawn().unwrap();
        delete_later(&exe).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        assert!(exe.exists()); // still running: it cannot go yet
        running.kill().unwrap();
        running.wait().unwrap();
        for _ in 0..50 {
            if !dir.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("{} is still there", dir.display());
    }
}
