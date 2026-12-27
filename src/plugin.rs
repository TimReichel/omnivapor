//! Plugins im Millennium-Format: finden, ihren Lua-Teil starten und Aufrufe zwischen Oberfläche und Lua vermitteln.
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

/// Über diese Funktion ruft Millenniums SDK das Backend.
pub const BINDING: &str = "__private_millennium_ffi_do_not_use__";
const RESPOND: &str = "window.MILLENNIUM_PRIVATE_INTERNAL_FOREIGN_FUNCTION_INTERFACE_DO_NOT_USE?.__handleResponse";
/// Abgetrennter Bereich auf Webseiten, in dem Plugins laufen.
pub const WORLD: &str = "sidecar";
/// Gibt Plugins auf Nachfrage Daten der Seite, siehe web.js.
pub const MIRROR: &str = r#"(()=>{if(window.top!==window)return;addEventListener("sidecar-lesen",e=>{let t;try{t=JSON.stringify(window[e.detail])}catch{}dispatchEvent(new CustomEvent("sidecar-wert",{detail:t??""}))})})()"#;
/// So oft wird ein abgestürzter Lua-Teil neu gestartet.
const RETRIES: u32 = 3;

#[derive(Clone, PartialEq, Debug)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub dir: PathBuf,
    backend: Option<PathBuf>,
    /// Warum das Plugin nicht laufen kann.
    pub problem: Option<String>,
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
            Some("plugin.json ist fehlerhaft".to_string())
        } else if !safe {
            Some("ungültiger Name in plugin.json".into())
        } else if !dir.join(".millennium").join("Dist").join("index.js").is_file() {
            Some("die fertige Datei .millennium/Dist/index.js fehlt".into())
        } else if wants && data["backendType"] != "lua" {
            Some("es braucht Python, das unterstützt auch Millennium nicht mehr".into())
        } else if wants && !dir.join(folder).join("main.lua").is_file() {
            Some("der Lua-Teil main.lua fehlt".into())
        } else {
            None
        };
        Some(Plugin {
            name: Some(text("common_name")).filter(|n| !n.is_empty()).unwrap_or(id.clone()),
            description: text("description"),
            version: text("version"),
            backend: (wants && problem.is_none()).then(|| dir.join(folder)),
            dir: dir.to_path_buf(),
            id,
            problem,
        })
    }

    /// Der Teil für Shop- und Community-Seiten, falls das Plugin einen hat.
    fn web(&self) -> Option<Piece> {
        let raw = std::fs::read(self.dir.join(".millennium").join("Dist").join("webkit.js")).ok()?;
        Some(piece(&self.id, "", &String::from_utf8_lossy(&raw)))
    }

    /// Kennung samt Inhalt, damit ein geändertes Plugin neu geladen wird, und das Skript für Steams Oberfläche.
    pub fn script(&self, map: &ClassMap) -> Option<(String, String)> {
        let raw = std::fs::read(self.dir.join(".millennium").join("Dist").join("index.js")).ok()?;
        // Manche Plugins enthalten alte Klassennamen fest im Code.
        let mut code = map.rewrite_js(&String::from_utf8_lossy(&raw));
        // Kleine Korrekturen für Plugins, die mit der aktuellen Steam-Oberfläche nicht mehr zurechtkommen.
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

/// Kennung und Skript.
pub type Piece = (String, String);

fn piece(plugin: &str, pattern: &str, code: &str) -> Piece {
    let mut h = DefaultHasher::new();
    (pattern, code).hash(&mut h);
    let key = format!("{plugin}@{:016x}", h.finish());
    // Diese Namen vergibt Steam für Daten seiner Webseiten.
    let globals = fancy_regex::Regex::new(r"\bg_[A-Za-z]\w{2,60}").expect("Muster");
    let names: std::collections::BTreeSet<&str> = globals.find_iter(code).flatten().map(|m| m.as_str()).collect();
    let js = format!("window.__sidecarWeb?.run({},{},{},{},async()=>{{\"use strict\";\n{code}\n}})", json!(key), json!(plugin), json!(pattern), json!(names));
    (key, js)
}

/// Eine Datei, die ein Plugin aus Lua heraus für Webseiten angemeldet hat.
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
    /// Unterscheidet Nachrichten eines abgelösten Prozesses.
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
        let (mut stdin, stdout) = (child.stdin.take().expect("Eingabe"), child.stdout.take().expect("Ausgabe"));
        // Eigener Thread, weil ein beschäftigtes Plugin seine Eingabe nicht liest und Omnivapor nicht warten darf.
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

/// Millenniums Schnittstelle. Eine eigene Fassung im Einstellungsordner geht vor.
pub fn sdk(store: &Path) -> String {
    std::fs::read_to_string(store.join("sdk.js")).unwrap_or_else(|_| include_str!("../data/sdk.js").into())
}

/// Woher ein Aufruf kam: Sitzung und Bereich einer Webseite, oder None für Steams eigene Oberfläche.
pub type Origin = Option<(String, u64)>;

/// Was der Motor in Steam ausführen soll.
pub enum Task {
    /// Nur ausführen.
    Eval(String),
    /// Dort ausführen, wo der Aufruf herkam.
    Reply(Origin, String),
    /// Ausführen und das Ergebnis mit `answer` zurückgeben.
    Front { plugin: String, run: u64, ask: u64, js: String },
    Say(String),
}

pub struct Plugins {
    active: Vec<Plugin>,
    hosts: HashMap<String, Host>,
    crashes: HashMap<String, u32>,
    /// Offene Aufrufe: Nummer -> (Plugin, Herkunft, Nummer dort).
    calls: HashMap<u64, (String, Origin, u64)>,
    /// Aus Lua angemeldete Dateien für Webseiten.
    modules: HashMap<u64, Module>,
    /// Steigt, wenn sich `web` geändert hat.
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
            store: store.join("plugin-daten"),
            steam: steam.to_path_buf(),
        }
    }

    pub fn active(&self) -> &[Plugin] {
        &self.active
    }

    /// Alles, was auf Shop- und Community-Seiten laufen soll.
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
        let given = d["path"].as_str().filter(|p| !p.is_empty()).ok_or("Pfad fehlt")?;
        let own = self.active.iter().find(|p| p.id == plugin).map(|p| p.dir.join(given));
        // Wie bei Millennium zählt der Pfad ab Steams Ordner „steamui“.
        let path = Some(self.steam.join("steamui").join(given)).filter(|p| p.is_file()).or(own).filter(|p| p.is_file());
        let path = path.ok_or_else(|| format!("{given} wurde nicht gefunden"))?;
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

    /// Gleicht die laufenden Lua-Teile mit der Auswahl ab.
    pub fn set(&mut self, wanted: Vec<Plugin>) -> Vec<Task> {
        let keep: HashSet<&str> = wanted.iter().map(|p| p.id.as_str()).collect();
        let gone: Vec<String> = self.hosts.keys().filter(|k| !keep.contains(k.as_str())).cloned().collect();
        self.stop(&gone);
        self.crashes.retain(|k, _| keep.contains(k.as_str()));
        self.modules.retain(|_, m| keep.contains(m.plugin.as_str()));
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
            Err(e) => Some(Task::Say(format!("Plugin {}: Lua-Teil startet nicht: {e}", p.name))),
        }
    }

    fn stop(&mut self, ids: &[String]) {
        let mut old: Vec<Host> = ids.iter().filter_map(|i| self.hosts.remove(i)).collect();
        for h in &old {
            let _ = h.input.send(json!({"do": "quit"}));
        }
        // Kurz Zeit zum Aufräumen lassen, dann beenden.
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

    /// Einstellungen eines Plugins lesen oder ändern. Die andere Seite erfährt von Änderungen.
    fn config(&mut self, plugin: &str, what: &str, args: &Value, from_lua: bool, out: &mut Vec<Task>) -> Result<Value, String> {
        if !self.active.iter().any(|p| p.id == plugin) {
            return Err("Plugin ist nicht aktiv".into());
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

    /// Ein Aufruf aus Steams Oberfläche oder von einem Plugin auf einer Webseite.
    pub fn called(&mut self, from: Origin, payload: &str) -> Vec<Task> {
        let mut out = Vec::new();
        let Ok(m) = serde_json::from_str::<Value>(payload) else { return out };
        if let Some(kind) = m["sidecar"].as_str() {
            let name = self.title(m["name"].as_str().unwrap_or_default());
            let text: String = m["text"].as_str().unwrap_or_default().chars().take(300).collect();
            out.push(Task::Say(if kind == "geladen" { format!("Plugin {name} ist geladen.") } else { format!("Plugin {name}: {}", text.lines().next().unwrap_or_default()) }));
            return out;
        }
        let Some(call) = m["call_id"].as_u64() else { return out };
        let d = &m["data"];
        let plugin = d["pluginName"].as_str().unwrap_or_default().to_string();
        match m["id"].as_u64() {
            // Millenniums eigene Aufrufe beim Start auf Webseiten: Systemfarben und eigenes CSS gibt es hier nicht.
            Some(0) if plugin == "core" => {
                let value = if d["methodName"] == "Core_GetSystemColors" { json!({}) } else { json!("") };
                out.push(response(&from, call, true, value));
            }
            Some(0) => {
                let Some(h) = self.hosts.get(&plugin) else {
                    out.push(response(&from, call, false, json!(format!("Der Lua-Teil von {plugin} läuft nicht"))));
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
            Some(2) if from.is_some() => out.push(response(&from, call, false, json!("auf Webseiten nicht verfügbar"))),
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

    /// Antwort der Oberfläche auf einen Aufruf aus Lua.
    pub fn answer(&self, plugin: &str, run: u64, ask: u64, r: Result<Value, String>) {
        if let Some(h) = self.hosts.get(plugin).filter(|h| h.run == run) {
            let ok = r.is_ok();
            let _ = h.input.send(json!({"answer": ask, "ok": ok, "value": r.unwrap_or_else(Value::String)}));
        }
    }

    /// Verarbeitet, was die Lua-Teile inzwischen geschickt haben.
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
                // Text, der selbst JSON ist, wird wie bei Millennium ausgepackt.
                Value::String(s) if v["ok"] == true => serde_json::from_str(s).unwrap_or_else(|_| v["value"].clone()),
                x => x.clone(),
            };
            if v["ok"] != true {
                out.push(Task::Say(format!("Plugin {}: {}", self.title(id), v["value"].as_str().unwrap_or_default())));
            }
            out.push(response(&from, call, v["ok"] == true, value));
        } else if let Some(t) = v["log"].as_str() {
            // Gewöhnliche Meldungen gehören nicht ins Protokoll, dort sollen Probleme auffallen.
            if v["level"] != "info" {
                out.push(Task::Say(format!("Plugin {}: {}", self.title(id), t.chars().take(300).collect::<String>())));
            }
        } else if let Some(t) = v["failed"].as_str() {
            out.push(Task::Say(format!("Plugin {}: Lua-Teil ist fehlerhaft: {t}", self.title(id))));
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
        out.push(Task::Say(format!("Plugin {name}: Lua-Teil ist abgestürzt und wird neu gestartet.")));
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

/// Rumpf, der eine vom Plugin freigegebene Funktion aufruft.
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
    fn findet_plugins_und_nennt_gruende() {
        let d = std::env::temp_dir().join(format!("sidecar-plugin-{}", std::process::id()));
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
        make("a", r#"{"name":"gut","backendType":"lua"}"#, &[js, "backend/main.lua"]);
        make("b", r#"{"name":"alt"}"#, &[js]);
        make("c", r#"{"name":"../böse","useBackend":false}"#, &[js]);
        make("d", r#"{"name":"nur-js","useBackend":false}"#, &[js]);
        make("e", r#"{"name":"leer","useBackend":false}"#, &[]);
        let l = list(&[d.clone(), d.clone()]);
        let ok: Vec<&str> = l.iter().filter(|p| p.problem.is_none()).map(|p| p.id.as_str()).collect();
        assert_eq!(ok, ["gut", "nur-js"]);
        assert_eq!(l.len(), 5);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn dateien_fuer_webseiten() {
        let d = std::env::temp_dir().join(format!("sidecar-web-{}", std::process::id()));
        let own = d.join("plugins").join("a");
        std::fs::create_dir_all(own.join(".millennium/Dist")).unwrap();
        std::fs::write(own.join("plugin.json"), r#"{"name":"a","useBackend":false}"#).unwrap();
        std::fs::write(own.join(".millennium/Dist/index.js"), "").unwrap();
        let mut p = Plugins::new(&d, &d);
        p.set(list(&[d.join("plugins")]));
        assert!(p.web().is_empty(), "ohne Webteil bleibt jede Seite unberührt");

        std::fs::write(own.join(".millennium/Dist/webkit.js"), "f(window.g_rgProfileData)").unwrap();
        std::fs::write(own.join("x.css"), "a{}").unwrap();
        let before = p.web_revision;
        let id = p.add_module("a", &json!({"css": true, "path": "x.css"})).unwrap();
        assert_eq!(p.add_module("a", &json!({"css": true, "path": "x.css"})).unwrap(), id, "nach einem Neustart nicht doppelt");
        assert!(p.web_revision > before && p.add_module("a", &json!({"path": "fehlt.js"})).is_err());
        let web = p.web();
        assert_eq!(web.len(), 3);
        assert!(web[1].1.contains(r#"["g_rgProfileData"]"#));
        assert!(!p.remove_module("b", id.as_u64()), "fremde Dateien sind tabu");
        assert!(p.remove_module("a", id.as_u64()));
        p.set(Vec::new());
        assert!(p.web().is_empty());

        // Millenniums eigener Aufruf wird genau dort beantwortet, wo er herkam.
        let from = Some(("sitzung".to_string(), 7));
        let t = p.called(from.clone(), r#"{"id":0,"call_id":3,"data":{"pluginName":"core","methodName":"Core_GetSystemColors"}}"#);
        assert!(matches!(&t[..], [Task::Reply(f, js)] if *f == from && js.contains("(3,")));
        std::fs::remove_dir_all(d).unwrap();
    }
}
