//! Recolors Steam's own style rules for dark, neutral themes: blue-grey surfaces lose their tint and get darker.
//! Happens on the user's PC, so a theme does not have to ship copies of Steam's CSS.
//! A theme asks for it with `@import "omnivapor:recolored";`.
use crate::css::{skip_string, strip_comments};
use fancy_regex::{Captures, Regex};
use std::sync::LazyLock;

/// The address that themes import.
pub const IMPORT: &str = "omnivapor:recolored";
/// Holds the place in a finished bundle until the rules are known.
pub const MARK: &str = "/*omnivapor:recolored*/";

/// Classes for online status without a readable name. As of 11347972, renames are followed.
const STATUS_CLASSES: [&str; 2] = ["ZrVcA2yjnYg-", "LCYi5cxHqgI-"];

/// Longest value that is taken over. Store pages have pictures in their rules.
const MAX_CLIENT: usize = 900;
const MAX_WEB: usize = 3000;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid pattern")
}
fn is(r: &Regex, s: &str) -> bool {
    r.is_match(s).unwrap_or(false)
}

/// Properties that carry colors, plus everything that a shorthand like `background` would reset.
static PROPERTY: LazyLock<Regex> = LazyLock::new(|| {
    re(r"^((-webkit-)?background(-color|-image|-size|-position(-[xy])?|-repeat|-clip|-origin|-attachment)?|-webkit-text-fill-color|color|border(-(top|right|bottom|left|block|inline)(-(start|end))?)?(-color)?|outline(-color)?|fill|stroke|box-shadow|--[\w-]+)$")
});
static SURFACE: LazyLock<Regex> = LazyLock::new(|| re(r"^((-webkit-)?background|border|outline|box-shadow)"));
/// Color scales and colors with a meaning keep their blue.
static OWN: LazyLock<Regex> = LazyLock::new(|| re(r"^--(color-(blue|sky|cyan|indigo)-\d+|status-color)$"));
static STATUS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)online|friend|persona|presence"));
static COLOR: LazyLock<Regex> = LazyLock::new(|| re(r"rgba?\([^()]*\)|#[0-9a-fA-F]{3,8}\b"));
static URL_OR_COLOR: LazyLock<Regex> = LazyLock::new(|| re(r"url\([^)]*\)|rgba?\([^()]*\)|#[0-9a-fA-F]{3,8}\b"));
static RELATIVE_URL: LazyLock<Regex> = LazyLock::new(|| re(r#"url\(\s*(["']?)(?!data:|#|https?:)([^"')]+)\1\s*\)"#));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"[\d.]+"));
static KEYFRAMES: LazyLock<Regex> = LazyLock::new(|| re(r"^@(-webkit-)?keyframes"));
static GROUP: LazyLock<Regex> = LazyLock::new(|| re(r"^@(media|supports|container|layer)"));
static SPECIAL: LazyLock<Regex> = LazyLock::new(|| re(r"forced-colors|prefers-contrast|print|monochrome"));

/// What a color is used for.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Background,
    /// A mostly transparent background.
    Veil,
    Other,
}

/// Hue in degrees, lightness and saturation from 0 to 1.
fn hls([r, g, b]: [f64; 3]) -> (f64, f64, f64) {
    let (r, g, b) = (r / 255.0, g / 255.0, b / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (sum, range) = (max + min, max - min);
    let l = sum / 2.0;
    if range == 0.0 {
        return (0.0, l, 0.0);
    }
    let s = if l <= 0.5 { range / sum } else { range / (2.0 - max - min) };
    let (rc, gc, bc) = ((max - r) / range, (max - g) / range, (max - b) / range);
    let h = if r == max { bc - gc } else if g == max { 2.0 + rc - bc } else { 4.0 + gc - rc };
    ((h / 6.0).rem_euclid(1.0) * 360.0, l, s)
}

/// From the lightness of Steam's surfaces to that of the recolored ones.
const CURVE: [(f64, f64); 8] = [(0.0, 0.0), (0.1, 0.045), (0.16, 0.07), (0.2, 0.095), (0.26, 0.14), (0.33, 0.2), (0.42, 0.33), (0.5, 0.5)];
const BUTTON: [u32; 3] = [74, 76, 80];
const TEXT: [u32; 3] = [223, 225, 228];

/// The neutral counterpart. None means that the color stays.
fn neutral(rgb: [f64; 3], role: Role, web: bool) -> Option<[u32; 3]> {
    let (h, l, mut s) = hls(rgb);
    let [r, g, b] = rgb;
    let mut spread = r.max(g).max(b) - r.min(g).min(b);
    if !(0.02..=0.97).contains(&l) {
        return None;
    }
    if web {
        if (188.0..=232.0).contains(&h) && l > 0.5 && s > 0.4 {
            return if l >= 0.85 { None } else { Some(if role == Role::Background { BUTTON } else { TEXT }) };
        }
        if (188.0..=250.0).contains(&h) && l < 0.36 && spread <= 130.0 {
            (s, spread) = (0.0, 0.0);
        } else if (188.0..=225.0).contains(&h) && (0.36..=0.5).contains(&l) && s < 0.75 {
            return Some(BUTTON);
        }
    }
    let greyish = spread <= 12.0 || ((185.0..=250.0).contains(&h) && (s < 0.42 || (l < 0.2 && spread <= 60.0)));
    if !greyish {
        return None;
    }
    if l >= 0.5 {
        // Text and light surfaces only lose their tint.
        let n = (r * 0.3 + g * 0.59 + b * 0.11).round_ties_even() as u32;
        return (spread > 4.0).then_some([n, n, (n + 1).min(255)]);
    }
    let (from, to) = CURVE.iter().zip(&CURVE[1..]).find(|(a, c)| (a.0..=c.0).contains(&l))?;
    let l = from.1 + (to.1 - from.1) * (l - from.0) / (to.0 - from.0);
    let n = (l * 255.0).round_ties_even() as u32;
    Some([n, n, (n + 2).min(255)])
}

/// Steam's control blue becomes a variable with the original as fallback, so that a theme can replace it.
fn accent(rgb: [f64; 3], alpha: f64, surface: bool) -> Option<String> {
    let (h, l, s) = hls(rgb);
    let [r, g, b] = rgb;
    if !((190.0..=228.0).contains(&h) && s >= 0.6 && r.max(g).max(b) - r.min(g).min(b) >= 125.0 && (0.28..=0.72).contains(&l)) {
        return None;
    }
    let name = match surface {
        false => "text",
        _ if l < 0.45 => "deep",
        _ if rgb == [0.0, 187.0, 255.0] => "light",
        _ => "surface",
    };
    let v = format!("var(--steam-blue-{name},rgb({r},{g},{b}))");
    Some(if alpha >= 1.0 { v } else { format!("color-mix(in srgb,{v} {}%,transparent)", (alpha * 10000.0).round() / 100.0) })
}

struct Look {
    role: Role,
    web: bool,
    /// Replace the control blue here.
    accent: bool,
    surface: bool,
}

fn color(t: &str, look: &Look) -> String {
    same_or_new(t, look).unwrap_or_else(|| t.to_string())
}
fn same_or_new(t: &str, look: &Look) -> Option<String> {
    if let Some(x) = t.strip_prefix('#') {
        let long: String = if x.len() <= 4 { x.chars().flat_map(|c| [c, c]).collect() } else { x.into() };
        if !matches!(long.len(), 6 | 8) {
            return None;
        }
        let part = |i: usize| u8::from_str_radix(&long[i..i + 2], 16).ok().map(f64::from);
        let rgb = [part(0)?, part(2)?, part(4)?];
        if look.accent {
            if let Some(v) = accent(rgb, part_or_one(&long), look.surface) {
                return Some(v);
            }
        }
        let [r, g, b] = neutral(rgb, look.role, look.web)?;
        return Some(format!("#{r:02x}{g:02x}{b:02x}{}", &long[6..]));
    }
    if t.contains('%') || t.contains("var") {
        return None;
    }
    let n: Vec<&str> = NUMBER.find_iter(t).flatten().map(|m| m.as_str()).collect();
    if n.len() < 3 {
        return None;
    }
    let v: Vec<f64> = n.iter().map_while(|x| x.parse().ok()).collect();
    let rgb = [*v.first()?, *v.get(1)?, *v.get(2)?];
    let alpha = v.get(3).copied();
    let role = if look.role == Role::Background && alpha.is_some_and(|a| a < 0.5) { Role::Veil } else { look.role };
    if look.accent {
        if let Some(v) = accent(rgb, alpha.unwrap_or(1.0), look.surface) {
            return Some(v);
        }
    }
    let c = neutral(rgb, role, look.web)?;
    let [r, g, b] = c;
    Some(match alpha {
        // A light veil over dark ground needs less strength than Steam's blue one.
        Some(a) if role == Role::Veil && c == TEXT => format!("rgba({r},{g},{b},{:.3})", a * 0.3),
        Some(_) => format!("rgba({r},{g},{b},{})", n[3]),
        None => format!("rgb({r},{g},{b})"),
    })
}
fn part_or_one(hex: &str) -> f64 {
    hex.get(6..8).and_then(|a| u8::from_str_radix(a, 16).ok()).map_or(1.0, |a| f64::from(a) / 255.0)
}

fn replace(text: &str, pattern: &Regex, f: impl Fn(&Captures) -> String) -> String {
    pattern.replace_all(text, |c: &Captures| f(c)).into_owned()
}

/// Splits at semicolons outside of strings and brackets.
fn declarations(body: &str) -> Vec<&str> {
    let b = body.as_bytes();
    let (mut out, mut from, mut depth, mut i) = (Vec::new(), 0, 0i32, 0);
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => {
                i = skip_string(b, i);
                continue;
            }
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b';' if depth == 0 => {
                out.push(&body[from..i]);
                from = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&body[from..]);
    out
}

/// Resolves an address the way the stylesheet at `base` would.
fn join(base: &str, reference: &str) -> String {
    let base = base.split(['?', '#']).next().unwrap_or_default();
    let Some(host) = base.find("://").map(|i| base[i + 3..].find('/').map_or(base.len(), |j| i + 3 + j)) else { return reference.into() };
    if reference.starts_with("//") {
        return format!("{}{reference}", &base[..base.find("//").unwrap_or(0)]);
    }
    let (path, rest) = reference.split_at(reference.find(['?', '#']).unwrap_or(reference.len()));
    let mut parts: Vec<&str> = if path.starts_with('/') { Vec::new() } else { base[host..].split('/').skip(1).collect() };
    parts.pop();
    let steps: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    for s in steps {
        match s {
            "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    format!("{}/{}{rest}", &base[..host], parts.join("/"))
}

struct Sheet<'a> {
    /// Address of the stylesheet, for relative addresses in it.
    base: &'a str,
    /// Store and community have more shades of blue, but no control blue.
    web: bool,
    status: [String; 2],
}

impl Sheet<'_> {
    fn rule(&self, selector: &str, body: &str) -> String {
        let status = is(&STATUS, selector) || self.status.iter().any(|c| selector.contains(c));
        let on_text = body.contains("text");
        let mut out: Vec<String> = Vec::new();
        for d in declarations(body) {
            let Some((p, v)) = d.split_once(':') else { continue };
            let (mut p, mut v) = (p.trim().to_string(), v.trim());
            if !is(&PROPERTY, &p) {
                continue;
            }
            let mut look = Look { role: Role::Other, web: self.web, accent: !self.web && !status, surface: is(&SURFACE, &p) };
            if p.starts_with("--") {
                look.accent &= !is(&OWN, &p);
                let new = replace(v, &COLOR, |c| color(&c[0], &look));
                if new != v {
                    out.push(format!("{p}:{new}"));
                }
                continue;
            }
            if (p.starts_with("border") || p.starts_with("outline")) && !p.ends_with("color") {
                // Only take the color, otherwise borders would return that Steam switches off elsewhere.
                let Ok(Some(m)) = COLOR.find(v) else { continue };
                p.push_str("-color");
                v = m.as_str();
            }
            if v.chars().count() > if self.web { MAX_WEB } else { MAX_CLIENT } || (v.contains("data:") && !self.web) || v.contains("<?") {
                continue;
            }
            if p.contains("background") && !on_text {
                look.role = Role::Background;
            }
            let v = replace(v, &RELATIVE_URL, |c| format!("url(\"{}\")", join(self.base, c[2].trim())));
            let v = replace(&v, &URL_OR_COLOR, |c| if c[0].starts_with("url") { c[0].to_string() } else { color(&c[0], &look) });
            out.push(format!("{p}:{v}"));
        }
        out.join(";")
    }

    fn walk(&self, css: &str, out: &mut String) {
        let b = css.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let mut j = i;
            while j < b.len() && !matches!(b[j], b'{' | b';' | b'}') {
                j = match b[j] {
                    b'"' | b'\'' => skip_string(b, j),
                    b'\\' => j + 2,
                    _ => j + 1,
                };
            }
            if j >= b.len() {
                break;
            }
            if b[j] != b'{' {
                i = j + 1;
                continue;
            }
            let selector = css[i..j].trim();
            let (mut depth, mut k) = (1, j + 1);
            while k < b.len() && depth > 0 {
                match b[k] {
                    b'"' | b'\'' => {
                        k = skip_string(b, k);
                        continue;
                    }
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                k += 1;
            }
            // Without the closing bracket, the file ends here.
            let body = if depth == 0 { &css[j + 1..k - 1] } else { &css[j + 1..] };
            i = k;
            if !selector.starts_with('@') {
                let r = self.rule(selector, body);
                if !r.is_empty() {
                    out.push_str(&format!("{selector}{{{r}}}\n"));
                }
            } else if is(&KEYFRAMES, selector) {
                // Focus animations hold their final color and thereby beat every normal rule.
                let look = Look { role: Role::Other, web: false, accent: false, surface: false };
                let new = replace(body, &COLOR, |c| color(&c[0], &look));
                if !self.web && new != body {
                    out.push_str(&format!("{selector}{{{}}}\n", new.split_whitespace().collect::<Vec<_>>().join(" ")));
                }
            } else if is(&GROUP, selector) && !is(&SPECIAL, selector) {
                let mut inner = String::new();
                self.walk(body, &mut inner);
                if !inner.is_empty() {
                    out.push_str(&format!("{selector}{{{inner}}}\n"));
                }
            }
        }
    }
}

/// The recolored rules of a stylesheet. `today` turns a class name into the one of the installed version.
pub fn recolor(css: &str, base: &str, web: bool, today: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(css.len() / 3);
    Sheet { base, web, status: STATUS_CLASSES.map(today) }.walk(&strip_comments(css), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(css: &str) -> String {
        recolor(css, "https://steamloopback.host/css/a.css", false, str::to_string)
    }
    fn web(css: &str) -> String {
        recolor(css, "https://store.example/public/css/v6/a.css?v=1", true, str::to_string)
    }

    #[test]
    fn surfaces_become_neutral() {
        assert_eq!(client(".a{background:#1b2838;margin:0}"), ".a{background:#121214}\n");
        assert_eq!(client(".a{color:#8b929a}.b{color:#fff}.c{margin:0}"), ".a{color:#919192}\n.b{color:#fff}\n");
        assert_eq!(client(".a{background:rgba(14,20,27,.5)}"), ".a{background:rgba(9,9,11,.5)}\n");
        // Green and red stay.
        assert_eq!(client(".a{background:#5ba32b}"), ".a{background:#5ba32b}\n");
        // Only the color of a border counts.
        assert_eq!(client(".a{border:1px solid #1b2838;border-radius:2px}"), ".a{border-color:#121214}\n");
    }

    #[test]
    fn control_blue_becomes_a_variable() {
        assert_eq!(client(".a{color:#1a9fff}"), ".a{color:var(--steam-blue-text,rgb(26,159,255))}\n");
        assert_eq!(client(".a{background:rgba(26,159,255,.5)}"), ".a{background:color-mix(in srgb,var(--steam-blue-surface,rgb(26,159,255)) 50%,transparent)}\n");
        // Online status and color scales keep their blue.
        assert_eq!(client(".online{color:#1a9fff}"), ".online{color:#1a9fff}\n");
        assert_eq!(client(":root{--color-blue-9:#1a9fff}"), "");
        let renamed = recolor(".new-{color:#1a9fff}", "", false, |_| "new-".into());
        assert_eq!(renamed, ".new-{color:#1a9fff}\n");
    }

    #[test]
    fn store_pages_have_their_own_rules() {
        assert_eq!(web(".a{color:#67c1f5}"), ".a{color:#dfe1e4}\n");
        assert_eq!(web(".a{background:#67c1f5}"), ".a{background:#4a4c50}\n");
        assert_eq!(web(".a{background:rgba(103,193,245,.2)}"), ".a{background:rgba(223,225,228,0.060)}\n");
    }

    #[test]
    fn structure_is_kept() {
        assert_eq!(client("@import 'x.css';@media (width>1px){.a{color:#8b929a}.b{margin:0}}@media print{.a{color:#8b929a}}"), "@media (width>1px){.a{color:#919192}\n}\n");
        assert_eq!(client("@keyframes k{0%{color:#8b929a}\n to{color:#fff}}"), "@keyframes k{0%{color:#919192} to{color:#fff}}\n");
        assert_eq!(client("/* .x{color:#8b929a} */.a::after{content:'};{';color:#8b929a}"), ".a::after{color:#919192}\n");
        // Unfinished files must not hang or crash.
        for css in ["", "{", "}", ".a{", ".a{color:#8b929a", ".a{color:'", "@media{", ".ä{color:#ü}", "\\"] {
            client(css);
        }
    }

    #[test]
    fn addresses_stay_valid() {
        let url = |r: &str| web(&format!(".a{{background:url({r})}}"));
        assert_eq!(url("../../images/a.png?x=1"), ".a{background:url(\"https://store.example/public/images/a.png?x=1\")}\n");
        assert_eq!(url("'/b.png'"), ".a{background:url(\"https://store.example/b.png\")}\n");
        assert_eq!(url("//cdn.example/b.png"), ".a{background:url(\"https://cdn.example/b.png\")}\n");
        assert_eq!(url("https://x.example/#1b2838"), ".a{background:url(https://x.example/#1b2838)}\n");
        assert_eq!(url("data:image/png;base64,AA=="), ".a{background:url(data:image/png;base64,AA==)}\n");
    }
}
