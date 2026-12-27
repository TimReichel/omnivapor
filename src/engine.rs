//! Connects to Steam's debug interface and keeps the theme up to date in every window.
use crate::css::ClassMap;
use crate::plugin::{Piece, Plugin, Plugins, Task, BINDING, MIRROR, WORLD};
use crate::recolor::MARK;
use crate::theme::{is_client, is_web, Options, Page, Theme};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

const SWEEP: Duration = Duration::from_secs(2);
/// If Steam quits this soon after loading, the theme is a suspect.
const PROBATION: Duration = Duration::from_secs(20);
const REMOVE: &str = r#"(()=>{const s=window.__sidecarSheet;if(s)document.adoptedStyleSheets=document.adoptedStyleSheets.filter(x=>x!==s);document.querySelectorAll("link[data-sidecar]").forEach(l=>l.remove());delete window.__sidecarSheet;delete window.__sidecar;return ""})()"#;
/// Theme scripts cannot be taken back, so Steam rebuilds its interface. Games keep running.
const RESTART: &str = "SteamClient.Browser.RestartJSContext()";
const PROBE: &str = r#"JSON.stringify({title:document.title,url:location.href,ready:!!document.body,mark:window.__sidecar||"",js:window.__sidecarJs||"",plug:window.__sidecarPlugins||[],panels:Object.keys(window.MILLENNIUM_SIDEBAR_NAVIGATION_PANELS||{}),err:(window.__sidecarErrors||[]).splice(0),sheets:[...document.styleSheets].filter(s=>s.href&&!s.disabled&&!s.ownerNode?.hasAttribute?.("data-sidecar")).map(s=>[s.href,s.media.mediaText]),cls:[...document.documentElement.classList,...(document.body?document.body.classList:[])]})"#;

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    Waiting,
    /// Something other than Steam answers on the port.
    Foreign,
    Connected { pages: usize, themed: usize },
}

pub struct Shared {
    pub steam_dir: Option<PathBuf>,
    /// Folder for settings and the last seen state of Steam.
    pub store: PathBuf,
    pub port: u16,
    pub enabled: bool,
    pub theme: Option<Theme>,
    pub options: Options,
    /// Goes up with every change, so that the pages are styled again.
    pub revision: u64,
    pub status: Status,
    pub log: Vec<String>,
    /// Run theme scripts.
    pub scripts: bool,
    /// Plugins that are switched on.
    pub plugins: Vec<Plugin>,
    /// Loaded plugins with a settings page of their own.
    pub panels: Vec<String>,
    /// Settings page that should be opened.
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
        // Chromium sometimes keeps the connection open despite "close".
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
    /// Number of a script that runs on every new web page of this window.
    Web { target: String, key: String },
    /// Steam has named all stylesheets of a web page.
    Sheets(String),
    /// Text of a stylesheet on a web page.
    Sheet { target: String, url: String },
    Panel(String),
    Front { plugin: String, run: u64, ask: u64 },
    Other,
}

struct Tab {
    session: String,
    title: String,
    client: bool,
    /// Identifies the scripts that run on the page.
    js: String,
    /// Loaded plugins, only for the SharedJSContext.
    plugins: Vec<String>,
    /// Plugin parts set up for web pages: identifier -> number in Steam.
    web: HashMap<String, String>,
    /// The connection to the Lua parts has been set up in this session.
    bound: bool,
    applied: String,
    asked: Option<Instant>,
    /// Steam reports the stylesheets of this web page: address -> number in Steam.
    sheets: Option<HashMap<String, String>>,
    /// Stylesheets whose text is still on its way.
    loading: usize,
}

/// Groups the objects Steam holds for `expose_internals`, so that they can be released afterwards.
const GROUP: &str = "sidecar";

/// Stores the names of a module the way the plugin SDK expects them.
const EXPOSE: &str = r#"function (index) {
  const scope = this.object ?? this, out = {};
  for (const name of Object.getOwnPropertyNames(scope)) try { out["__millennium_x_" + name] = scope[name] } catch {}
  (window.__sidecarInternals ??= {})[window.__sidecarModuleNames[index]] = out;
}"#;

struct Link {
    ws: WebSocket<TcpStream>,
    next: u64,
    asks: HashMap<u64, Ask>,
    /// Messages that arrived during `ask` and still have to be handled.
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

