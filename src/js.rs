//! Fügt die ES-Module eines Themes zu einem Skript zusammen, das ohne eigenen Server läuft.
//! Skripte werden über die Debug-Schnittstelle ausgeführt und scheitern deshalb nicht an der CSP der Shopseiten.
use crate::css::{resolve, ClassMap};
use fancy_regex::Regex;
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[ \t]*import\s*(?:([\w$*{},\s]+?)\s*from\s*)?["']([^"'\n]+)["'](?:\s*with\s*\{[^}]*\})?[ \t]*;?"#).unwrap()
});
static EXPORT_FROM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^[ \t]*export\s*(\*|\{[^}]*\})\s*from\s*["']([^"'\n]+)["'][ \t]*;?"#).unwrap());
static EXPORT_LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^[ \t]*export\s*\{([^}]*)\}[ \t]*;?").unwrap());
static EXPORT_DEFAULT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^[ \t]*export\s+default\s+").unwrap());
static EXPORT_DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*export\s+(const|let|var|class|function\s*\*?|async\s+function\s*\*?)\s*([\w$]+)").unwrap()
});
static EXPORT_ANY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^[ \t]*export\b.*$").unwrap());

#[derive(Default)]
pub struct Scripts {
    ids: HashMap<PathBuf, usize>,
    modules: Vec<String>,
    entries: Vec<(usize, String)>,
    pub problems: Vec<String>,
}

fn names(list: &str) -> Vec<(String, String)> {
    list.split(',')
        .filter_map(|p| {
            let mut w = p.split_whitespace();
            let a = w.next()?.to_string();
            let b = match (w.next(), w.next()) {
                (Some("as"), Some(b)) => b.to_string(),
                _ => a.clone(),
            };
            Some((a, b))
        })
        .collect()
}

fn getter(name: &str, expr: &str) -> String {
    format!("Object.defineProperty(__e,{},{{enumerable:true,configurable:true,get:()=>{expr}}});", json!(name))
}

impl Scripts {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn add_entry(&mut self, root: &Path, file: &str, map: &ClassMap) {
        // Manche Themes nennen Skripte, die es nicht gibt. Das ist kein Fehler, der Nutzer betrifft.
        if let Some(id) = resolve(root, root, file).and_then(|p| self.module(root, &p, map)) {
            if !self.entries.iter().any(|e| e.0 == id) {
                self.entries.push((id, file.to_string()));
            }
        }
    }

    fn module(&mut self, root: &Path, file: &Path, map: &ClassMap) -> Option<usize> {
        if let Some(id) = self.ids.get(file) {
            return Some(*id);
        }
        let raw = std::fs::read(file).ok()?;
        let src = String::from_utf8_lossy(&raw).trim_start_matches('\u{feff}').to_string();
        if src.trim().is_empty() {
            return None;
        }
        // Platz sofort belegen, damit gegenseitige Importe nicht endlos laufen.
        let id = self.modules.len();
        self.ids.insert(file.to_path_buf(), id);
        self.modules.push(String::new());
        let base = file.parent().unwrap_or(root).to_path_buf();
        let short = file.strip_prefix(root.canonicalize().ok()?).unwrap_or(file).to_string_lossy().replace('\\', "/");

        let mut head = String::new();
        let mut tail = String::new();
        let mut n = 0;
        let import = |me: &mut Self, spec: &str| -> String {
            match resolve(root, &base, spec).filter(|_| spec.starts_with('.') || spec.starts_with('/')) {
                Some(p) => match me.module(root, &p, map) {
                    Some(id) => format!("await __r({id})"),
                    None => "{}".into(),
                },
                None => {
                    me.problems.push(format!("{short}: {spec} nicht gefunden"));
                    "{}".into()
                }
            }
        };

        let mut out = replace(&src, &EXPORT_FROM, |c| {
            let from = import(self, &c[2]);
            n += 1;
            let mut s = format!("const __x{n}={from};");
            if c[1] == "*" {
                s.push_str(&format!("for(const k of Object.keys(__x{n}))if(k!==\"default\")Object.defineProperty(__e,k,{{enumerable:true,configurable:true,get:()=>__x{n}[k]}});"));
            } else {
                for (a, b) in names(c[1].trim_matches(['{', '}'])) {
                    s.push_str(&getter(&b, &format!("__x{n}[{}]", json!(a))));
                }
            }
            head.push_str(&s);
            String::new()
        });
        out = replace(&out, &IMPORT, |c| {
            let from = import(self, &c[2]);
            n += 1;
            let mut s = format!("const __x{n}={from};");
            let clause = c[1].trim().to_string();
            let (plain, list) = match clause.split_once('{') {
                Some((p, l)) => (p.to_string(), l.trim_end_matches('}').trim_end().trim_end_matches('}').to_string()),
                None => (clause, String::new()),
            };
            for p in plain.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                match p.strip_prefix('*') {
                    Some(ns) => s.push_str(&format!("const {}=__x{n};", ns.trim().trim_start_matches("as").trim())),
                    None => s.push_str(&format!("const {p}=__x{n}.default;")),
                }
            }
            let l: Vec<String> = names(&list).into_iter().map(|(a, b)| format!("{a}:{b}")).collect();
            if !l.is_empty() {
                s.push_str(&format!("const {{{}}}=__x{n};", l.join(",")));
            }
            head.push_str(&s);
            String::new()
        });
        out = replace(&out, &EXPORT_LIST, |c| {
            for (a, b) in names(&c[1]) {
                head.push_str(&getter(&b, &a));
            }
            String::new()
        });
        out = replace(&out, &EXPORT_DECL, |c| {
            head.push_str(&getter(&c[2], &c[2]));
            format!("{} {}", c[1], c[2])
        });
        out = replace(&out, &EXPORT_DEFAULT, |_| "__e.default=".into());
        if let Ok(Some(m)) = EXPORT_ANY.find(&out) {
            self.problems.push(format!("{short}: nicht unterstützt: {}", m.as_str().trim()));
        }
        // import.meta gibt es nur in echten Modulen.
        out = out.replace("import.meta.url", &json!(format!("https://millennium.host/skins/theme/{short}")).to_string());
        tail.push('\n');
        self.modules[id] = format!("async(__e,__r)=>{{\"use strict\";{head}{}{tail}}}", map.rewrite_js(&out));
        Some(id)
    }

    /// Das fertige Skript. `hash` verhindert, dass es auf einer Seite zweimal läuft.
    pub fn finish(&self, hash: &str) -> String {
        let entries: Vec<_> = self.entries.iter().map(|(id, f)| json!([id, f])).collect();
        format!(
            "({})({},[{}],{})",
            include_str!("run.js").trim(),
            json!(hash),
            self.modules.join(",\n"),
            json!(entries)
        )
    }
}

