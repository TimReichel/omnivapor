//! Finds, starts and quits Steam. Only changes Steam's files after an explicit click.
use std::path::{Path, PathBuf};
use std::process::Command;

const PROXY: &str = "wsock32.dll";
const PAUSED: &str = "wsock32.dll.omnivapor-paused";

/// The paused DLL, also under the names that earlier versions gave it.
fn paused(dir: &Path) -> Option<PathBuf> {
    std::iter::once(PAUSED).chain(crate::migrate::PAUSED).map(|n| dir.join(n)).find(|p| p.is_file())
}

/// State of another theme loader that hooks into Steam through a DLL. It and Omnivapor cannot run at the same time.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum OtherLoader {
    Absent,
    Active,
    Paused,
}

#[cfg(windows)]
fn reg<T: winreg::types::FromRegValue>(name: &str) -> Option<T> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Valve\\Steam").ok()?.get_value(name).ok()
}

pub fn find() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(p) = reg::<String>("SteamPath") {
            let p = PathBuf::from(p.replace('/', "\\"));
            if p.join("steam.exe").is_file() {
                return Some(p);
            }
        }
        let p = PathBuf::from("C:\\Program Files (x86)\\Steam");
        if p.join("steam.exe").is_file() {
            return Some(p);
        }
    }
    None
}

/// Is a game running? Then Steam must not be restarted.
pub fn game_running() -> bool {
    #[cfg(windows)]
    {
        return reg::<u32>("RunningAppID").unwrap_or(0) != 0;
    }
    #[cfg(not(windows))]
    false
}

pub fn running() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        return Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq steam.exe", "/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("\"steam.exe\""));
    }
    #[cfg(not(windows))]
    false
}

pub fn start(dir: &Path) -> Result<(), String> {
    Command::new(dir.join("steam.exe"))
        .arg("-cef-enable-debugging")
        .current_dir(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| t!("Steam could not be started: {}", e))
}

pub fn shutdown(dir: &Path) -> Result<(), String> {
    Command::new(dir.join("steam.exe"))
        .arg("-shutdown")
        .current_dir(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| t!("Steam could not be quit: {}", e))
}

pub fn ui_build(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("steamui").join("changelist.txt")).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn is_loader(p: &Path) -> bool {
    std::fs::read(p).is_ok_and(|b| {
        let has = |n: &[u8]| b.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
        has(b"millennium") || has(b"m\0i\0l\0l\0e\0n\0n\0i\0u\0m")
    })
}

pub fn other_loader(dir: &Path) -> OtherLoader {
    if is_loader(&dir.join(PROXY)) {
        OtherLoader::Active
    } else if paused(dir).is_some() {
        OtherLoader::Paused
    } else {
        OtherLoader::Absent
    }
}

/// Pauses the other loader by renaming its DLL. Its themes and settings stay in place.
pub fn pause_other(dir: &Path, pause: bool) -> Result<(), String> {
    let (from, to) = if pause { (dir.join(PROXY), dir.join(PAUSED)) } else { (paused(dir).unwrap_or_default(), dir.join(PROXY)) };
    if to.exists() {
        if !pause {
            return Err(t!("{} already exists, the other theme loader seems to have been installed again.", PROXY));
        }
        // Do not overwrite an older paused copy, move it aside.
        let mut n = 1;
        while dir.join(format!("{PAUSED}.{n}")).exists() {
            n += 1;
        }
        std::fs::rename(&to, dir.join(format!("{PAUSED}.{n}"))).map_err(|e| e.to_string())?;
    }
    std::fs::rename(from, to).map_err(|e| t!("The other theme loader could not be switched: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pauses_the_other_loader_and_brings_it_back() {
        let d = std::env::temp_dir().join(format!("sidecar-steam-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(other_loader(&d), OtherLoader::Absent);
        std::fs::write(d.join(PROXY), b"unrelated dll").unwrap();
        assert_eq!(other_loader(&d), OtherLoader::Absent);
        std::fs::write(d.join(PROXY), b"xx lib\\Millennium.dll xx").unwrap();
        assert_eq!(other_loader(&d), OtherLoader::Active);
        pause_other(&d, true).unwrap();
        assert_eq!(other_loader(&d), OtherLoader::Paused);
        pause_other(&d, false).unwrap();
        assert_eq!(other_loader(&d), OtherLoader::Active);
        // Paused by an earlier version.
        std::fs::rename(d.join(PROXY), d.join(crate::migrate::PAUSED[1])).unwrap();
        assert_eq!(other_loader(&d), OtherLoader::Paused);
        pause_other(&d, false).unwrap();
        assert_eq!(other_loader(&d), OtherLoader::Active);
        std::fs::remove_dir_all(d).unwrap();
    }
}
