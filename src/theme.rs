//! Reads themes (skin.json).
use crate::css::{Bundle, ClassMap, Stats};
use crate::js::Scripts;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type Options = BTreeMap<String, String>;

#[derive(Clone)]
pub struct Slider {
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub unit: String,
    pub variable: String,
}

#[derive(Clone)]
pub struct Condition {
    pub name: String,
    pub description: String,
    pub group: String,
    pub default: String,
    pub values: Vec<String>,
    pub slider: Option<Slider>,
    /// Name in an earlier version of the theme, so that saved choices still apply, and today's value for each old one.
    formerly: Option<(String, BTreeMap<String, String>)>,
}

impl Condition {
    /// The two values of an option that only switches something on, such as "no" and "yes".
    pub fn off_and_on(&self) -> Option<(&str, &str)> {
        let [a, b] = self.values.as_slice() else { return None };
        let is = |v: &str, words: [&str; 3]| words.iter().any(|w| v.eq_ignore_ascii_case(w));
        let (off, on) = (["no", "off", "false"], ["yes", "on", "true"]);
        if is(a, off) && is(b, on) {
            Some((a, b))
        } else {
            (is(a, on) && is(b, off)).then_some((b, a))
        }
    }
}

#[derive(Clone)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub dir: PathBuf,
    pub conditions: Vec<Condition>,
    data: Value,
}

/// A page in the Steam client.
#[derive(Clone, Default, Debug)]
pub struct Page {
    pub title: String,
    pub url: String,
    pub classes: Vec<String>,
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}
fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    }
}

/// Patterns that apply when the theme sets `UseDefaultPatches`.
const DEFAULTS: [(&str, &str); 14] = [
    ("^Steam$", "libraryroot.custom.css"),
    ("^OverlayBrowser_Browser$", "libraryroot.custom.css"),
    ("^SP Overlay:", "libraryroot.custom.css"),
    ("Menu$", "libraryroot.custom.css"),
    ("Supernav$", "libraryroot.custom.css"),
    ("^notificationtoasts_", "libraryroot.custom.css"),
    ("^SteamBrowser_Find$", "libraryroot.custom.css"),
    ("^OverlayTab\\d+_Find$", "libraryroot.custom.css"),
    ("^Steam Big Picture Mode$", "bigpicture.custom.css"),
    ("^QuickAccess_", "bigpicture.custom.css"),
    ("^MainMenu_", "bigpicture.custom.css"),
    (".friendsui-container", "friends.custom.css"),
    (".ModalDialogPopup", "libraryroot.custom.css"),
    (".FullModalOverlay", "libraryroot.custom.css"),
];

/// Pages from the web that themes apply to. Checkout and sign-in are left out on purpose.
pub fn is_web(url: &str) -> bool {
    ["https://store.steampowered.com/", "https://steamcommunity.com/"].iter().any(|p| url.starts_with(p))
        && !url.contains("/login")
        && !url.contains("/checkout")
}
pub fn is_client(url: &str) -> bool {
    url.starts_with("https://steamloopback.host/") || url.starts_with("about:blank")
}

