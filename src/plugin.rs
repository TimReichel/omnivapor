//! Finds plugins, starts their Lua parts and passes calls between the interface and Lua.
use crate::css::ClassMap;
use crate::lua::MARK;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// The plugin SDK calls the backend through this function.
pub const BINDING: &str = "__private_millennium_ffi_do_not_use__";
const RESPOND: &str = "window.MILLENNIUM_PRIVATE_INTERNAL_FOREIGN_FUNCTION_INTERFACE_DO_NOT_USE?.__handleResponse";
/// Isolated world on web pages in which plugins run.
pub const WORLD: &str = "sidecar";
/// Hands plugins data of the page on request, see web.js.
pub const MIRROR: &str = r#"(()=>{if(window.top!==window)return;addEventListener("omnivapor-read",e=>{let t;try{t=JSON.stringify(window[e.detail])}catch{}dispatchEvent(new CustomEvent("omnivapor-value",{detail:t??""}))})})()"#;
/// How often a crashed Lua part is restarted.
const RETRIES: u32 = 3;

#[derive(Clone, PartialEq, Debug)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub dir: PathBuf,
    backend: Option<PathBuf>,
    /// Fingerprint of the Lua files, so that a changed Lua part is started again.
    lua: u64,
    /// Why the plugin cannot run.
    pub problem: Option<String>,
}

/// A finished script of the plugin, in one of the two folders plugins use for that.
fn built(dir: &Path, file: &str) -> Option<PathBuf> {
    [".millennium/Dist", "dist"].iter().map(|d| dir.join(d).join(file)).find(|p| p.is_file())
}

fn hash_lua(dir: &Path, h: &mut DefaultHasher) {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    for p in all {
        if p.is_dir() {
            hash_lua(&p, h);
        } else if p.extension().is_some_and(|e| e == "lua") {
            (&p, std::fs::read(&p).unwrap_or_default()).hash(h);
        }
    }
}

/// Opens a plugin's settings page. The script returns "open" or a reason why it did not work.
pub fn panel_script(id: &str) -> String {
    include_str!("panel.js")
        .replace("$NAME", &json!(id).to_string())
        .replace("$BROKEN", &json!(t!("This plugin's settings cannot be shown:")).to_string())
        .replace("$CLOSE", &json!(t!("Close")).to_string())
}

impl Plugin {
    fn load(dir: &Path) -> Option<Plugin> {
        let folder = dir.file_name()?.to_string_lossy().into_owned();
        let raw = std::fs::read_to_string(dir.join("plugin.json")).ok()?;
        let data: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
        let text = |k: &str| data[k].as_str().unwrap_or_default().to_string();
        let id = Some(text("name")).filter(|n| !n.is_empty()).unwrap_or(folder);
        let folder = data["backend"].as_str().unwrap_or("backend");
        let wants = data["useBackend"].as_bool().unwrap_or(true);
        let safe = id.len() < 100 && id.chars().all(|c| c.is_alphanumeric() || "-_. ".contains(c)) && !id.starts_with('.');
        let problem = if data.is_null() {
            Some(t!("plugin.json is invalid").to_string())
        } else if !safe {
            Some(t!("invalid name in plugin.json").into())
        } else if built(dir, "index.js").is_none() {
            Some(t!("the built file dist/index.js is missing").into())
        } else if wants && data["backendType"] != "lua" {
            Some(t!("it needs Python, which is not supported").into())
        } else if wants && !dir.join(folder).join("main.lua").is_file() {
            Some(t!("the Lua part main.lua is missing").into())
        } else {
            None
        };
        let backend = (wants && problem.is_none()).then(|| dir.join(folder));
        let mut lua = DefaultHasher::new();
        if let Some(b) = &backend {
            hash_lua(b, &mut lua);
        }
        Some(Plugin {
            lua: lua.finish(),
            name: Some(text("common_name")).filter(|n| !n.is_empty()).unwrap_or(id.clone()),
            description: text("description"),
            version: text("version"),
            backend,
            dir: dir.to_path_buf(),
            id,
            problem,
        })
    }

