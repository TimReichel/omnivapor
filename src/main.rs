#![cfg_attr(windows, windows_subsystem = "windows")]
#[macro_use]
mod lang;
mod autostart;
mod background;
mod catalog;
mod css;
mod engine;
mod heal;
mod js;
mod lua;
mod migrate;
mod plugin;
mod recolor;
mod steam;
mod theme;
mod tray;
mod update;

use eframe::egui::{self, Color32, RichText};
use background::Report;
use serde_json::{json, Value};
use catalog::{Item, Kind};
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
    /// Message that the window shows when it opens.
    note: Option<String>,
}

/// Folder for settings, themes and plugins.
fn home() -> PathBuf {
    std::env::var_os("APPDATA").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default().join("Omnivapor")
}

fn args() -> Args {
    let mut a = Args { steam: None, config: home(), port: 8080, headless: None, check: false, background: false, note: None };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        match k.as_str() {
            "--steam-dir" => a.steam = it.next().map(PathBuf::from),
            "--config-dir" => a.config = it.next().map(PathBuf::from).unwrap_or_default(),
            "--port" => a.port = it.next().and_then(|p| p.parse().ok()).unwrap_or(8080),
            "--headless" => a.headless = it.next().and_then(|p| p.parse().ok()),
            "--check" => a.check = true,
            // For development only: writes the state of Steam's classes to a file.
            "--snapshot" => {
                let to = it.next().unwrap_or_default();
                if let Some(s) = a.steam.clone().or_else(steam::find).and_then(|d| heal::Snapshot::take(&d)) {
                    let _ = std::fs::write(to, s.write());
                }
                std::process::exit(0);
            }
            // Lua part of a plugin, started by the background program.
            "--plugin" => {
                let (name, dir, steam) = (it.next().unwrap_or_default(), it.next().unwrap_or_default(), it.next().unwrap_or_default());
                lua::run(&name, Path::new(&dir), &steam);
                std::process::exit(0);
            }
            "--note" | migrate::NOTE => a.note = it.next(),
            "--background" | migrate::BACKGROUND => a.background = true,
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
    /// Plugins that are switched on.
    plugins: Vec<String>,
    /// Look for a new version on GitHub once a day.
    look: bool,
    /// Counts "Reload", so that the background program reads the files again.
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
        let from_other = || steam.and_then(|s| read(s.join("millennium").join("config").join("config.json"))).unwrap_or(Value::Null);
        if let Some(v) = read(dir.join("config.json")) {
            return Config {
                theme: v["theme"].as_str().unwrap_or_default().into(),
                enabled: v["enabled"].as_bool().unwrap_or(true),
                scripts: v["scripts"].as_bool().unwrap_or(true),
                // Without the list, the file comes from a version without plugins. Then the previous loader's choice applies.
                plugins: if v["plugins"].is_array() { names(&v["plugins"]) } else { names(&from_other()["plugins"]["enabledPlugins"]) },
                look: v["look"].as_bool().unwrap_or(true),
                reload: v["reload"].as_u64().unwrap_or(0),
                options: options_from(&v["options"]),
            };
        }
        // On the first start, take over the choices made in the previous loader.
        let m = from_other();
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
        // Write next to it first, then swap: a crash does not leave half a file behind.
        write_atomic(&dir.join("config.json"), &serde_json::to_vec_pretty(&v)?)
    }
}

pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, data)?;
    std::fs::rename(tmp, path)
}

/// Command that opens the settings window with the same folders.
pub fn window_command(exe: &Path, a: &Args) -> std::process::Command {
    let mut c = std::process::Command::new(exe);
    c.arg("--config-dir").arg(&a.config).arg("--port").arg(a.port.to_string());
    if let Some(s) = &a.steam {
        c.arg("--steam-dir").arg(s);
    }
    c
}