impl Theme {
    pub fn load(dir: &Path) -> Result<Theme, String> {
        let id = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let raw = std::fs::read_to_string(dir.join("skin.json")).map_err(|e| format!("{id}: {e}"))?;
        let data: Value =
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|e| t!("{}: skin.json is invalid: {}", id, e))?;
        let conditions = data["Conditions"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, c)| {
                let values: Vec<String> = c["values"].as_object().into_iter().flatten().map(|(k, _)| k.clone()).collect();
                let slider = c["slider"].as_object().map(|s| {
                    let n = |k: &str, d: f64| s.get(k).and_then(Value::as_f64).unwrap_or(d);
                    Slider {
                        min: n("min", 0.0),
                        max: n("max", 100.0),
                        step: n("step", 1.0),
                        unit: s.get("unit").map(text).unwrap_or_default(),
                        variable: s.get("cssVariable").map(text).unwrap_or_default(),
                    }
                });
                let group = [text(&c["tab"]), text(&c["section"])];
                Condition {
                    name: name.clone(),
                    description: text(&c["description"]).replace("[i]", "").replace("[/i]", ""),
                    group: group.iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" / "),
                    default: match text(&c["default"]) {
                        d if d.is_empty() => values.first().cloned().unwrap_or_default(),
                        d => d,
                    },
                    values,
                    slider,
                    formerly: c["formerly"]["name"].as_str().map(|n| {
                        let renamed = c["formerly"]["values"].as_object().into_iter().flatten();
                        (n.to_string(), renamed.filter_map(|(old, new)| Some((old.clone(), new.as_str()?.to_string()))).collect())
                    }),
                }
            })
            .collect();
        let name = match text(&data["name"]) {
            n if n.is_empty() => id.clone(),
            n => n,
        };
        Ok(Theme { id, name, author: text(&data["author"]), version: text(&data["version"]), dir: dir.to_path_buf(), conditions, data })
    }

    pub fn value<'a>(&'a self, c: &'a Condition, options: &'a Options) -> &'a str {
        let before = || {
            let (name, values) = c.formerly.as_ref()?;
            let old = options.get(name)?;
            Some(values.get(old).unwrap_or(old))
        };
        match options.get(&c.name).or_else(before) {
            Some(v) if c.slider.is_some() || c.values.contains(v) => v,
            _ => &c.default,
        }
    }

    /// Stylesheets and scripts that belong on this page, in loading order.
    pub fn files(&self, page: &Page, options: &Options, map: &ClassMap) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut add = |f: String| {
            let l = f.to_ascii_lowercase();
            if (l.ends_with(".css") || l.ends_with(".js")) && !out.contains(&f) {
                out.push(f);
            }
        };
        let web = is_web(&page.url);
        if web {
            strings(&self.data["Steam-WebKit"]).into_iter().for_each(&mut add);
        }
        let patches = self.data["Patches"].as_array();
        if self.data["UseDefaultPatches"].as_bool() == Some(true) {
            let own = |m: &str| patches.into_iter().flatten().any(|p| p["MatchRegexString"].as_str() == Some(m));
            for (m, f) in DEFAULTS {
                if !own(m) && matches(m, page, map) && self.dir.join(f).is_file() {
                    add(f.to_string());
                }
                let js = f.replace(".css", ".js");
                if !own(m) && matches(m, page, map) && self.dir.join(&js).is_file() {
                    add(js);
                }
            }
        }
        for p in patches.into_iter().flatten() {
            if p["MatchRegexString"].as_str().is_some_and(|m| matches(m, page, map)) {
                strings(&p["TargetCss"]).into_iter().for_each(&mut add);
                strings(&p["TargetJs"]).into_iter().for_each(&mut add);
            }
        }
        for c in &self.conditions {
            for kind in ["TargetCss", "TargetJs"] {
                let t = &self.data["Conditions"][&c.name]["values"][self.value(c, options)][kind];
                if strings(&t["affects"]).iter().any(|m| matches(m, page, map)) {
                    strings(&t["src"]).into_iter().for_each(&mut add);
                }
            }
        }
        out
    }

    pub fn build(&self, files: &[String], options: &Options, map: &ClassMap) -> (Bundle, Stats) {
        let mut b = Bundle::default();
        if let Some(root) = self.data["RootColors"].as_str() {
            b.add_file(&self.dir, root);
        }
        for f in files.iter().filter(|f| f.to_ascii_lowercase().ends_with(".css")) {
            b.add_file(&self.dir, f);
        }
        for c in &self.conditions {
            if let Some(s) = &c.slider {
                let v = self.value(c, options);
                let ok = s.variable.starts_with("--") && s.variable.bytes().all(|c| c == b'-' || c == b'_' || c.is_ascii_alphanumeric());
                if ok && v.parse::<f64>().is_ok() {
                    b.css.push_str(&format!(":root{{{}:{v}{}}}\n", s.variable, s.unit));
                }
            }
        }
        let mut stats = Stats::default();
        b.css = map.rewrite(&b.css, &mut stats);
        // Small fixes for known themes whose rules do not fit the current Steam version.
        let fixes: Value = serde_json::from_str(include_str!("../data/fixes.json")).expect("bundled fixes");
        if let Some(f) = fixes[&self.name].as_str() {
            b.css.push_str(f);
        }
        (b, stats)
    }

    pub fn scripts(&self, files: &[String], map: &ClassMap) -> Scripts {
        let mut s = Scripts::default();
        for f in files.iter().filter(|f| f.to_ascii_lowercase().ends_with(".js")) {
            s.add_entry(&self.dir, f, map);
        }
        s
    }

    /// How many of the old Steam names in the whole theme can still be resolved: (found, total).
    pub fn compatibility(&self, map: &ClassMap) -> (usize, usize) {
        let mut stats = Stats::default();
        // Files only for store and community are left out, their classes do not occur in the client.
        let mut web: Vec<String> = strings(&self.data["Steam-WebKit"]);
        let mut client: Vec<String> = Vec::new();
        for p in self.data["Patches"].as_array().into_iter().flatten() {
            let to = if p["MatchRegexString"].as_str().is_some_and(|m| m.starts_with("http")) { &mut web } else { &mut client };
            to.extend(strings(&p["TargetCss"]));
        }
        let mut web: Vec<PathBuf> = web.iter().filter(|f| !client.contains(f)).map(|f| self.dir.join(f)).collect();
        // Whatever these files import belongs to them.
        let import = fancy_regex::Regex::new(r#"@import\s+(?:url\()?\s*["']?([^"')\s;]+)"#).expect("valid pattern");
        let mut next = 0;
        while let Some(file) = web.get(next).cloned() {
            next += 1;
            let text = std::fs::read(&file).map(|raw| crate::css::strip_comments(&String::from_utf8_lossy(&raw)).to_string()).unwrap_or_default();
            for c in import.captures_iter(&text).flatten() {
                let f = file.with_file_name(&c[1]);
                if !web.contains(&f) {
                    web.push(f);
                }
            }
        }
        let mut todo = vec![self.dir.clone()];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let Ok(t) = e.file_type() else { continue };
                if t.is_dir() && e.file_name() != ".git" {
                    todo.push(e.path());
                } else if t.is_file() && !web.contains(&e.path()) && e.path().extension().is_some_and(|x| x == "css") {
                    if let Ok(raw) = std::fs::read(e.path()) {
                        map.rewrite(&crate::css::strip_comments(&String::from_utf8_lossy(&raw)), &mut stats);
                    }
                }
            }
        }
        (stats.used.len() - stats.dead.len(), stats.used.len())
    }
}

