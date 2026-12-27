//! Richtet ein, dass ein ganz normaler Steam-Start genügt.
//! Dazu gehören zwei Dinge: Omnivapor startet mit Windows, und Steam öffnet seine Debug-Schnittstelle von selbst.
use std::path::{Path, PathBuf};

#[cfg(windows)]
const NAME: &str = "Omnivapor";
#[cfg(windows)]
const OLD_NAME: &str = "Sidecar";
const MARKER: &str = ".cef-enable-remote-debugging";

/// Fester Platz, damit der Autostart nicht am Download-Ordner hängt.
pub fn installed_exe() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    Some(base.join("Programs").join("Omnivapor").join("omnivapor.exe"))
}

#[cfg(windows)]
fn run_key() -> std::io::Result<winreg::RegKey> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    Ok(RegKey::predef(HKEY_CURRENT_USER).create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run")?.0)
}

/// Auch ein Eintrag aus der Zeit als „Sidecar“ zählt. `enable` ersetzt ihn.
fn entered() -> bool {
    #[cfg(windows)]
    return run_key().is_ok_and(|k| [NAME, OLD_NAME].iter().any(|n| k.get_value::<String, _>(n).is_ok()));
    #[cfg(not(windows))]
    false
}

pub fn enabled(steam: &Path) -> bool {
    entered() && steam.join(MARKER).exists()
}

pub fn enable(steam: &Path) -> Result<(), String> {
    let marker = steam.join(MARKER);
    if !marker.exists() {
        std::fs::write(&marker, b"").map_err(|e| format!("Steam-Ordner nicht beschreibbar: {e}"))?;
    }
    #[cfg(windows)]
    {
        let exe = installed_exe().ok_or("LOCALAPPDATA fehlt")?;
        run_key()
            .and_then(|k| {
                k.set_value(NAME, &format!("\"{}\" --hintergrund", exe.display()))?;
                let _ = k.delete_value(OLD_NAME);
                Ok(())
            })
            .map_err(|e| format!("Autostart ließ sich nicht eintragen: {e}"))?;
    }
    Ok(())
}

/// Legt die Markierung neu an, wenn der Autostart eingerichtet ist, sie aber fehlt.
pub fn repair(steam: &Path) -> bool {
    let marker = steam.join(MARKER);
    // Millennium löscht die Datei bei jedem Start. Solange es aktiv ist, wäre das ein Hin und Her.
    entered() && !marker.exists() && crate::steam::millennium(steam) != crate::steam::Millennium::Active && std::fs::write(marker, b"").is_ok()
}

pub fn disable(steam: &Path) -> Result<(), String> {
    #[cfg(windows)]
    if let Ok(k) = run_key() {
        let _ = k.delete_value(NAME);
        let _ = k.delete_value(OLD_NAME);
    }
    match std::fs::remove_file(steam.join(MARKER)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{MARKER} ließ sich nicht löschen: {e}")),
        _ => Ok(()),
    }
}

/// Kopiert das laufende Programm an seinen festen Platz. Das Hintergrundprogramm muss vorher beendet sein.
pub fn install() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let to = installed_exe().ok_or("LOCALAPPDATA fehlt")?;
    if !same(&me, &to) {
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        // Erst daneben kopieren, damit nie eine halbe Datei im Autostart steht.
        let tmp = to.with_extension("neu");
        std::fs::copy(&me, &tmp).and_then(|_| std::fs::rename(&tmp, &to)).map_err(|e| format!("Kopieren nach {} fehlgeschlagen: {e}", to.display()))?;
    }
    Ok(to)
}

/// Gleicher Pfad oder gleicher Inhalt.
pub fn same(a: &Path, b: &Path) -> bool {
    if a.canonicalize().ok().is_some_and(|x| b.canonicalize().ok() == Some(x)) {
        return true;
    }
    matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
}
