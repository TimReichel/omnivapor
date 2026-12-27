//! Der dauerhafte Teil: wartet auf Steam und hält das Theme aktiv. Das Einstellungsfenster ist ein
//! eigener Prozess und spricht nur über Dateien mit ihm, damit ein Fehler dort dem Theme nichts tut.
use crate::engine::{self, Shared, State, Status};
use crate::{steam, theme, theme_dirs, Args, Config};
use serde_json::{json, Value};
use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Hält eine Datei gesperrt, solange der Prozess lebt. Nach einem Absturz gibt Windows sie von selbst frei.
pub fn lock(dir: &Path, name: &str) -> Option<File> {
    std::fs::create_dir_all(dir).ok()?;
    let f = File::options().create(true).truncate(false).write(true).open(dir.join(name)).ok()?;
    f.try_lock().ok()?;
    Some(f)
}

pub fn is_running(dir: &Path) -> bool {
    lock(dir, "hintergrund.lock").is_none()
}

pub fn start(exe: &Path, a: &Args) -> Result<(), String> {
    let mut c = std::process::Command::new(exe);
    c.arg("--hintergrund").arg("--config-dir").arg(&a.config).arg("--port").arg(a.port.to_string());
    if let Some(s) = &a.steam {
        c.arg("--steam-dir").arg(s);
    }
    c.spawn().map(|_| ()).map_err(|e| format!("Omnivapor ließ sich nicht im Hintergrund starten: {e}"))
}

/// Bittet das Hintergrundprogramm, die Einstellungsseite eines Plugins in Steam zu öffnen.
pub fn open_panel(dir: &Path, plugin: &str) -> bool {
    crate::write_atomic(&dir.join("einstellungen"), plugin.as_bytes()).is_ok()
}

