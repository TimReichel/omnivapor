//! Updates per Klick. Eine neue Fassung kommt aus den Veröffentlichungen auf GitHub oder liegt samt `update.json` in
//! einem Ordner `update`. Das Fenster bietet sie an und tauscht das Programm nach dem Klick aus. Startet die neue Fassung nicht, kommt die alte zurück.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    pub notes: String,
    sha256: String,
    /// Leer, solange die Fassung nur im Internet liegt.
    exe: PathBuf,
}

impl Update {
    pub fn is_online(&self) -> bool {
        self.exe.as_os_str().is_empty()
    }

    pub fn newer_than(&self, other: &Update) -> bool {
        number(&self.version) > number(&other.version)
    }
}

fn number(v: &str) -> Option<[u32; 3]> {
    let mut p = v.trim().split('.').map(|n| n.parse().ok());
    let out = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(out)
}

fn downloads(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads").join(name))
}

/// Ordner, in denen eine neue Fassung liegen kann.
fn dirs() -> Vec<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from));
    downloads("Omnivapor").into_iter().chain(beside).map(|d| d.join("update")).collect()
}

/// Sucht die neueste Fassung, die neuer ist als die laufende.
pub fn find() -> Option<Update> {
    newest(&dirs(), env!("CARGO_PKG_VERSION"))
}

/// Lädt eine Datei aus einer Veröffentlichung.
fn get(path: &str, limit: u64) -> Result<Vec<u8>, String> {
    use ureq::tls::{RootCerts, TlsConfig};
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(600)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .user_agent("Omnivapor")
        .build()
        .new_agent();
    let url = format!("{}/releases/{path}", env!("CARGO_PKG_REPOSITORY"));
    let mut r = agent.get(&url).call().map_err(|e| e.to_string())?;
    r.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| e.to_string())
}

/// Fragt nach der neuesten Veröffentlichung. Ohne Netz oder ohne neuere Fassung kommt nichts zurück.
pub fn online() -> Option<Update> {
    let raw = get("latest/download/update.json", 64 * 1024).ok()?;
    parse(&String::from_utf8_lossy(&raw), env!("CARGO_PKG_VERSION"))
}

/// Lädt die angebotene Fassung in einen eigenen Ordner und prüft sie.
pub fn download(u: &Update, dir: &Path) -> Result<Update, String> {
    let data = get(&format!("download/v{}/omnivapor.exe", u.version), 200 * 1024 * 1024)
        .map_err(|e| format!("Das Update ließ sich nicht laden: {e}"))?;
    if sum(&data) != u.sha256 {
        return Err(DAMAGED.into());
    }
    let exe = dir.join("omnivapor.exe");
    std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&exe, data)).map_err(|e| format!("Das Update ließ sich nicht speichern: {e}"))?;
    Ok(Update { exe, ..u.clone() })
}

/// Abstand zwischen zwei Suchen im Internet.
pub const PAUSE: Duration = Duration::from_secs(24 * 3600);
const DAMAGED: &str = "Das Update ist unvollständig oder beschädigt. Es wurde nichts geändert.";