/// Filled circle with a hole, as RGBA.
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
    /// Messages of this window, in addition to the log of the background program.
    notes: Vec<String>,
    auto: bool,
    config: Config,
    config_dir: PathBuf,
    steam: Option<PathBuf>,
    themes: Vec<Theme>,
    plugins: Vec<Plugin>,
    compat: Option<(usize, usize)>,
    compat_rx: Option<Receiver<(usize, usize)>>,
    other: steam::OtherLoader,
    checked: Instant,
    job: Option<Receiver<Result<(), String>>>,
    error: String,
    filter: String,
    update: Option<update::Update>,
    looked: Instant,
    /// Newer version on the internet, and the search for it.
    online: Option<update::Update>,
    online_rx: Option<Receiver<Option<update::Update>>>,
    asked: Option<Instant>,
    load: Option<Receiver<Result<update::Update, String>>>,
    /// Chosen update. It is installed as soon as the window is closed.
    chosen: Arc<Mutex<Option<update::Update>>>,
    /// Whether the catalog is shown instead of what is installed.
    browse: bool,
    catalog: Vec<Item>,
    /// The pictures of the catalog on the graphics card, in the same order.
    pictures: Vec<Option<egui::TextureHandle>>,
    /// Name and picture that is shown enlarged.
    enlarged: Option<(String, egui::TextureHandle)>,
    catalog_rx: Option<Receiver<Result<Vec<Item>, String>>>,
    catalog_asked: Option<Instant>,
    catalog_error: String,
    /// What should be uninstalled, until the question is answered: kind, id and name.
    doomed: Option<(Kind, String, String)>,
    removal: Option<Receiver<Result<(), String>>>,
}

fn theme_dirs(config: &Path, steam: Option<&Path>) -> Vec<PathBuf> {
    let mut d = vec![config.join("themes")];
    d.extend(steam.map(|s| s.join("millennium").join("themes")));
    d
}

