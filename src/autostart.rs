//! Makes a perfectly normal Steam start sufficient.
//! That takes two things: Omnivapor starts with Windows, and Steam opens its debug interface by itself.
use std::path::{Path, PathBuf};

#[cfg(windows)]
const NAME: &str = "Omnivapor";
const MARKER: &str = ".cef-enable-remote-debugging";

/// Fixed location, so that autostart does not depend on the download folder.
pub fn installed_exe() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    Some(base.join("Programs").join("Omnivapor").join("omnivapor.exe"))
}

#[cfg(windows)]
fn run_key() -> std::io::Result<winreg::RegKey> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    Ok(RegKey::predef(HKEY_CURRENT_USER).create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run")?.0)
}

fn entered() -> bool {
    #[cfg(windows)]
    return run_key().is_ok_and(|k| k.get_value::<String, _>(NAME).is_ok());
    #[cfg(not(windows))]
    false
}

pub fn enabled(steam: &Path) -> bool {
    entered() && steam.join(MARKER).exists()
}

pub fn enable(steam: &Path) -> Result<(), String> {
    let marker = steam.join(MARKER);
    if !marker.exists() {
        std::fs::write(&marker, b"").map_err(|e| t!("Steam folder is not writable: {}", e))?;
    }
    #[cfg(windows)]
    {
        let exe = installed_exe().ok_or(t!("LOCALAPPDATA is missing"))?;
        run_key()
            .and_then(|k| k.set_value(NAME, &format!("\"{}\" --background", exe.display())))
            .map_err(|e| t!("Autostart could not be set up: {}", e))?;
    }
    Ok(())
}

/// Puts the marker back if autostart is set up but the marker is missing.
pub fn repair(steam: &Path) -> bool {
    let marker = steam.join(MARKER);
    // Another theme loader deletes the file on every start. While it is active, the two would keep undoing each other.
    entered() && !marker.exists() && crate::steam::other_loader(steam) != crate::steam::OtherLoader::Active && std::fs::write(marker, b"").is_ok()
}

pub fn disable(steam: &Path) -> Result<(), String> {
    #[cfg(windows)]
    if let Ok(k) = run_key() {
        let _ = k.delete_value(NAME);
    }
    match std::fs::remove_file(steam.join(MARKER)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(t!("{} could not be deleted: {}", MARKER, e)),
        _ => Ok(()),
    }
}

/// Copies the running program to its fixed location. The background program has to be stopped first.
pub fn install() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let to = installed_exe().ok_or(t!("LOCALAPPDATA is missing"))?;
    if !same(&me, &to) {
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        // Copy next to it first, so that autostart never points to half a file.
        let tmp = to.with_extension("new");
        std::fs::copy(&me, &tmp).and_then(|_| std::fs::rename(&tmp, &to)).map_err(|e| t!("Copying to {} failed: {}", to.display(), e))?;
    }
    Ok(to)
}

/// The version of the installed copy, which the copy itself cannot be asked for.
fn version_file() -> Option<PathBuf> {
    Some(installed_exe()?.with_file_name("version.txt"))
}

pub fn remember_version() {
    if let Some(f) = version_file() {
        let _ = std::fs::write(f, env!("CARGO_PKG_VERSION"));
    }
}

/// Is the installed copy newer than this program? Then an old download must not replace it.
pub fn installed_is_newer() -> bool {
    let known = version_file().and_then(|f| std::fs::read_to_string(f).ok());
    installed_exe().is_some_and(|e| e.is_file()) && known.is_some_and(|v| crate::update::is_newer(&v, env!("CARGO_PKG_VERSION")))
}

/// Same path or same content.
pub fn same(a: &Path, b: &Path) -> bool {
    if a.canonicalize().ok().is_some_and(|x| b.canonicalize().ok() == Some(x)) {
        return true;
    }
    matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
}
