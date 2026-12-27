#![cfg_attr(windows, windows_subsystem = "windows")]
mod autostart;
mod background;
mod css;
mod engine;
mod heal;
mod js;
mod lua;
mod plugin;
mod steam;
mod theme;
mod tray;
mod umzug;
mod update;

use eframe::egui::{self, Color32, RichText};
use background::Report;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use plugin::Plugin;
use theme::{Options, Theme};

#[derive(Clone)]
pub struct Args {
    steam: Option<PathBuf>,
    config: PathBuf,
    port: u16,
    headless: Option<u64>,
    check: bool,
    background: bool,
    /// Zweiter Schritt des Umzugs von Sidecar.
    moving: bool,
    /// Meldung, die das Fenster beim Öffnen zeigt.
    note: Option<String>,
}

fn args() -> Args {
    let mut a = Args { steam: None, config: umzug::home(), port: 8080, headless: None, check: false, background: false, moving: false, note: None };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        match k.as_str() {
            "--steam-dir" => a.steam = it.next().map(PathBuf::from),
            "--config-dir" => a.config = it.next().map(PathBuf::from).unwrap_or_default(),
            "--port" => a.port = it.next().and_then(|p| p.parse().ok()).unwrap_or(8080),
            "--headless" => a.headless = it.next().and_then(|p| p.parse().ok()),
            "--check" => a.check = true,
            // Nur für die Entwicklung: schreibt den Stand der Steam-Klassen in eine Datei.
            "--stand" => {
                let to = it.next().unwrap_or_default();
                if let Some(s) = a.steam.clone().or_else(steam::find).and_then(|d| heal::Snapshot::take(&d)) {
                    let _ = std::fs::write(to, s.write());
                }
                std::process::exit(0);
            }
            // Lua-Teil eines Plugins, wird vom Hintergrundprogramm gestartet.
            "--plugin" => {
                let (name, dir, steam) = (it.next().unwrap_or_default(), it.next().unwrap_or_default(), it.next().unwrap_or_default());
                lua::run(&name, Path::new(&dir), &steam);
                std::process::exit(0);
            }
            "--meldung" => a.note = it.next(),
            "--umzug" => a.moving = true,
            "--hintergrund" => a.background = true,
            _ => {}
        }
    }
    a
}

#[derive(Default, Clone, PartialEq)]
pub struct Config {
    theme: String,
    enabled: bool,
    scripts: bool,
    /// Eingeschaltete Plugins.
    plugins: Vec<String>,
    /// Einmal am Tag auf GitHub nach einer neuen Fassung sehen.
    look: bool,
    /// Zählt „Neu laden“, damit das Hintergrundprogramm die Dateien neu liest.
    reload: u64,
    options: BTreeMap<String, Options>,
}

fn options_from(v: &Value) -> BTreeMap<String, Options> {
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(t, o)| {
            let o = o.as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), String::from)));
            (t.clone(), o.collect())
        })
        .collect()
}

fn names(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect()
}

impl Config {
    fn load(dir: &Path, steam: Option<&Path>) -> Config {
        let read = |p: PathBuf| std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let from_millennium = || steam.and_then(|s| read(s.join("millennium").join("config").join("config.json"))).unwrap_or(Value::Null);
        if let Some(v) = read(dir.join("config.json")) {
            return Config {
                theme: v["theme"].as_str().unwrap_or_default().into(),
                enabled: v["enabled"].as_bool().unwrap_or(true),
                scripts: v["scripts"].as_bool().unwrap_or(true),
                // Fehlt die Liste, stammt die Datei aus einer Fassung ohne Plugins. Dann gilt, was in Millennium eingeschaltet war.
                plugins: if v["plugins"].is_array() { names(&v["plugins"]) } else { names(&from_millennium()["plugins"]["enabledPlugins"]) },
                look: v["look"].as_bool().unwrap_or(true),
                reload: v["reload"].as_u64().unwrap_or(0),
                options: options_from(&v["options"]),
            };
        }
        // Beim ersten Start die Auswahl aus Millennium übernehmen.
        let m = from_millennium();
        Config {
            theme: m["themes"]["activeTheme"].as_str().unwrap_or_default().into(),
            enabled: true,
            scripts: m["themes"]["allowedScripts"].as_bool().unwrap_or(true),
            plugins: names(&m["plugins"]["enabledPlugins"]),
            look: true,
            reload: 0,
            options: options_from(&m["themes"]["conditions"]),
        }
    }
    fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let v = json!({"theme": self.theme, "enabled": self.enabled, "scripts": self.scripts, "plugins": self.plugins, "look": self.look, "reload": self.reload, "options": self.options});
        // Erst daneben schreiben, dann tauschen: ein Absturz hinterlässt keine halbe Datei.
        write_atomic(&dir.join("config.json"), &serde_json::to_vec_pretty(&v)?)
    }
}

pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, data)?;
    std::fs::rename(tmp, path)
}

/// Befehl, der das Einstellungsfenster mit denselben Ordnern öffnet.
pub fn window_command(exe: &Path, a: &Args) -> std::process::Command {
    let mut c = std::process::Command::new(exe);
    c.arg("--config-dir").arg(&a.config).arg("--port").arg(a.port.to_string());
    if let Some(s) = &a.steam {
        c.arg("--steam-dir").arg(s);
    }
    c
}

/// Gefüllter Kreis mit Aussparung, als RGBA.
pub fn icon(size: u32) -> Vec<u8> {
    let c = (size as f32 - 1.0) / 2.0;
    let mut out = Vec::new();
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 - c, y as f32 - c);
            let r = (dx * dx + dy * dy).sqrt() / c;
            let hole = ((dx - c * 0.3).powi(2) + (dy + c * 0.3).powi(2)).sqrt() / c;
            let a = ((1.0 - r) * c).clamp(0.0, 1.0) * ((hole - 0.32) * c).clamp(0.0, 1.0);
            out.extend_from_slice(&[102, 108, 255, (a * 255.0) as u8]);
        }
    }
    out
}

struct App {
    args: Args,
    report: Report,
    running: bool,
    polled: Option<Instant>,
    /// Meldungen dieses Fensters, zusätzlich zum Protokoll des Hintergrundprogramms.
    notes: Vec<String>,
    auto: bool,
    config: Config,
    config_dir: PathBuf,
    steam: Option<PathBuf>,
    themes: Vec<Theme>,
    plugins: Vec<Plugin>,
    compat: Option<(usize, usize)>,
    compat_rx: Option<Receiver<(usize, usize)>>,
    millennium: steam::Millennium,
    checked: Instant,
    job: Option<Receiver<Result<(), String>>>,
    error: String,
    filter: String,
    update: Option<update::Update>,
    looked: Instant,
    /// Neuere Fassung im Internet, und die laufende Suche danach.
    online: Option<update::Update>,
    online_rx: Option<Receiver<Option<update::Update>>>,
    asked: Option<Instant>,
    load: Option<Receiver<Result<update::Update, String>>>,
    /// Gewähltes Update. Eingespielt wird es, sobald das Fenster zu ist.
    chosen: Arc<Mutex<Option<update::Update>>>,
}

fn theme_dirs(config: &Path, steam: Option<&Path>) -> Vec<PathBuf> {
    let mut d = vec![config.join("themes")];
    d.extend(steam.map(|s| s.join("millennium").join("themes")));
    d
}