/// Quits Steam, pauses or resumes the other loader if asked, and starts Steam with the interface open.
fn restart(dir: &Path, pause: Option<bool>) -> Result<(), String> {
    if steam::game_running() {
        return Err(t!("A game is running. Please close it first.").into());
    }
    if steam::running() {
        steam::shutdown(dir)?;
        let end = Instant::now() + Duration::from_secs(45);
        while steam::running() {
            if Instant::now() > end {
                return Err(t!("Steam does not quit. Please close it by hand and try again.").into());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    if let Some(p) = pause {
        steam::pause_other(dir, p)?;
    }
    steam::start(dir)
}

impl App {
    fn new(args: Args, notes: Vec<String>, config: Config, steam: Option<PathBuf>, themes: Vec<Theme>, chosen: Arc<Mutex<Option<update::Update>>>) -> Self {
        let config_dir = args.config.clone();
        let auto = steam.as_deref().is_some_and(autostart::enabled);
        let other = steam.as_deref().map_or(steam::OtherLoader::Absent, steam::other_loader);
        let plugins = plugin::list(&plugin::dirs(&config_dir, steam.as_deref()));
        let mut a = App {
            plugins,
            args, notes, auto, report: Report::default(), running: true, polled: None, config, config_dir, steam, themes, other,
            compat: None, compat_rx: None, checked: Instant::now(), job: None, error: String::new(), filter: String::new(),
            update: update::find(), looked: Instant::now(), online: None, online_rx: None, asked: None, load: None, chosen,
            browse: false, catalog: Vec::new(), pictures: Vec::new(), enlarged: None, catalog_rx: None, catalog_asked: None, catalog_error: String::new(), doomed: None, removal: None,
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
            self.error = t!("Settings not saved: {}", e);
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

    /// Switches whether a normal Steam start is enough.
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

    /// Looks for a new version on the internet and picks up the result of a download.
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

    /// The newest version. If both are equal, the one already downloaded.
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
                (Color32::from_rgb(230, 90, 80), t!("Background program is not running").to_string())
            } else if r.connected {
                (Color32::from_rgb(70, 190, 110), t!("Connected, theme active in {} of {} windows", r.themed, r.pages))
            } else if r.foreign {
                (yellow, t!("Steam is still starting or the port is in use").to_string())
            } else {
                (yellow, t!("Waiting for Steam").to_string())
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
                ui.label(t!("Downloading update …"));
            });
        } else if let Some(u) = self.offer() {
            ui.horizontal_wrapped(|ui| {
                if ui.button(RichText::new(t!("Update to {}", u.version)).strong()).clicked() {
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
                ui.label(if u.notes.is_empty() { t!("Omnivapor restarts briefly.") } else { &u.notes });
            });
        }
        if safe {
            ui.colored_label(Color32::from_rgb(230, 90, 80), t!("Safe mode: theme and plugins were switched off because Steam quit twice."));
        }
        if !self.error.is_empty() {
            ui.colored_label(Color32::from_rgb(230, 90, 80), &self.error);
        }
        if self.steam.is_none() {
            ui.colored_label(Color32::from_rgb(230, 90, 80), t!("Steam was not found."));
            return;
        }
        ui.add_space(6.0);
        let busy = self.job.is_some();
        let connected = self.running && r.connected;
        ui.horizontal(|ui| {
            if busy {
                ui.spinner();
                ui.label(t!("Restarting Steam …"));
                return;
            }
            match self.other {
                steam::OtherLoader::Active => {
                    if ui.button(t!("Pause the other theme loader and start Steam")).on_hover_text(t!("Quits Steam, renames wsock32.dll in the Steam folder and starts Steam again. Themes and settings are kept.")).clicked() {
                        self.run(Some(true));
                    }
                }
                m => {
                    if !connected && ui.button(t!("Start Steam")).on_hover_text(t!("Starts Steam with its debug interface open. If Steam is already running, it is restarted.")).clicked() {
                        self.run(None);
                    }
                    if m == steam::OtherLoader::Paused && ui.button(t!("Back to the other theme loader")).on_hover_text(t!("Undoes the pause and restarts Steam.")).clicked() {
                        self.run(Some(false));
                    }
                }
            }
        });
        let mut auto = self.auto;
        if ui
            .add_enabled(!busy, egui::Checkbox::new(&mut auto, t!("Start automatically with Steam")))
            .on_hover_text(t!("Omnivapor starts with Windows and waits next to the clock. Start Steam as usual and the theme is there. Steam's debug interface is then open on every start, even without Omnivapor."))
            .changed()
        {
            self.set_auto(auto);
        }
        if !self.running && ui.button(t!("Start background program")).clicked() {
            self.error = start_background(&self.args, self.auto).err().unwrap_or_default();
        }
        if self.other == steam::OtherLoader::Active {
            ui.label(RichText::new(t!("Another theme loader is still active. Both at the same time would get in each other's way.")).small());
        }
    }

    fn plugins(&mut self, ui: &mut egui::Ui) {
        if self.plugins.is_empty() {
            return;
        }
        let (mut changed, mut open) = (false, None);
        egui::CollapsingHeader::new(t!("Plugins ({} of {} on)", self.active_plugins(), self.plugins.len())).default_open(true).show(ui, |ui| {
            for p in &self.plugins {
                let mut on = p.problem.is_none() && self.config.plugins.contains(&p.id);
                let label = if p.version.is_empty() { p.name.clone() } else { format!("{} {}", p.name, p.version) };
                let r = ui
                    .horizontal(|ui| {
                        let r = ui.add_enabled(p.problem.is_none(), egui::Checkbox::new(&mut on, label));
                        // Not every plugin has settings, and Steam has to be running for them.
                        if on && self.report.panels.contains(&p.id) && ui.small_button(t!("Settings")).on_hover_text(t!("Opens in Steam.")).clicked() {
                            open = Some(p.id.clone());
                        }
                        r
                    })
                    .inner;
                let hint = t!("Plugins have the same rights as programs on your PC. Only switch on what you know. When you switch one off, Steam rebuilds its interface.");
                if r.on_hover_text(format!("{}\n\n{hint}", p.description)).changed() {
                    self.config.plugins.retain(|i| *i != p.id);
                    if on {
                        self.config.plugins.push(p.id.clone());
                    }
                    changed = true;
                }
                if let Some(e) = &p.problem {
                    ui.label(RichText::new(t!("Does not run: {}.", e)).small());
                }
            }
        });
        ui.separator();
        if changed {
            self.push();
        }
        if let Some(id) = open {
            if !background::open_panel(&self.config_dir, &id) {
                self.notes.push(t!("The settings could not be opened.").into());
            }
        }
    }

    fn active_plugins(&self) -> usize {
        self.plugins.iter().filter(|p| p.problem.is_none() && self.config.plugins.contains(&p.id)).count()
    }

    /// Reads themes and plugins again, here and in the background program.
    fn reload(&mut self) {
        let (themes, bad) = theme::list(&theme_dirs(&self.config_dir, self.steam.as_deref()));
        self.themes = themes;
        self.plugins = plugin::list(&plugin::dirs(&self.config_dir, self.steam.as_deref()));
        self.notes = bad;
        self.config.reload += 1;
        self.measure();
        self.push();
    }

    /// Loads the catalog once a day, or as soon as it is opened if the daily search is off.
    fn poll_catalog(&mut self, ctx: &egui::Context) {
        if (self.config.look || self.browse) && self.catalog_rx.is_none() && self.catalog_asked.is_none_or(|t| t.elapsed() > update::PAUSE) {
            self.catalog_asked = Some(Instant::now());
            let (tx, rx) = channel();
            std::thread::spawn(move || tx.send(catalog::load()));
            self.catalog_rx = Some(rx);
        }
        if let Some(r) = self.catalog_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.catalog_rx = None;
            match r {
                Ok(l) => {
                    // Mipmaps keep the text in the small pictures from flickering into dots.
                    let look = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
                    let load = |i: &Item| i.picture.as_ref().map(|p| ctx.load_texture(&i.id, egui::ColorImage::from_rgba_unmultiplied(p.size, &p.rgba), look));
                    self.pictures = l.iter().map(load).collect();
                    self.catalog = l;
                    self.catalog_error.clear();
                }
                Err(e) => self.catalog_error = e,
            }
        }
    }

    /// Everything in the catalog that is installed in an older version, with the folders.
    fn updates(&self) -> Vec<(Item, Vec<PathBuf>)> {
        let old = |i: &Item| match i.state(&self.themes, &self.plugins) {
            catalog::State::Old(dirs) if i.too_new().is_none() => Some((i.clone(), dirs)),
            _ => None,
        };
        self.catalog.iter().filter_map(old).collect()
    }

    /// Installed themes and plugins that the catalog does not have: kind, id, name and version.
    fn others(&self) -> Vec<(Kind, String, String, String)> {
        let known = |kind, id: &str| {
            let same = |i: &&Item| i.kind == kind && i.id.eq_ignore_ascii_case(id);
            self.catalog.iter().find(same).is_some_and(|i| i.state(&self.themes, &self.plugins) != catalog::State::Taken)
        };
        let themes = self.themes.iter().map(|t| (Kind::Theme, t.id.clone(), t.name.clone(), t.version.clone()));
        let plugins = self.plugins.iter().map(|p| (Kind::Plugin, p.id.clone(), p.name.clone(), p.version.clone()));
        let mut out: Vec<(Kind, String, String, String)> = Vec::new();
        for o in themes.chain(plugins).filter(|o| !known(o.0, &o.1)) {
            // A second copy in another folder goes along with the first one.
            if !out.iter().any(|x| x.0 == o.0 && x.1.eq_ignore_ascii_case(&o.1)) {
                out.push(o);
            }
        }
        out
    }

    fn install(&mut self, item: &Item) {
        self.error = item.install(&self.config_dir).err().unwrap_or_default();
        if self.error.is_empty() {
            if item.kind == Kind::Plugin && !self.config.plugins.contains(&item.id) {
                self.config.plugins.push(item.id.clone());
            }
            self.reload();
        }
    }

    /// Asks before uninstalling, and picks up the result.
    fn removal(&mut self, ui: &mut egui::Ui) {
        if let Some(r) = self.removal.as_ref().and_then(|r| r.try_recv().ok()) {
            self.removal = None;
            self.error = r.err().unwrap_or_default();
            self.reload();
        }
        if self.removal.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t!("Uninstalling …"));
            });
            self.doomed = None;
        }
        let Some((kind, id, name)) = self.doomed.clone() else { return };
        let (mut yes, mut no) = (false, false);
        let r = egui::Modal::new(egui::Id::unique("uninstall")).show(ui.ctx(), |ui| {
            ui.set_max_width(320.0);
            ui.heading(t!("Uninstall {}?", name));
            ui.label(t!("The folder goes to the recycle bin. Saved settings and data are kept in case you install it again."));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                yes = ui.button(t!("Uninstall")).clicked();
                no = ui.button(t!("Cancel")).clicked();
            });
        });
        if yes {
            self.uninstall(kind, &id, &name);
        }
        if yes || no || r.should_close() {
            self.doomed = None;
        }
    }

    fn uninstall(&mut self, kind: Kind, id: &str, name: &str) {
        let steam = self.steam.as_deref();
        let dirs = match kind {
            Kind::Theme => theme_dirs(&self.config_dir, steam),
            Kind::Plugin => plugin::dirs(&self.config_dir, steam),
        };
        // Off first, so that nothing in Steam still uses it.
        match kind {
            Kind::Theme if self.config.theme == id => self.config.theme.clear(),
            Kind::Theme => {}
            Kind::Plugin => self.config.plugins.retain(|p| p != id),
        }
        self.push();
        let (tx, rx) = channel();
        let (id, name) = (id.to_string(), name.to_string());
        std::thread::spawn(move || tx.send(catalog::remove(&catalog::copies(kind, &id, &dirs)).map_err(|e| t!("{} could not be uninstalled: {}", name, e))));
        self.removal = Some(rx);
    }

    fn update_items(&mut self, items: &[(Item, Vec<PathBuf>)]) {
        let failed: Vec<String> = items.iter().flat_map(|(i, dirs)| dirs.iter().filter_map(|d| i.write(d).err())).collect();
        self.error = failed.join("\n");
        self.reload();
    }

    fn catalog(&mut self, ui: &mut egui::Ui) {
        if self.catalog_rx.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t!("Loading the catalog …"));
            });
        } else if !self.catalog_error.is_empty() {
            ui.colored_label(Color32::from_rgb(230, 90, 80), &self.catalog_error);
            if ui.button(t!("Try again")).clicked() {
                self.catalog_asked = None;
            }
        }
        let updates = self.updates();
        if updates.len() > 1 && ui.button(t!("Update all")).clicked() {
            self.update_items(&updates);
        }
        let items = self.catalog.clone();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (kind, title) in [(Kind::Theme, t!("Themes")), (Kind::Plugin, t!("Plugins"))] {
                if !items.iter().any(|i| i.kind == kind) {
                    continue;
                }
                ui.add_space(8.0);
                ui.heading(title);
                if kind == Kind::Plugin {
                    ui.label(RichText::new(t!("Plugins have the same rights as programs on your PC. They are switched on right after installing.")).small());
                }
                for (n, i) in items.iter().enumerate().filter(|(_, i)| i.kind == kind) {
                    ui.add_space(6.0);
                    match self.pictures.get(n).cloned().flatten() {
                        Some(p) => {
                            ui.horizontal_top(|ui| {
                                self.thumbnail(ui, &i.name, p);
                                ui.vertical(|ui| self.entry(ui, i));
                            });
                        }
                        None => self.entry(ui, i),
                    }
                    ui.separator();
                }
            }
            // While the catalog is loading, everything would seem to come from elsewhere.
            let others = if self.catalog_rx.is_some() { Vec::new() } else { self.others() };
            if !others.is_empty() {
                ui.add_space(8.0);
                ui.heading(t!("Also installed"));
                ui.label(RichText::new(t!("Not from this catalog, so Omnivapor cannot update them.")).small());
            }
            for (kind, id, name, version) in others {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.strong(&name);
                    ui.weak(version);
                    ui.weak(if kind == Kind::Theme { t!("Theme") } else { t!("Plugin") });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(t!("Uninstall")).clicked() {
                            self.doomed = Some((kind, id, name.clone()));
                        }
                    });
                });
                ui.separator();
            }
        });
    }

    fn entry(&mut self, ui: &mut egui::Ui, i: &Item) {
        ui.horizontal(|ui| {
            ui.strong(&i.name);
            ui.weak(&i.version);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.action(ui, i));
        });
        ui.label(&i.description);
    }

    fn thumbnail(&mut self, ui: &mut egui::Ui, name: &str, picture: egui::TextureHandle) {
        let image = egui::Image::new(&picture).max_size(egui::vec2(224.0, 140.0)).corner_radius(4.0).alt_text(name).sense(egui::Sense::click());
        if ui.add(image).on_hover_cursor(egui::CursorIcon::ZoomIn).on_hover_text(t!("Enlarge")).clicked() {
            self.enlarged = Some((name.to_string(), picture));
        }
    }

    /// Shows the clicked picture as large as the window allows, until the next click or Escape.
    fn enlarged(&mut self, ui: &mut egui::Ui) {
        let Some((name, picture)) = &self.enlarged else { return };
        let room = ui.ctx().content_rect().size() - egui::vec2(40.0, 70.0);
        let r = egui::Modal::new(egui::Id::unique("picture")).show(ui.ctx(), |ui| {
            ui.strong(name);
            let image = egui::Image::new(picture).max_size(room).corner_radius(4.0).alt_text(name).sense(egui::Sense::click());
            ui.add(image).on_hover_cursor(egui::CursorIcon::ZoomOut).clicked()
        });
        if r.inner || r.should_close() {
            self.enlarged = None;
        }
    }

    /// The button of an entry in the catalog, or why there is none.
    fn action(&mut self, ui: &mut egui::Ui, i: &Item) {
        let state = i.state(&self.themes, &self.plugins);
        if matches!(state, catalog::State::Current | catalog::State::Old(_)) && ui.button(t!("Uninstall")).clicked() {
            let id = self.themes.iter().find(|t| i.kind == Kind::Theme && t.id.eq_ignore_ascii_case(&i.id)).map_or(&i.id, |t| &t.id).clone();
            self.doomed = Some((i.kind, id, i.name.clone()));
        }
        match (state, i.too_new()) {
            (catalog::State::Taken, _) => {
                ui.weak(t!("Name in use")).on_hover_text(t!("Something else with the same name is installed. It is not replaced."));
            }
            (catalog::State::New | catalog::State::Old(_), Some(v)) => {
                ui.weak(t!("Needs Omnivapor {}", v));
            }
            (catalog::State::New, None) => {
                if ui.button(t!("Install")).clicked() {
                    self.install(i);
                }
            }
            (catalog::State::Old(dirs), None) => {
                if ui.button(RichText::new(t!("Update")).strong()).clicked() {
                    self.update_items(&[(i.clone(), dirs)]);
                }
            }
            (catalog::State::Current, _) if i.kind == Kind::Plugin => {
                ui.weak(t!("Installed"));
            }
            (catalog::State::Current, _) => {
                let id = self.themes.iter().find(|t| t.id.eq_ignore_ascii_case(&i.id)).map(|t| t.id.clone()).unwrap_or_default();
                if self.config.enabled && self.config.theme == id {
                    ui.weak(t!("In use"));
                } else if ui.button(t!("Use")).clicked() {
                    self.config.theme = id;
                    self.config.enabled = true;
                    self.measure();
                    self.push();
                }
            }
        }
    }

    fn themes(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut self.config.enabled, t!("Apply theme")).changed();
            changed |= ui
                .checkbox(&mut self.config.scripts, t!("Scripts"))
                .on_hover_text(t!("Runs the theme's scripts. Many themes need them. They can control Steam, so only switch this on for themes you trust."))
                .changed();
            let name = self.current().map_or(t!("No theme").to_string(), |t| t.name.clone());
            let before = self.config.theme.clone();
            egui::ComboBox::from_id_salt("theme").selected_text(name).width(260.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.config.theme, String::new(), t!("No theme"));
                for t in &self.themes {
                    let label = if t.author.is_empty() { t.name.clone() } else { format!("{} ({})", t.name, t.author) };
                    ui.selectable_value(&mut self.config.theme, t.id.clone(), label);
                }
            });
            if self.config.theme != before {
                changed = true;
                self.measure();
            }
            if ui.button(t!("Reload")).on_hover_text(t!("Reads themes and plugins again")).clicked() {
                self.reload();
            }
        });
        if let Some((ok, all)) = self.compat.filter(|c| c.1 > 0) {
            ui.label(RichText::new(t!("{} of {} Steam classes used by the theme exist in your Steam version ({}%).", ok, all, ok * 100 / all)).small());
        }
        ui.separator();
        if let Some(t) = self.current().cloned() {
            if !t.conditions.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(t!("Options"));
                    ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t!("Search")).desired_width(200.0));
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
                    ui.strong(if g.is_empty() { t!("General") } else { g });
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
                                // Only apply when released, otherwise everything would be rebuilt for every pixel.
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
            ui.label(t!("No themes installed. You find some in the catalog. Your own belong in %APPDATA%\\Omnivapor\\themes."));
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
            self.other = self.steam.as_deref().map_or(steam::OtherLoader::Absent, steam::other_loader);
        }
        egui::Panel::bottom("log").resizable(true).default_size(110.0).show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.strong(t!("Log"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(t!("Licenses")).on_hover_text(t!("Licenses of the included packages")).clicked() {
                        self.error = show_licenses(&self.config_dir).err().unwrap_or_default();
                    }
                    let look = ui.checkbox(&mut self.config.look, t!("Check for updates"));
                    if look.on_hover_text(t!("Asks GitHub once a day for new versions of Omnivapor and of the themes and plugins in the catalog. They are only installed after you click.")).changed() {
                        self.asked = None;
                        self.catalog_asked = None;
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
            self.poll_catalog(ui.ctx());
            self.removal(ui);
            self.enlarged(ui);
            let updates = self.updates().len();
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.browse, false, t!("Installed"));
                let label = match updates {
                    0 => t!("Catalog").to_string(),
                    1 => t!("Catalog (1 update)").to_string(),
                    n => t!("Catalog ({} updates)", n),
                };
                ui.selectable_value(&mut self.browse, true, label);
            });
            ui.separator();
            if self.browse {
                self.catalog(ui);
            } else {
                self.plugins(ui);
                self.themes(ui);
            }
        });
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
}

