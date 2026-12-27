//! Führt den Lua-Teil eines Plugins aus. Jedes Plugin läuft in einem eigenen Prozess: Hängt es oder stürzt es ab,
//! merken weder Steam noch Omnivapor noch die anderen Plugins etwas davon.
//!
//! Gesprochen wird in JSON-Zeilen über Ein- und Ausgabe. Die Schnittstelle entspricht der von Millennium.
use mlua::{Function, IntoLuaMulti, Lua, LuaOptions, MultiValue, StdLib, Table, Value as Lv, Variadic};
use serde_json::{json, Map, Number, Value};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

/// Kennzeichnet unsere Zeilen, falls ein Plugin selbst etwas ausgibt.
pub const MARK: char = '\u{1}';
const DEPTH: usize = 64;
/// Millennium-Version, deren Schnittstelle nachgebildet ist.
pub const COMPATIBLE: &str = "3.8.0";
/// Mehr nimmt auch Millennium nicht an.
const MAX_BODY: u64 = 64 * 1024 * 1024;

fn send(v: Value) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{MARK}{v}");
    let _ = o.flush();
}

/// Fragt das Hintergrundprogramm und wartet auf die Antwort. Was dabei sonst eintrifft, kommt danach an die Reihe.
struct Wire {
    waiting: VecDeque<Value>,
    next: u64,
}

impl Wire {
    fn read() -> Option<Value> {
        let mut line = String::new();
        loop {
            line.clear();
            if std::io::stdin().lock().read_line(&mut line).ok()? == 0 {
                return None;
            }
            if let Ok(v) = serde_json::from_str(&line) {
                return Some(v);
            }
        }
    }

    fn ask(&mut self, what: &str, data: Value) -> Result<Value, String> {
        self.next += 1;
        send(json!({"ask": self.next, "what": what, "data": data}));
        loop {
            let v = Self::read().ok_or("Omnivapor wurde beendet")?;
            if v["answer"] == self.next {
                return if v["ok"] == true { Ok(v["value"].clone()) } else { Err(v["value"].as_str().unwrap_or("unbekannter Fehler").into()) };
            }
            self.waiting.push_back(v);
        }
    }
}

fn text(s: &mlua::String) -> String {
    s.to_string_lossy()
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        return json!(n as i64);
    }
    Number::from_f64(n).map_or(Value::Null, Value::Number)
}

fn to_json(v: &Lv, depth: usize) -> Result<Value, String> {
    if depth > DEPTH {
        return Err("Tabelle ist zu tief verschachtelt".into());
    }
    Ok(match v {
        Lv::Boolean(b) => json!(b),
        Lv::Integer(i) => json!(i),
        Lv::Number(n) => number(*n),
        Lv::String(s) => json!(text(s)),
        Lv::Table(t) => {
            let entries: Vec<(Lv, Lv)> = t.pairs::<Lv, Lv>().filter_map(Result::ok).collect();
            let index = |k: &Lv| match k {
                Lv::Integer(i) if *i >= 1 => Some(*i as usize),
                Lv::Number(n) if *n >= 1.0 && n.fract() == 0.0 => Some(*n as usize),
                _ => None,
            };
            let max = entries.iter().map(|(k, _)| index(k)).try_fold(0, |m, i| i.map(|i| m.max(i)));
            match max {
                // Kleine Lücken werden zu null, wie bei cjson.
                Some(max) if max > 0 && (max <= 10 || max <= entries.len() * 2) => {
                    let mut l = vec![Value::Null; max];
                    for (k, v) in &entries {
                        l[index(k).unwrap_or(1) - 1] = to_json(v, depth + 1)?;
                    }
                    Value::Array(l)
                }
                _ => {
                    let mut m = Map::new();
                    for (k, v) in &entries {
                        let k = match k {
                            Lv::String(s) => text(s),
                            Lv::Integer(i) => i.to_string(),
                            Lv::Number(n) => number(*n).to_string(),
                            _ => return Err("Schlüssel muss Text oder Zahl sein".into()),
                        };
                        m.insert(k, to_json(v, depth + 1)?);
                    }
                    Value::Object(m)
                }
            }
        }
        Lv::Nil | Lv::LightUserData(_) => Value::Null,
        other => return Err(format!("{} lässt sich nicht als JSON schreiben", other.type_name())),
    })
}

