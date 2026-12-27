//! Findet, startet und beendet Steam. Verändert Steam-Dateien nur auf ausdrücklichen Klick.
use std::path::{Path, PathBuf};
use std::process::Command;

const PROXY: &str = "wsock32.dll";
const PAUSED: &str = "wsock32.dll.omnivapor-pausiert";
/// Name aus der Zeit als „Sidecar“.
const PAUSED_OLD: &str = "wsock32.dll.sidecar-pausiert";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Millennium {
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

/// Läuft gerade ein Spiel? Dann darf Steam nicht neu gestartet werden.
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
        .map_err(|e| format!("Steam ließ sich nicht starten: {e}"))
}

pub fn shutdown(dir: &Path) -> Result<(), String> {
    Command::new(dir.join("steam.exe"))
        .arg("-shutdown")
        .current_dir(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Steam ließ sich nicht beenden: {e}"))
}

pub fn ui_build(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("steamui").join("changelist.txt")).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn is_millennium_proxy(p: &Path) -> bool {
    std::fs::read(p).is_ok_and(|b| {
        let has = |n: &[u8]| b.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
        has(b"millennium") || has(b"m\0i\0l\0l\0e\0n\0n\0i\0u\0m")
    })
}

pub fn millennium(dir: &Path) -> Millennium {
    if is_millennium_proxy(&dir.join(PROXY)) {
        Millennium::Active
    } else if [PAUSED, PAUSED_OLD].iter().any(|p| dir.join(p).is_file()) {
        Millennium::Paused
    } else {
        Millennium::Absent
    }
}

/// Pausiert Millennium durch Umbenennen seiner Ladedatei. Themes und Einstellungen bleiben liegen.
pub fn pause_millennium(dir: &Path, pause: bool) -> Result<(), String> {
    let (from, to) = if pause {
        (PROXY, PAUSED)
    } else if dir.join(PAUSED).is_file() {
        (PAUSED, PROXY)
    } else {
        (PAUSED_OLD, PROXY)
    };
    let to = dir.join(to);
    if to.exists() {
        if !pause {
            return Err(format!("{PROXY} ist schon vorhanden, Millennium wurde offenbar neu installiert."));
        }
        // Eine alte pausierte Fassung nicht überschreiben, sondern beiseitelegen.
        let mut n = 1;
        while dir.join(format!("{PAUSED}.{n}")).exists() {
            n += 1;
        }
        std::fs::rename(&to, dir.join(format!("{PAUSED}.{n}"))).map_err(|e| e.to_string())?;
    }
    std::fs::rename(dir.join(from), to).map_err(|e| format!("Millennium ließ sich nicht umschalten: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn millennium_pausieren_und_zurueck() {
        let d = std::env::temp_dir().join(format!("sidecar-steam-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(millennium(&d), Millennium::Absent);
        std::fs::write(d.join(PROXY), b"fremde dll").unwrap();
        assert_eq!(millennium(&d), Millennium::Absent);
        std::fs::write(d.join(PROXY), b"xx lib\\Millennium.dll xx").unwrap();
        assert_eq!(millennium(&d), Millennium::Active);
        pause_millennium(&d, true).unwrap();
        assert_eq!(millennium(&d), Millennium::Paused);
        pause_millennium(&d, false).unwrap();
        assert_eq!(millennium(&d), Millennium::Active);
        // Von Sidecar pausiert.
        std::fs::rename(d.join(PROXY), d.join(PAUSED_OLD)).unwrap();
        assert_eq!(millennium(&d), Millennium::Paused);
        pause_millennium(&d, false).unwrap();
        assert_eq!(millennium(&d), Millennium::Active);
        std::fs::remove_dir_all(d).unwrap();
    }
}
