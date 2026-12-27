//! Verbindet sich mit Steams Debug-Schnittstelle und hält das Theme auf allen Fenstern aktuell.
use crate::css::ClassMap;
use crate::plugin::{Piece, Plugin, Plugins, Task, BINDING, MIRROR, WORLD};
use crate::theme::{is_client, is_web, Options, Page, Theme};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

const SWEEP: Duration = Duration::from_secs(2);
/// Bricht Steam so kurz nach dem Laden ab, gilt das Theme als verdächtig.
const PROBATION: Duration = Duration::from_secs(20);
const REMOVE: &str = r#"(()=>{const s=window.__sidecarSheet;if(s)document.adoptedStyleSheets=document.adoptedStyleSheets.filter(x=>x!==s);document.querySelectorAll("link[data-sidecar]").forEach(l=>l.remove());delete window.__sidecarSheet;delete window.__sidecar;return ""})()"#;
/// Theme-Skripte lassen sich nicht zurücknehmen, deshalb baut Steam seine Oberfläche neu auf. Spiele laufen weiter.
const RESTART: &str = "SteamClient.Browser.RestartJSContext()";
const PROBE: &str = r#"JSON.stringify({title:document.title,url:location.href,ready:!!document.body,mark:window.__sidecar||"",js:window.__sidecarJs||"",plug:window.__sidecarPlugins||[],panels:Object.keys(window.MILLENNIUM_SIDEBAR_NAVIGATION_PANELS||{}),err:(window.__sidecarErrors||[]).splice(0),cls:[...document.documentElement.classList,...(document.body?document.body.classList:[])]})"#;

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    Waiting,
    /// Auf dem Port antwortet etwas anderes als Steam.
    Foreign,
    Connected { pages: usize, themed: usize },
}

pub struct Shared {
    pub steam_dir: Option<PathBuf>,
    /// Ordner für Einstellungen und den zuletzt gesehenen Steam-Stand.
    pub store: PathBuf,
    pub port: u16,
    pub enabled: bool,
    pub theme: Option<Theme>,
    pub options: Options,
    /// Wird bei jeder Änderung erhöht, damit die Seiten neu gestaltet werden.
    pub revision: u64,
    pub status: Status,
    pub log: Vec<String>,
    /// Theme-Skripte ausführen.
    pub scripts: bool,
    /// Eingeschaltete Plugins.
    pub plugins: Vec<Plugin>,
    /// Geladene Plugins mit eigener Einstellungsseite.
    pub panels: Vec<String>,
    /// Einstellungsseite, die geöffnet werden soll.
    pub open_panel: Option<String>,
    pub crashes: u32,
    pub safe_mode: bool,
    pub quit: bool,
    pub done: bool,
}

impl Shared {
    pub fn new(port: u16, store: PathBuf) -> Self {
        Shared {
            steam_dir: None,
            store,
            port,
            enabled: false,
            theme: None,
            options: Options::new(),
            revision: 0,
            status: Status::Waiting,
            log: Vec::new(),
            scripts: false,
            plugins: Vec::new(),
            panels: Vec::new(),
            open_panel: None,
            crashes: 0,
            safe_mode: false,
            quit: false,
            done: false,
        }
    }

    pub fn say(&mut self, s: impl Into<String>) {
        let s = s.into();
        if self.log.last() != Some(&s) {
            self.log.push(s);
        }
        if self.log.len() > 300 {
            self.log.drain(..100);
        }
    }
}

pub type State = Arc<Mutex<Shared>>;

fn http_get(port: u16, path: &str) -> Option<Value> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").ok()?;
    let (mut buf, mut chunk) = (Vec::new(), [0u8; 8192]);
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end && buf.len() < 4_000_000 {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
        // Chromium hält die Verbindung trotz "close" manchmal offen.
        if let Some(v) = body(&buf) {
            return Some(v);
        }
    }
    body(&buf)
}
fn body(buf: &[u8]) -> Option<Value> {
    let at = buf.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    serde_json::from_slice(&buf[at..]).ok()
}

enum Ask {
    Attach(String),
    Probe(String),
    Setup(String),
    Internals(String),
    Script(String),
    Inject { target: String, hash: String, scripts: Option<Arc<str>> },
    /// Nummer eines Skripts, das auf jeder neuen Webseite dieses Fensters läuft.
    Web { target: String, key: String },
    Panel(String),
    Front { plugin: String, run: u64, ask: u64 },
    Other,
}