fn to_lua(lua: &Lua, v: &Value) -> mlua::Result<Lv> {
    Ok(match v {
        Value::Null => Lv::NULL,
        Value::Bool(b) => Lv::Boolean(*b),
        Value::Number(n) => Lv::Number(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => Lv::String(lua.create_string(s)?),
        Value::Array(l) => {
            let t = lua.create_table()?;
            for (i, v) in l.iter().enumerate() {
                t.raw_set(i + 1, to_lua(lua, v)?)?;
            }
            Lv::Table(t)
        }
        Value::Object(m) => {
            let t = lua.create_table()?;
            for (k, v) in m {
                t.raw_set(k.as_str(), to_lua(lua, v)?)?;
            }
            Lv::Table(t)
        }
    })
}

/// Rückgabe nach Lua-Art: Wert, oder nil und Fehlertext.
fn pair<T: IntoLuaMulti>(lua: &Lua, r: Result<T, impl ToString>) -> mlua::Result<MultiValue> {
    match r {
        Ok(v) => v.into_lua_multi(lua),
        Err(e) => (Lv::Nil, e.to_string()).into_lua_multi(lua),
    }
}

fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn files(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let test = |f: fn(&Path) -> bool| lua.create_function(move |_, p: mlua::String| Ok(f(Path::new(&text(&p)))));
    t.set("exists", test(Path::exists)?)?;
    t.set("is_directory", test(Path::is_dir)?)?;
    t.set("is_file", test(Path::is_file)?)?;
    t.set("is_symlink", test(Path::is_symlink)?)?;
    t.set("is_empty", test(|p| if p.is_dir() { p.read_dir().is_ok_and(|mut d| d.next().is_none()) } else { p.metadata().is_ok_and(|m| m.len() == 0) })?)?;
    let part = |f: fn(&Path) -> String| lua.create_function(move |_, p: mlua::String| Ok(f(Path::new(&text(&p)))));
    t.set("filename", part(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned())?)?;
    t.set("extension", part(|p| p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default())?)?;
    t.set("stem", part(|p| p.file_stem().unwrap_or_default().to_string_lossy().into_owned())?)?;
    t.set("parent_path", part(|p| p.parent().map(shown).unwrap_or_default())?)?;
    t.set(
        "join",
        lua.create_function(|_, l: Variadic<mlua::String>| Ok(shown(&l.iter().map(text).collect::<PathBuf>())))?,
    )?;
    t.set(
        "create_directory",
        lua.create_function(|lua, p: mlua::String| {
            let p = PathBuf::from(text(&p));
            pair(lua, if p.is_dir() { Ok(false) } else { std::fs::create_dir(p).map(|_| true) })
        })?,
    )?;
    t.set(
        "create_directories",
        lua.create_function(|lua, p: mlua::String| {
            let p = PathBuf::from(text(&p));
            pair(lua, if p.is_dir() { Ok(false) } else { std::fs::create_dir_all(p).map(|_| true) })
        })?,
    )?;
    t.set(
        "remove",
        lua.create_function(|lua, p: mlua::String| {
            let p = PathBuf::from(text(&p));
            let r = match p.symlink_metadata() {
                Err(_) => Ok(false),
                Ok(m) if m.is_dir() => std::fs::remove_dir(p).map(|_| true),
                Ok(_) => std::fs::remove_file(p).map(|_| true),
            };
            pair(lua, r)
        })?,
    )?;
    t.set(
        "remove_all",
        lua.create_function(|lua, p: mlua::String| {
            let p = PathBuf::from(text(&p));
            let r = match p.symlink_metadata() {
                Err(_) => Ok(0),
                Ok(m) if m.is_dir() => {
                    let n = walk(&p, 0, true).map_or(0, |l| l.len()) + 1;
                    std::fs::remove_dir_all(p).map(|_| n)
                }
                Ok(_) => std::fs::remove_file(p).map(|_| 1),
            };
            pair(lua, r)
        })?,
    )?;
    let list = |deep: bool| {
        lua.create_function(move |lua, p: mlua::String| {
            let l = match walk(Path::new(&text(&p)), 0, deep) {
                Ok(l) => l,
                Err(e) => return pair::<Lv>(lua, Err(e)),
            };
            let out = lua.create_table()?;
            for (e, depth) in l {
                let t = lua.create_table()?;
                let kind = e.file_type().ok();
                t.set("name", e.file_name().to_string_lossy().into_owned())?;
                t.set("path", shown(&e.path()))?;
                t.set("is_directory", kind.is_some_and(|k| k.is_dir()))?;
                t.set("is_file", kind.is_some_and(|k| k.is_file()))?;
                t.set("is_symlink", kind.is_some_and(|k| k.is_symlink()))?;
                if kind.is_some_and(|k| k.is_file()) {
                    t.set("size", e.metadata().map_or(0.0, |m| m.len() as f64))?;
                }
                if deep {
                    t.set("depth", depth)?;
                }
                out.push(t)?;
            }
            out.into_lua_multi(lua)
        })
    };
    t.set("list", list(false)?)?;
    t.set("list_recursive", list(true)?)?;
    let two = |deep: Option<bool>| {
        lua.create_function(move |lua, (a, b, throw): (mlua::String, mlua::String, Option<bool>)| {
            let (a, b) = (PathBuf::from(text(&a)), PathBuf::from(text(&b)));
            let r = match deep {
                None => std::fs::rename(&a, &b),
                Some(deep) => copy(&a, &b, deep),
            };
            match r {
                Err(e) if throw == Some(true) => Err(mlua::Error::external(e)),
                r => pair(lua, r.map(|_| true)),
            }
        })
    };
    t.set("rename", two(None)?)?;
    t.set("copy", two(Some(false))?)?;
    t.set("copy_recursive", two(Some(true))?)?;
    t.set("file_size", lua.create_function(|lua, p: mlua::String| pair(lua, std::fs::metadata(text(&p)).map(|m| m.len() as f64)))?)?;
    t.set(
        "last_write_time",
        lua.create_function(|lua, p: mlua::String| {
            let r = std::fs::metadata(text(&p)).and_then(|m| m.modified());
            pair(lua, r.map(|t| t.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs() as f64)))
        })?,
    )?;
    t.set("current_path", lua.create_function(|lua, ()| pair(lua, std::env::current_dir().map(|p| shown(&p))))?)?;
    t.set("set_current_path", lua.create_function(|lua, p: mlua::String| pair(lua, std::env::set_current_dir(text(&p)).map(|_| true)))?)?;
    t.set("absolute", lua.create_function(|lua, p: mlua::String| pair(lua, std::path::absolute(text(&p)).map(|p| shown(&p))))?)?;
    t.set(
        "canonical",
        lua.create_function(|lua, p: mlua::String| {
            // Windows stellt \\?\ voran, das können viele Programme nicht lesen.
            pair(lua, std::fs::canonicalize(text(&p)).map(|p| shown(&p).trim_start_matches(r"\\?\").to_string()))
        })?,
    )?;
    t.set(
        "relative",
        lua.create_function(|lua, (p, base): (mlua::String, Option<mlua::String>)| {
            let r = std::path::absolute(text(&p)).and_then(|p| {
                let base = base.map_or_else(std::env::current_dir, |b| std::path::absolute(text(&b)))?;
                let same = p.components().zip(base.components()).take_while(|(a, b)| a == b).count();
                let up = base.components().skip(same).map(|_| PathBuf::from(".."));
                Ok(shown(&up.chain(p.components().skip(same).map(|c| PathBuf::from(c.as_os_str()))).collect::<PathBuf>()))
            });
            pair(lua, r)
        })?,
    )?;
    t.set(
        "space_info",
        lua.create_function(|lua, p: mlua::String| {
            let Some((all, free, usable)) = space(&text(&p)) else { return pair::<Lv>(lua, Err("Laufwerk nicht lesbar")) };
            let t = lua.create_table()?;
            t.set("capacity", all)?;
            t.set("free", free)?;
            t.set("available", usable)?;
            t.into_lua_multi(lua)
        })?,
    )?;
    Ok(t)
}

#[cfg(windows)]
fn space(p: &str) -> Option<(f64, f64, f64)> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let w: Vec<u16> = p.encode_utf16().chain([0]).collect();
    let (mut usable, mut all, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: w ist nullterminiert, die drei Ziele leben bis nach dem Aufruf.
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut usable, &mut all, &mut free) };
    (ok != 0).then_some((all as f64, free as f64, usable as f64))
}
#[cfg(not(windows))]
fn space(_: &str) -> Option<(f64, f64, f64)> {
    None
}

fn walk(p: &Path, depth: usize, deep: bool) -> std::io::Result<Vec<(std::fs::DirEntry, usize)>> {
    let mut out = Vec::new();
    for e in p.read_dir()?.flatten() {
        // Verknüpfungen werden nicht verfolgt, sonst drohen Schleifen.
        let sub = (deep && depth < DEPTH && e.file_type().is_ok_and(|k| k.is_dir())).then(|| e.path());
        out.push((e, depth));
        if let Some(s) = sub {
            out.extend(walk(&s, depth + 1, deep).unwrap_or_default());
        }
    }
    Ok(out)
}

fn copy(a: &Path, b: &Path, deep: bool) -> std::io::Result<()> {
    if !a.is_dir() {
        return std::fs::copy(a, b).map(|_| ());
    }
    if b.starts_with(a) {
        return Err(std::io::Error::other("Ziel liegt in der Quelle"));
    }
    std::fs::create_dir_all(b)?;
    for e in a.read_dir()?.flatten() {
        if deep || e.path().is_file() {
            copy(&e.path(), &b.join(e.file_name()), deep)?;
        }
    }
    Ok(())
}

fn request(url: &str, o: &Table, to: Option<&Path>) -> Result<(u16, Vec<(String, String)>, Vec<u8>, u64), String> {
    use ureq::tls::TlsConfig;
    let get = |k: &str| o.get::<Option<mlua::String>>(k).ok().flatten().map(|s| text(&s));
    let flag = |k: &str| o.get::<Option<bool>>(k).ok().flatten().unwrap_or(true);
    let wait = o.get::<Option<f64>>("timeout").ok().flatten().filter(|t| *t > 0.0 && *t < 86400.0);
    let tls = TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).disable_verification(!flag("verify_ssl")).build();
    let mut c = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs_f64(wait.unwrap_or(if to.is_some() { 3600.0 } else { 30.0 }))))
        .max_redirects(if flag("follow_redirects") { 10 } else { 0 })
        .max_redirects_will_error(false)
        .tls_config(tls)
        .user_agent(get("user_agent").unwrap_or("Lua-HTTP/1.0".into()));
    if let Some(p) = get("proxy").filter(|p| !p.is_empty()) {
        let p = if p.contains("://") { p } else { format!("http://{p}") };
        c = c.proxy(Some(ureq::Proxy::new(&p).map_err(|e| e.to_string())?));
    }
    let mut r = ureq::http::Request::builder().method(get("method").unwrap_or("GET".into()).to_uppercase().as_str()).uri(url);
    if let Ok(Some(h)) = o.get::<Option<Table>>("headers") {
        for (k, v) in h.pairs::<mlua::String, mlua::String>().flatten() {
            r = r.header(text(&k), text(&v));
        }
    }
    if let Ok(Some(a)) = o.get::<Option<Table>>("auth") {
        use base64::Engine;
        let part = |k: &str| a.get::<Option<mlua::String>>(k).ok().flatten().map(|s| text(&s)).unwrap_or_default();
        let both = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", part("user"), part("pass")));
        r = r.header("authorization", format!("Basic {both}"));
    }
    let data = o.get::<Option<mlua::String>>("data").ok().flatten().map(|d| d.as_bytes().to_vec());
    let agent = c.build().new_agent();
    let sent = match data {
        Some(d) => agent.run(r.body(d).map_err(|e| e.to_string())?),
        None => agent.run(r.body(()).map_err(|e| e.to_string())?),
    };
    let mut res = sent.map_err(|e| e.to_string())?;
    let head = res.headers().iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
    let status = res.status().as_u16();
    if let Some(to) = to {
        let mut f = std::fs::File::create(to).map_err(|e| e.to_string())?;
        let n = std::io::copy(&mut res.body_mut().as_reader(), &mut f).map_err(|e| e.to_string())?;
        return Ok((status, head, Vec::new(), n));
    }
    let body = res.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(|e| e.to_string())?;
    Ok((status, head, body, 0))
}

