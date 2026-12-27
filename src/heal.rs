//! Findet umbenannte Steam-Klassen nach einem Update wieder.
//!
//! Steam ersetzt bei manchen Updates alle Klassennamen, die Regeln selbst bleiben aber fast gleich und stehen
//! in derselben Reihenfolge. Deshalb wird aus jeder Regel ein Muster ohne Klassennamen gebildet. Zwei Versionen
//! lassen sich an eindeutigen Musterfolgen ausrichten, und an gleicher Stelle steht dann die gleiche Klasse.
use crate::css::{css_files, is_class_char, is_class_start, looks_hashed, skip_string, skip_url, starts_url, strip_comments};
use std::collections::{HashMap, HashSet};
use std::path::Path;

const ANCHOR: usize = 2;
/// Weniger Regeln bedeuten, dass Steam gerade erst Dateien schreibt oder etwas anderes nicht stimmt.
const PLAUSIBLE: usize = 5000;

/// Regeln einer Steam-Version in Reihenfolge: Muster und die darin vorkommenden Klassen.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Snapshot(Vec<(u64, Vec<String>)>);

/// Kurze neue Namen (13 Zeichen, endet auf -) oder lange alte.
pub fn is_generated(t: &str) -> bool {
    (t.ends_with('-') && (12..=14).contains(&t.len())) || looks_hashed(t)
}