    /// The part for store and community pages, if the plugin has one.
    fn web(&self) -> Option<Piece> {
        let raw = std::fs::read(built(&self.dir, "webkit.js")?).ok()?;
        Some(piece(&self.id, "", &String::from_utf8_lossy(&raw)))
    }

    /// Identifier including the content, so that a changed plugin is loaded again, and the script for Steam's interface.
    pub fn script(&self, map: &ClassMap) -> Option<(String, String)> {
        let raw = std::fs::read(built(&self.dir, "index.js")?).ok()?;
        // Some plugins have old class names hard-coded.
        let mut code = map.rewrite_js(&String::from_utf8_lossy(&raw));
        // Small fixes for plugins that can no longer cope with the current Steam interface.
        let fixes: Value = serde_json::from_str(include_str!("../data/plugin-fixes.json")).unwrap_or_default();
        for f in fixes[&self.id].as_array().into_iter().flatten() {
            if let (Some(old), Some(new)) = (f[0].as_str(), f[1].as_str()) {
                code = code.replace(old, new);
            }
        }
        let mut h = DefaultHasher::new();
        code.hash(&mut h);
        let mark = format!("{}@{:016x}", self.id, h.finish());
        let js = include_str!("plugin.js").replace("$NAME", &json!(self.id).to_string()).replace("$MARK", &json!(mark).to_string());
        Some((mark, js.replace("/*$CODE*/", &code)))
    }
}

/// Identifier and script.
pub type Piece = (String, String);

fn piece(plugin: &str, pattern: &str, code: &str) -> Piece {
    let mut h = DefaultHasher::new();
    (pattern, code).hash(&mut h);
    let key = format!("{plugin}@{:016x}", h.finish());
    // Steam uses these names for the data of its web pages.
    let globals = fancy_regex::Regex::new(r"\bg_[A-Za-z]\w{2,60}").expect("valid pattern");
    let names: std::collections::BTreeSet<&str> = globals.find_iter(code).flatten().map(|m| m.as_str()).collect();
    let js = format!("window.__sidecarWeb?.run({},{},{},{},async()=>{{\"use strict\";\n{code}\n}})", json!(key), json!(plugin), json!(pattern), json!(names));
    (key, js)
}

/// A file that a plugin has registered for web pages from Lua.
#[derive(PartialEq)]
struct Module {
    plugin: String,
    css: bool,
    path: PathBuf,
    pattern: String,
}

impl Module {
    fn piece(&self) -> Option<Piece> {
        let text = String::from_utf8_lossy(&std::fs::read(&self.path).ok()?).into_owned();
        let code = if self.css { format!("window.__sidecarWeb.css({})", json!(text)) } else { text };
        Some(piece(&self.plugin, &self.pattern, &code))
    }
}

pub fn dirs(config: &Path, steam: Option<&Path>) -> Vec<PathBuf> {
    let mut d = vec![config.join("plugins")];
    d.extend(steam.into_iter().flat_map(|s| [s.join("millennium").join("plugins"), s.join("plugins")]));
    d
}

pub fn list(dirs: &[PathBuf]) -> Vec<Plugin> {
    let mut out: Vec<Plugin> = Vec::new();
    for d in dirs {
        let mut found: Vec<Plugin> = std::fs::read_dir(d).into_iter().flatten().flatten().filter_map(|e| Plugin::load(&e.path())).collect();
        found.sort_by_key(|p| p.name.to_lowercase());
        for p in found {
            if !out.iter().any(|o| o.id == p.id) {
                out.push(p);
            }
        }
    }
    out
}

enum Event {
    Line(Value),
    Gone,
}

struct Host {
    child: Child,
    input: Sender<Value>,
    /// Tells messages of a replaced process apart.
    run: u64,
}