    /// Ok(None) means: nothing to read right now.
    fn read(&mut self) -> Result<Option<Value>, ()> {
        match self.waiting.pop_front() {
            Some(v) => Ok(Some(v)),
            None => self.receive(),
        }
    }

    /// Asks a question and waits for the answer; everything else is left for `read`.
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

    /// Lets plugins find the names Steam's modules do not export. Rewriting Steam's files is not
    /// necessary for that, a reading look through the debug interface is enough.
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

/// Finished CSS per combination of files, so that it is not computed again for every page.
#[derive(Default)]
struct Cache {
    revision: u64,
    built: HashMap<(bool, Vec<String>), Ready>,
    /// With recolored rules, by theme part and stylesheets.
    filled: HashMap<(String, Vec<(String, String)>), Ready>,
}

/// Steam's own rules in the colors of `recolor`. Stays valid for as long as Steam runs.
#[derive(Default)]
struct Colors {
    client: Option<Arc<str>>,
    /// Address of a stylesheet on store and community pages -> recolored rules.
    web: HashMap<String, Arc<str>>,
}

/// Finished pages and stylesheets that are kept, a page takes up to a megabyte.
const KEEP_PAGES: usize = 24;
const KEEP_SHEETS: usize = 300;

/// All rules of the client. They come from the files, so that parts Steam loads later are already right.
fn client_colors(dir: &Path, map: &ClassMap) -> Arc<str> {
    let mut out = String::new();
    for f in crate::css::css_files(dir) {
        if let Ok(raw) = std::fs::read(f) {
            let css = String::from_utf8_lossy(&raw);
            // The on-screen keyboard has color schemes of its own, which the user picks in Steam.
            if css.contains(".KeyTheme_") {
                continue;
            }
            out.push_str(&crate::recolor::recolor(&css, "https://steamloopback.host/css/x.css", false, |c| map.current(c)));
        }
    }
    out.into()
}

/// Puts the recolored rules into the place that the theme has reserved for them.
fn fill(r: &Ready, sheets: Vec<(String, String)>, colors: &Colors, cache: &mut Cache) -> Ready {
    let key = (r.hash.clone(), sheets);
    if let Some(hit) = cache.filled.get(&key) {
        return hit.clone();
    }
    let mut css = String::new();
    if key.1.is_empty() {
        css.push_str(colors.client.as_deref().unwrap_or_default());
    }
    for (url, media) in &key.1 {
        let Some(c) = colors.web.get(url).filter(|c| !c.is_empty()) else { continue };
        if media.is_empty() {
            css.push_str(c);
        } else {
            css.push_str(&format!("@media {media}{{{c}}}\n"));
        }
    }
    let ready = Ready::new(r.bundle.replacen(MARK, &css, 1), &r.links, r.js.clone());
    if cache.filled.len() >= KEEP_PAGES {
        cache.filled.clear();
    }
    cache.filled.insert(key, ready.clone());
    ready
}

#[derive(Clone)]
struct Ready {
    hash: String,
    css: Arc<str>,
    /// The style rules without the script around them, if recolored rules are still missing.
    bundle: Arc<str>,
    links: Vec<String>,
    /// Identifier and finished script.
    js: Option<(String, Arc<str>)>,
}

impl Ready {
    fn new(css: String, links: &[String], js: Option<(String, Arc<str>)>) -> Ready {
        let hash = hash_of((&css, links));
        let code = format!("({})({},{},{})", include_str!("inject.js").trim(), json!(css), json!(links), json!(hash));
        let bundle = if css.contains(MARK) { css.into() } else { "".into() };
        Ready { hash, css: code.into(), bundle, links: links.to_vec(), js }
    }