struct Tab {
    session: String,
    title: String,
    client: bool,
    /// Kennung der Skripte, die auf der Seite laufen.
    js: String,
    /// Geladene Plugins, nur beim SharedJSContext.
    plugins: Vec<String>,
    /// Eingerichtete Plugin-Teile für Webseiten: Kennung -> Nummer in Steam.
    web: HashMap<String, String>,
    /// Die Verbindung zu den Lua-Teilen ist in dieser Sitzung eingerichtet.
    bound: bool,
    applied: String,
    asked: Option<Instant>,
}

/// Fasst die Gegenstände zusammen, die Steam für `expose_internals` festhält, damit sie danach freikommen.
const GROUP: &str = "sidecar";

/// Legt die Namen eines Moduls so ab, wie Millenniums Schnittstelle sie erwartet.
const EXPOSE: &str = r#"function (index) {
  const scope = this.object ?? this, out = {};
  for (const name of Object.getOwnPropertyNames(scope)) try { out["__millennium_x_" + name] = scope[name] } catch {}
  (window.__sidecarInternals ??= {})[window.__sidecarModuleNames[index]] = out;
}"#;

struct Link {
    ws: WebSocket<TcpStream>,
    next: u64,
    asks: HashMap<u64, Ask>,
    /// Nachrichten, die während `ask` ankamen und noch zu bearbeiten sind.
    waiting: VecDeque<Value>,
}

impl Link {
    fn open(port: u16) -> Result<Option<Link>, ()> {
        let Some(version) = http_get(port, "/json/version") else { return Ok(None) };
        let pages = http_get(port, "/json/list").unwrap_or(Value::Null);
        let is_steam = pages
            .as_array()
            .is_some_and(|l| l.iter().any(|p| p["url"].as_str().is_some_and(|u| u.starts_with("https://steamloopback.host/"))));
        if !is_steam {
            return Err(());
        }
        let connect = || -> Option<Link> {
            let path = version["webSocketDebuggerUrl"].as_str()?.splitn(4, '/').nth(3)?.to_string();
            let s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(1)).ok()?;
            s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
            s.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
            let (ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}/{path}"), s).ok()?;
            ws.get_ref().set_read_timeout(Some(Duration::from_millis(100))).ok()?;
            Some(Link { ws, next: 0, asks: HashMap::new(), waiting: VecDeque::new() })
        };
        Ok(connect())
    }

    fn send(&mut self, session: Option<&str>, method: &str, params: Value, ask: Ask) -> bool {
        self.next += 1;
        let mut m = json!({"id": self.next, "method": method, "params": params});
        if let Some(s) = session {
            m["sessionId"] = json!(s);
        }
        self.asks.insert(self.next, ask);
        self.ws.send(Message::text(m.to_string())).is_ok()
    }

    fn eval(&mut self, session: &str, js: &str, ask: Ask) -> bool {
        self.send(Some(session), "Runtime.evaluate", json!({"expression": js, "returnByValue": true}), ask)
    }

    /// Ok(None) bedeutet: gerade nichts zu lesen.
    fn read(&mut self) -> Result<Option<Value>, ()> {
        match self.waiting.pop_front() {
            Some(v) => Ok(Some(v)),
            None => self.receive(),
        }
    }

    /// Stellt eine Frage und wartet auf die Antwort; alles andere bleibt für `read` liegen.
    fn ask(&mut self, session: &str, method: &str, params: Value, until: Instant) -> Option<Value> {
        self.next += 1;
        let id = self.next;
        let m = json!({"id": id, "method": method, "params": params, "sessionId": session});
        self.ws.send(Message::text(m.to_string())).ok()?;
        while Instant::now() < until {
            match self.receive().ok()? {
                Some(mut v) if v["id"] == id => return Some(v["result"].take()),
                Some(v) => self.waiting.push_back(v),
                None => {}
            }
        }
        None
    }

    /// Macht die nicht exportierten Namen von Steams Modulen für Plugins auffindbar. Millennium schreibt dafür
    /// Steams Dateien um; hier genügt ein lesender Blick über die Debug-Schnittstelle.
    fn expose_internals(&mut self, session: &str, list: &str) -> Option<()> {
        let until = Instant::now() + Duration::from_secs(5);
        let own = |id: &str| json!({"objectId": id, "ownProperties": true});
        let functions = self.ask(session, "Runtime.getProperties", own(list), until)?;
        for f in functions["result"].as_array()? {
            let (Some(index), Some(id)) = (f["name"].as_str().and_then(|n| n.parse::<u32>().ok()), f["value"]["objectId"].as_str()) else { continue };
            let inner = self.ask(session, "Runtime.getProperties", own(id), until)?;
            let scopes = inner["internalProperties"].as_array().into_iter().flatten().find(|p| p["name"] == "[[Scopes]]");
            let Some(id) = scopes.and_then(|s| s["value"]["objectId"].as_str()) else { continue };
            let scopes = self.ask(session, "Runtime.getProperties", own(id), until)?;
            let module = scopes["result"].as_array().into_iter().flatten().find(|s| s["value"]["description"].as_str().is_some_and(|d| d.starts_with("Module")));
            let Some(id) = module.and_then(|m| m["value"]["objectId"].as_str()) else { continue };
            let p = json!({"objectId": id, "functionDeclaration": EXPOSE, "arguments": [{"value": index}]});
            self.ask(session, "Runtime.callFunctionOn", p, until)?;
        }
        Some(())
    }

    fn receive(&mut self) -> Result<Option<Value>, ()> {
        match self.ws.read() {
            Ok(Message::Text(t)) => Ok(serde_json::from_str(&t).ok()),
            Ok(Message::Close(_)) => Err(()),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(None),
            Err(_) => Err(()),
        }
    }
}