fn web(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set(
        "request",
        lua.create_function(|lua, (url, o): (mlua::String, Option<Table>)| {
            let o = o.map_or_else(|| lua.create_table(), Ok)?;
            match request(&text(&url), &o, None) {
                Ok((status, head, body, _)) => {
                    let r = lua.create_table()?;
                    r.set("status", status)?;
                    r.set("body", lua.create_string(body)?)?;
                    r.set("headers", lua.create_table_from(head)?)?;
                    r.into_lua_multi(lua)
                }
                Err(e) => pair::<Lv>(lua, Err(e)),
            }
        })?,
    )?;
    t.set(
        "download",
        lua.create_function(|lua, (url, to, o): (mlua::String, mlua::String, Option<Table>)| {
            let o = o.map_or_else(|| lua.create_table(), Ok)?;
            match request(&text(&url), &o, Some(Path::new(&text(&to)))) {
                Ok((status, _, _, n)) => {
                    let r = lua.create_table()?;
                    r.set("success", (200..300).contains(&status))?;
                    r.set("status", status)?;
                    r.set("bytes_written", n as f64)?;
                    r.into_lua_multi(lua)
                }
                Err(e) => pair::<Lv>(lua, Err(e)),
            }
        })?,
    )?;
    Ok(t)
}

fn regex(lua: &Lua) -> mlua::Result<Table> {
    use fancy_regex::{Captures, Regex};
    let t = lua.create_table()?;
    fn hit(lua: &Lua, c: &Captures) -> mlua::Result<Table> {
        let t = lua.create_table()?;
        for (i, g) in c.iter().enumerate() {
            t.raw_set(i, g.map_or("", |g| g.as_str()))?;
        }
        if let Some(all) = c.get(0) {
            t.set("pos", all.start() + 1)?;
            t.set("len", all.as_str().len())?;
        }
        Ok(t)
    }
    let make = |p: &mlua::String| Regex::new(&text(p));
    t.set(
        "match",
        lua.create_function(move |lua, (s, p): (mlua::String, mlua::String)| {
            pair(lua, Regex::new(&format!("^(?:{})$", text(&p))).map(|r| r.is_match(&text(&s)).unwrap_or(false)))
        })?,
    )?;
    t.set(
        "test",
        lua.create_function(move |lua, (s, p, f): (mlua::String, mlua::String, Option<String>)| {
            let i = if f.is_some_and(|f| f.contains('i')) { "(?i)" } else { "" };
            pair(lua, Regex::new(&format!("{i}{}", text(&p))).map(|r| r.is_match(&text(&s)).unwrap_or(false)))
        })?,
    )?;
    t.set(
        "search",
        lua.create_function(move |lua, (s, p): (mlua::String, mlua::String)| {
            let s = text(&s);
            match make(&p) {
                Ok(r) => match r.captures(&s) {
                    Ok(Some(c)) => hit(lua, &c)?.into_lua_multi(lua),
                    _ => Lv::Nil.into_lua_multi(lua),
                },
                Err(e) => pair::<Lv>(lua, Err(e)),
            }
        })?,
    )?;
    t.set(
        "find_all",
        lua.create_function(move |lua, (s, p): (mlua::String, mlua::String)| {
            let s = text(&s);
            match make(&p) {
                Ok(r) => {
                    let out = lua.create_table()?;
                    for c in r.captures_iter(&s).flatten() {
                        out.push(hit(lua, &c)?)?;
                    }
                    out.into_lua_multi(lua)
                }
                Err(e) => pair::<Lv>(lua, Err(e)),
            }
        })?,
    )?;
    t.set(
        "replace",
        lua.create_function(move |lua, (s, p, n): (mlua::String, mlua::String, mlua::String)| {
            // $1a meint in ECMAScript Gruppe 1 und dann a, in Rust eine Gruppe namens 1a.
            let n = Regex::new(r"\$(\d+)").map(|r| r.replace_all(&text(&n), "$${$1}").replace("$&", "${0}")).unwrap_or_default();
            pair(lua, make(&p).map(|r| r.replace_all(&text(&s), n.as_str()).into_owned()))
        })?,
    )?;
    t.set(
        "replace_first",
        lua.create_function(move |lua, (s, p, n): (mlua::String, mlua::String, mlua::String)| {
            pair(lua, make(&p).map(|r| r.replace(&text(&s), fancy_regex::NoExpand(&text(&n))).into_owned()))
        })?,
    )?;
    t.set(
        "split",
        lua.create_function(move |lua, (s, p): (mlua::String, mlua::String)| {
            let s = text(&s);
            match make(&p) {
                Ok(r) => r.split(&s).flatten().map(String::from).collect::<Vec<_>>().into_lua_multi(lua),
                Err(e) => pair::<Lv>(lua, Err(e)),
            }
        })?,
    )?;
    t.set("escape", lua.create_function(|_, s: mlua::String| Ok(fancy_regex::escape(&text(&s)).into_owned()))?)?;
    Ok(t)
}