fn matches(pattern: &str, page: &Page, map: &ClassMap) -> bool {
    let regex = |s: &str| fancy_regex::Regex::new(pattern).ok().and_then(|r| r.is_match(s).ok()).unwrap_or(false);
    if pattern.starts_with("http") {
        return is_web(&page.url) && regex(&page.url);
    }
    if is_web(&page.url) {
        // Web pages only get what is explicitly meant for them (Steam-WebKit or a URL pattern).
        return false;
    }
    if regex(&page.title) {
        return true;
    }
    let translated = pattern.strip_prefix('.').and_then(|p| map.translate(p));
    page.classes.iter().any(|c| {
        let c = format!(".{c}");
        c.contains(pattern) || translated.is_some_and(|t| c[1..] == *t)
    })
}

pub fn list(dirs: &[PathBuf]) -> (Vec<Theme>, Vec<String>) {
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    for e in dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
        if e.path().join("skin.json").is_file() {
            match Theme::load(&e.path()) {
                Ok(t) => ok.push(t),
                Err(e) => bad.push(e),
            }
        }
    }
    ok.sort_by_key(|t| t.name.to_lowercase());
    (ok, bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_survive_renamed_options() {
        let d = std::env::temp_dir().join(format!("omnivapor-theme-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("skin.json"), r#"{"Conditions": {"Color": {"formerly": {"name": "Farbe", "values": {"Rot": "Red"}}, "default": "Blue", "values": {"Blue": {}, "Red": {}}}}}"#).unwrap();
        let t = Theme::load(&d).unwrap();
        let value = |o: &[(&str, &str)]| t.value(&t.conditions[0], &o.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()).to_string();
        assert_eq!(value(&[]), "Blue");
        assert_eq!(value(&[("Farbe", "Rot")]), "Red");
        assert_eq!(value(&[("Farbe", "Rot"), ("Color", "Blue")]), "Blue");
        assert_eq!(value(&[("Farbe", "Unknown")]), "Blue");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn yes_and_no_become_a_switch() {
        let c = |v: &[&str]| Condition { name: String::new(), description: String::new(), group: String::new(), default: String::new(), values: v.iter().map(|v| v.to_string()).collect(), slider: None, formerly: None };
        assert_eq!(c(&["yes", "no"]).off_and_on(), Some(("no", "yes")));
        assert_eq!(c(&["Off", "On"]).off_and_on(), Some(("Off", "On")));
        assert_eq!(c(&["Blue", "Red"]).off_and_on(), None);
        assert_eq!(c(&["yes", "no", "auto"]).off_and_on(), None);
    }
}