/// Beendet das Hintergrundprogramm sauber, das Theme wird dabei entfernt.
pub fn stop(dir: &Path) -> bool {
    if !is_running(dir) {
        return true;
    }
    if std::fs::write(dir.join("stop"), b"").is_err() {
        return false;
    }
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end {
        if !is_running(dir) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[derive(Default, Clone)]
pub struct Report {
    pub connected: bool,
    pub foreign: bool,
    pub pages: u64,
    pub themed: u64,
    pub safe_mode: bool,
    pub log: Vec<String>,
    /// Plugins, deren Einstellungen sich öffnen lassen.
    pub panels: Vec<String>,
}

impl Report {
    pub fn read(dir: &Path) -> Option<Report> {
        let v: Value = serde_json::from_slice(&std::fs::read(dir.join("status.json")).ok()?).ok()?;
        Some(Report {
            connected: v["connected"] == true,
            foreign: v["foreign"] == true,
            pages: v["pages"].as_u64().unwrap_or(0),
            themed: v["themed"].as_u64().unwrap_or(0),
            safe_mode: v["safe_mode"] == true,
            panels: v["panels"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(String::from)).collect(),
            log: v["log"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(String::from)).collect(),
        })
    }
}

fn report(s: &Shared) -> Vec<u8> {
    let (connected, pages, themed) = match s.status {
        Status::Connected { pages, themed } => (true, pages, themed),
        _ => (false, 0, 0),
    };
    let foreign = s.status == Status::Foreign;
    json!({"connected": connected, "foreign": foreign, "pages": pages, "themed": themed, "safe_mode": s.safe_mode, "log": s.log, "panels": if connected { &s.panels[..] } else { &[] }})
        .to_string()
        .into_bytes()
}

fn apply(state: &State, a: &Args) {
    let steam = a.steam.clone().or_else(steam::find);
    let config = Config::load(&a.config, steam.as_deref());
    let (themes, bad) = theme::list(&theme_dirs(&a.config, steam.as_deref()));
    let mut s = state.lock().unwrap();
    s.theme = themes.into_iter().find(|t| t.id == config.theme);
    s.options = config.options.get(&config.theme).cloned().unwrap_or_default();
    s.scripts = config.scripts;
    let found = crate::plugin::list(&crate::plugin::dirs(&a.config, steam.as_deref()));
    s.plugins = found.into_iter().filter(|p| p.problem.is_none() && config.plugins.contains(&p.id)).collect();
    s.enabled = config.enabled;
    if s.enabled {
        s.safe_mode = false;
        s.crashes = 0;
    }
    s.steam_dir = steam;
    s.revision += 1;
    bad.into_iter().for_each(|b| s.say(b));
}

/// Steam-Updates und Aufräumprogramme können die Schnittstelle schließen. Das wird hier bemerkt.
fn watch(state: &State, closed: &mut u32) {
    let (dir, status) = {
        let s = state.lock().unwrap();
        (s.steam_dir.clone(), s.status.clone())
    };
    let Some(dir) = dir else { return };
    if crate::autostart::repair(&dir) {
        state.lock().unwrap().say("Steams Schnittstelle war wieder abgeschaltet und ist jetzt erneut eingerichtet.");
    }
    let shut = status == Status::Waiting && steam::millennium(&dir) != steam::Millennium::Active && steam::running();
    *closed = if shut { *closed + 1 } else { 0 };
    // Beim ersten Mal kann Steam noch starten. Danach nur einmal melden.
    if *closed == 2 {
        state.lock().unwrap().say("Steam läuft, aber ohne offene Schnittstelle. Bitte Steam einmal beenden und neu starten.");
    }
}

pub fn run(a: Args) {
    // Beim Neustart des Hintergrundprogramms kann das alte noch einen Moment laufen.
    let end = Instant::now() + Duration::from_secs(5);
    let _lock = loop {
        match lock(&a.config, "hintergrund.lock") {
            Some(l) => break l,
            None if Instant::now() > end => return,
            None => std::thread::sleep(Duration::from_millis(200)),
        }
    };
    let stop = a.config.join("stop");
    let _ = std::fs::remove_file(&stop);
    let panel = a.config.join("einstellungen");
    let _ = std::fs::remove_file(&panel);
    let state: State = Arc::new(Mutex::new(Shared::new(a.port, a.config.clone())));
    apply(&state, &a);
    {
        let mut s = state.lock().unwrap();
        let line = match &s.steam_dir {
            Some(d) => format!("Omnivapor {} läuft. Steam-Oberfläche {}.", env!("CARGO_PKG_VERSION"), steam::ui_build(d)),
            None => "Steam wurde nicht gefunden.".into(),
        };
        s.say(line);
    }
    let e = state.clone();
    std::thread::spawn(move || engine::run(e));

    let (mut guard, mut closed) = (Instant::now(), 0);
    let mut tray = crate::tray::Tray::new();
    let read = || std::fs::read(a.config.join("config.json")).unwrap_or_default();
    let (mut seen, mut written, mut checked) = (read(), Vec::new(), Instant::now());
    let (found, news) = std::sync::mpsc::channel();
    if a.headless.is_none() {
        let b = a.clone();
        std::thread::spawn(move || {
            // Direkt nach der Anmeldung gibt es oft noch kein Netz.
            std::thread::sleep(Duration::from_secs(60));
            loop {
                if Config::load(&b.config, None).look {
                    if let Some(u) = crate::update::online() {
                        let _ = found.send(u.version);
                    }
                }
                std::thread::sleep(crate::update::PAUSE);
            }
        });
    }
    let deadline = a.headless.map(|s| Instant::now() + Duration::from_secs(s));
    loop {
        match tray.poll() {
            crate::tray::Event::Open => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = crate::window_command(&exe, &a).spawn();
                }
            }
            crate::tray::Event::Quit => break,
            crate::tray::Event::None => {}
        }
        if let Ok(version) = news.try_recv() {
            tray.announce(&version);
        }
        if checked.elapsed() > Duration::from_millis(400) {
            checked = Instant::now();
            if stop.exists() || deadline.is_some_and(|d| Instant::now() > d) {
                break;
            }
            if let Ok(id) = std::fs::read_to_string(&panel) {
                let _ = std::fs::remove_file(&panel);
                state.lock().unwrap().open_panel = Some(id);
            }
            let now = read();
            // Eine leere Datei wird gerade erst geschrieben.
            if now != seen && !now.is_empty() {
                seen = now;
                apply(&state, &a);
            }
            let (r, safe) = {
                let s = state.lock().unwrap();
                (report(&s), s.safe_mode)
            };
            if r != written && crate::write_atomic(&a.config.join("status.json"), &r).is_ok() {
                written = r;
            }
            if safe {
                // Dauerhaft abschalten, sonst käme das Theme nach dem nächsten Windows-Start wieder.
                let mut c = Config::load(&a.config, a.steam.clone().or_else(steam::find).as_deref());
                if c.enabled || !c.plugins.is_empty() {
                    c.enabled = false;
                    c.plugins.clear();
                    let _ = c.save(&a.config);
                    seen = read();
                }
            }
        }
        if guard.elapsed() > Duration::from_secs(60) {
            guard = Instant::now();
            watch(&state, &mut closed);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(tray);
    engine::finish(&state);
    let _ = std::fs::remove_file(&stop);
    let mut s = state.lock().unwrap();
    s.status = Status::Waiting;
    let _ = crate::write_atomic(&a.config.join("status.json"), &report(&s));
}