/// Bausteine für `lua.lua`, das daraus utils und datetime zusammensetzt.
fn native(lua: &Lua) -> mlua::Result<Table> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let t = lua.create_table()?;
    t.set("sleep", lua.create_function(|_, ms: f64| {
        std::thread::sleep(Duration::from_millis(ms.max(0.0) as u64));
        Ok(())
    })?)?;
    t.set("micros", lua.create_function(|_, ()| Ok(UNIX_EPOCH.elapsed().map_or(0.0, |d| d.as_micros() as f64)))?)?;
    t.set("base64_encode", lua.create_function(|_, s: mlua::String| Ok(STANDARD.encode(s.as_bytes())))?)?;
    t.set(
        "base64_decode",
        lua.create_function(|lua, s: mlua::String| lua.create_string(STANDARD.decode(s.as_bytes().trim_ascii()).unwrap_or_default()))?,
    )?;
    t.set("read", lua.create_function(|lua, p: mlua::String| match std::fs::read(text(&p)) {
        Ok(b) => lua.create_string(b)?.into_lua_multi(lua),
        Err(e) => pair::<Lv>(lua, Err(e)),
    })?)?;
    t.set("write", lua.create_function(|lua, (p, s, add): (mlua::String, mlua::String, bool)| {
        let f = std::fs::File::options().create(true).write(true).append(add).truncate(!add).open(text(&p));
        match f.and_then(|mut f| f.write_all(&s.as_bytes())) {
            Ok(()) => true.into_lua_multi(lua),
            Err(e) => (false, e.to_string()).into_lua_multi(lua),
        }
    })?)?;
    t.set("setenv", lua.create_function(|_, (k, v): (mlua::String, mlua::String)| {
        let k = text(&k);
        if k.is_empty() || k.contains(['=', '\0']) {
            return Ok(false);
        }
        // SAFETY: Dieser Prozess hat nur einen Thread, der Umgebungsvariablen benutzt.
        unsafe { std::env::set_var(k, text(&v)) };
        Ok(true)
    })?)?;
    t.set("getenv", lua.create_function(|_, k: mlua::String| Ok(std::env::var(text(&k)).ok()))?)?;
    t.set("exec", lua.create_function(|lua, c: mlua::String| {
        let c = text(&c);
        #[cfg(windows)]
        let r = {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("cmd.exe").raw_arg(format!("/c {c}")).creation_flags(0x0800_0000).stdin(std::process::Stdio::null()).output()
        };
        #[cfg(not(windows))]
        let r = std::process::Command::new("sh").arg("-c").arg(c).stdin(std::process::Stdio::null()).output();
        match r {
            Ok(o) => (lua.create_string(o.stdout)?, o.status.code().unwrap_or(-1)).into_lua_multi(lua),
            Err(e) => pair::<Lv>(lua, Err(e)),
        }
    })?)?;
    Ok(t)
}