// Eigene Hashfunktion, weil die Werte in Dateien stehen und sich nie ändern dürfen.
fn fnv(parts: &[&str]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in parts.iter().flat_map(|p| p.bytes().chain([0xff])) {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Zerlegt einen Selektor in ein Muster ohne generierte Namen und die Liste dieser Namen.
fn skeleton(sel: &str) -> (String, Vec<String>) {
    let b = sel.as_bytes();
    let (mut out, mut names) = (String::with_capacity(sel.len()), Vec::new());
    let (mut i, mut from) = (0, 0);
    let push = |s: &str, out: &mut String| {
        for c in s.chars() {
            if c.is_whitespace() {
                if !out.ends_with([' ', '>', '+', '~', ',', '(']) && !out.is_empty() {
                    out.push(' ');
                }
            } else {
                if matches!(c, '>' | '+' | '~' | ',' | ')') && out.ends_with(' ') {
                    out.pop();
                }
                // Anführungszeichen in Attributen lässt mancher Minifier weg.
                if c != '"' && c != '\'' {
                    out.push(c);
                }
            }
        }
    };
    while i < b.len() {
        if b[i] == b'.' && i + 1 < b.len() && is_class_start(b[i + 1]) {
            let mut j = i + 1;
            while j < b.len() && is_class_char(b[j]) {
                j += 1;
            }
            if is_generated(&sel[i + 1..j]) {
                push(&sel[from..i], &mut out);
                out.push_str(".?");
                names.push(sel[i + 1..j].to_string());
                from = j;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    push(&sel[from..], &mut out);
    (out.trim_end().replace("::", ":"), names)
}

/// Nur die Art der Eigenschaft zählt. Werte schreibt jeder Minifier anders.
fn property(decl: &str) -> Option<String> {
    let p = decl.split_once(':')?.0.trim().to_ascii_lowercase();
    if p.starts_with("--") {
        return Some(p);
    }
    let p = ["-webkit-", "-moz-", "-ms-"].iter().find_map(|x| p.strip_prefix(x)).unwrap_or(&p).to_string();
    p.split('-').next().map(String::from)
}

impl Snapshot {
    pub fn take(steam_dir: &Path) -> Option<Snapshot> {
        let mut all = Vec::new();
        for f in css_files(steam_dir) {
            let raw = std::fs::read(f).ok()?;
            all.extend(rules(&String::from_utf8_lossy(&raw)));
            all.push((0, Vec::new()));
        }
        (all.len() >= PLAUSIBLE).then_some(Snapshot(all))
    }

    pub fn classes(&self) -> HashSet<&str> {
        self.0.iter().flat_map(|r| &r.1).map(String::as_str).collect()
    }

    pub fn write(&self) -> String {
        let mut s = String::new();
        for (h, c) in &self.0 {
            s.push_str(&format!("{h:x}"));
            for c in c {
                s.push(' ');
                s.push_str(c);
            }
            s.push('\n');
        }
        s
    }

    pub fn parse(text: &str) -> Snapshot {
        let line = |l: &str| {
            let mut w = l.split(' ');
            Some((u64::from_str_radix(w.next()?, 16).ok()?, w.map(String::from).collect()))
        };
        Snapshot(text.lines().filter_map(line).collect())
    }

    /// Ordnet Klassen dieser Version denen einer neueren zu, nur wo es eindeutig ist.
    pub fn align(&self, new: &Snapshot) -> HashMap<String, String> {
        let (a, b) = (&self.0, &new.0);
        let anchors = |s: &[(u64, Vec<String>)]| {
            let mut m: HashMap<[u64; ANCHOR], Option<usize>> = HashMap::new();
            for (i, w) in s.windows(ANCHOR).enumerate() {
                let key = std::array::from_fn(|k| w[k].0);
                if key.contains(&0) {
                    continue;
                }
                m.entry(key).and_modify(|e| *e = None).or_insert(Some(i));
            }
            m
        };
        let (ia, ib) = (anchors(a), anchors(b));
        let mut done = HashSet::new();
        let mut votes: HashMap<&str, HashMap<&str, u32>> = HashMap::new();
        let mut starts: Vec<(usize, usize)> = ia.iter().filter_map(|(k, i)| Some(((*i)?, (*ib.get(k)?)?))).collect();
        starts.sort_unstable();
        for (i, j) in starts {
            for step in [1isize, -1] {
                let (mut x, mut y) = if step == 1 { (i as isize, j as isize) } else { (i as isize - 1, j as isize - 1) };
                while x >= 0 && y >= 0 && (x as usize) < a.len() && (y as usize) < b.len() {
                    let (p, q) = (&a[x as usize], &b[y as usize]);
                    if p.0 != q.0 || p.0 == 0 || !done.insert((x, y)) {
                        break;
                    }
                    for (u, v) in p.1.iter().zip(&q.1) {
                        *votes.entry(u).or_default().entry(v).or_default() += 1;
                    }
                    x += step;
                    y += step;
                }
            }
        }
        let mut back: HashMap<&str, (u32, &str)> = HashMap::new();
        for (u, c) in &votes {
            for (v, n) in c {
                let e = back.entry(v).or_insert((*n, u));
                if (*n, *u) > *e {
                    *e = (*n, u);
                }
            }
        }
        votes
            .iter()
            .filter_map(|(u, c)| {
                let (v, n) = c.iter().max_by_key(|(v, n)| (**n, **v))?;
                let second = c.iter().filter(|(x, _)| x != &v).map(|(_, n)| *n).max().unwrap_or(0);
                (*n >= 2 * second && back[v].1 == *u).then(|| (u.to_string(), v.to_string()))
            })
            .collect()
    }
}

fn rules(css: &str) -> Vec<(u64, Vec<String>)> {
    let css = strip_comments(css);
    let b = css.as_bytes();
    let mut out = Vec::new();
    // Offene Blöcke: Selektor und gesammelte Eigenschaften.
    let mut stack: Vec<(&str, Vec<String>)> = Vec::new();
    let (mut i, mut from) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => {
                i = skip_string(b, i);
                continue;
            }
            b'\\' => {
                i += 2;
                continue;
            }
            _ if starts_url(b, i) => {
                i = skip_url(b, i);
                continue;
            }
            b'{' => {
                stack.push((css[from..i].trim(), Vec::new()));
                from = i + 1;
            }
            c @ (b';' | b'}') => {
                if let (Some(top), Some(p)) = (stack.last_mut(), property(&css[from..i])) {
                    top.1.push(p);
                }
                from = i + 1;
                if c == b'}' {
                    if let Some((sel, mut props)) = stack.pop() {
                        if !props.is_empty() && !sel.starts_with('@') {
                            props.sort_unstable();
                            props.dedup();
                            let (sk, names) = skeleton(sel);
                            out.push((fnv(&[&sk, &props.join("|")]), names));
                        }
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

pub struct Healed {
    /// Alter Name auf heutigen Namen, nur wo sie sich unterscheiden.
    pub map: HashMap<String, String>,
    /// Meldung, falls Steam sich seit dem letzten Mal geändert hat.
    pub note: Option<String>,
}

/// Vergleicht die installierte Version mit der zuletzt gesehenen und merkt sich das Ergebnis.
pub fn check(steam_dir: &Path, store: &Path) -> Healed {
    let read = |n: &str| std::fs::read_to_string(store.join(n)).ok();
    let pairs = |t: &str| -> HashMap<String, String> {
        t.lines().filter_map(|l| l.split_once(' ')).map(|(a, b)| (a.to_string(), b.to_string())).collect()
    };
    let saved = read("steam-klassen.txt").map(|t| Snapshot::parse(&t)).filter(|s| s.0.len() >= PLAUSIBLE);
    let mut map = saved.as_ref().and_then(|_| read("umbenannt.txt")).map(|t| pairs(&t)).unwrap_or_default();
    let first = saved.is_none();
    let shipped = || Snapshot::parse(include_str!("../data/baseline.txt"));
    let old = saved.unwrap_or_else(shipped);
    let Some(new) = Snapshot::take(steam_dir) else { return Healed { map, note: None } };
    if new == old && !first {
        return Healed { map, note: None };
    }
    let now = new.classes();
    let before = old.classes();
    let gone: Vec<&str> = before.iter().copied().filter(|c| !now.contains(c)).collect();
    let mut note = None;
    if !gone.is_empty() {
        let step = old.align(&new);
        // Namen, die es weiterhin gibt, behalten ihre Bedeutung.
        let next = |c: &str| if now.contains(c) { Some(c.to_string()) } else { step.get(c).cloned() };
        map = map.into_iter().map(|(o, c)| (o, next(&c).unwrap_or(c))).collect();
        let mut found = 0;
        for c in &gone {
            if let Some(n) = step.get(*c) {
                map.insert(c.to_string(), n.clone());
                found += 1;
            }
        }
        // War ein früherer Vergleich lückenhaft, hilft der direkte Weg vom mitgelieferten Stand.
        for (o, n) in if first { HashMap::new() } else { shipped().align(&new) } {
            if !now.contains(o.as_str()) && map.get(&o).is_none_or(|c| !now.contains(c.as_str())) {
                map.insert(o, n);
            }
        }
        if !first {
            note = Some(format!("Steam wurde aktualisiert: {} Klassen sind weggefallen oder umbenannt, {found} davon wiedergefunden.", gone.len()));
        }
    } else if !first {
        note = Some("Steam wurde aktualisiert, alle bisherigen Klassen sind noch da.".into());
    }
    let list: String = {
        let mut l: Vec<_> = map.iter().map(|(a, b)| format!("{a} {b}\n")).collect();
        l.sort();
        l.concat()
    };
    // Zuerst die Zuordnung, dann der Stand: bricht es dazwischen ab, wird beim nächsten Mal neu verglichen.
    let _ = crate::write_atomic(&store.join("umbenannt.txt"), list.as_bytes())
        .and_then(|_| crate::write_atomic(&store.join("steam-klassen.txt"), new.write().as_bytes()));
    Healed { map, note }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merkt_sich_updates() {
        let d = std::env::temp_dir().join(format!("sidecar-heal-{}", std::process::id()));
        let css = d.join("steamui").join("css");
        std::fs::create_dir_all(&css).unwrap();
        // Genug verschiedene Regeln, damit der Stand als vollständig gilt.
        let sheet = |p: &str| -> String {
            (0..PLAUSIBLE).map(|i| format!(".{p}{i:0>9}- .w{i}{{color:red}}")).collect()
        };
        for (p, note) in [("aB", false), ("cD", true), ("cD", false), ("eF", true)] {
            std::fs::write(css.join("a.css"), sheet(p)).unwrap();
            let h = check(&d, &d);
            assert_eq!(h.note.is_some(), note, "{p}");
            if p != "aB" {
                assert_eq!(h.map["aB000000007-"], format!("{p}000000007-"));
            }
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    fn sample(names: impl Fn(usize) -> String, skip: usize) -> String {
        let props = ["color", "margin", "padding", "display", "width", "height", "opacity", "flex"];
        (0..200)
            .filter(|i| *i != skip)
            .map(|i| format!(".{}{}>span:hover{{{}:1;{}:2}}\n", names(i), if i % 3 == 0 { ".Panel" } else { "" }, props[i % 8], props[(i / 8) % 8]))
            .collect()
    }

    #[test]
    fn erkennt_umbenannte_klassen() {
        let old = Snapshot(rules(&sample(|i| format!("aB{i:0>10}-"), 999)));
        let new = Snapshot(rules(&sample(|i| format!("Zz{i:0>10}-"), 57)));
        let m = old.align(&new);
        assert!(m.len() > 180, "{}", m.len());
        assert!(m.iter().all(|(a, b)| a[2..] == b[2..]), "falsche Zuordnung");
        assert_eq!(Snapshot::parse(&old.write()), old);
    }

    #[test]
    fn schreibweise_ist_egal() {
        let a = rules(".aB0000000001- > .Panel::before , a[x=\"1\"] {\n  -webkit-mask-image : none;\n color: red;\n}\n@media (x) { .q{margin-left:1px} }");
        let b = rules(".Zz0000000001->.Panel:before,a[x=1]{color:#f00;mask:none}@media (x){.q{margin:0}}");
        assert_eq!(a.iter().map(|r| r.0).collect::<Vec<_>>(), b.iter().map(|r| r.0).collect::<Vec<_>>());
        assert_eq!(a.len(), 2);
        assert_eq!(rules(".a{b:url(data:x,'(1)')}.c{d:url('a)b;}')}.e{f:g}").len(), 3);
    }
}
