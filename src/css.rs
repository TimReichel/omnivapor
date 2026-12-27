//! Prepares theme CSS: resolves @import, embeds local files and
//! translates old Steam class names into those of the installed version.
use base64::Engine;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

const MAX_ASSET: u64 = 4 * 1024 * 1024;
const MAX_DEPTH: usize = 16;
/// Common names that also occur outside of Steam's modules.
const KEEP_NAMES: [&str; 4] = ["gpfocus", "gpfocuswithin", "Focusable", "Panel"];

#[derive(Default)]
pub struct ClassMap {
    map: HashMap<String, String>,
    multi: HashMap<String, Vec<String>>,
    names: HashMap<String, Vec<String>>,
    live: HashSet<String>,
    /// Renamed by Steam since the snapshot that ships with the program.
    renamed: HashMap<String, String>,
}

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Stats {
    pub used: HashSet<String>,
    pub dead: HashSet<String>,
}

pub fn is_class_start(c: u8) -> bool {
    c == b'-' || c == b'_' || c.is_ascii_alphabetic() || c >= 0x80
}
pub fn is_class_char(c: u8) -> bool {
    is_class_start(c) || c.is_ascii_digit()
}

/// Old Steam names: 19 to 24 characters, mixed case, without a recognisable word.
pub fn looks_hashed(t: &str) -> bool {
    if !(19..=24).contains(&t.len()) || !t.is_ascii() {
        return false;
    }
    let up = t.bytes().filter(u8::is_ascii_uppercase).count();
    let low = t.bytes().filter(u8::is_ascii_lowercase).count();
    let digits = t.bytes().filter(u8::is_ascii_digit).count();
    up >= 3 && low >= 3 && (digits > 0 || up * 10 >= t.len() * 3)
}

pub fn skip_string(b: &[u8], i: usize) -> usize {
    let q = b[i];
    let mut j = i + 1;
    while j < b.len() && b[j] != q {
        j += if b[j] == b'\\' { 2 } else { 1 };
    }
    (j + 1).min(b.len())
}
fn skip_comment(b: &[u8], i: usize) -> usize {
    let mut j = i + 2;
    while j + 1 < b.len() {
        if b[j] == b'*' && b[j + 1] == b'/' {
            return j + 2;
        }
        j += 1;
    }
    b.len()
}
pub fn starts_url(b: &[u8], i: usize) -> bool {
    b.len() >= i + 4 && b[i..i + 4].eq_ignore_ascii_case(b"url(") && (i == 0 || !is_class_char(b[i - 1]))
}
pub fn skip_url(b: &[u8], i: usize) -> usize {
    let mut j = i + 4;
    while j < b.len() && b[j] != b')' {
        if b[j] == b'"' || b[j] == b'\'' {
            j = skip_string(b, j);
        } else {
            j += if b[j] == b'\\' { 2 } else { 1 };
        }
    }
    (j + 1).min(b.len())
}

pub fn strip_comments(css: &str) -> String {
    let b = css.as_bytes();
    let (mut out, mut i, mut from) = (String::with_capacity(css.len()), 0, 0);
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'*') => {
                out.push_str(&css[from..i]);
                i = skip_comment(b, i);
                from = i;
            }
            b'"' | b'\'' => i = skip_string(b, i),
            b'\\' => i += 2,
            _ if starts_url(b, i) => i = skip_url(b, i),
            _ => i += 1,
        }
    }
    if from < css.len() {
        out.push_str(&css[from..]);
    }
    out
}