fn encode(_: &Lua, v: Lv) -> mlua::Result<String> {
    to_json(&v, 0).map(|v| v.to_string()).map_err(mlua::Error::runtime)
}
fn decode(lua: &Lua, s: mlua::String) -> mlua::Result<Lv> {
    let v: Value = serde_json::from_str(&text(&s)).map_err(mlua::Error::runtime)?;
    to_lua(lua, &v)
}

/// Kurze Meldung ohne Aufrufliste.
fn plain(e: &mlua::Error) -> String {
    match e {
        mlua::Error::CallbackError { cause, .. } => plain(cause),
        e => e.to_string().lines().take_while(|l| !l.starts_with("stack traceback")).collect::<Vec<_>>().join(" "),
    }
}

fn setup(lua: &Lua, wire: &Rc<RefCell<Wire>>, name: &str, backend: &Path, steam: &str) -> mlua::Result<()> {
    let g = lua.globals();
    g.set("MILLENNIUM_PLUGIN_SECRET_NAME", name)?;
    g.set("MILLENNIUM_PLUGIN_SECRET_BACKEND_ABSOLUTE", shown(backend))?;
    let ask = {
        let wire = wire.clone();
        lua.create_function(move |lua, (what, data): (String, Lv)| {
            let data = to_json(&data, 0).map_err(mlua::Error::runtime)?;
            match wire.borrow_mut().ask(&what, data) {
                Ok(v) => to_lua(lua, &v)?.into_lua_multi(lua),
                Err(e) => pair::<Lv>(lua, Err(e)),
            }
        })?
    };
    let log = lua.create_function(|_, (level, msg): (String, String)| {
        send(json!({"log": msg, "level": level}));
        Ok(())
    })?;
    let json_lib = lua.create_table()?;
    json_lib.set("encode", lua.create_function(encode)?)?;
    json_lib.set("decode", lua.create_function(decode)?)?;
    json_lib.set("null", Lv::NULL)?;
    let dir = backend.to_path_buf();
    // Lädt Module selbst, weil Lua unter Windows an Pfaden mit Umlauten scheitert.
    let find = lua.create_function(move |lua, m: mlua::String| {
        let rel = text(&m).replace('.', "/");
        for f in [dir.join(format!("{rel}.lua")), dir.join(&rel).join("init.lua")] {
            if let Ok(src) = std::fs::read(&f) {
                return Ok(Lv::Function(lua.load(src).set_name(format!("@{}", shown(&f))).into_function()?));
            }
        }
        Ok(Lv::String(lua.create_string(format!("\n\tkein Modul '{rel}' im Plugin"))?))
    })?;
    lua.load(include_str!("lua.lua")).set_name("=sidecar").call::<()>((
        lua.create_table_from([
            ("json", Lv::Table(json_lib)),
            ("fs", Lv::Table(files(lua)?)),
            ("http", Lv::Table(web(lua)?)),
            ("regex", Lv::Table(regex(lua)?)),
            ("native", Lv::Table(native(lua)?)),
        ])?,
        ask,
        log,
        find,
        steam,
        COMPATIBLE,
    ))
}