impl Host {
    fn start(p: &Plugin, backend: &Path, steam: &Path, run: u64, tx: Sender<(String, u64, Event)>) -> std::io::Result<Host> {
        let mut c = Command::new(std::env::current_exe()?);
        c.arg("--plugin").arg(&p.id).arg(backend).arg(steam);
        c.current_dir(&p.dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let mut child = c.spawn()?;
        let (mut stdin, stdout) = (child.stdin.take().expect("piped stdin"), child.stdout.take().expect("piped stdout"));
        // A thread of its own, because a busy plugin does not read its input and Omnivapor must not wait.
        let (input, rx) = channel::<Value>();
        std::thread::spawn(move || {
            for v in rx {
                if writeln!(stdin, "{v}").and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let id = p.id.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let mut line = Vec::new();
            while r.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                if let Some(v) = String::from_utf8_lossy(&line).strip_prefix(MARK).and_then(|l| serde_json::from_str(l).ok()) {
                    if tx.send((id.clone(), run, Event::Line(v))).is_err() {
                        return;
                    }
                }
                line.clear();
            }
            let _ = tx.send((id, run, Event::Gone));
        });
        Ok(Host { child, input, run })
    }
}

/// The plugin SDK. A copy in the settings folder takes precedence.
pub fn sdk(store: &Path) -> String {
    std::fs::read_to_string(store.join("sdk.js")).unwrap_or_else(|_| include_str!("../data/sdk.js").into())
}

/// Where a call came from: session and world of a web page, or None for Steam's own interface.
pub type Origin = Option<(String, u64)>;

/// What the engine should run in Steam.
pub enum Task {
    /// Just run it.
    Eval(String),
    /// Run it where the call came from.
    Reply(Origin, String),
    /// Run it and return the result with `answer`.
    Front { plugin: String, run: u64, ask: u64, js: String },
    Say(String),
}

pub struct Plugins {
    active: Vec<Plugin>,
    hosts: HashMap<String, Host>,
    crashes: HashMap<String, u32>,
    /// Open calls: number -> (plugin, origin, number there).
    calls: HashMap<u64, (String, Origin, u64)>,
    /// Files for web pages registered from Lua.
    modules: HashMap<u64, Module>,
    /// Goes up when `web` has changed.
    pub web_revision: u64,
    next: u64,
    tx: Sender<(String, u64, Event)>,
    rx: Receiver<(String, u64, Event)>,
    store: PathBuf,
    steam: PathBuf,
}

fn response(from: &Origin, call: u64, ok: bool, value: Value) -> Task {
    Task::Reply(from.clone(), format!("{RESPOND}({call},{})", json!({"success": ok, "returnJson": value})))
}

impl Plugins {
    pub fn new(store: &Path, steam: &Path) -> Plugins {
        let (tx, rx) = channel();
        Plugins {
            active: Vec::new(),
            hosts: HashMap::new(),
            crashes: HashMap::new(),
            calls: HashMap::new(),
            modules: HashMap::new(),
            web_revision: 0,
            next: 0,
            tx,
            rx,
            store: store.join("plugin-data"),
            steam: steam.to_path_buf(),
        }
    }

    pub fn active(&self) -> &[Plugin] {
        &self.active
    }

    /// Everything that should run on store and community pages.
    pub fn web(&self) -> Vec<Piece> {
        let mut own: Vec<(&u64, &Module)> = self.modules.iter().collect();
        own.sort_by_key(|(id, _)| **id);
        let mut out: Vec<Piece> = self.active.iter().filter_map(Plugin::web).chain(own.into_iter().filter_map(|(_, m)| m.piece())).collect();
        if !out.is_empty() {
            let js = include_str!("web.js").replace("$BINDING", BINDING).replace("$SDK", &sdk(self.store.parent().unwrap_or(&self.store)));
            out.insert(0, ("grundlage".into(), js));
        }
        out
    }

    fn add_module(&mut self, plugin: &str, d: &Value) -> Result<Value, String> {
        let given = d["path"].as_str().filter(|p| !p.is_empty()).ok_or("path is missing")?;
        let own = self.active.iter().find(|p| p.id == plugin).map(|p| p.dir.join(given));
        // Plugins give the path relative to Steam's folder "steamui".
        let path = Some(self.steam.join("steamui").join(given)).filter(|p| p.is_file()).or(own).filter(|p| p.is_file());
        let path = path.ok_or_else(|| format!("{given} was not found"))?;
        let pattern = d["pattern"].as_str().unwrap_or(".*").to_string();
        let m = Module { plugin: plugin.into(), css: d["css"] == true, path, pattern };
        if let Some((id, _)) = self.modules.iter().find(|(_, o)| **o == m) {
            return Ok(json!(id));
        }
        self.next += 1;
        self.modules.insert(self.next, m);
        self.web_revision += 1;
        Ok(json!(self.next))
    }