/// Fertiges CSS je Dateikombination, damit nicht jede Seite neu gerechnet wird.
#[derive(Default)]
struct Cache {
    revision: u64,
    built: HashMap<(bool, Vec<String>), Ready>,
}

#[derive(Clone)]
struct Ready {
    hash: String,
    css: Arc<str>,
    /// Kennung und fertiges Skript.
    js: Option<(String, Arc<str>)>,
}

fn hash_of(v: impl Hash) -> String {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn prepare(theme: &Theme, options: &Options, scripts: bool, page: &Page, map: &ClassMap, cache: &mut Cache, notes: &mut Vec<String>) -> Option<Ready> {
    let files = theme.files(page, options, map);
    if files.is_empty() {
        return None;
    }
    let key = (is_web(&page.url), files.clone());
    if let Some(hit) = cache.built.get(&key) {
        return Some(hit.clone());
    }
    // Shop und Community haben eigene Klassennamen, die zufällig wie alte aus dem Client heißen können.
    let plain = ClassMap::default();
    let map = if is_web(&page.url) { &plain } else { map };
    let (bundle, _) = theme.build(&files, options, map);
    let mut problems: BTreeSet<String> = bundle.missing.iter().cloned().collect();
    let hash = hash_of((&bundle.css, &bundle.links));
    let css = format!("({})({},{},{})", include_str!("inject.js").trim(), json!(bundle.css), json!(bundle.links), json!(hash));
    let js = scripts.then(|| theme.scripts(&files, map)).filter(|s| !s.is_empty()).map(|s| {
        problems.extend(s.problems.iter().cloned());
        let id = hash_of(s.finish(""));
        let code = s.finish(&id);
        (id, code.into())
    });
    if !problems.is_empty() {
        let more = problems.len().saturating_sub(3);
        let some = problems.into_iter().take(3).collect::<Vec<_>>().join(", ");
        let rest = if more > 0 { format!(" und {more} weitere Dateien") } else { String::new() };
        notes.push(format!("Im Theme fehlt etwas: {some}{rest}"));
    }
    let r = Ready { hash, css: css.into(), js };
    cache.built.insert(key, r.clone());
    Some(r)
}

/// Hält den Motor an und wartet, bis das Theme aus Steam entfernt ist.
pub fn finish(state: &State) {
    state.lock().unwrap().quit = true;
    let end = Instant::now() + Duration::from_secs(4);
    while !state.lock().unwrap().done && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn run(state: State) {
    let mut announced = false;
    let mut millennium: Option<(Instant, bool)> = None;
    loop {
        let (port, dir) = {
            let s = state.lock().unwrap();
            if s.quit {
                break;
            }
            (s.port, s.steam_dir.clone().unwrap_or_default())
        };
        if millennium.is_none_or(|m| m.0.elapsed() > Duration::from_secs(10)) {
            let active = crate::steam::millennium(&dir) == crate::steam::Millennium::Active;
            if active && !millennium.is_some_and(|m| m.1) {
                state.lock().unwrap().say("Millennium ist aktiv, deshalb hält sich Omnivapor zurück.");
            }
            millennium = Some((Instant::now(), active));
        }
        if millennium.is_some_and(|m| m.1) {
            state.lock().unwrap().status = Status::Waiting;
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        match Link::open(port) {
            Ok(Some(link)) => {
                announced = false;
                let store = state.lock().unwrap().store.clone();
                let healed = crate::heal::check(&dir, &store);
                let map = ClassMap::load(&dir, healed.map);
                if let Some(n) = healed.note {
                    let theme = state.lock().unwrap().theme.clone();
                    let fit = theme.map(|t| (t.compatibility(&map), t.name)).filter(|((_, all), _)| *all > 0);
                    let mut s = state.lock().unwrap();
                    s.say(n);
                    if let Some(((ok, all), name)) = fit {
                        s.say(format!("{name}: {ok} von {all} Klassen passen zu dieser Version ({} %).", ok * 100 / all));
                    }
                }
                state.lock().unwrap().say(format!("Mit Steam verbunden ({} Klassen in dieser Version).", map.live_count()));
                let injected = serve(&state, link, &map, Plugins::new(&store, &dir));
                let mut s = state.lock().unwrap();
                s.status = Status::Waiting;
                if !s.quit {
                    // Nicht jedes Ende kurz nach dem Laden ist ein Absturz, deshalb erst beim zweiten Mal eingreifen.
                    if injected.is_some_and(|t| t.elapsed() < PROBATION) {
                        s.crashes += 1;
                        if s.crashes >= 2 {
                            s.safe_mode = true;
                            s.enabled = false;
                            s.plugins.clear();
                            s.say("Steam hat sich zweimal kurz nach dem Laden von Theme und Plugins beendet. Beides ist jetzt aus.");
                        }
                    }
                    s.say("Verbindung zu Steam beendet.");
                }
            }
            Ok(None) => state.lock().unwrap().status = Status::Waiting,
            Err(()) => {
                let mut s = state.lock().unwrap();
                s.status = Status::Foreign;
                if !announced {
                    s.say(format!("Auf Port {port} antwortet ein anderes Programm oder Steam startet noch."));
                    announced = true;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    state.lock().unwrap().done = true;
}

fn run_tasks(state: &State, link: &mut Link, tabs: &HashMap<String, Tab>, tasks: Vec<Task>) {
    for t in tasks {
        let session = tabs.values().find(|t| t.title == "SharedJSContext").map(|t| t.session.clone());
        match (t, session) {
            (Task::Say(s), _) => state.lock().unwrap().say(s),
            (Task::Eval(js), Some(s)) => {
                link.eval(&s, &js, Ask::Other);
            }
            (Task::Reply(None, js), Some(s)) => {
                link.eval(&s, &js, Ask::Other);
            }
            (Task::Reply(Some((s, context)), js), _) => {
                link.send(Some(&s), "Runtime.evaluate", json!({"expression": js, "contextId": context}), Ask::Other);
            }
            (Task::Front { plugin, run, ask, js }, Some(s)) => {
                let p = json!({"expression": js, "returnByValue": true, "awaitPromise": true});
                link.send(Some(&s), "Runtime.evaluate", p, Ask::Front { plugin, run, ask });
            }
            // Ohne Steam-Fenster gibt es niemanden, der antwortet. Das Plugin bekommt beim Neuverbinden einen neuen Prozess.
            _ => {}
        }
    }
}

/// Richtet die Plugin-Teile für Webseiten in einem Fenster ein. Sie laufen dann auch nach jedem Seitenwechsel.
fn equip(link: &mut Link, target: &str, tab: &mut Tab, pieces: &[Piece]) {
    let s = tab.session.clone();
    let gone: Vec<String> = tab.web.keys().filter(|k| !pieces.iter().any(|p| p.0 == **k)).cloned().collect();
    for key in &gone {
        if let Some(id) = tab.web.remove(key).filter(|i| !i.is_empty()) {
            link.send(Some(&s), "Page.removeScriptToEvaluateOnNewDocument", json!({"identifier": id}), Ask::Other);
        }
    }
    if tab.web.is_empty() && !pieces.is_empty() {
        // Ohne diese Meldungen richtet Chromium die Verbindung in neuen Seiten nicht ein.
        link.send(Some(&s), "Runtime.enable", json!({}), Ask::Other);
        // Nur der abgetrennte Bereich bekommt die Verbindung zu den Lua-Teilen, die Seite selbst nicht.
        link.send(Some(&s), "Runtime.addBinding", json!({"name": BINDING, "executionContextName": WORLD}), Ask::Other);
        link.send(Some(&s), "Page.addScriptToEvaluateOnNewDocument", json!({"source": MIRROR, "runImmediately": true}), Ask::Other);
    }
    for (key, js) in pieces {
        if !tab.web.contains_key(key) {
            tab.web.insert(key.clone(), String::new());
            let p = json!({"source": js, "worldName": WORLD, "runImmediately": gone.is_empty()});
            link.send(Some(&s), "Page.addScriptToEvaluateOnNewDocument", p, Ask::Web { target: target.into(), key: key.clone() });
        }
    }
    if !gone.is_empty() {
        // Was ein Plugin auf der Seite geändert hat, verschwindet nur mit ihr.
        link.send(Some(&s), "Page.reload", json!({}), Ask::Other);
    }
}

/// Läuft, solange die Verbindung steht. Gibt zurück, wann zuerst ein Theme geladen wurde.
fn serve(state: &State, mut link: Link, map: &ClassMap, mut plugins: Plugins) -> Option<Instant> {
    let mut tabs: HashMap<String, Tab> = HashMap::new();
    let mut attaching: BTreeSet<String> = BTreeSet::new();
    let mut cache = Cache::default();
    let mut first: Option<Instant> = None;
    let mut sweep = Instant::now();
    let mut seen_revision = 0;
    let mut restarted: Option<Instant> = None;
    // Revision, für die `scripts` gilt, und je Plugin Kennung und Skript.
    let mut scripts: (u64, Vec<(String, String)>) = (0, Vec::new());
    let mut web: (u64, Vec<Piece>) = (0, Vec::new());
    if !link.send(None, "Target.setDiscoverTargets", json!({"discover": true}), Ask::Other) {
        return None;
    }
    loop {
        let (quit, revision) = {
            let mut s = state.lock().unwrap();
            if first.is_some_and(|t| t.elapsed() >= PROBATION) {
                s.crashes = 0;
            }
            let next = Status::Connected { pages: tabs.len(), themed: tabs.values().filter(|t| !t.applied.is_empty()).count() };
            if s.status != next {
                s.status = next;
            }
            (s.quit, s.revision)
        };
        if quit {
            // Beim Beenden sieht Steam wieder aus wie vorher.
            for (id, t) in tabs.iter_mut() {
                link.eval(&t.session, REMOVE, Ask::Other);
                equip(&mut link, id, t, &[]);
            }
            if tabs.values().any(|t| t.client && !(t.js.is_empty() && t.plugins.is_empty())) {
                if let Some(t) = tabs.values().find(|t| t.title == "SharedJSContext") {
                    link.eval(&t.session, RESTART, Ask::Other);
                }
            }
            let end = Instant::now() + Duration::from_millis(700);
            while Instant::now() < end && !link.asks.is_empty() {
                match link.read() {
                    Ok(Some(m)) => {
                        m["id"].as_u64().map(|id| link.asks.remove(&id));
                    }
                    Ok(None) => {}
                    Err(()) => break,
                }
            }
            return first;
        }
        if revision != scripts.0 {
            let wanted = {
                let s = state.lock().unwrap();
                if s.safe_mode { Vec::new() } else { s.plugins.clone() }
            };
            let tasks = plugins.set(wanted);
            scripts = (revision, plugins.active().iter().filter_map(|p| p.script(map)).collect());
            // Antworten der Plugins sollen nicht auf das nächste Ereignis aus Steam warten.
            let wait = if scripts.1.is_empty() { 100 } else { 20 };
            let _ = link.ws.get_ref().set_read_timeout(Some(Duration::from_millis(wait)));
            run_tasks(state, &mut link, &tabs, tasks);
        }
        let tasks = plugins.poll();
        run_tasks(state, &mut link, &tabs, tasks);
        if web.0 != plugins.web_revision {
            web = (plugins.web_revision, plugins.web());
            for (id, t) in tabs.iter_mut().filter(|(_, t)| !t.web.is_empty()) {
                equip(&mut link, id, t, &web.1);
            }
        }
        let open = state.lock().unwrap().open_panel.take();
        if let Some(id) = open {
            match tabs.values().find(|t| t.title == "SharedJSContext") {
                Some(t) => {
                    let (s, js) = (t.session.clone(), include_str!("panel.js").replace("$NAME", &json!(id).to_string()));
                    link.send(Some(&s), "Runtime.evaluate", json!({"expression": js, "returnByValue": true, "awaitPromise": true}), Ask::Panel(id));
                }
                None => state.lock().unwrap().say("Steam ist noch nicht so weit. Bitte gleich noch einmal versuchen."),
            }
        }
        if sweep.elapsed() >= SWEEP || revision != seen_revision {
            seen_revision = revision;
            sweep = Instant::now();
            for (id, t) in tabs.iter_mut() {
                // Eine hängende Seite wird nicht mit Anfragen überhäuft.
                if t.asked.is_none_or(|a| a.elapsed() > Duration::from_secs(15)) {
                    t.asked = Some(Instant::now());
                    if !link.eval(&t.session, PROBE, Ask::Probe(id.clone())) {
                        return first;
                    }
                }
            }
        }
        let msg = match link.read() {
            Ok(Some(m)) => m,
            Ok(None) => continue,
            Err(()) => return first,
        };
        if let Some(id) = msg["id"].as_u64() {
            let result = &msg["result"];
            match link.asks.remove(&id) {
                Some(Ask::Attach(target)) => {
                    attaching.remove(&target);
                    if let Some(session) = result["sessionId"].as_str() {
                        let session = session.to_string();
                        link.send(Some(&session), "Page.enable", json!({}), Ask::Other);
                        link.eval(&session, PROBE, Ask::Probe(target.clone()));
                        tabs.insert(target, Tab { session, title: String::new(), client: false, js: String::new(), plugins: Vec::new(), web: HashMap::new(), bound: false, applied: String::new(), asked: Some(Instant::now()) });
                    }
                }
                Some(Ask::Probe(target)) => {
                    let Some(tab) = tabs.get_mut(&target) else { continue };
                    tab.asked = None;
                    let Some(v) = result["result"]["value"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()) else { continue };
                    if v["ready"] != true {
                        continue;
                    }
                    let page = Page {
                        title: v["title"].as_str().unwrap_or_default().into(),
                        url: v["url"].as_str().unwrap_or_default().into(),
                        classes: v["cls"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(String::from)).collect(),
                    };
                    let mark = v["mark"].as_str().unwrap_or_default().to_string();
                    let shared = page.title == "SharedJSContext";
                    tab.title = page.title.clone();
                    tab.client = is_client(&page.url);
                    tab.js = v["js"].as_str().unwrap_or_default().to_string();
                    let mut notes: Vec<String> = v["err"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|e| Some(format!("Theme-Skript in „{}“: {}", page.title, e.as_str()?)))
                        .collect();
                    // Kopieren statt rechnen, solange die Sperre gehalten wird: die Oberfläche soll flüssig bleiben.
                    let (theme, options, use_scripts, revision) = {
                        let s = state.lock().unwrap();
                        (if s.enabled { s.theme.clone() } else { None }, s.options.clone(), s.scripts, s.revision)
                    };
                    if shared {
                        let panels: Vec<String> = v["panels"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(String::from)).collect();
                        state.lock().unwrap().panels = panels;
                        tab.plugins = v["plug"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(String::from)).collect();
                        let removed = tab.plugins.iter().any(|p| !scripts.1.iter().any(|s| s.0 == *p));
                        let new: Vec<&(String, String)> = scripts.1.iter().filter(|s| !tab.plugins.contains(&s.0)).collect();
                        let session = tab.session.clone();
                        if removed {
                            // Ein geladenes Plugin lässt sich nur mit einem Neuaufbau entfernen.
                            if restarted.is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
                                restarted = Some(Instant::now());
                                link.eval(&session, RESTART, Ask::Other);
                                tab.plugins.clear();
                                state.lock().unwrap().say("Steam baut seine Oberfläche neu auf, weil sich die Plugins geändert haben.");
                                for t in tabs.values_mut().filter(|t| t.client) {
                                    t.js.clear();
                                    t.applied.clear();
                                }
                            }
                            continue;
                        }
                        // Nach einem Absturz von Omnivapor sind die Plugins noch geladen, ihre Verbindung gehörte aber zur alten Sitzung.
                        if !new.is_empty() || (!tab.bound && !tab.plugins.is_empty()) {
                            tab.bound = true;
                            link.send(Some(&session), "Runtime.addBinding", json!({"name": BINDING}), Ask::Other);
                        }
                        if !new.is_empty() {
                            first.get_or_insert_with(Instant::now);
                            if tab.plugins.is_empty() {
                                let store = state.lock().unwrap().store.clone();
                                let sdk = crate::plugin::sdk(&store);
                                link.eval(&session, &format!("window.__sidecarLoadSdk??=()=>{{{sdk}\n}},undefined"), Ask::Other);
                                link.eval(&session, &include_str!("ready.js").replace("$VERSION", &json!(crate::lua::COMPATIBLE).to_string()), Ask::Other);
                                let p = json!({"expression": include_str!("internals.js"), "awaitPromise": true, "objectGroup": GROUP});
                                link.send(Some(&session), "Runtime.evaluate", p, Ask::Internals(session.clone()));
                            }
                            for (_, js) in new {
                                link.eval(&session, js, Ask::Script("SharedJSContext".into()));
                            }
                        }
                        if use_scripts && theme.is_some() && mark.is_empty() {
                            tab.asked = Some(Instant::now());
                            let s = tab.session.clone();
                            link.send(Some(&s), "Runtime.evaluate", json!({"expression": include_str!("setup.js"), "returnByValue": true, "awaitPromise": true}), Ask::Setup(target));
                        }
                        continue;
                    }
                    if cache.revision != revision {
                        cache = Cache { revision, ..Default::default() };
                    }
                    let allowed = tab.client || is_web(&page.url);
                    if is_web(&page.url) && !web.1.is_empty() {
                        equip(&mut link, &target, tab, &web.1);
                    }
                    let wanted = theme.filter(|_| allowed).and_then(|t| prepare(&t, &options, use_scripts, &page, map, &mut cache, &mut notes));
                    for n in notes {
                        state.lock().unwrap().say(n);
                    }
                    let want_js = wanted.as_ref().and_then(|r| r.js.as_ref()).map(|j| j.0.clone()).unwrap_or_default();
                    let stale = tab.client && !tab.js.is_empty() && tab.js != want_js;
                    let session = tab.session.clone();
                    match wanted {
                        Some(r) => {
                            if mark == format!("blockiert:{}", r.hash) {
                                tab.applied.clear();
                                state.lock().unwrap().say(format!("Das Theme hat „{}“ leer gemacht und wurde dort zurückgenommen.", page.title));
                            } else {
                                let run = r.js.filter(|_| tab.js.is_empty()).map(|j| j.1);
                                if mark != r.hash {
                                    first.get_or_insert_with(Instant::now);
                                    tab.asked = Some(Instant::now());
                                    link.eval(&session, &r.css, Ask::Inject { target, hash: r.hash, scripts: run });
                                } else {
                                    tab.applied = r.hash;
                                    if let Some(js) = run {
                                        link.eval(&session, &js, Ask::Script(page.title));
                                    }
                                }
                            }
                        }
                        None => {
                            tab.applied.clear();
                            if !mark.is_empty() {
                                link.eval(&session, REMOVE, Ask::Other);
                            }
                        }
                    }
                    if stale && restarted.is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
                        if let Some(t) = tabs.values().find(|t| t.title == "SharedJSContext") {
                            restarted = Some(Instant::now());
                            let s = t.session.clone();
                            link.eval(&s, RESTART, Ask::Other);
                            // Die alten Fenster antworten danach oft nie mehr. Ihr letzter Stand darf keinen weiteren Neuaufbau auslösen.
                            for t in tabs.values_mut().filter(|t| t.client) {
                                t.js.clear();
                                t.applied.clear();
                            }
                            state.lock().unwrap().say("Steam baut seine Oberfläche neu auf, damit die alten Theme-Skripte verschwinden.");
                        }
                    }
                }
                Some(Ask::Internals(session)) => {
                    if let Some(id) = result["result"]["objectId"].as_str() {
                        link.expose_internals(&session, id);
                    }
                    link.eval(&session, "window.__sidecarInternalsDone=true", Ask::Other);
                    link.send(Some(&session), "Runtime.releaseObjectGroup", json!({"objectGroup": GROUP}), Ask::Other);
                }
                Some(Ask::Setup(target)) => {
                    if let Some(t) = tabs.get_mut(&target) {
                        t.asked = None;
                    }
                    if result["result"]["value"].as_str() != Some("bereit:react+dom") {
                        state.lock().unwrap().say("React wurde in Steam nicht gefunden. Einzelne Theme-Funktionen können fehlen.");
                    }
                }
                Some(Ask::Script(title)) => {
                    if let Some(e) = result["exceptionDetails"]["exception"]["description"].as_str() {
                        state.lock().unwrap().say(format!("Theme-Skript in „{title}“: {}", e.lines().next().unwrap_or_default()));
                    }
                }
                Some(Ask::Inject { target, hash, scripts }) => {
                    let Some(tab) = tabs.get_mut(&target) else { continue };
                    tab.asked = None;
                    if result["result"]["value"].as_str() == Some(&hash) {
                        tab.applied = hash;
                        if let Some(js) = scripts {
                            let (s, title) = (tab.session.clone(), tab.title.clone());
                            link.eval(&s, &js, Ask::Script(title));
                        }
                    } else if let Some(e) = result["exceptionDetails"]["exception"]["description"].as_str() {
                        let line = e.lines().next().unwrap_or_default().to_string();
                        state.lock().unwrap().say(format!("Theme konnte nicht geladen werden: {line}"));
                    }
                }
                Some(Ask::Web { target, key }) => {
                    let id = result["identifier"].as_str().unwrap_or_default();
                    if let Some(slot) = tabs.get_mut(&target).and_then(|t| t.web.get_mut(&key)) {
                        *slot = id.into();
                    }
                }
                Some(Ask::Panel(id)) => {
                    let error = result["exceptionDetails"]["exception"]["description"].as_str().and_then(|e| e.lines().next());
                    if result["result"]["value"] != "offen" {
                        state.lock().unwrap().say(format!("Die Einstellungen von {id} ließen sich nicht öffnen: {}", error.or(result["result"]["value"].as_str()).unwrap_or("Steam antwortet nicht.")));
                    }
                }
                Some(Ask::Front { plugin, run, ask }) => {
                    let r = match result["exceptionDetails"]["exception"]["description"].as_str() {
                        Some(e) => Err(e.lines().next().unwrap_or_default().to_string()),
                        None => Ok(result["result"]["value"].clone()),
                    };
                    plugins.answer(&plugin, run, ask, r);
                }
                _ => {}
            }
            continue;
        }
        let p = &msg["params"];
        match msg["method"].as_str().unwrap_or_default() {
            "Target.targetCreated" | "Target.targetInfoChanged" => {
                let info = &p["targetInfo"];
                let id = info["targetId"].as_str().unwrap_or_default().to_string();
                let kind = info["type"].as_str().unwrap_or_default();
                if let Some(t) = tabs.get_mut(&id) {
                    if t.asked.is_none() {
                        t.asked = Some(Instant::now());
                        let s = t.session.clone();
                        link.eval(&s, PROBE, Ask::Probe(id));
                    }
                } else if matches!(kind, "page" | "webview") && !attaching.contains(&id) {
                    attaching.insert(id.clone());
                    link.send(None, "Target.attachToTarget", json!({"targetId": id, "flatten": true}), Ask::Attach(id.clone()));
                }
            }
            "Runtime.bindingCalled" => {
                // Aufrufe kommen aus Steams eigenem Kontext oder aus dem abgetrennten Bereich einer Webseite.
                // Die Skripte der Webseite selbst haben diese Funktion nicht.
                let s = msg["sessionId"].as_str().unwrap_or_default();
                let tab = tabs.values().find(|t| t.session == s).filter(|_| p["name"] == BINDING);
                let from = match tab {
                    Some(t) if t.title == "SharedJSContext" && t.client => None,
                    Some(t) if !t.web.is_empty() => Some((s.to_string(), p["executionContextId"].as_u64().unwrap_or(0))),
                    _ => continue,
                };
                let tasks = plugins.called(from, p["payload"].as_str().unwrap_or_default());
                run_tasks(state, &mut link, &tabs, tasks);
            }
            "Target.targetDestroyed" => {
                tabs.remove(p["targetId"].as_str().unwrap_or_default());
            }
            "Target.targetCrashed" => {
                tabs.remove(p["targetId"].as_str().unwrap_or_default());
                // Beim Neuaufbau meldet Steam die alten Fenster als abgestürzt.
                if restarted.is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
                    state.lock().unwrap().say("Ein Steam-Fenster ist abgestürzt.");
                }
            }
            "Target.detachedFromTarget" => {
                let s = p["sessionId"].as_str().unwrap_or_default().to_string();
                tabs.retain(|_, t| t.session != s);
            }
            "Page.domContentEventFired" | "Page.loadEventFired" => {
                let s = msg["sessionId"].as_str().unwrap_or_default().to_string();
                if let Some((id, t)) = tabs.iter_mut().find(|(_, t)| t.session == s) {
                    t.asked = Some(Instant::now());
                    link.eval(&s, PROBE, Ask::Probe(id.clone()));
                }
            }
            _ => {}
        }
    }
}
