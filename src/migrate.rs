//! Versions up to 0.8 used German names for files and arguments. This brings their data along.
//! The old files stay, so that version 0.8 still finds everything if it has to come back after a failed update.
use crate::background;
use std::path::Path;
use std::time::{Duration, Instant};

/// Arguments that version 0.8 passes on or has entered for autostart.
pub const NOTE: &str = "--meldung";
pub const BACKGROUND: &str = "--hintergrund";
/// Held by the background program of version 0.8. Ours holds it as well.
pub const LOCK: &str = "hintergrund.lock";
/// Earlier names of the paused DLL of another theme loader.
pub const PAUSED: [&str; 2] = ["wsock32.dll.omnivapor-pausiert", "wsock32.dll.sidecar-pausiert"];

const FILES: [(&str, &str); 3] = [("plugin-daten", "plugin-data"), ("steam-klassen.txt", "steam-classes.txt"), ("umbenannt.txt", "renamed.txt")];

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if !from.is_dir() {
        return std::fs::copy(from, to).map(|_| ());
    }
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        copy(&e.path(), &to.join(e.file_name()))?;
    }
    Ok(())
}

pub fn run(dir: &Path) -> Result<(), String> {
    let todo: Vec<_> = FILES.iter().filter(|(old, new)| dir.join(old).exists() && !dir.join(new).exists()).collect();
    // The old background program has to be gone, only then are all plugin data written.
    let old_runs = || dir.join(LOCK).is_file() && !background::is_running(dir) && background::lock(dir, LOCK).is_none();
    if old_runs() {
        let _ = std::fs::write(dir.join("stop"), b"");
        let end = Instant::now() + Duration::from_secs(8);
        while old_runs() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = std::fs::remove_file(dir.join("stop"));
    }
    for (old, new) in todo {
        // Copy next to it first, so that half a folder never counts as finished.
        let tmp = dir.join(format!("{new}.{}.tmp", std::process::id()));
        let r = copy(&dir.join(old), &tmp).and_then(|_| std::fs::rename(&tmp, dir.join(new)));
        if let Err(e) = r {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(t!("The data of the previous version could not be taken over: {}", e));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_of_the_previous_version_comes_along_once() {
        let d = std::env::temp_dir().join(format!("omnivapor-migrate-{}", std::process::id()));
        std::fs::create_dir_all(d.join("plugin-daten")).unwrap();
        let note = |n: &str| std::fs::read_to_string(d.join(n).join("backlog.json")).unwrap();
        std::fs::write(d.join("plugin-daten/backlog.json"), "note").unwrap();
        std::fs::write(d.join("umbenannt.txt"), "a b").unwrap();
        run(&d).unwrap();
        assert_eq!(note("plugin-data"), "note");
        assert_eq!(std::fs::read_to_string(d.join("renamed.txt")).unwrap(), "a b");
        // Later changes are never overwritten, and the old data stay.
        std::fs::write(d.join("plugin-data/backlog.json"), "newer").unwrap();
        run(&d).unwrap();
        assert_eq!((note("plugin-data"), note("plugin-daten")), ("newer".into(), "note".into()));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 4);
        std::fs::remove_dir_all(d).unwrap();
    }
}