    fn remove_module(&mut self, plugin: &str, id: Option<u64>) -> bool {
        let Some(id) = id.filter(|i| self.modules.get(i).is_some_and(|m| m.plugin == plugin)) else { return false };
        self.modules.remove(&id);
        self.web_revision += 1;
        true
    }

    /// Brings the running Lua parts in line with the selection.
    pub fn set(&mut self, wanted: Vec<Plugin>) -> Vec<Task> {
        let keep: HashSet<&str> = wanted.iter().map(|p| p.id.as_str()).collect();
        // An updated plugin starts afresh.
        let changed: HashSet<&str> = self.active.iter().filter(|a| wanted.iter().any(|p| p.id == a.id && p != *a)).map(|a| a.id.as_str()).collect();
        let stays = |id: &str| keep.contains(id) && !changed.contains(id);
        let gone: Vec<String> = self.hosts.keys().filter(|k| !stays(k)).cloned().collect();
        self.crashes.retain(|k, _| stays(k));
        self.modules.retain(|_, m| stays(&m.plugin));
        self.stop(&gone);
        self.web_revision += 1;
        self.active = wanted;
        let new: Vec<Plugin> = self.active.iter().filter(|p| !self.hosts.contains_key(&p.id) && !self.crashes.contains_key(&p.id)).cloned().collect();
        new.iter().filter_map(|p| self.start(p)).collect()
    }

    fn start(&mut self, p: &Plugin) -> Option<Task> {
        let backend = p.backend.as_ref()?;
        self.next += 1;
        match Host::start(p, backend, &self.steam, self.next, self.tx.clone()) {
            Ok(h) => {
                self.hosts.insert(p.id.clone(), h);
                None
            }
            Err(e) => Some(Task::Say(t!("Plugin {}: Lua part does not start: {}", p.name, e))),
        }
    }

    fn stop(&mut self, ids: &[String]) {
        let mut old: Vec<Host> = ids.iter().filter_map(|i| self.hosts.remove(i)).collect();
        for h in &old {
            let _ = h.input.send(json!({"do": "quit"}));
        }
        // Leave a moment for cleaning up, then end it.
        let end = Instant::now() + Duration::from_millis(600);
        while Instant::now() < end && old.iter_mut().any(|h| matches!(h.child.try_wait(), Ok(None))) {
            std::thread::sleep(Duration::from_millis(20));
        }
        for h in &mut old {
            let _ = h.child.kill();
            let _ = h.child.wait();
        }
    }

    fn title(&self, id: &str) -> String {
        self.active.iter().find(|p| p.id == id).map_or(id, |p| &p.name).to_string()
    }

    fn data(&self, plugin: &str) -> Map<String, Value> {
        let read = std::fs::read(self.store.join(format!("{plugin}.json"))).ok();
        read.and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
    }

    /// Reads or changes a plugin's settings. The other side is told about changes.
    fn config(&mut self, plugin: &str, what: &str, args: &Value, from_lua: bool, out: &mut Vec<Task>) -> Result<Value, String> {
        if !self.active.iter().any(|p| p.id == plugin) {
            return Err("plugin is not active".into());
        }
        let mut all = self.data(plugin);
        let key = args["key"].as_str().unwrap_or_default().to_string();
        if key.is_empty() && !what.ends_with("all") {
            return Err("missing key".into());
        }
        let new = match what {
            "get" => return Ok(all.get(&key).cloned().unwrap_or(Value::Null)),
            "all" => return Ok(Value::Object(all)),
            "set" => {
                all.insert(key.clone(), args["value"].clone());
                args["value"].clone()
            }
            "delete" => {
                all.remove(&key);
                Value::Null
            }
            "delete_all" => {
                all.clear();
                Value::Null
            }
            _ => return Err("unknown config method".into()),
        };
        let raw = serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&self.store)
            .and_then(|_| crate::write_atomic(&self.store.join(format!("{plugin}.json")), &raw))
            .map_err(|e| e.to_string())?;
        if from_lua {
            out.push(Task::Eval(format!("window.__millennium_plugin_config_changed__?.({},{},{})", json!(plugin), json!(key), json!(new.to_string()))));
        } else if let Some(h) = self.hosts.get(plugin) {
            let _ = h.input.send(json!({"do": "config", "key": key, "value": new}));
        }
        Ok(json!({"success": true}))
    }