fn sum(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Liest `update.json`, wenn darin eine neuere Fassung als `current` steht.
fn parse(raw: &str, current: &str) -> Option<Update> {
    let v: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let u = Update {
        version: v["version"].as_str()?.trim().into(),
        notes: v["notes"].as_str().unwrap_or_default().into(),
        sha256: v["sha256"].as_str()?.to_lowercase(),
        exe: PathBuf::new(),
    };
    (number(&u.version)? > number(current)?).then_some(u)
}

fn newest(dirs: &[PathBuf], current: &str) -> Option<Update> {
    let read = |dir: &PathBuf| {
        let u = parse(&std::fs::read_to_string(dir.join("update.json")).ok()?, current)?;
        let exe = dir.join("omnivapor.exe");
        exe.is_file().then_some(Update { exe, ..u })
    };
    dirs.iter().filter_map(read).max_by_key(|u| number(&u.version))
}

fn beside(exe: &Path, name: &str) -> PathBuf {
    exe.with_file_name(name)
}

/// Bringt die alte Fassung zurück.
fn restore(targets: &[PathBuf]) {
    for t in targets {
        let old = beside(t, "omnivapor-alt.exe");
        // Eine laufende Datei lässt sich unter Windows umbenennen, aber nicht löschen.
        let _ = std::fs::rename(t, beside(t, "omnivapor-defekt.exe"));
        let _ = std::fs::rename(old, t);
    }
}

/// Tauscht alle Kopien des Programms. Schlägt eine fehl, bleibt überall die alte Fassung.
fn replace(u: &Update, targets: &[PathBuf]) -> Result<(), String> {
    let data = std::fs::read(&u.exe).map_err(|e| format!("Das Update lässt sich nicht lesen: {e}"))?;
    if sum(&data) != u.sha256 {
        return Err(DAMAGED.into());
    }
    for (i, t) in targets.iter().enumerate() {
        let new = beside(t, "omnivapor-neu.exe");
        let old = beside(t, "omnivapor-alt.exe");
        let written = std::fs::write(&new, &data).and_then(|_| std::fs::rename(t, &old));
        let done = written.and_then(|_| std::fs::rename(&new, t).inspect_err(|_| {
            let _ = std::fs::rename(&old, t);
        }));
        if let Err(e) = done {
            let _ = std::fs::remove_file(&new);
            restore(&targets[..i]);
            return Err(format!("Das Update ließ sich nicht einspielen, die alte Fassung bleibt: {e}"));
        }
    }
    Ok(())
}

/// Spielt das Update ein und startet das Fenster neu. Das Hintergrundprogramm muss vorher beendet sein.
pub fn apply(u: &Update, a: &crate::Args) {
    let Ok(me) = std::env::current_exe() else { return };
    let open = |note: &str| {
        let mut c = crate::window_command(&me, a);
        if !note.is_empty() {
            c.arg("--meldung").arg(note);
        }
        c.spawn()
    };
    // Wer noch die Datei aus der Zeit als „Sidecar“ öffnet, soll dieselbe Fassung bekommen.
    let old = downloads("Sidecar").map(|d| d.join("sidecar.exe"));
    // Auch die anderen Kopien, sonst brächte eine davon später die alte Fassung zurück.
    let mut targets = vec![me.clone()];
    for t in [crate::autostart::installed_exe(), downloads("Omnivapor").map(|d| d.join("omnivapor.exe")), old].into_iter().flatten() {
        if t.is_file() && !targets.iter().any(|x| x.canonicalize().ok() == t.canonicalize().ok()) {
            targets.push(t);
        }
    }
    if let Err(e) = replace(u, &targets) {
        let _ = open(&e);
        return;
    }
    let failed = match open(&format!("Update auf {} ist eingespielt.", u.version)) {
        Err(_) => true,
        Ok(mut child) => {
            let end = Instant::now() + Duration::from_secs(8);
            loop {
                match child.try_wait() {
                    Ok(Some(s)) => break !s.success(),
                    _ if Instant::now() > end => break false,
                    _ => std::thread::sleep(Duration::from_millis(200)),
                }
            }
        }
    };
    if failed {
        crate::background::stop(&a.config);
        restore(&targets);
        let _ = open(&format!("Version {} startet nicht. Die bisherige Fassung läuft weiter.", u.version));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nur_neuere_fassungen_werden_angeboten() {
        let raw = r#"{"version":"0.8.0","sha256":"AB","notes":"n"}"#;
        let u = parse(raw, "0.7.9").unwrap();
        assert!(u.is_online());
        assert_eq!(u.sha256, "ab");
        assert_eq!(parse(raw, "0.8.0"), None);
        assert_eq!(parse("<html>nicht gefunden</html>", "0.1.0"), None);
        assert!(!u.newer_than(&u) && parse(r#"{"version":"0.10.0","sha256":""}"#, "0.7.9").unwrap().newer_than(&u));
    }

    #[test]
    fn update_wird_geprueft_getauscht_und_zurueckgenommen() {
        let t = std::env::temp_dir().join(format!("sidecar-update-{}", std::process::id()));
        let (up, a, b) = (t.join("update"), t.join("a"), t.join("b"));
        for d in [&up, &a, &b] {
            std::fs::create_dir_all(d).unwrap();
        }
        let sum = "00";
        let real: String = Sha256::digest(b"neu").iter().map(|x| format!("{x:02x}")).collect();
        let write = |version: &str, sum: &str| std::fs::write(up.join("update.json"), format!("\u{feff}{{\"version\":\"{version}\",\"sha256\":\"{sum}\"}}")).unwrap();
        write("0.10.0", sum);
        assert_eq!(newest(&[up.clone()], "0.9.0"), None, "ohne Programmdatei kein Angebot");
        std::fs::write(up.join("omnivapor.exe"), "neu").unwrap();
        let bad = newest(&[up.clone()], "0.9.0").unwrap();
        assert_eq!(newest(&[up.clone()], "0.10.0"), None);
        write("1.x", &real);
        assert_eq!(newest(&[up.clone()], "0.9.0"), None);

        let targets = [a.join("omnivapor.exe"), b.join("omnivapor.exe")];
        let read = || targets.iter().map(|x| std::fs::read_to_string(x).unwrap()).collect::<Vec<_>>();
        targets.iter().for_each(|x| std::fs::write(x, "alt").unwrap());
        assert!(replace(&bad, &targets).unwrap_err().contains("beschädigt"));
        assert_eq!(read(), ["alt", "alt"]);

        write("0.10.0", &real);
        let good = newest(&[up.clone()], "0.9.0").unwrap();
        replace(&good, &targets).unwrap();
        assert_eq!(read(), ["neu", "neu"]);
        restore(&targets);
        assert_eq!(read(), ["alt", "alt"]);

        // Lässt sich die zweite Kopie nicht tauschen, bleibt auch die erste alt.
        let gone = [targets[0].clone(), t.join("fehlt").join("omnivapor.exe")];
        assert!(replace(&good, &gone).is_err());
        assert_eq!(read(), ["alt", "alt"]);
        std::fs::remove_dir_all(t).unwrap();
    }
}
