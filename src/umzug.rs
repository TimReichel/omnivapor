//! Bis 0.7 hieß das Programm „Sidecar“. Beim ersten Start unter dem neuen Namen kommen Einstellungen, Themes, Plugins
//! und deren Daten mit. Der alte Ordner bleibt liegen, damit auch eine zurückgeholte alte Fassung weiterläuft.
use crate::{background, Args};
use eframe::egui;
use std::path::{Path, PathBuf};

const NOTE: &str = "Sidecar heißt jetzt Omnivapor. Einstellungen, Themes und Plugins sind übernommen.";

/// Dateien, die nur für einen laufenden Prozess gelten.
const SKIP: [&str; 6] = ["hintergrund.lock", "fenster.lock", "stop", "einstellungen", "status.json", "update"];

fn base() -> PathBuf {
    std::env::var_os("APPDATA").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default()
}

/// Ordner für Einstellungen.
pub fn home() -> PathBuf {
    base().join("Omnivapor")
}

fn old_home() -> PathBuf {
    base().join("Sidecar")
}

/// Die alte Fassung gibt nach einem Update ihren eigenen Ordner mit. Ist der schon umgezogen, gilt der neue.
fn is_default(config: &Path) -> bool {
    config == home() || config == old_home()
}

fn pending(config: &Path) -> bool {
    is_default(config) && old_home().join("config.json").is_file() && !home().join("config.json").is_file()
}

fn copy(from: &Path, to: &Path, top: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let name = e.file_name();
        if top && SKIP.iter().any(|s| name == *s) {
            continue;
        }
        let (a, b) = (e.path(), to.join(&name));
        if std::fs::metadata(&a)?.is_dir() {
            copy(&a, &b, false)?;
        } else {
            std::fs::copy(&a, &b)?;
        }
    }
    Ok(())
}

/// Kopiert erst daneben, damit nie ein halber Ordner als fertig gilt.
fn move_data(from: &Path, to: &Path) -> Result<(), String> {
    let tmp = to.with_extension(format!("{}.tmp", std::process::id()));
    let r = copy(from, &tmp, true).and_then(|_| {
        // Ein leerer Ordner kann schon da sein. Einer mit Inhalt lässt sich so nicht entfernen.
        let _ = std::fs::remove_dir(to);
        std::fs::rename(&tmp, to)
    });
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    r.map_err(|e| format!("Die Einstellungen von Sidecar ließen sich nicht übernehmen: {e}"))
}

struct Probe;
impl eframe::App for Probe {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        ui.label("Omnivapor wird eingerichtet …");
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// Legt den Ordner für Einstellungen fest und zieht bei Bedarf um. `false` heißt: dieser Prozess ist fertig.
pub fn run(a: &mut Args) -> bool {
    if !pending(&a.config) {
        if a.config == old_home() && home().join("config.json").is_file() {
            a.config = home();
        }
        return true;
    }
    if !a.background && !a.check && !a.moving {
        // Nach einem Update beobachtet die alte Fassung diesen Prozess und kommt zurück, wenn er scheitert.
        // Deshalb zuerst zeigen, dass ein Fenster aufgeht, und erst danach etwas ändern.
        let size = egui::ViewportBuilder::default().with_title("Omnivapor").with_inner_size([320.0, 60.0]);
        let options = eframe::NativeOptions { viewport: size, ..Default::default() };
        let shown = eframe::run_native("Omnivapor", options, Box::new(|_| Ok(Box::new(Probe)))).is_ok();
        let next = std::env::current_exe().and_then(|me| {
            let mut c = crate::window_command(&me, a);
            if let Some(n) = &a.note {
                c.arg("--meldung").arg(n);
            }
            c.arg("--umzug").spawn()
        });
        if !shown || next.is_err() {
            std::process::exit(1);
        }
        return false;
    }
    if a.check {
        a.config = old_home();
        return true;
    }
    // Erst wenn die alte Fassung steht, sind alle Plugin-Daten geschrieben.
    let done = if background::stop(&old_home()) { move_data(&old_home(), &home()) } else { Err("Sidecar läuft noch und ließ sich nicht beenden.".into()) };
    match done {
        Ok(()) => {
            a.config = home();
            a.note = Some(NOTE.into());
        }
        // Lieber mit dem alten Ordner weiterlaufen als ohne Einstellungen. Der nächste Start versucht es wieder.
        Err(e) => {
            a.config = old_home();
            a.note = Some(e);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daten_ziehen_vollstaendig_um() {
        let d = std::env::temp_dir().join(format!("omnivapor-umzug-{}", std::process::id()));
        let (old, new) = (d.join("Sidecar"), d.join("Omnivapor"));
        std::fs::create_dir_all(old.join("plugin-daten")).unwrap();
        std::fs::create_dir_all(old.join("update")).unwrap();
        for (f, t) in [("config.json", "{}"), ("plugin-daten/backlog.json", "notiz"), ("plugin-daten/stop", "x"), ("stop", ""), ("status.json", "{}")] {
            std::fs::write(old.join(f), t).unwrap();
        }
        std::fs::create_dir_all(&new).unwrap();
        move_data(&old, &new).unwrap();
        assert_eq!(std::fs::read_to_string(new.join("plugin-daten/backlog.json")).unwrap(), "notiz");
        assert!(new.join("config.json").is_file() && new.join("plugin-daten/stop").is_file());
        assert!(!new.join("stop").exists() && !new.join("status.json").exists() && !new.join("update").exists());
        assert!(old.join("plugin-daten/backlog.json").is_file(), "der alte Ordner bleibt");
        // Vorhandene Daten werden nie überschrieben.
        std::fs::write(old.join("plugin-daten/backlog.json"), "anders").unwrap();
        assert!(move_data(&old, &new).is_err());
        assert_eq!(std::fs::read_to_string(new.join("plugin-daten/backlog.json")).unwrap(), "notiz");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        std::fs::remove_dir_all(d).unwrap();
    }
}