/// Beendet Steam, schaltet bei Bedarf Millennium um und startet Steam mit offener Schnittstelle.
fn restart(dir: &Path, pause: Option<bool>) -> Result<(), String> {
    if steam::game_running() {
        return Err("Es läuft gerade ein Spiel. Bitte zuerst beenden.".into());
    }
    if steam::running() {
        steam::shutdown(dir)?;
        let end = Instant::now() + Duration::from_secs(45);
        while steam::running() {
            if Instant::now() > end {
                return Err("Steam beendet sich nicht. Bitte von Hand schließen und noch einmal versuchen.".into());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    if let Some(p) = pause {
        steam::pause_millennium(dir, p)?;
    }
    steam::start(dir)
}

impl App {
    fn new(args: Args, notes: Vec<String>, config: Config, steam: Option<PathBuf>, themes: Vec<Theme>, chosen: Arc<Mutex<Option<update::Update>>>) -> Self {
        let config_dir = args.config.clone();
        let auto = steam.as_deref().is_some_and(autostart::enabled);
        let millennium = steam.as_deref().map_or(steam::Millennium::Absent, steam::millennium);
        let plugins = plugin::list(&plugin::dirs(&config_dir, steam.as_deref()));
        let mut a = App {
            plugins,
            args, notes, auto, report: Report::default(), running: true, polled: None, config, config_dir, steam, themes, millennium,
            compat: None, compat_rx: None, checked: Instant::now(), job: None, error: String::new(), filter: String::new(),
            update: update::find(), looked: Instant::now(), online: None, online_rx: None, asked: None, load: None, chosen,
        };
        a.measure();
        a
    }

    fn current(&self) -> Option<&Theme> {
        self.themes.iter().find(|t| t.id == self.config.theme)
    }

    fn measure(&mut self) {
        self.compat = None;
        self.compat_rx = None;
        if let (Some(t), Some(s)) = (self.current().cloned(), self.steam.clone()) {
            let (tx, rx) = channel();
            let store = self.config_dir.clone();
            std::thread::spawn(move || tx.send(t.compatibility(&css::ClassMap::load(&s, heal::check(&s, &store).map))));
            self.compat_rx = Some(rx);
        }
    }

    fn push(&mut self) {
        if let Err(e) = self.config.save(&self.config_dir) {
            self.error = format!("Einstellungen nicht gespeichert: {e}");
        }
    }

    fn poll(&mut self) {
        if self.polled.is_some_and(|p| p.elapsed() < Duration::from_millis(500)) {
            return;
        }
        self.polled = Some(Instant::now());
        self.running = background::is_running(&self.config_dir);
        let was = self.report.safe_mode;
        if let Some(r) = Report::read(&self.config_dir) {
            self.report = r;
        }
        if self.report.safe_mode && !was {
            self.config.enabled = false;
            self.config.plugins.clear();
        }
    }

    /// Schaltet um, ob ein normaler Steam-Start genügt.
    fn set_auto(&mut self, on: bool) {
        let Some(dir) = self.steam.clone() else { return };
        let r = if on { autostart_on(&self.args, &dir) } else { autostart::disable(&dir) };
        self.error = r.err().unwrap_or_default();
        self.auto = autostart::enabled(&dir);
    }

    fn run(&mut self, pause: Option<bool>) {
        let Some(dir) = self.steam.clone() else { return };
        let (tx, rx) = channel();
        std::thread::spawn(move || tx.send(restart(&dir, pause)));
        self.job = Some(rx);
        self.error.clear();
    }

    /// Sucht im Internet nach einer neuen Fassung und holt das Ergebnis eines Downloads ab.
    fn poll_update(&mut self, ctx: &egui::Context) {
        if self.config.look && self.asked.is_none_or(|t| t.elapsed() > update::PAUSE) {
            self.asked = Some(Instant::now());
            let (tx, rx) = channel();
            std::thread::spawn(move || tx.send(update::online()));
            self.online_rx = Some(rx);
        }
        if let Some(u) = self.online_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.online = u;
            self.online_rx = None;
        }
        match self.load.as_ref().and_then(|r| r.try_recv().ok()) {
            Some(Ok(u)) => {
                self.load = None;
                *self.chosen.lock().unwrap() = Some(u);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(Err(e)) => {
                self.load = None;
                self.error = e;
            }
            None => {}
        }
    }

    /// Die neueste Fassung, bei Gleichstand die schon geladene.
    fn offer(&self) -> Option<update::Update> {
        match (&self.update, &self.online) {
            (Some(a), Some(b)) if b.newer_than(a) => Some(b.clone()),
            (Some(a), _) => Some(a.clone()),
            (None, b) => b.clone().filter(|_| self.config.look),
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let (r, safe) = (self.report.clone(), self.report.safe_mode);
        ui.horizontal(|ui| {
            ui.heading("Omnivapor");
            let yellow = Color32::from_rgb(220, 160, 50);
            let (color, text) = if !self.running {
                (Color32::from_rgb(230, 90, 80), "Hintergrundprogramm läuft nicht".to_string())
            } else if r.connected {
                (Color32::from_rgb(70, 190, 110), format!("Verbunden, Theme aktiv in {} von {} Fenstern", r.themed, r.pages))
            } else if r.foreign {
                (yellow, "Steam startet noch oder der Port ist belegt".to_string())
            } else {
                (yellow, "Warte auf Steam".to_string())
            };
            let (dot, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 5.0, color);
            ui.label(text);
        });
        if self.looked.elapsed() > Duration::from_secs(5) {
            self.looked = Instant::now();
            self.update = update::find();
        }
        self.poll_update(ui.ctx());
        if self.load.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Update wird geladen …");
            });
        } else if let Some(u) = self.offer() {
            ui.horizontal_wrapped(|ui| {
                if ui.button(RichText::new(format!("Auf {} aktualisieren", u.version)).strong()).clicked() {
                    if u.is_online() {
                        let (tx, rx) = channel();
                        let (u, dir) = (u.clone(), self.config_dir.join("update"));
                        std::thread::spawn(move || tx.send(update::download(&u, &dir)));
                        self.load = Some(rx);
                    } else {
                        *self.chosen.lock().unwrap() = Some(u.clone());
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                ui.label(if u.notes.is_empty() { "Omnivapor startet dabei kurz neu." } else { &u.notes });
            });
        }
        if safe {
            ui.colored_label(Color32::from_rgb(230, 90, 80), "Sicherer Modus: Theme und Plugins wurden abgeschaltet, weil Steam sich zweimal beendet hat.");
        }
        if !self.error.is_empty() {
            ui.colored_label(Color32::from_rgb(230, 90, 80), &self.error);
        }
        if self.steam.is_none() {
            ui.colored_label(Color32::from_rgb(230, 90, 80), "Steam wurde nicht gefunden.");
            return;
        }
        ui.add_space(6.0);
        let busy = self.job.is_some();
        let connected = self.running && r.connected;
        ui.horizontal(|ui| {
            if busy {
                ui.spinner();
                ui.label("Steam wird neu gestartet …");
                return;
            }
            match self.millennium {
                steam::Millennium::Active => {
                    if ui.button("Millennium pausieren und Steam starten").on_hover_text("Beendet Steam, benennt wsock32.dll im Steam-Ordner um und startet Steam wieder. Themes und Einstellungen bleiben erhalten.").clicked() {
                        self.run(Some(true));
                    }
                }
                m => {
                    if !connected && ui.button("Steam starten").on_hover_text("Startet Steam mit offener Debug-Schnittstelle. Läuft Steam schon, wird es neu gestartet.").clicked() {
                        self.run(None);
                    }
                    if m == steam::Millennium::Paused && ui.button("Zurück zu Millennium").on_hover_text("Macht das Pausieren rückgängig und startet Steam neu.").clicked() {
                        self.run(Some(false));
                    }
                }
            }
        });
        let mut auto = self.auto;
        if ui
            .add_enabled(!busy, egui::Checkbox::new(&mut auto, "Automatisch mit Steam starten"))
            .on_hover_text("Omnivapor startet mit Windows und wartet neben der Uhr. Startest du Steam wie gewohnt, ist das Theme dabei. Steams Debug-Schnittstelle ist dann bei jedem Start offen, auch ohne Omnivapor.")
            .changed()
        {
            self.set_auto(auto);
        }
        if !self.running && ui.button("Hintergrundprogramm starten").clicked() {
            self.error = start_background(&self.args, self.auto).err().unwrap_or_default();
        }
        if self.millennium == steam::Millennium::Active {
            ui.label(RichText::new("Millennium ist noch aktiv. Beide gleichzeitig würden sich in die Quere kommen.").small());
        }
    }

    fn plugins(&mut self, ui: &mut egui::Ui) {
        if self.plugins.is_empty() {
            return;
        }
        let (mut changed, mut open) = (false, None);
        egui::CollapsingHeader::new(format!("Plugins ({} von {} an)", self.active_plugins(), self.plugins.len())).default_open(true).show(ui, |ui| {
            for p in &self.plugins {
                let mut on = p.problem.is_none() && self.config.plugins.contains(&p.id);
                let label = if p.version.is_empty() { p.name.clone() } else { format!("{} {}", p.name, p.version) };
                let r = ui
                    .horizontal(|ui| {
                        let r = ui.add_enabled(p.problem.is_none(), egui::Checkbox::new(&mut on, label));
                        // Nicht jedes Plugin hat Einstellungen, und Steam muss dafür laufen.
                        if on && self.report.panels.contains(&p.id) && ui.small_button("Einstellungen").on_hover_text("Öffnet sich in Steam.").clicked() {
                            open = Some(p.id.clone());
                        }
                        r
                    })
                    .inner;
                let hint = "Plugins haben dieselben Rechte wie Programme auf deinem PC. Schalte nur ein, was du kennst. Beim Ausschalten baut Steam seine Oberfläche neu auf.";
                if r.on_hover_text(format!("{}\n\n{hint}", p.description)).changed() {
                    self.config.plugins.retain(|i| *i != p.id);
                    if on {
                        self.config.plugins.push(p.id.clone());
                    }
                    changed = true;
                }
                if let Some(e) = &p.problem {
                    ui.label(RichText::new(format!("Läuft nicht: {e}.")).small());
                }
            }
        });
        ui.separator();
        if changed {
            self.push();
        }
        if let Some(id) = open {
            if !background::open_panel(&self.config_dir, &id) {
                self.notes.push("Die Einstellungen ließen sich nicht öffnen.".into());
            }
        }
    }

    fn active_plugins(&self) -> usize {
        self.plugins.iter().filter(|p| p.problem.is_none() && self.config.plugins.contains(&p.id)).count()
    }

    fn themes(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut self.config.enabled, "Theme anwenden").changed();
            changed |= ui
                .checkbox(&mut self.config.scripts, "Skripte")
                .on_hover_text("Führt die Skripte des Themes aus. Viele Themes brauchen sie. Sie können Steam steuern, also nur bei Themes einschalten, denen du vertraust.")
                .changed();
            let name = self.current().map_or("Kein Theme".to_string(), |t| t.name.clone());
            let before = self.config.theme.clone();
            egui::ComboBox::from_id_salt("theme").selected_text(name).width(260.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.config.theme, String::new(), "Kein Theme");
                for t in &self.themes {
                    let label = if t.author.is_empty() { t.name.clone() } else { format!("{} ({})", t.name, t.author) };
                    ui.selectable_value(&mut self.config.theme, t.id.clone(), label);
                }
            });
            if self.config.theme != before {
                changed = true;
                self.measure();
            }
            if ui.button("Neu laden").on_hover_text("Liest Themes und Plugins neu ein").clicked() {
                let (themes, bad) = theme::list(&theme_dirs(&self.config_dir, self.steam.as_deref()));
                self.themes = themes;
                self.plugins = plugin::list(&plugin::dirs(&self.config_dir, self.steam.as_deref()));
                self.notes = bad;
                self.config.reload += 1;
                self.measure();
                changed = true;
            }
        });
        if let Some((ok, all)) = self.compat.filter(|c| c.1 > 0) {
            ui.label(RichText::new(format!("{ok} von {all} Steam-Klassen des Themes gibt es in deiner Steam-Version ({} %).", ok * 100 / all)).small());
        }
        ui.separator();
        if let Some(t) = self.current().cloned() {
            if !t.conditions.is_empty() {
                ui.horizontal(|ui| {
                    ui.label("Optionen");
                    ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Suchen").desired_width(200.0));
                });
            }
            let options = self.config.options.entry(t.id.clone()).or_default();
            let needle = self.filter.to_lowercase();
            let mut groups: Vec<&str> = Vec::new();
            for c in &t.conditions {
                if !groups.contains(&c.group.as_str()) {
                    groups.push(&c.group);
                }
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for g in groups {
                    let items: Vec<_> = t.conditions.iter().filter(|c| c.group == g && c.name.to_lowercase().contains(&needle)).collect();
                    if items.is_empty() {
                        continue;
                    }
                    ui.add_space(8.0);
                    ui.strong(if g.is_empty() { "Allgemein" } else { g });
                    for c in items {
                        let now = t.value(c, options).to_string();
                        ui.horizontal(|ui| {
                            ui.allocate_ui_with_layout(egui::vec2(250.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.set_min_width(250.0);
                                ui.add(egui::Label::new(&c.name).truncate()).on_hover_text(&c.description);
                            });
                            if let Some(s) = &c.slider {
                                let mut v = now.parse::<f64>().unwrap_or(s.min);
                                let r = ui.add(egui::Slider::new(&mut v, s.min..=s.max.max(s.min)).step_by(s.step).suffix(&s.unit));
                                if r.changed() {
                                    options.insert(c.name.clone(), v.to_string());
                                }
                                // Erst beim Loslassen anwenden, sonst wird bei jedem Pixel neu gebaut.
                                changed |= r.drag_stopped() || (r.changed() && !r.dragged());
                            } else {
                                let mut v = now.clone();
                                egui::ComboBox::from_id_salt(&c.name).selected_text(&v).width(230.0).show_ui(ui, |ui| {
                                    for x in &c.values {
                                        ui.selectable_value(&mut v, x.clone(), x);
                                    }
                                });
                                if v != now {
                                    options.insert(c.name.clone(), v);
                                    changed = true;
                                }
                            }
                        });
                    }
                }
            });
        } else if self.themes.is_empty() {
            ui.label("Keine Themes gefunden. Omnivapor liest die Themes aus dem Millennium-Ordner und aus %APPDATA%\\Omnivapor\\themes.");
        }
        if changed {
            self.push();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.poll();
        if let Some(c) = self.compat_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.compat = Some(c);
            self.compat_rx = None;
        }
        if let Some(r) = self.job.as_ref().and_then(|r| r.try_recv().ok()) {
            self.error = r.err().unwrap_or_default();
            self.job = None;
            self.checked = Instant::now() - Duration::from_secs(60);
        }
        if self.job.is_none() && self.checked.elapsed() > Duration::from_secs(10) {
            self.checked = Instant::now();
            self.millennium = self.steam.as_deref().map_or(steam::Millennium::Absent, steam::millennium);
        }
        egui::Panel::bottom("log").resizable(true).default_size(110.0).show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.strong("Protokoll");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Lizenzen").on_hover_text("Lizenzen der enthaltenen Pakete").clicked() {
                        self.error = show_licenses(&self.config_dir).err().unwrap_or_default();
                    }
                    let look = ui.checkbox(&mut self.config.look, "Nach Updates suchen");
                    if look.on_hover_text("Fragt einmal am Tag bei GitHub nach einer neuen Fassung. Eingespielt wird erst nach deinem Klick.").changed() {
                        self.asked = None;
                        self.push();
                    }
                    ui.label(concat!("Omnivapor ", env!("CARGO_PKG_VERSION")));
                });
            });
            egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                for l in self.report.log.iter().chain(&self.notes) {
                    ui.label(RichText::new(l).small());
                }
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            self.header(ui);
            ui.separator();
            self.plugins(ui);
            self.themes(ui);
        });
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
}

