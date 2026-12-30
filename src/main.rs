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
mod look;
mod lua;
mod migrate;
mod plugin;
mod recolor;
mod steam;
mod theme;
mod tray;
mod update;

use eframe::egui::{self, RichText};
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

#[derive(Clone, Copy, PartialEq, Hash, Debug)]
enum Page {
    Themes,
    Plugins,
    Catalog,
    Settings,
    Log,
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
    page: Page,
    logo: Option<egui::TextureHandle>,
    /// How many of the notes have been closed.
    read: usize,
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
            page: Page::Themes, logo: None, read: 0, catalog: Vec::new(), pictures: Vec::new(), enlarged: None, catalog_rx: None, catalog_asked: None, catalog_error: String::new(), doomed: None, removal: None,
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

    /// Pages at the top, below them what Steam is doing and the button for it.
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status").resizable(false).show_separator_line(false).frame(egui::Frame::new()).show(ui, |ui| {
            self.status(ui);
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| self.steam_button(ui));
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let logo = self.logo.get_or_insert_with(|| ui.ctx().load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([64, 64], &icon(64)), egui::TextureOptions::LINEAR));
            ui.add(egui::Image::new(&*logo).fit_to_exact_size(egui::vec2(22.0, 22.0)));
            ui.label(look::strong("Omnivapor", 16.0));
        });
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        let updates = self.updates().len();
        for (page, text, count) in [
            (Page::Themes, t!("Themes"), 0),
            (Page::Plugins, t!("Plugins"), 0),
            (Page::Catalog, t!("Catalog"), updates),
            (Page::Settings, t!("Settings"), 0),
            (Page::Log, t!("Log"), 0),
        ] {
            if look::nav(ui, self.page == page, text, count).clicked() {
                self.page = page;
            }
        }
    }

    /// Whether Steam is connected. Until it is, the newest message says what is going on.
    fn status(&mut self, ui: &mut egui::Ui) {
        let r = &self.report;
        let newest = r.log.last().cloned().unwrap_or_default();
        let (color, text, more) = if !self.running {
            (look::RED, t!("Background program is not running"), String::new())
        } else if r.connected {
            (look::GREEN, t!("Connected to Steam"), t!("Theme active in {} of {} windows", r.themed, r.pages))
        } else if r.foreign {
            (look::YELLOW, t!("Steam is still starting or the port is in use"), newest)
        } else {
            (look::YELLOW, t!("Waiting for Steam"), newest)
        };
        ui.horizontal_top(|ui| {
            ui.add_space(4.0);
            let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 17.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, color);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(text).wrap());
                if !more.is_empty() {
                    look::two_lines(ui, &more);
                }
            });
        });
    }

    fn steam_button(&mut self, ui: &mut egui::Ui) {
        if self.steam.is_none() {
            return;
        }
        let wide = egui::vec2(ui.available_width(), 34.0);
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t!("Restarting Steam …"));
            });
        } else if !self.running {
            if ui.add_sized(wide, look::primary(t!("Start background program")).wrap()).clicked() {
                self.error = start_background(&self.args, self.auto).err().unwrap_or_default();
            }
        } else if !self.report.connected && self.other != steam::OtherLoader::Active {
            let hint = t!("Starts Steam with its debug interface open. If Steam is already running, it is restarted.");
            if ui.add_sized(wide, look::primary(t!("Start Steam"))).on_hover_text(hint).clicked() {
                self.run(None);
            }
        }
    }

    /// Everything that needs attention, above every page.
    fn banners(&mut self, ui: &mut egui::Ui) {
        if self.looked.elapsed() > Duration::from_secs(5) {
            self.looked = Instant::now();
            self.update = update::find();
        }
        self.poll_update(ui.ctx());
        if self.load.is_some() {
            look::banner(ui, look::WHITE, t!("Downloading update …"), |ui| {
                ui.spinner();
            });
        } else if let Some(u) = self.offer() {
            let mut clicked = false;
            let text = if u.notes.is_empty() { t!("Omnivapor restarts briefly.") } else { &u.notes };
            look::banner(ui, look::WHITE, text, |ui| clicked = ui.add(look::primary(t!("Update to {}", u.version))).clicked());
            if clicked && u.is_online() {
                let (tx, rx) = channel();
                let dir = self.config_dir.join("update");
                std::thread::spawn(move || tx.send(update::download(&u, &dir)));
                self.load = Some(rx);
            } else if clicked {
                *self.chosen.lock().unwrap() = Some(u);
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if self.report.safe_mode {
            look::banner(ui, look::RED, t!("Safe mode: theme and plugins were switched off because Steam quit twice."), |_| {});
        }
        if self.steam.is_none() {
            look::banner(ui, look::RED, t!("Steam was not found."), |_| {});
        }
        if self.other == steam::OtherLoader::Active && self.job.is_none() {
            let mut clicked = false;
            look::banner(ui, look::YELLOW, t!("Another theme loader is still active. Both at the same time would get in each other's way."), |ui| {
                let hint = t!("Quits Steam, renames wsock32.dll in the Steam folder and starts Steam again. Themes and settings are kept.");
                clicked = ui.add(look::primary(t!("Pause it and start Steam"))).on_hover_text(hint).clicked();
            });
            if clicked {
                self.run(Some(true));
            }
        }
        if !self.error.is_empty() {
            let mut closed = false;
            look::banner(ui, look::RED, &self.error, |ui| closed = ui.button(t!("Close")).clicked());
            if closed {
                self.error.clear();
            }
        }
        // Messages of this window, such as a theme that cannot be read. They are in the log as well.
        let mut read = self.read.min(self.notes.len());
        for n in &self.notes[read..] {
            look::banner(ui, look::YELLOW, n, |ui| {
                if ui.button(t!("Close")).clicked() {
                    read = self.notes.len();
                }
            });
        }
        self.read = read;
    }

    fn reload_button(&mut self, ui: &mut egui::Ui) {
        if ui.button(t!("Reload")).on_hover_text(t!("Reads themes and plugins again")).clicked() {
            self.reload();
        }
    }

    fn plugins(&mut self, ui: &mut egui::Ui) {
        look::title(ui, t!("Plugins"), |ui| {
            self.reload_button(ui);
            if !self.plugins.is_empty() {
                ui.label(look::small(t!("{} of {} on", self.active_plugins(), self.plugins.len())));
            }
        });
        if self.plugins.is_empty() {
            self.empty(ui, t!("No plugins installed. You find some in the catalog."));
            return;
        }
        let (mut changed, mut open) = (false, None);
        look::group(ui, |ui| {
            for (n, p) in self.plugins.iter().enumerate() {
                let mut on = p.problem.is_none() && self.config.plugins.contains(&p.id);
                let text = |ui: &mut egui::Ui| {
                    look::describe(ui, &p.name, &p.version, &p.description);
                    if let Some(e) = &p.problem {
                        ui.add(egui::Label::new(RichText::new(t!("Does not run: {}.", e)).small().color(look::YELLOW)).wrap());
                    }
                };
                look::row(ui, n == 0, text, |ui| {
                    let r = ui.add_enabled_ui(p.problem.is_none(), |ui| look::switch(ui, &mut on, &p.name)).inner;
                    if r.changed() {
                        self.config.plugins.retain(|i| *i != p.id);
                        if on {
                            self.config.plugins.push(p.id.clone());
                        }
                        changed = true;
                    }
                    // Not every plugin has settings, and Steam has to be running for them.
                    if on && self.report.panels.contains(&p.id) && ui.button(t!("Settings")).on_hover_text(t!("Opens in Steam.")).clicked() {
                        open = Some(p.id.clone());
                    }
                });
            }
        });
        ui.add_space(8.0);
        ui.add(egui::Label::new(look::small(t!("Plugins have the same rights as programs on your PC. Only switch on what you know. When you switch one off, Steam rebuilds its interface."))).wrap());
        if changed {
            self.push();
        }
        if let Some(id) = open {
            if !background::open_panel(&self.config_dir, &id) {
                self.notes.push(t!("The settings could not be opened.").into());
            }
        }
    }

    /// Shown instead of an empty list, with the way to the catalog.
    fn empty(&mut self, ui: &mut egui::Ui, text: &str) {
        look::group(ui, |ui| {
            ui.add_space(14.0);
            ui.add(egui::Label::new(text).wrap());
            ui.add_space(12.0);
            if ui.add(look::primary(t!("Open the catalog"))).clicked() {
                self.page = Page::Catalog;
            }
            ui.add_space(14.0);
        });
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
        self.read = 0;
        self.config.reload += 1;
        self.measure();
        self.push();
    }

    /// Loads the catalog once a day, or as soon as it is opened if the daily search is off.
    fn poll_catalog(&mut self, ctx: &egui::Context) {
        if (self.config.look || self.page == Page::Catalog) && self.catalog_rx.is_none() && self.catalog_asked.is_none_or(|t| t.elapsed() > update::PAUSE) {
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
        let r = egui::Modal::new(egui::Id::unique("uninstall")).frame(look::dialog(ui)).show(ui.ctx(), |ui| {
            ui.set_max_width(340.0);
            ui.label(look::strong(t!("Uninstall {}?", name), 18.0));
            ui.label(t!("The folder goes to the recycle bin. Saved settings and data are kept in case you install it again."));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                yes = ui.add(look::danger(t!("Uninstall"))).clicked();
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
        let updates = self.updates();
        let mut all = false;
        look::title(ui, t!("Catalog"), |ui| all = updates.len() > 1 && ui.add(look::primary(t!("Update all"))).clicked());
        if all {
            self.update_items(&updates);
        }
        if self.catalog_rx.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t!("Loading the catalog …"));
            });
        } else if !self.catalog_error.is_empty() {
            let mut again = false;
            look::banner(ui, look::RED, &self.catalog_error, |ui| again = ui.button(t!("Try again")).clicked());
            if again {
                self.catalog_asked = None;
            }
        }
        let items = self.catalog.clone();
        let (themes, plugins): (Vec<_>, Vec<_>) = items.iter().zip(self.pictures.clone()).partition(|(i, _)| i.kind == Kind::Theme);
        if !themes.is_empty() {
            ui.label(look::strong(t!("Themes"), 15.5));
            ui.add_space(2.0);
            ui.scope(|ui| look::grid(ui, &themes, 270.0, |w| look::picture_height(w) + 118.0, |ui, rect, (i, p)| self.offered_theme(ui, rect, i, p.as_ref())));
        }
        if !plugins.is_empty() {
            look::section(ui, t!("Plugins"));
            look::group(ui, |ui| {
                for (n, (i, _)) in plugins.iter().enumerate() {
                    look::row(ui, n == 0, |ui| look::describe(ui, &i.name, &i.version, &i.description), |ui| self.action(ui, i));
                }
            });
            ui.add_space(4.0);
            ui.add(egui::Label::new(look::small(t!("Plugins have the same rights as programs on your PC. They are switched on right after installing."))).wrap());
        }
        // While the catalog is loading, everything would seem to come from elsewhere.
        let others = if self.catalog_rx.is_some() { Vec::new() } else { self.others() };
        if others.is_empty() {
            return;
        }
        look::section(ui, t!("Also installed"));
        look::group(ui, |ui| {
            for (n, (kind, id, name, version)) in others.into_iter().enumerate() {
                let sort = if kind == Kind::Theme { t!("Theme") } else { t!("Plugin") };
                look::row(ui, n == 0, |ui| look::describe(ui, &name, &format!("{version}  {sort}"), ""), |ui| {
                    if ui.button(t!("Uninstall")).clicked() {
                        self.doomed = Some((kind, id, name.clone()));
                    }
                });
            }
        });
        ui.add_space(4.0);
        ui.label(look::small(t!("Not from this catalog, so Omnivapor cannot update them.")));
    }

    /// Card of a theme in the catalog. A click on the picture enlarges it.
    fn offered_theme(&mut self, ui: &mut egui::Ui, rect: egui::Rect, i: &Item, picture: Option<&egui::TextureHandle>) {
        look::card(ui, rect, false);
        let top = look::cover(ui, rect, picture, &i.name);
        if let Some(p) = picture {
            let r = ui.interact(top, ui.scope_id().with(("picture", &i.id)), egui::Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {}", t!("Enlarge"), i.name)));
            look::card_frame(ui, rect, false, r.has_focus());
            if r.on_hover_cursor(egui::CursorIcon::ZoomIn).on_hover_text(t!("Enlarge")).clicked() {
                self.enlarged = Some((i.name.clone(), p.clone()));
            }
        }
        let inner = egui::Rect::from_min_max(top.left_bottom() + egui::vec2(14.0, 10.0), rect.max - egui::vec2(14.0, 12.0));
        let ui = &mut ui.new_child(egui::UiBuilder::new().id_salt(&i.id).max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 3.0);
        ui.spacing_mut().interact_size.y = 0.0;
        look::describe(ui, &i.name, &i.version, "");
        look::two_lines(ui, &i.description);
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.spacing_mut().interact_size.y = 30.0;
            ui.horizontal(|ui| self.action(ui, i))
        });
    }

    /// Shows the clicked picture as large as the window allows, until the next click or Escape.
    fn enlarged(&mut self, ui: &mut egui::Ui) {
        let Some((name, picture)) = &self.enlarged else { return };
        let room = ui.ctx().content_rect().size() - egui::vec2(72.0, 110.0);
        let r = egui::Modal::new(egui::Id::unique("picture")).frame(look::dialog(ui)).show(ui.ctx(), |ui| {
            ui.label(look::strong(name, 15.5));
            let image = egui::Image::new(picture).max_size(room).corner_radius(6.0).alt_text(name).sense(egui::Sense::click());
            ui.add(image).on_hover_cursor(egui::CursorIcon::ZoomOut).clicked()
        });
        if r.inner || r.should_close() {
            self.enlarged = None;
        }
    }

    /// The buttons of an entry in the catalog, or why there are none. The next step comes first.
    fn action(&mut self, ui: &mut egui::Ui, i: &Item) {
        let state = i.state(&self.themes, &self.plugins);
        let installed = matches!(state, catalog::State::Current | catalog::State::Old(_));
        // Text as tall as a button, so that both stand on one line.
        let note = |ui: &mut egui::Ui, text: String| ui.add(egui::Button::new(look::small(text)).frame(false).sense(egui::Sense::hover()));
        match (state, i.too_new()) {
            (catalog::State::Taken, _) => {
                note(ui, t!("Name in use").into()).on_hover_text(t!("Something else with the same name is installed. It is not replaced."));
            }
            (catalog::State::New | catalog::State::Old(_), Some(v)) => {
                note(ui, t!("Needs Omnivapor {}", v));
            }
            (catalog::State::New, None) => {
                if ui.add(look::primary(t!("Install"))).clicked() {
                    self.install(i);
                }
            }
            (catalog::State::Old(dirs), None) => {
                if ui.add(look::primary(t!("Update"))).clicked() {
                    self.update_items(&[(i.clone(), dirs)]);
                }
            }
            (catalog::State::Current, _) if i.kind == Kind::Plugin => {}
            (catalog::State::Current, _) => {
                let id = self.themes.iter().find(|t| t.id.eq_ignore_ascii_case(&i.id)).map(|t| t.id.clone()).unwrap_or_default();
                if self.config.enabled && self.config.theme == id {
                    note(ui, t!("In use").into());
                } else if ui.add(look::primary(t!("Use"))).clicked() {
                    self.choose(id);
                }
            }
        }
        if installed && ui.button(t!("Uninstall")).clicked() {
            let id = self.themes.iter().find(|t| i.kind == Kind::Theme && t.id.eq_ignore_ascii_case(&i.id)).map_or(&i.id, |t| &t.id).clone();
            self.doomed = Some((i.kind, id, i.name.clone()));
        }
    }

    /// Applies this theme.
    fn choose(&mut self, id: String) {
        self.config.theme = id;
        self.config.enabled = true;
        self.measure();
        self.push();
    }

    /// The picture from the catalog, if it is loaded and has this theme.
    fn picture(&self, t: &Theme) -> Option<&egui::TextureHandle> {
        let same = |i: &Item| i.kind == Kind::Theme && i.id.eq_ignore_ascii_case(&t.id) && i.state(&self.themes, &self.plugins) != catalog::State::Taken;
        self.pictures.get(self.catalog.iter().position(same)?)?.as_ref()
    }

    fn themes(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        look::title(ui, t!("Themes"), |ui| {
            changed = look::switch(ui, &mut self.config.enabled, t!("Apply theme")).changed();
            ui.label(t!("Apply theme"));
            ui.add_space(8.0);
            self.reload_button(ui);
        });
        if self.themes.is_empty() {
            self.empty(ui, t!("No themes installed. You find some in the catalog. Your own belong in %APPDATA%\\Omnivapor\\themes."));
        }
        let mut chosen = None;
        let themes = self.themes.clone();
        ui.scope(|ui| {
            look::grid(ui, &themes, 200.0, |w| look::picture_height(w) + 58.0, |ui, rect, t| {
                let active = self.config.enabled && self.config.theme == t.id;
                let r = ui.interact(rect, ui.scope_id().with(&t.dir), egui::Sense::click());
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, active, &t.name));
                look::card(ui, rect, r.hovered());
                let top = look::cover(ui, rect, self.picture(t), &t.name);
                look::card_frame(ui, rect, active, r.has_focus());
                let inner = egui::Rect::from_min_max(top.left_bottom() + egui::vec2(14.0, 10.0), rect.max - egui::vec2(14.0, 4.0));
                let ui = &mut ui.new_child(egui::UiBuilder::new().id_salt(&t.dir).max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(look::strong(&t.name, 14.0)).truncate());
                let about = [&t.version, &t.author].into_iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(", ");
                ui.add(egui::Label::new(look::small(about)).truncate());
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !active {
                    chosen = Some(t.id.clone());
                }
            });
        });
        if let Some(id) = chosen {
            self.choose(id);
        }
        if let Some(t) = self.current().cloned() {
            changed |= self.options(ui, &t);
        }
        if changed {
            self.push();
        }
    }

    /// The options of the chosen theme. Returns whether one was changed.
    fn options(&mut self, ui: &mut egui::Ui, t: &Theme) -> bool {
        let mut changed = false;
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            ui.label(look::strong(&t.name, 18.0));
            if t.conditions.len() > 6 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t!("Search")).desired_width(180.0));
                });
            } else {
                self.filter.clear();
            }
        });
        if let Some((ok, all)) = self.compat.filter(|c| c.1 > 0) {
            ui.add(egui::Label::new(look::small(t!("{} of {} Steam classes used by the theme exist in your Steam version ({}%).", ok, all, ok * 100 / all))).wrap());
        }
        let options = self.config.options.entry(t.id.clone()).or_default();
        let needle = self.filter.to_lowercase();
        let mut groups: Vec<&str> = Vec::new();
        for c in &t.conditions {
            if !groups.contains(&c.group.as_str()) {
                groups.push(&c.group);
            }
        }
        // One group without a name needs no heading.
        let plain = groups == [""];
        for g in groups {
            let items: Vec<_> = t.conditions.iter().filter(|c| c.group == g && c.name.to_lowercase().contains(&needle)).collect();
            if items.is_empty() {
                continue;
            }
            if plain {
                ui.add_space(6.0);
            } else {
                look::section(ui, if g.is_empty() { t!("General") } else { g });
            }
            look::group(ui, |ui| {
                for (n, c) in items.into_iter().enumerate() {
                    let now = t.value(c, options).to_string();
                    look::row(ui, n == 0, |ui| look::describe(ui, &c.name, "", &c.description), |ui| {
                        if let Some(s) = &c.slider {
                            let mut v = now.parse::<f64>().unwrap_or(s.min);
                            ui.spacing_mut().interact_size.y = 24.0;
                            ui.visuals_mut().selection.bg_fill = look::DIM;
                            let r = ui.add(egui::Slider::new(&mut v, s.min..=s.max.max(s.min)).step_by(s.step).suffix(&s.unit));
                            if r.changed() {
                                options.insert(c.name.clone(), v.to_string());
                            }
                            // Only apply when released, otherwise everything would be rebuilt for every pixel.
                            changed |= r.drag_stopped() || (r.changed() && !r.dragged());
                        } else if let Some((off, on)) = c.off_and_on() {
                            let mut v = now == on;
                            if look::switch(ui, &mut v, &c.name).changed() {
                                options.insert(c.name.clone(), if v { on } else { off }.to_string());
                                changed = true;
                            }
                        } else {
                            let mut v = now.clone();
                            egui::ComboBox::from_id_salt(&c.name).selected_text(&v).width(200.0).show_ui(ui, |ui| {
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
            });
        }
        changed
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        look::title(ui, t!("Settings"), |_| {});
        let toggle = |ui: &mut egui::Ui, on: &mut bool, name: &str| look::switch(ui, on, name).changed();
        let (mut auto, mut look_for, mut scripts) = (self.auto, self.config.look, self.config.scripts);
        let (mut set_auto, mut set_look, mut set_scripts, mut back, mut licenses) = (false, false, false, false, false);
        look::group(ui, |ui| {
            let (name, text) = (t!("Start automatically with Steam"), t!("Omnivapor starts with Windows and waits next to the clock. Start Steam as usual and the theme is there. Steam's debug interface is then open on every start, even without Omnivapor."));
            look::row(ui, true, |ui| look::describe(ui, name, "", text), |ui| {
                ui.add_enabled_ui(self.steam.is_some() && self.job.is_none(), |ui| set_auto = toggle(ui, &mut auto, name));
            });
            let (name, text) = (t!("Check for updates"), t!("Asks GitHub once a day for new versions of Omnivapor and of the themes and plugins in the catalog. They are only installed after you click."));
            look::row(ui, false, |ui| look::describe(ui, name, "", text), |ui| set_look = toggle(ui, &mut look_for, name));
            let (name, text) = (t!("Theme scripts"), t!("Runs the theme's scripts. Many themes need them. They can control Steam, so only switch this on for themes you trust."));
            look::row(ui, false, |ui| look::describe(ui, name, "", text), |ui| set_scripts = toggle(ui, &mut scripts, name));
            if self.other == steam::OtherLoader::Paused {
                let text = |ui: &mut egui::Ui| look::describe(ui, t!("The other theme loader is paused"), "", t!("Undoes the pause and restarts Steam."));
                look::row(ui, false, text, |ui| back = ui.add_enabled(self.job.is_none(), egui::Button::new(t!("Back to the other theme loader"))).clicked());
            }
        });
        ui.add_space(look::GAP);
        look::group(ui, |ui| {
            let text = |ui: &mut egui::Ui| look::describe(ui, "Omnivapor", env!("CARGO_PKG_VERSION"), t!("Licenses of the included packages"));
            look::row(ui, true, text, |ui| licenses = ui.button(t!("Licenses")).clicked());
        });
        if set_auto {
            self.set_auto(auto);
        }
        if set_look {
            self.config.look = look_for;
            self.asked = None;
            self.catalog_asked = None;
        }
        self.config.scripts = scripts;
        if set_look || set_scripts {
            self.push();
        }
        if back {
            self.run(Some(false));
        }
        if licenses {
            self.error = show_licenses(&self.config_dir).err().unwrap_or_default();
        }
    }

    fn log(&mut self, ui: &mut egui::Ui) {
        let lines: Vec<&String> = self.report.log.iter().chain(&self.notes).collect();
        look::title(ui, t!("Log"), |ui| {
            if ui.button(t!("Copy")).clicked() {
                ui.ctx().copy_text(lines.iter().map(|l| l.as_str()).collect::<Vec<_>>().join("\n"));
            }
        });
        look::group(ui, |ui| {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            for l in lines {
                ui.add(egui::Label::new(l).wrap().selectable(true));
            }
            ui.add_space(8.0);
        });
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
        self.poll_catalog(ui.ctx());
        let side = egui::Frame::new().fill(look::SIDE).inner_margin(12);
        egui::Panel::left("pages").exact_size(208.0).resizable(false).show_separator_line(false).frame(side).show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(look::BACK)).show(ui, |ui| {
            // Every page keeps its own scroll position. The margin is inside, so that the bar stands at the edge.
            egui::ScrollArea::vertical().id_salt(self.page).auto_shrink(false).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin::symmetric(24, 18)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let top = ui.cursor().top();
                    self.banners(ui);
                    if ui.cursor().top() > top {
                        ui.add_space(10.0);
                    }
                    self.removal(ui);
                    match self.page {
                        Page::Themes => self.themes(ui),
                        Page::Plugins => self.plugins(ui),
                        Page::Catalog => self.catalog(ui),
                        Page::Settings => self.settings(ui),
                        Page::Log => self.log(ui),
                    }
                });
            });
        });
        self.enlarged(ui);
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
            .with_inner_size([960.0, 700.0])
            .with_min_inner_size([680.0, 460.0])
            .with_icon(egui::IconData { rgba: icon(64), width: 64, height: 64 }),
        ..Default::default()
    };
    let b = a.clone();
    let s = steam.clone();
    let chosen = Arc::new(Mutex::new(None));
    let chosen_in = chosen.clone();
    let r = eframe::run_native("Omnivapor", native, Box::new(move |c| {
        look::setup(&c.egui_ctx);
        Ok(Box::new(App::new(b, notes, config, s, themes, chosen_in)))
    }));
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