fn replace(src: &str, re: &Regex, mut f: impl FnMut(&[String]) -> String) -> String {
    let (mut out, mut from) = (String::with_capacity(src.len()), 0);
    for c in re.captures_iter(src).flatten() {
        let all = c.get(0).unwrap();
        let groups: Vec<String> = (0..c.len()).map(|i| c.get(i).map_or(String::new(), |m| m.as_str().to_string())).collect();
        out.push_str(&src[from..all.start()]);
        out.push_str(&f(&groups));
        from = all.end();
    }
    out.push_str(&src[from..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_laufen_in_node() {
        let d = std::env::temp_dir().join(format!("sidecar-js-{}", std::process::id()));
        std::fs::create_dir_all(d.join("lib")).unwrap();
        std::fs::write(d.join("a.js"), "import X, { plus as add, zahl } from './lib/b.js';\nimport * as alles from \"./lib/b.js\";\nimport './lib/c.js'\nimport {\n  eins,\n  zwei\n} from './lib/d.js';\nglobalThis.out = [X.n, add(1, 2), zahl, Object.keys(alles).sort().join(), globalThis.c, eins + zwei, /['\"]/.test(\"'\")];\n").unwrap();
        std::fs::write(d.join("lib/b.js"), "\u{feff}export const plus = (a, b) => a + b;\nexport let zahl = 1; zahl = 7;\nexport async function f() {}\nexport default { n: 5 };\n").unwrap();
        std::fs::write(d.join("lib/c.js"), "import { zahl } from './b.js';\nglobalThis.c = 'c' + zahl;").unwrap();
        std::fs::write(d.join("lib/d.js"), "const eins = 1, z = 2;\nexport { eins, z as zwei };\nexport * from './b.js';").unwrap();
        let mut s = Scripts::default();
        s.add_entry(&d, "a.js", &ClassMap::default());
        s.add_entry(&d, "gibtsnicht.js", &ClassMap::default());
        assert!(s.problems.is_empty(), "{:?}", s.problems);
        let js = format!("globalThis.window=globalThis;{};setTimeout(()=>console.log(JSON.stringify([out,window.__sidecarErrors||[]])),50)", s.finish("h"));
        let o = std::process::Command::new("node").args(["-e", &js]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), r#"[[5,3,7,"default,f,plus,zahl","c7",3,true],[]]"#, "{}", String::from_utf8_lossy(&o.stderr));
        std::fs::remove_dir_all(d).unwrap();
    }
}