    /// A call from Steam's interface or from a plugin on a web page.
    pub fn called(&mut self, from: Origin, payload: &str) -> Vec<Task> {
        let mut out = Vec::new();
        let Ok(m) = serde_json::from_str::<Value>(payload) else { return out };
        if let Some(kind) = m["sidecar"].as_str() {
            let name = self.title(m["name"].as_str().unwrap_or_default());
            let text: String = m["text"].as_str().unwrap_or_default().chars().take(300).collect();
            out.push(Task::Say(if kind == "loaded" { t!("Plugin {} is loaded.", name) } else { format!("Plugin {name}: {}", crate::lang::text(text.lines().next().unwrap_or_default())) }));
            return out;
        }
        let Some(call) = m["call_id"].as_u64() else { return out };
        let d = &m["data"];
        let plugin = d["pluginName"].as_str().unwrap_or_default().to_string();
        match m["id"].as_u64() {
            // The SDK's own calls at startup on web pages: system colours and custom CSS do not exist here.
            Some(0) if plugin == "core" => {
                let value = if d["methodName"] == "Core_GetSystemColors" { json!({}) } else { json!("") };
                out.push(response(&from, call, true, value));
            }
            Some(0) => {
                let Some(h) = self.hosts.get(&plugin) else {
                    out.push(response(&from, call, false, json!(format!("the Lua part of {plugin} is not running"))));
                    return out;
                };
                self.next += 1;
                let _ = h.input.send(json!({"do": "call", "id": self.next, "method": d["methodName"], "args": d["argumentList"]}));
                self.calls.insert(self.next, (plugin, from, call));
            }
            Some(1) => {
                if let Some(h) = self.hosts.get(&plugin) {
                    let _ = h.input.send(json!({"do": "frontend_loaded"}));
                }
                out.push(response(&from, call, true, Value::Null));
            }
            Some(2) if from.is_some() => out.push(response(&from, call, false, json!("not available on web pages"))),
            Some(2) => {
                let js = frontend(&plugin, d["methodName"].as_str().unwrap_or_default(), &d["argumentList"]);
                out.push(Task::Eval(format!(
                    "(async()=>{js})().then(v=>{RESPOND}({call},{{success:true,returnJson:v??null}}),e=>{RESPOND}({call},{{success:false,returnJson:String(e)}}))"
                )));
            }
            Some(3) => {
                let what = ["get", "set", "delete", "all", "delete_all"].get(d["methodName"].as_u64().unwrap_or(99) as usize).copied().unwrap_or("?");
                let r = self.config(&plugin, what, &d["argumentList"], false, &mut out);
                let ok = r.is_ok();
                out.push(response(&from, call, ok, r.unwrap_or_else(Value::String)));
            }
            _ => out.push(response(&from, call, false, json!("unbekannter Aufruf"))),
        }
        out
    }

    /// Answer of the interface to a call from Lua.
    pub fn answer(&self, plugin: &str, run: u64, ask: u64, r: Result<Value, String>) {
        if let Some(h) = self.hosts.get(plugin).filter(|h| h.run == run) {
            let ok = r.is_ok();
            let _ = h.input.send(json!({"answer": ask, "ok": ok, "value": r.unwrap_or_else(Value::String)}));
        }
    }

    /// Handles what the Lua parts have sent in the meantime.
    pub fn poll(&mut self) -> Vec<Task> {
        let mut out = Vec::new();
        while let Ok((id, run, e)) = self.rx.try_recv() {
            if self.hosts.get(&id).is_none_or(|h| h.run != run) {
                continue;
            }
            match e {
                Event::Line(v) => self.line(&id, run, v, &mut out),
                Event::Gone => self.gone(&id, &mut out),
            }
        }
        out
    }