impl ClassMap {
    pub fn load(steam_dir: &Path, renamed: HashMap<String, String>) -> Self {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../data/classmap.json")).expect("bundled table");
        let list = |k: &str| -> HashMap<String, Vec<String>> {
            v[k].as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| {
                    let l = v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from));
                    (k.clone(), l.collect())
                })
                .collect()
        };
        let pairs = |v: &serde_json::Value| -> HashMap<String, String> {
            v.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()
        };
        let extra: serde_json::Value = serde_json::from_str(include_str!("../data/extra.json")).expect("bundled additions");
        let mut map = pairs(&v["map"]);
        // Our own matches for names that are missing from the bundled table or outdated there.
        map.extend(pairs(&extra));
        ClassMap { map, multi: list("multi"), names: list("names"), live: live_classes(steam_dir), renamed }
    }

    pub fn live_count(&self) -> usize {
        self.live.len()
    }

    /// Today's name, if the class still exists.
    fn today<'a>(&'a self, c: &'a str) -> Option<&'a str> {
        if self.live.contains(c) {
            return Some(c);
        }
        self.renamed.get(c).filter(|n| self.live.contains(*n)).map(String::as_str)
    }

    fn live_of<'a>(&'a self, l: &'a [String]) -> Vec<&'a str> {
        l.iter().filter_map(|c| self.today(c)).collect()
    }

    /// The name of a class in the installed version, or the one given.
    pub fn current(&self, c: &str) -> String {
        self.today(c).unwrap_or(c).to_string()
    }

    /// A single new name, for example for patterns in skin.json.
    pub fn translate(&self, token: &str) -> Option<&str> {
        // Themes may already use the new names. Then only the list of renames helps.
        self.map.get(token).and_then(|n| self.today(n)).or_else(|| {
            let n = self.renamed.get(token).filter(|n| !self.live.contains(token) && self.live.contains(*n))?;
            Some(n.as_str())
        })
    }

    fn class(&self, t: &str, stats: &mut Stats) -> String {
        let hashed = crate::heal::is_generated(t) && (looks_hashed(t) || t.bytes().any(|c| c.is_ascii_digit() || c.is_ascii_uppercase())) || self.map.contains_key(t) || self.multi.contains_key(t);
        if hashed {
            stats.used.insert(t.to_string());
            if let Some(n) = self.translate(t) {
                return format!(".{n}");
            }
            if let Some(l) = self.multi.get(t) {
                let l = self.live_of(l);
                if !l.is_empty() {
                    return format!(":is(.{})", l.join(",."));
                }
            }
            if !self.live.contains(t) {
                stats.dead.insert(t.to_string());
            }
            return format!(".{t}");
        }
        if !KEEP_NAMES.contains(&t) {
            if let Some(l) = self.names.get(t) {
                let l = self.live_of(l);
                if !l.is_empty() {
                    return format!(":is(.{t},.{})", l.join(",."));
                }
            }
        }
        format!(".{t}")
    }

    /// Class names in scripts. Only the old, unmistakable ones: readable names could be variables.
    pub fn rewrite_js(&self, js: &str) -> String {
        let b = js.as_bytes();
        let mut out = String::with_capacity(js.len());
        let (mut i, mut from) = (0, 0);
        while i < b.len() {
            if b[i] == b'\\' {
                i += 2;
                continue;
            }
            if !is_class_char(b[i]) {
                i += 1;
                continue;
            }
            let mut j = i;
            while j < b.len() && is_class_char(b[j]) {
                j += 1;
            }
            let t = &js[i..j];
            // Themes often cut off the dot with slice(1), so this is always exactly one name.
            let new = self.translate(t).or_else(|| self.multi.get(t).and_then(|l| self.live_of(l).into_iter().next()));
            if let Some(n) = new {
                out.push_str(&js[from..i]);
                out.push_str(n);
                from = j;
            }
            i = j;
        }
        if from < js.len() {
            out.push_str(&js[from..]);
        }
        out
    }

    /// Replaces class names, also in attribute selectors and animation names.
    pub fn rewrite(&self, css: &str, stats: &mut Stats) -> String {
        let b = css.as_bytes();
        let mut out = String::with_capacity(css.len() + css.len() / 8);
        let (mut i, mut from) = (0, 0);
        while i < b.len() {
            if b[i] == b'\\' {
                i += 2;
            } else if starts_url(b, i) {
                i = skip_url(b, i);
            } else if b[i] == b'.' && i + 1 < b.len() && is_class_start(b[i + 1]) {
                let mut j = i + 1;
                while j < b.len() && is_class_char(b[j]) {
                    j += 1;
                }
                // Escaped names such as .a\:b stay unchanged.
                if b.get(j) != Some(&b'\\') {
                    out.push_str(&css[from..i]);
                    out.push_str(&self.class(&css[i + 1..j], stats));
                    from = j;
                }
                i = j;
            } else if is_class_char(b[i]) {
                let mut j = i;
                while j < b.len() && is_class_char(b[j]) {
                    j += 1;
                }
                let t = &css[i..j];
                if crate::heal::is_generated(t) {
                    if let Some(n) = self.translate(t) {
                        out.push_str(&css[from..i]);
                        out.push_str(n);
                        from = j;
                    }
                }
                i = j;
            } else {
                i += 1;
            }
        }
        if from < css.len() {
            out.push_str(&css[from..]);
        }
        out
    }
}

