//! One-click updates. A new version comes from the releases on GitHub or lies in a folder `update` together with
//! `update.json`. The window offers it and swaps the program after a click. If the new version does not start, the old one comes back.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    pub notes: String,
    sha256: String,
    /// Empty while the version only exists on the internet.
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

pub fn is_newer(a: &str, b: &str) -> bool {
    number(a) > number(b)
}

fn number(v: &str) -> Option<[u32; 3]> {
    let mut p = v.trim().split('.').map(|n| n.parse().ok());
    let out = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(out)
}

fn downloads(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads").join(name))
}

/// Folders that may hold a new version.
fn dirs() -> Vec<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from));
    downloads("Omnivapor").into_iter().chain(beside).map(|d| d.join("update")).collect()
}

/// Finds the newest version that is newer than the running one.
pub fn find() -> Option<Update> {
    newest(&dirs(), env!("CARGO_PKG_VERSION"))
}

/// Downloads a file from a release.
fn get(path: &str, limit: u64) -> Result<Vec<u8>, String> {
    fetch(&format!("{}/releases/{path}", env!("CARGO_PKG_REPOSITORY")), limit)
}

pub fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    use ureq::tls::{RootCerts, TlsConfig};
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(600)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .user_agent("Omnivapor")
        .build()
        .new_agent();
    let mut r = agent.get(url).call().map_err(|e| e.to_string())?;
    r.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| e.to_string())
}

/// Asks for the latest release. Returns nothing without a network or a newer version.
pub fn online() -> Option<Update> {
    let raw = get("latest/download/update.json", 64 * 1024).ok()?;
    parse(&String::from_utf8_lossy(&raw), env!("CARGO_PKG_VERSION"))
}

/// Downloads the offered version into a folder of its own and checks it.
pub fn download(u: &Update, dir: &Path) -> Result<Update, String> {
    let data = get(&format!("download/v{}/omnivapor.exe", u.version), 200 * 1024 * 1024)
        .map_err(|e| t!("The update could not be downloaded: {}", e))?;
    if sum(&data) != u.sha256 {
        return Err(t!("The update is incomplete or damaged. Nothing was changed.").into());
    }
    let exe = dir.join("omnivapor.exe");
    std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&exe, data)).map_err(|e| t!("The update could not be saved: {}", e))?;
    Ok(Update { exe, ..u.clone() })
}

/// Time between two searches on the internet.
pub const PAUSE: Duration = Duration::from_secs(24 * 3600);

fn sum(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Reads `update.json` if it names a version newer than `current`.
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

/// Brings the old version back.
fn restore(targets: &[PathBuf]) {
    for t in targets {
        let old = beside(t, "omnivapor-old.exe");
        // Windows allows renaming a running file, but not deleting it.
        let _ = std::fs::rename(t, beside(t, "omnivapor-broken.exe"));
        let _ = std::fs::rename(old, t);
    }
}

/// Swaps all copies of the program. If one fails, the old version stays everywhere.
fn replace(u: &Update, targets: &[PathBuf]) -> Result<(), String> {
    let data = std::fs::read(&u.exe).map_err(|e| t!("The update cannot be read: {}", e))?;
    if sum(&data) != u.sha256 {
        return Err(t!("The update is incomplete or damaged. Nothing was changed.").into());
    }
    for (i, t) in targets.iter().enumerate() {
        let new = beside(t, "omnivapor-new.exe");
        let old = beside(t, "omnivapor-old.exe");
        let written = std::fs::write(&new, &data).and_then(|_| std::fs::rename(t, &old));
        let done = written.and_then(|_| std::fs::rename(&new, t).inspect_err(|_| {
            let _ = std::fs::rename(&old, t);
        }));
        if let Err(e) = done {
            let _ = std::fs::remove_file(&new);
            restore(&targets[..i]);
            return Err(t!("The update could not be installed, the old version stays: {}", e));
        }
    }
    Ok(())
}

/// Installs the update and restarts the window. The background program has to be stopped first.
pub fn apply(u: &Update, a: &crate::Args) {
    let Ok(me) = std::env::current_exe() else { return };
    let open = |note: &str| {
        let mut c = crate::window_command(&me, a);
        if !note.is_empty() {
            c.arg("--note").arg(note);
        }
        c.spawn()
    };
    // Anyone who still opens the file under its name before 0.8 should get the same version.
    let old = downloads("Sidecar").map(|d| d.join("sidecar.exe"));
    // The other copies too, otherwise one of them would bring the old version back later.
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
    let failed = match open(&t!("Update to {} is installed.", u.version)) {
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
        let _ = open(&t!("Version {} does not start. The previous version keeps running.", u.version));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_versions_are_offered() {
        let raw = r#"{"version":"0.8.0","sha256":"AB","notes":"n"}"#;
        let u = parse(raw, "0.7.9").unwrap();
        assert!(u.is_online());
        assert_eq!(u.sha256, "ab");
        assert_eq!(parse(raw, "0.8.0"), None);
        assert_eq!(parse("<html>not found</html>", "0.1.0"), None);
        assert!(!u.newer_than(&u) && parse(r#"{"version":"0.10.0","sha256":""}"#, "0.7.9").unwrap().newer_than(&u));
    }

    #[test]
    fn update_is_checked_swapped_and_undone() {
        let t = std::env::temp_dir().join(format!("omnivapor-update-{}", std::process::id()));
        let (up, a, b) = (t.join("update"), t.join("a"), t.join("b"));
        for d in [&up, &a, &b] {
            std::fs::create_dir_all(d).unwrap();
        }
        let sum = "00";
        let real: String = Sha256::digest(b"new").iter().map(|x| format!("{x:02x}")).collect();
        let write = |version: &str, sum: &str| std::fs::write(up.join("update.json"), format!("\u{feff}{{\"version\":\"{version}\",\"sha256\":\"{sum}\"}}")).unwrap();
        write("0.10.0", sum);
        assert_eq!(newest(&[up.clone()], "0.9.0"), None, "no offer without the program file");
        std::fs::write(up.join("omnivapor.exe"), "new").unwrap();
        let bad = newest(&[up.clone()], "0.9.0").unwrap();
        assert_eq!(newest(&[up.clone()], "0.10.0"), None);
        write("1.x", &real);
        assert_eq!(newest(&[up.clone()], "0.9.0"), None);

        let targets = [a.join("omnivapor.exe"), b.join("omnivapor.exe")];
        let read = || targets.iter().map(|x| std::fs::read_to_string(x).unwrap()).collect::<Vec<_>>();
        targets.iter().for_each(|x| std::fs::write(x, "old").unwrap());
        assert!(replace(&bad, &targets).unwrap_err().eq(t!("The update is incomplete or damaged. Nothing was changed.")));
        assert_eq!(read(), ["old", "old"]);

        write("0.10.0", &real);
        let good = newest(&[up.clone()], "0.9.0").unwrap();
        replace(&good, &targets).unwrap();
        assert_eq!(read(), ["new", "new"]);
        restore(&targets);
        assert_eq!(read(), ["old", "old"]);

        // If the second copy cannot be swapped, the first one stays old as well.
        let gone = [targets[0].clone(), t.join("missing").join("omnivapor.exe")];
        assert!(replace(&good, &gone).is_err());
        assert_eq!(read(), ["old", "old"]);
        std::fs::remove_dir_all(t).unwrap();
    }
}