    fn line(&mut self, id: &str, run: u64, v: Value, out: &mut Vec<Task>) {
        if let Some((_, from, call)) = v["id"].as_u64().and_then(|n| self.calls.remove(&n)) {
            let value = match &v["value"] {
                // Text that is JSON itself gets unpacked. Plugins rely on it.
                Value::String(s) if v["ok"] == true => serde_json::from_str(s).unwrap_or_else(|_| v["value"].clone()),
                x => x.clone(),
            };
            if v["ok"] != true {
                out.push(Task::Say(format!("Plugin {}: {}", self.title(id), v["value"].as_str().unwrap_or_default())));
            }
            out.push(response(&from, call, v["ok"] == true, value));
        } else if let Some(t) = v["log"].as_str() {
            // Ordinary messages do not belong in the log, problems should stand out there.
            if v["level"] != "info" {
                out.push(Task::Say(format!("Plugin {}: {}", self.title(id), t.chars().take(300).collect::<String>())));
            }
        } else if let Some(t) = v["failed"].as_str() {
            out.push(Task::Say(t!("Plugin {}: error in the Lua part: {}", self.title(id), t)));
            self.crashes.insert(id.into(), RETRIES);
        } else if let Some(ask) = v["ask"].as_u64() {
            let d = &v["data"];
            let r = match v["what"].as_str().unwrap_or_default() {
                "enabled" => Ok(json!(self.active.iter().any(|p| Some(p.id.as_str()) == d["name"].as_str()))),
                "browser_add" => self.add_module(id, d),
                "browser_remove" => Ok(json!(self.remove_module(id, d["id"].as_u64()))),
                "frontend" => {
                    let js = frontend(id, d["method"].as_str().unwrap_or_default(), &d["args"]);
                    out.push(Task::Front { plugin: id.into(), run, ask, js: format!("(async()=>{js})()") });
                    return;
                }
                w => match w.strip_prefix("config_") {
                    Some(w) => self.config(id, w, d, true, out),
                    None => Err("unbekannte Anfrage".into()),
                },
            };
            self.answer(id, run, ask, r);
        }
    }

    fn gone(&mut self, id: &str, out: &mut Vec<Task>) {
        if let Some(mut h) = self.hosts.remove(id) {
            let _ = h.child.kill();
            let _ = h.child.wait();
        }
        let open: Vec<u64> = self.calls.iter().filter(|(_, c)| c.0 == id).map(|(n, _)| *n).collect();
        for n in open {
            if let Some((_, from, call)) = self.calls.remove(&n) {
                out.push(response(&from, call, false, json!("Der Lua-Teil wurde beendet")));
            }
        }
        let n = self.crashes.entry(id.into()).or_default();
        *n += 1;
        let (n, name) = (*n, self.title(id));
        if n > RETRIES {
            if n == RETRIES + 1 {
                out.push(Task::Say(format!("Plugin {name}: Lua-Teil bleibt aus.")));
            }
            return;
        }
        out.push(Task::Say(t!("Plugin {}: the Lua part crashed and is being restarted.", name)));
        if let Some(p) = self.active.iter().find(|p| p.id == id).cloned() {
            out.extend(self.start(&p));
            if let Some(h) = self.hosts.get(id) {
                let _ = h.input.send(json!({"do": "frontend_loaded"}));
            }
        }
    }
}

impl Drop for Plugins {
    fn drop(&mut self) {
        let all: Vec<String> = self.hosts.keys().cloned().collect();
        self.stop(&all);
    }
}