/// Steam's current stylesheets in a fixed order.
pub fn css_files(steam_dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(steam_dir.join("steamui").join("css"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "css"))
        .collect();
    let stem = |p: &PathBuf| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    if files.iter().any(|p| stem(p).starts_with("chunk~")) {
        // Steam leaves files of ancient versions behind (2783.css). They do not count.
        files.retain(|p| !stem(p).bytes().all(|c| c.is_ascii_digit()));
    }
    files.sort();
    files
}

fn live_classes(steam_dir: &Path) -> HashSet<String> {
    let mut live = HashSet::new();
    for f in css_files(steam_dir) {
        let Ok(raw) = std::fs::read(f) else { continue };
        let b = &raw[..];
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'/' if b.get(i + 1) == Some(&b'*') => i = skip_comment(b, i),
                b'"' | b'\'' => i = skip_string(b, i),
                b'\\' => i += 2,
                b'.' if i + 1 < b.len() && is_class_start(b[i + 1]) => {
                    let mut j = i + 1;
                    while j < b.len() && is_class_char(b[j]) {
                        j += 1;
                    }
                    live.insert(String::from_utf8_lossy(&b[i + 1..j]).into_owned());
                    i = j;
                }
                _ if starts_url(b, i) => i = skip_url(b, i),
                _ => i += 1,
            }
        }
    }
    live
}