fn call(lua: &Lua, m: &Value) -> Result<Value, String> {
    let name = m["method"].as_str().ok_or("Methode fehlt")?;
    let g = lua.globals();
    let mut args: Vec<Lv> = Vec::new();
    let f: Function = match name.split_once(':') {
        Some((t, f)) => {
            let t: Table = g.get(t).map_err(|_| format!("Tabelle nicht gefunden: {t}"))?;
            args.push(Lv::Table(t.clone()));
            t.get(f).map_err(|_| format!("Methode nicht gefunden: {name}"))?
        }
        None => g.get(name).map_err(|_| format!("Funktion nicht gefunden: {name}"))?,
    };
    // Millennium sortiert benannte Argumente nach dem Alphabet und übergibt sie der Reihe nach. Plugins verlassen sich darauf.
    let list: Vec<&Value> = match &m["args"] {
        Value::Array(l) => l.iter().collect(),
        Value::Object(o) => {
            let mut l: Vec<_> = o.iter().collect();
            l.sort_by(|a, b| a.0.cmp(b.0));
            l.into_iter().map(|x| x.1).collect()
        }
        _ => Vec::new(),
    };
    for a in list {
        args.push(if a.is_null() { Lv::Nil } else { to_lua(lua, a).map_err(|e| e.to_string())? });
    }
    let r: Lv = f.call(MultiValue::from_iter(args)).map_err(|e| plain(&e))?;
    match r {
        Lv::Table(_) | Lv::Boolean(_) | Lv::String(_) => to_json(&r, 0),
        // Zahlen kommen bei Millennium als Text an.
        Lv::Integer(_) | Lv::Number(_) => Ok(json!(to_json(&r, 0)?.to_string())),
        _ => Ok(Value::Null),
    }
}