/// Startet das Hintergrundprogramm, bei eingerichtetem Autostart die fest installierte Fassung.
fn start_background(a: &Args, auto: bool) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = if auto { autostart::installed_exe().filter(|p| p.is_file()).unwrap_or(me) } else { me };
    background::start(&exe, a)
}

/// Installiert diese Fassung fest und lässt sie das Hintergrundprogramm übernehmen.
fn autostart_on(a: &Args, steam: &Path) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let current = autostart::installed_exe().is_some_and(|p| autostart::same(&me, &p));
    if !current || !background::is_running(&a.config) {
        if !background::stop(&a.config) {
            return Err("Das laufende Hintergrundprogramm ließ sich nicht beenden.".into());
        }
        let exe = autostart::install()?;
        background::start(&exe, a)?;
    }
    autostart::enable(steam)
}

/// Öffnet die Lizenztexte in dem Programm, das für Textdateien eingestellt ist.
fn show_licenses(dir: &Path) -> Result<(), String> {
    let file = dir.join("lizenzen.txt");
    std::fs::write(&file, include_str!("../data/lizenzen.txt")).map_err(|e| e.to_string())?;
    let open = if cfg!(windows) { "explorer" } else { "xdg-open" };
    std::process::Command::new(open).arg(file).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Holt ein schon offenes Einstellungsfenster nach vorn.
fn focus_window() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};
        let t: Vec<u16> = "Omnivapor\0".encode_utf16().collect();
        // SAFETY: t ist nullterminiert und lebt bis nach dem Aufruf.
        unsafe {
            let h = FindWindowW(std::ptr::null(), t.as_ptr());
            if !h.is_null() {
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
        }
    }
}