/// Body that calls a function the plugin has exposed.
fn frontend(plugin: &str, method: &str, args: &Value) -> String {
    let args: Vec<String> = match args {
        Value::Array(l) => l.iter().map(Value::to_string).collect(),
        Value::Object(o) => o.values().map(Value::to_string).collect(),
        _ => Vec::new(),
    };
    let path = json!(method.split('.').collect::<Vec<_>>());
    format!(
        "{{let t,f=window.PLUGIN_LIST?.[{}];if(!f)throw Error('frontend not loaded yet!');for(const k of {path}){{t=f;f=f?.[k]}}if(typeof f!=='function')throw Error('function not found');return await f.call(t,{})}}",
        json!(plugin),
        args.join(",")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_plugins_and_names_problems() {
        let d = std::env::temp_dir().join(format!("omnivapor-plugin-{}", std::process::id()));
        let make = |n: &str, j: &str, files: &[&str]| {
            for f in files {
                let p = d.join(n).join(f);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, "").unwrap();
            }
            std::fs::create_dir_all(d.join(n)).unwrap();
            std::fs::write(d.join(n).join("plugin.json"), j).unwrap();
        };
        let js = ".millennium/Dist/index.js";
        make("a", r#"{"name":"good","backendType":"lua"}"#, &[js, "backend/main.lua"]);
        make("b", r#"{"name":"old"}"#, &[js]);
        make("c", r#"{"name":"../evil","useBackend":false}"#, &[js]);
        make("d", r#"{"name":"js-only","useBackend":false}"#, &["dist/index.js"]);
        make("e", r#"{"name":"empty","useBackend":false}"#, &[]);
        let l = list(&[d.clone(), d.clone()]);
        let ok: Vec<&str> = l.iter().filter(|p| p.problem.is_none()).map(|p| p.id.as_str()).collect();
        assert_eq!(ok, ["good", "js-only"]);
        assert_eq!(l.len(), 5);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_changed_lua_part_is_started_again() {
        let d = std::env::temp_dir().join(format!("omnivapor-lua-{}", std::process::id()));
        let own = d.join("plugins").join("a");
        for f in ["dist", "backend"] {
            std::fs::create_dir_all(own.join(f)).unwrap();
        }
        std::fs::write(own.join("plugin.json"), r#"{"name":"a","backendType":"lua"}"#).unwrap();
        std::fs::write(own.join("dist/index.js"), "").unwrap();
        std::fs::write(own.join("backend/main.lua"), "return 1").unwrap();
        let mut p = Plugins::new(&d, &d);
        let mut run = || {
            p.set(list(&[d.join("plugins")]));
            p.hosts["a"].run
        };
        let first = run();
        assert_eq!(run(), first, "nothing changed");
        std::fs::write(own.join("backend/main.lua"), "return 2").unwrap();
        assert_ne!(run(), first);
        drop(p);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn files_for_web_pages() {
        let d = std::env::temp_dir().join(format!("omnivapor-web-{}", std::process::id()));
        let own = d.join("plugins").join("a");
        std::fs::create_dir_all(own.join(".millennium/Dist")).unwrap();
        std::fs::write(own.join("plugin.json"), r#"{"name":"a","useBackend":false}"#).unwrap();
        std::fs::write(own.join(".millennium/Dist/index.js"), "").unwrap();
        let mut p = Plugins::new(&d, &d);
        p.set(list(&[d.join("plugins")]));
        assert!(p.web().is_empty(), "without a web part every page stays untouched");

        std::fs::write(own.join(".millennium/Dist/webkit.js"), "f(window.g_rgProfileData)").unwrap();
        std::fs::write(own.join("x.css"), "a{}").unwrap();
        let before = p.web_revision;
        let id = p.add_module("a", &json!({"css": true, "path": "x.css"})).unwrap();
        assert_eq!(p.add_module("a", &json!({"css": true, "path": "x.css"})).unwrap(), id, "not twice after a restart");
        assert!(p.web_revision > before && p.add_module("a", &json!({"path": "missing.js"})).is_err());
        let web = p.web();
        assert_eq!(web.len(), 3);
        assert!(web[1].1.contains(r#"["g_rgProfileData"]"#));
        assert!(!p.remove_module("b", id.as_u64()), "files of others are off limits");
        assert!(p.remove_module("a", id.as_u64()));
        p.set(Vec::new());
        assert!(p.web().is_empty());

        // The SDK's own call is answered exactly where it came from.
        let from = Some(("session".to_string(), 7));
        let t = p.called(from.clone(), r#"{"id":0,"call_id":3,"data":{"pluginName":"core","methodName":"Core_GetSystemColors"}}"#);
        assert!(matches!(&t[..], [Task::Reply(f, js)] if *f == from && js.contains("(3,")));
        std::fs::remove_dir_all(d).unwrap();
    }
}