    fn needs_colors(&self) -> bool {
        !self.bundle.is_empty()
    }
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
    // Store and community have class names of their own, which may happen to look like old ones from the client.
    let plain = ClassMap::default();
    let map = if is_web(&page.url) { &plain } else { map };
    let (bundle, _) = theme.build(&files, options, map);
    let mut problems: BTreeSet<String> = bundle.missing.iter().cloned().collect();
    let js = scripts.then(|| theme.scripts(&files, map)).filter(|s| !s.is_empty()).map(|s| {
        problems.extend(s.problems.iter().cloned());
        let id = hash_of(s.finish(""));
        let code = s.finish(&id);
        (id, code.into())
    });
    if !problems.is_empty() {
        let more = problems.len().saturating_sub(3);
        let some = problems.into_iter().take(3).collect::<Vec<_>>().join(", ");
        notes.push(if more > 0 { t!("The theme is missing something: {} and {} more files", some, more) } else { t!("The theme is missing something: {}", some) });
    }
    let r = Ready::new(bundle.css, &bundle.links, js);
    cache.built.insert(key, r.clone());
    Some(r)
}

/// Stops the engine and waits until the theme has been removed from Steam.
pub fn finish(state: &State) {
    state.lock().unwrap().quit = true;
    let end = Instant::now() + Duration::from_secs(4);
    while !state.lock().unwrap().done && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn run(state: State) {
    let mut announced = false;
    let mut other: Option<(Instant, bool)> = None;
    loop {
        let (port, dir) = {
            let s = state.lock().unwrap();
            if s.quit {
                break;
            }
            (s.port, s.steam_dir.clone().unwrap_or_default())
        };
        if other.is_none_or(|m| m.0.elapsed() > Duration::from_secs(10)) {
            let active = crate::steam::other_loader(&dir) == crate::steam::OtherLoader::Active;
            if active && !other.is_some_and(|m| m.1) {
                state.lock().unwrap().say(t!("Another theme loader is active, so Omnivapor stays out of the way."));
            }
            other = Some((Instant::now(), active));
        }
        if other.is_some_and(|m| m.1) {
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
                        s.say(t!("{}: {} of {} classes fit this version ({}%).", name, ok, all, ok * 100 / all));
                    }
                }
                state.lock().unwrap().say(t!("Connected to Steam ({} classes in this version).", map.live_count()));
                let injected = serve(&state, link, &dir, &map, Plugins::new(&store, &dir));
                let mut s = state.lock().unwrap();
                s.status = Status::Waiting;
                if !s.quit {
                    // Not every exit soon after loading is a crash, so only step in the second time.
                    if injected.is_some_and(|t| t.elapsed() < PROBATION) {
                        s.crashes += 1;
                        if s.crashes >= 2 {
                            s.safe_mode = true;
                            s.enabled = false;
                            s.plugins.clear();
                            s.say(t!("Steam quit twice shortly after loading the theme and plugins. Both are now off."));
                        }
                    }
                    s.say(t!("Connection to Steam closed."));
                }
            }
            Ok(None) => state.lock().unwrap().status = Status::Waiting,
            Err(()) => {
                let mut s = state.lock().unwrap();
                s.status = Status::Foreign;
                if !announced {
                    s.say(t!("Another program answers on port {}, or Steam is still starting.", port));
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
            // Without a Steam window there is nobody to answer. The plugin gets a new process when Steam reconnects.
            _ => {}
        }
    }
}

/// Sets up the plugin parts for web pages in a window. They then also run after every navigation.
fn equip(link: &mut Link, target: &str, tab: &mut Tab, pieces: &[Piece]) {
    let s = tab.session.clone();
    let gone: Vec<String> = tab.web.keys().filter(|k| !pieces.iter().any(|p| p.0 == **k)).cloned().collect();
    for key in &gone {
        if let Some(id) = tab.web.remove(key).filter(|i| !i.is_empty()) {
            link.send(Some(&s), "Page.removeScriptToEvaluateOnNewDocument", json!({"identifier": id}), Ask::Other);
        }
    }
    if tab.web.is_empty() && !pieces.is_empty() {
        // Without these events, Chromium does not set up the connection in new pages.
        link.send(Some(&s), "Runtime.enable", json!({}), Ask::Other);
        // Only the isolated world gets the connection to the Lua parts, the page itself does not.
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
        // Whatever a plugin changed on the page only goes away together with the page.
        link.send(Some(&s), "Page.reload", json!({}), Ask::Other);
    }
}

/// Runs while the connection is up. Returns when a theme was first loaded.
fn serve(state: &State, mut link: Link, dir: &Path, map: &ClassMap, mut plugins: Plugins) -> Option<Instant> {
    let mut tabs: HashMap<String, Tab> = HashMap::new();
    let mut attaching: BTreeSet<String> = BTreeSet::new();
    let mut cache = Cache::default();
    let mut colors = Colors::default();
    let mut first: Option<Instant> = None;
    let mut sweep = Instant::now();
    let mut seen_revision = 0;
    let mut restarted: Option<Instant> = None;
    // Revision that `scripts` belongs to, and identifier and script of each plugin.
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
            // When quitting, Steam looks the way it did before.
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
            // Answers from plugins should not have to wait for the next event from Steam.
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
                    let (s, js) = (t.session.clone(), crate::plugin::panel_script(&id));
                    link.send(Some(&s), "Runtime.evaluate", json!({"expression": js, "returnByValue": true, "awaitPromise": true}), Ask::Panel(id));
                }
                None => state.lock().unwrap().say(t!("Steam is not ready yet. Please try again in a moment.")),
            }
        }
        if sweep.elapsed() >= SWEEP || revision != seen_revision {
            seen_revision = revision;
            sweep = Instant::now();
            for (id, t) in tabs.iter_mut() {
                // A page that hangs is not flooded with requests.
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
                        tabs.insert(target, Tab { session, title: String::new(), client: false, js: String::new(), plugins: Vec::new(), web: HashMap::new(), bound: false, applied: String::new(), asked: Some(Instant::now()), sheets: None, loading: 0 });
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
                        .filter_map(|e| Some(t!("Theme script in “{}”: {}", page.title, e.as_str()?)))
                        .collect();
                    // Copy instead of computing while the lock is held: the interface should stay smooth.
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
                            // A loaded plugin can only be removed by rebuilding the interface.
                            if restarted.is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
                                restarted = Some(Instant::now());
                                link.eval(&session, RESTART, Ask::Other);
                                tab.plugins.clear();
                                state.lock().unwrap().say(t!("Steam is rebuilding its interface because the plugins have changed."));
                                for t in tabs.values_mut().filter(|t| t.client) {
                                    t.js.clear();
                                    t.applied.clear();
                                }
                            }
                            continue;
                        }
                        // After a crash of Omnivapor, the plugins are still loaded, but their connection belonged to the old session.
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
                    let wanted = match wanted {
                        Some(r) if r.needs_colors() && tab.client => {
                            colors.client.get_or_insert_with(|| client_colors(dir, map));
                            Some(fill(&r, Vec::new(), &colors, &mut cache))
                        }
                        Some(r) if r.needs_colors() => {
                            let session = tab.session.clone();
                            let Some(known) = &tab.sheets else {
                                // Steam first names all stylesheets, then the page is looked at again.
                                tab.sheets = Some(HashMap::new());
                                tab.asked = Some(Instant::now());
                                link.send(Some(&session), "DOM.enable", json!({}), Ask::Other);
                                link.send(Some(&session), "CSS.enable", json!({}), Ask::Sheets(target));
                                continue;
                            };
                            let sheets: Vec<(String, String)> = serde_json::from_value(v["sheets"].clone()).unwrap_or_default();
                            let missing: BTreeSet<&String> = sheets.iter().map(|s| &s.0).filter(|u| !colors.web.contains_key(*u) && known.contains_key(*u)).collect();
                            if !missing.is_empty() {
                                tab.loading = missing.len();
                                tab.asked = Some(Instant::now());
                                for url in missing {
                                    link.send(Some(&session), "CSS.getStyleSheetText", json!({"styleSheetId": known[url]}), Ask::Sheet { target: target.clone(), url: url.clone() });
                                }
                                continue;
                            }
                            // Without any recolorable rules, the place still has to be cleared.
                            let sheets = if sheets.is_empty() { vec![Default::default()] } else { sheets };
                            Some(fill(&r, sheets, &colors, &mut cache))
                        }
                        r => {
                            if tab.sheets.take().is_some() {
                                let session = tab.session.clone();
                                link.send(Some(&session), "CSS.disable", json!({}), Ask::Other);
                                link.send(Some(&session), "DOM.disable", json!({}), Ask::Other);
                            }
                            r
                        }
                    };
                    let want_js = wanted.as_ref().and_then(|r| r.js.as_ref()).map(|j| j.0.clone()).unwrap_or_default();
                    let stale = tab.client && !tab.js.is_empty() && tab.js != want_js;
                    let session = tab.session.clone();
                    match wanted {
                        Some(r) => {
                            if mark == format!("blocked:{}", r.hash) {
                                tab.applied.clear();
                                state.lock().unwrap().say(t!("The theme left “{}” empty and was removed there.", page.title));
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
                            // The old windows often never answer after that. Their last state must not trigger another rebuild.
                            for t in tabs.values_mut().filter(|t| t.client) {
                                t.js.clear();
                                t.applied.clear();
                            }
                            state.lock().unwrap().say(t!("Steam is rebuilding its interface to get rid of the old theme scripts."));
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
                    if !result["result"]["value"].as_str().is_some_and(|v| v.ends_with(":react+dom")) {
                        state.lock().unwrap().say(t!("React was not found in Steam. Some theme features may be missing."));
                    }
                }
                Some(Ask::Script(title)) => {
                    if let Some(e) = result["exceptionDetails"]["exception"]["description"].as_str() {
                        state.lock().unwrap().say(t!("Theme script in “{}”: {}", title, e.lines().next().unwrap_or_default()));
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
                        state.lock().unwrap().say(t!("The theme could not be loaded: {}", line));
                    }
                }
                Some(Ask::Web { target, key }) => {
                    let id = result["identifier"].as_str().unwrap_or_default();
                    if let Some(slot) = tabs.get_mut(&target).and_then(|t| t.web.get_mut(&key)) {
                        *slot = id.into();
                    }
                }
                Some(Ask::Sheets(target)) => {
                    let Some(tab) = tabs.get_mut(&target) else { continue };
                    let s = tab.session.clone();
                    tab.asked = Some(Instant::now());
                    link.eval(&s, PROBE, Ask::Probe(target));
                }
                Some(Ask::Sheet { target, url }) => {
                    let Some(tab) = tabs.get_mut(&target) else { continue };
                    match result["text"].as_str().filter(|t| !t.is_empty()) {
                        Some(text) => {
                            if colors.web.len() >= KEEP_SHEETS {
                                colors.web.clear();
                            }
                            let c = crate::recolor::recolor(text, &url, true, str::to_string);
                            colors.web.insert(url, c.into());
                        }
                        // The page has moved on or the file could not be read. Without a number, nobody asks for it again.
                        None => {
                            tab.sheets.as_mut().map(|s| s.remove(&url));
                        }
                    }
                    tab.loading = tab.loading.saturating_sub(1);
                    if tab.loading == 0 {
                        let s = tab.session.clone();
                        tab.asked = Some(Instant::now());
                        link.eval(&s, PROBE, Ask::Probe(target));
                    }
                }
                Some(Ask::Panel(id)) => {
                    let error = result["exceptionDetails"]["exception"]["description"].as_str().and_then(|e| e.lines().next());
                    if result["result"]["value"] != "open" {
                        state.lock().unwrap().say(t!("The settings of {} could not be opened: {}", id, crate::lang::text(error.or(result["result"]["value"].as_str()).unwrap_or("Steam does not answer."))));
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
                // Calls come from Steam's own context or from the isolated world of a web page.
                // The scripts of the web page itself do not have this function.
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
                // During a rebuild, Steam reports the old windows as crashed.
                if restarted.is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
                    state.lock().unwrap().say(t!("A Steam window has crashed."));
                }
            }
            "Target.detachedFromTarget" => {
                let s = p["sessionId"].as_str().unwrap_or_default().to_string();
                tabs.retain(|_, t| t.session != s);
            }
            "CSS.styleSheetAdded" => {
                let s = msg["sessionId"].as_str().unwrap_or_default().to_string();
                let h = &p["header"];
                let (Some(url), Some(number)) = (h["sourceURL"].as_str().filter(|u| u.starts_with("https://")), h["styleSheetId"].as_str()) else { continue };
                if h["isInline"] == true {
                    continue;
                }
                if let Some((id, t)) = tabs.iter_mut().find(|(_, t)| t.session == s) {
                    if let Some(sheets) = &mut t.sheets {
                        sheets.insert(url.into(), number.into());
                    }
                    // Pages load parts later. Their colors should not wait for the next round.
                    if t.asked.is_none() {
                        t.asked = Some(Instant::now());
                        link.eval(&s, PROBE, Ask::Probe(id.clone()));
                    }
                }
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