/// Resolves a path from a theme. Anything outside the theme folder is rejected.
pub fn resolve(root: &Path, base: &Path, reference: &str) -> Option<PathBuf> {
    let r = reference.split(['?', '#']).next()?.trim().replace("%20", " ");
    if r.is_empty() || r.contains(':') || r.starts_with("//") {
        return None;
    }
    let start = if r.starts_with('/') { root } else { base };
    let mut p = start.to_path_buf();
    for c in Path::new(r.trim_start_matches('/')).components() {
        match c {
            Component::Normal(n) => p.push(n),
            Component::ParentDir => {
                p.pop();
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    let real = p.canonicalize().ok()?;
    real.starts_with(root.canonicalize().ok()?).then_some(real)
}

#[derive(Default)]
pub struct Bundle {
    pub css: String,
    /// External stylesheets (such as Google Fonts) that are added as <link>.
    pub links: Vec<String>,
    pub missing: Vec<String>,
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return &s[1..s.len() - 1];
        }
    }
    s
}

impl Bundle {
    pub fn add_file(&mut self, root: &Path, file: &str) {
        match resolve(root, root, file) {
            Some(p) => {
                let css = self.inline(root, &p, &mut Vec::new());
                self.css.push_str(&css);
                self.css.push('\n');
            }
            None => self.missing.push(file.to_string()),
        }
    }

    fn inline(&mut self, root: &Path, file: &Path, stack: &mut Vec<PathBuf>) -> String {
        if stack.len() >= MAX_DEPTH || stack.iter().any(|p| p == file) {
            return String::new();
        }
        let Ok(raw) = std::fs::read(file) else {
            self.missing.push(file.display().to_string());
            return String::new();
        };
        stack.push(file.to_path_buf());
        let text = String::from_utf8_lossy(&raw);
        let css = strip_comments(text.trim_start_matches('\u{feff}'));
        let base = file.parent().unwrap_or(root).to_path_buf();
        let b = css.as_bytes();
        let mut out = String::with_capacity(css.len());
        let (mut i, mut from) = (0, 0);
        while i < b.len() {
            let import = b[i] == b'@' && b.len() > i + 7 && b[i..i + 7].eq_ignore_ascii_case(b"@import");
            let charset = b[i] == b'@' && b.len() > i + 8 && b[i..i + 8].eq_ignore_ascii_case(b"@charset");
            if import || charset {
                out.push_str(&css[from..i]);
                let mut j = i + 7;
                while j < b.len() && b[j] != b';' {
                    if b[j] == b'"' || b[j] == b'\'' {
                        j = skip_string(b, j);
                    } else if starts_url(b, j) {
                        j = skip_url(b, j);
                    } else {
                        j += 1;
                    }
                }
                if import {
                    let rule = css[i + 7..j].trim().to_string();
                    let inner = self.import(root, &base, &rule, stack);
                    out.push_str(&inner);
                }
                i = (j + 1).min(b.len());
                from = i;
            } else if starts_url(b, i) {
                let end = skip_url(b, i);
                let r = unquote(css[i + 4..end].trim_end_matches(')'));
                if let Some(data) = self.asset(root, &base, r) {
                    out.push_str(&css[from..i]);
                    out.push_str(&format!("url(\"{data}\")"));
                    from = end;
                }
                i = end;
            } else {
                i += match b[i] {
                    b'"' | b'\'' => skip_string(b, i) - i,
                    b'\\' => 2,
                    _ => 1,
                };
            }
        }
        if from < css.len() {
            out.push_str(&css[from..]);
        }
        stack.pop();
        out
    }

    fn import(&mut self, root: &Path, base: &Path, rule: &str, stack: &mut Vec<PathBuf>) -> String {
        let b = rule.as_bytes();
        if b.is_empty() {
            return String::new();
        }
        let (target, rest) = if starts_url(b, 0) {
            let e = skip_url(b, 0);
            (unquote(rule[4..e].trim_end_matches(')')).to_string(), rule[e..].trim())
        } else if b[0] == b'"' || b[0] == b'\'' {
            let e = skip_string(b, 0);
            (unquote(&rule[..e]).to_string(), rule[e..].trim())
        } else {
            return String::new();
        };
        if target == crate::recolor::IMPORT {
            return crate::recolor::MARK.into();
        }
        if target.starts_with("https://") {
            if !self.links.contains(&target) {
                self.links.push(target);
            }
            return String::new();
        }
        let Some(p) = resolve(root, base, &target) else {
            self.missing.push(target);
            return String::new();
        };
        let mut css = self.inline(root, &p, stack);
        let mut media = rest.to_string();
        let mut layer = None;
        if let Some(r) = rest.strip_prefix("layer(") {
            if let Some(e) = r.find(')') {
                layer = Some(r[..e].to_string());
                media = r[e + 1..].trim().to_string();
            }
        } else if rest == "layer" || rest.starts_with("layer ") {
            layer = Some(String::new());
            media = rest[5..].trim().to_string();
        }
        if let Some(r) = media.strip_prefix("supports(") {
            // Count brackets so that supports((a) and (b)) works.
            let mut depth = 1;
            let end = r.char_indices().find_map(|(i, c)| {
                depth += match c {
                    '(' => 1,
                    ')' => -1,
                    _ => 0,
                };
                (depth == 0).then_some(i)
            });
            if let Some(e) = end {
                css = format!("@supports ({}) {{\n{css}\n}}\n", &r[..e]);
                media = r[e + 1..].trim().to_string();
            }
        }
        if !media.is_empty() {
            css = format!("@media {media} {{\n{css}\n}}\n");
        }
        if let Some(l) = layer {
            css = format!("@layer {l} {{\n{css}\n}}\n");
        }
        css
    }

    fn asset(&mut self, root: &Path, base: &Path, r: &str) -> Option<String> {
        if r.starts_with('#') || r.contains(':') || r.is_empty() {
            return None;
        }
        // Paths starting with / usually mean Steam's own files.
        let Some(p) = resolve(root, base, r) else {
            if !r.starts_with('/') {
                self.missing.push(r.to_string());
            }
            return None;
        };
        if p.metadata().ok()?.len() > MAX_ASSET {
            self.missing.push(t!("{} (too large)", r));
            return None;
        }
        let mime = match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "woff2" => "font/woff2",
            "woff" => "font/woff",
            "ttf" => "font/ttf",
            "otf" => "font/otf",
            _ => return None,
        };
        let data = base64::engine::general_purpose::STANDARD.encode(std::fs::read(p).ok()?);
        Some(format!("data:{mime};base64,{data}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cm() -> ClassMap {
        ClassMap {
            map: [("_1fEbX-PfpZ2FhkhttWcm-V".into(), "abcDEF123-_-".into()), ("zXrpABNQHpWKgSzqnGlL".into(), "gone-".into())].into(),
            multi: [("A8t0l4hosrczsiZ0vmoNi".into(), vec!["m1-".into(), "m2-".into()])].into(),
            names: [("AccountMenu".into(), vec!["n1-".into(), "n2-".into()])].into(),
            renamed: [("oldNEW12345-".into(), "m1-".into())].into(),
            live: ["abcDEF123-_-", "m1-", "m2-", "n1-"].iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn translates_names() {
        let mut s = Stats::default();
        let out = cm().rewrite(
            ".a ._1fEbX-PfpZ2FhkhttWcm-V:hover{opacity:.5;margin:-.5em}[class*=\"_1fEbX-PfpZ2FhkhttWcm-V\"]{}.A8t0l4hosrczsiZ0vmoNi{}.AccountMenu{}.zXrpABNQHpWKgSzqnGlL{background:url(x._1fEbX-PfpZ2FhkhttWcm-V)}",
            &mut s,
        );
        assert_eq!(out, ".a .abcDEF123-_-:hover{opacity:.5;margin:-.5em}[class*=\"abcDEF123-_-\"]{}:is(.m1-,.m2-){}:is(.AccountMenu,.n1-){}.zXrpABNQHpWKgSzqnGlL{background:url(x._1fEbX-PfpZ2FhkhttWcm-V)}");
        assert_eq!((s.used.len(), s.dead.len()), (3, 1));
    }

    #[test]
    fn follows_renames() {
        let mut c = cm();
        c.renamed = [("abcDEF123-_-".to_string(), "xyzGHI456-_-".to_string())].into();
        c.live = ["xyzGHI456-_-".to_string()].into();
        let mut s = Stats::default();
        assert_eq!(c.rewrite(".abcDEF123-_-{}._1fEbX-PfpZ2FhkhttWcm-V{}", &mut s), ".xyzGHI456-_-{}.xyzGHI456-_-{}");
        assert_eq!(c.rewrite_js("q('.abcDEF123-_-')"), "q('.xyzGHI456-_-')");
        assert!(s.dead.is_empty());
    }

    #[test]
    fn old_version_stays_unchanged() {
        let mut c = cm();
        c.live = ["_1fEbX-PfpZ2FhkhttWcm-V".to_string()].into();
        let mut s = Stats::default();
        let css = "._1fEbX-PfpZ2FhkhttWcm-V{color:red}";
        assert_eq!(c.rewrite(css, &mut s), css);
        assert!(s.dead.is_empty());
    }

    #[test]
    fn imports_and_limits() {
        let d = std::env::temp_dir().join(format!("omnivapor-css-{}", std::process::id()));
        let t = d.join("theme");
        std::fs::create_dir_all(t.join("sub")).unwrap();
        std::fs::write(d.join("secret.css"), ".secret{}").unwrap();
        std::fs::write(t.join("a.css"), "/* @import 'none.css'; */@import url(\"sub/b.css\") screen;@import '../secret.css';@import url('https://fonts.example/x?a=1;2');.a{background:url( './p.svg' )}").unwrap();
        std::fs::write(t.join("p.svg"), "<svg/>").unwrap();
        std::fs::write(t.join("sub/b.css"), "@import '../a.css';.b{background:url(../p.svg)}").unwrap();
        let mut b = Bundle::default();
        b.add_file(&t, "a.css");
        assert!(b.css.contains("@media screen {") && b.css.contains(".b{background:url(\"data:image/svg+xml;base64,"));
        assert!(b.css.contains(".a{background:url(\"data:"));
        assert!(!b.css.contains("secret"));
        assert_eq!(b.links, ["https://fonts.example/x?a=1;2"]);
        assert_eq!(b.missing, ["../secret.css"]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