/// Starts the background program, the installed one if autostart is set up.
fn start_background(a: &Args, auto: bool) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = if auto { autostart::installed_exe().filter(|p| p.is_file()).unwrap_or(me) } else { me };
    background::start(&exe, a)
}

/// Installs this version and lets it take over the background program.
fn autostart_on(a: &Args, steam: &Path) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let current = autostart::installed_exe().is_some_and(|p| autostart::same(&me, &p));
    if !current || !background::is_running(&a.config) {
        if !background::stop(&a.config) {
            return Err(t!("The running background program could not be stopped.").into());
        }
        let exe = autostart::install()?;
        background::start(&exe, a)?;
    }
    autostart::remember_version();
    autostart::enable(steam)
}

/// Opens the license texts in whatever program is set for text files.
fn show_licenses(dir: &Path) -> Result<(), String> {
    let file = dir.join("licenses.txt");
    std::fs::write(&file, include_str!("../data/licenses.txt")).map_err(|e| e.to_string())?;
    let open = if cfg!(windows) { "explorer" } else { "xdg-open" };
    std::process::Command::new(open).arg(file).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Brings a settings window that is already open to the front.
fn focus_window() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};
        let t: Vec<u16> = "Omnivapor\0".encode_utf16().collect();
        // SAFETY: t is null-terminated and outlives the call.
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
    if !a.check {
        a.note = migrate::run(&a.config).err().or(a.note);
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
    let auto = steam.as_deref().is_some_and(autostart::enabled);
    if auto && autostart::installed_is_newer() {
        // An old download was opened. It must not replace the newer installed version.
        if autostart::installed_exe().is_some_and(|e| window_command(&e, &a).spawn().is_ok()) {
            return;
        }
    }
    let Some(window) = background::lock(&a.config, "window.lock") else {
        focus_window();
        return;
    };
    if !a.config.join("config.json").exists() {
        let _ = config.save(&a.config);
    }
    let ready = match &steam {
        // A newer downloaded version replaces the installed one.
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
    // Without autostart, closing the window also removes the theme.
    if !steam.as_deref().is_some_and(autostart::enabled) {
        background::stop(&a.config);
    }
    let failed = r.is_err();
    if let Err(e) = r {
        let _ = std::fs::write(a.config.join("error.txt"), e.to_string());
    }
    let update = chosen.lock().unwrap().take();
    if let Some(u) = update {
        background::stop(&a.config);
        drop(window);
        update::apply(&u, &a);
    } else if failed {
        // This tells the previous version after an update that this one does not run.
        std::process::exit(1);
    }
}