/// Einstieg des Plugin-Prozesses.
pub fn run(name: &str, backend: &Path, steam: &str) {
    let wire = Rc::new(RefCell::new(Wire { waiting: VecDeque::new(), next: 0 }));
    // SAFETY: Plugins dürfen wie bei Millennium auch ffi und debug benutzen.
    let lua = unsafe { Lua::unsafe_new_with(StdLib::ALL, LuaOptions::default()) };
    let start = || -> mlua::Result<Table> {
        setup(&lua, &wire, name, backend, steam)?;
        let main = backend.join("main.lua");
        let src = std::fs::read(&main).map_err(|e| mlua::Error::runtime(format!("{}: {e}", shown(&main))))?;
        match lua.load(src).set_name(format!("@{}", shown(&main))).eval::<Lv>()? {
            Lv::Table(t) => Ok(t),
            _ => Err(mlua::Error::runtime("main.lua gibt keine Tabelle zurück")),
        }
    };
    let plugin = match start() {
        Ok(t) => t,
        Err(e) => {
            send(json!({"failed": plain(&e)}));
            return;
        }
    };
    let _ = lua.globals().set("MILLENNIUM_PLUGIN_DEFINITION", plugin.clone());
    let event = |n: &str| {
        if let Ok(Some(f)) = plugin.get::<Option<Function>>(n) {
            if let Err(e) = f.call::<()>(()) {
                send(json!({"log": format!("{n}: {}", plain(&e)), "level": "error"}));
            }
        }
    };
    event("on_load");
    send(json!({"started": true}));
    loop {
        let next = wire.borrow_mut().waiting.pop_front();
        let Some(m) = next.or_else(Wire::read) else { break };
        match m["do"].as_str() {
            Some("call") => {
                let r = call(&lua, &m);
                let ok = r.is_ok();
                send(json!({"id": m["id"], "ok": ok, "value": r.unwrap_or_else(Value::String)}));
            }
            Some("frontend_loaded") => event("on_frontend_loaded"),
            Some("config") => {
                if let (Ok(f), Ok(v)) = (lua.globals().get::<Function>("__sidecar_config"), to_lua(&lua, &m["value"])) {
                    if let Err(e) = f.call::<()>((m["key"].as_str().unwrap_or_default(), v)) {
                        send(json!({"log": plain(&e), "level": "error"}));
                    }
                }
            }
            Some("quit") => break,
            _ => {}
        }
    }
    event("on_unload");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_verhalten_sich_wie_bei_millennium() {
        let d = std::env::temp_dir().join(format!("sidecar-lua-ä-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("mod.lua"), "return {x = 7}").unwrap();
        std::fs::write(d.join("json.lua"), "error('falsches Modul')").unwrap();
        let lua = unsafe { Lua::unsafe_new_with(StdLib::ALL, LuaOptions::default()) };
        let wire = Rc::new(RefCell::new(Wire { waiting: VecDeque::new(), next: 0 }));
        setup(&lua, &wire, "test", &d, "/steam").unwrap();
        lua.load(include_str!("../test/module.lua")).exec().unwrap();
        // Reihenfolge der Argumente: alphabetisch nach Namen.
        lua.load("function F(a, b) return a .. b end T = {} function T:m(x) return {x, self == T} end function N() return 5 end").exec().unwrap();
        let run = |m: Value| call(&lua, &m);
        assert_eq!(run(json!({"method": "F", "args": {"z": "2", "a": "1"}})).unwrap(), "12");
        assert_eq!(run(json!({"method": "T:m", "args": [3]})).unwrap(), json!([3, true]));
        assert_eq!(run(json!({"method": "N"})).unwrap(), "5");
        assert!(run(json!({"method": "fehlt"})).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
}