fn main() {
    let mut a = args();
    if !umzug::run(&mut a) {
        return;
    }
    if a.background {
        background::run(a);
        return;
    }
    let steam = a.steam.clone().or_else(steam::find);
    let config = Config::load(&a.config, steam.as_deref());
    let (themes, mut notes) = theme::list(&theme_dirs(&a.config, steam.as_deref()));
    if a.check {
        let dir = steam.as_deref().unwrap_or(Path::new(""));
        let map = css::ClassMap::load(dir, heal::check(dir, &a.config).map);
        for t in &themes {
            let (ok, all) = t.compatibility(&map);
            println!("{}: {ok}/{all}", t.id);
        }
        return;
    }
    let Some(window) = background::lock(&a.config, "fenster.lock") else {
        focus_window();
        return;
    };
    if !a.config.join("config.json").exists() {
        let _ = config.save(&a.config);
    }
    let auto = steam.as_deref().is_some_and(autostart::enabled);
    let ready = match &steam {
        // Eine neuere heruntergeladene Fassung ersetzt die installierte.
        Some(s) if auto => autostart_on(&a, s),
        _ if background::is_running(&a.config) => Ok(()),
        _ => start_background(&a, false),
    };
    notes.extend(ready.err());
    notes.extend(a.note.clone());
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Omnivapor")
            .with_inner_size([640.0, 740.0])
            .with_min_inner_size([560.0, 420.0])
            .with_icon(egui::IconData { rgba: icon(64), width: 64, height: 64 }),
        ..Default::default()
    };
    let b = a.clone();
    let s = steam.clone();
    let chosen = Arc::new(Mutex::new(None));
    let c = chosen.clone();
    let r = eframe::run_native("Omnivapor", native, Box::new(move |_| Ok(Box::new(App::new(b, notes, config, s, themes, c)))));
    // Ohne Autostart gilt wie bisher: Fenster zu, Theme weg.
    if !steam.as_deref().is_some_and(autostart::enabled) {
        background::stop(&a.config);
    }
    let failed = r.is_err();
    if let Err(e) = r {
        let _ = std::fs::write(a.config.join("fehler.txt"), e.to_string());
    }
    let update = chosen.lock().unwrap().take();
    if let Some(u) = update {
        background::stop(&a.config);
        drop(window);
        update::apply(&u, &a);
    } else if failed {
        // Daran erkennt die vorige Fassung nach einem Update, dass diese hier nicht läuft.
        std::process::exit(1);
    }
}
