//! Texts in the user's language. The code holds the English text, `data/de.json` the German one for each.
//! German is used when Windows itself is in German.
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::LazyLock;

/// `t!("text")` gives the translated text, `t!("text with {}", value)` also fills in the values in order.
macro_rules! t {
    ($s:literal) => {
        crate::lang::text($s)
    };
    ($s:literal, $($a:expr),+) => {
        crate::lang::fill(crate::lang::text($s), &[$(&$a as &dyn std::fmt::Display),+])
    };
}

const GERMAN: &str = include_str!("../data/de.json");

fn german() -> bool {
    if let Ok(l) = std::env::var("OMNIVAPOR_LANG") {
        return l.starts_with("de");
    }
    #[cfg(windows)]
    {
        const LANG_GERMAN: u16 = 7;
        // SAFETY: takes no arguments and has no preconditions.
        return unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff == LANG_GERMAN;
    }
    #[cfg(not(windows))]
    false
}

/// The translation, or the text itself if there is none.
pub fn text(s: &str) -> &str {
    static TABLE: LazyLock<HashMap<String, String>> = LazyLock::new(|| if german() { serde_json::from_str(GERMAN).expect("bundled translation") } else { HashMap::new() });
    TABLE.get(s).map_or(s, |t| t)
}

pub fn fill(s: &str, values: &[&dyn Display]) -> String {
    let mut out = String::new();
    let mut values = values.iter();
    let mut parts = s.split("{}");
    out.push_str(parts.next().unwrap_or_default());
    for p in parts {
        if let Some(v) = values.next() {
            out.push_str(&v.to_string());
        }
        out.push_str(p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_has_a_german_translation() {
        let table: HashMap<String, String> = serde_json::from_str(GERMAN).unwrap();
        let used = fancy_regex::Regex::new(r#"\bt!\(\s*("(?:[^"\\]|\\.)*")"#).unwrap();
        let (mut code, mut seen) = (String::new(), 0);
        for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
            let f = f.unwrap().path();
            if !f.ends_with("lang.rs") {
                code += &std::fs::read_to_string(f).unwrap();
            }
        }
        for m in used.captures_iter(&code) {
            let key: String = serde_json::from_str(&m.unwrap()[1]).unwrap();
            assert!(table.contains_key(&key), "no translation: {key}");
            seen += 1;
        }
        assert!(seen > 80, "{seen}");
        for (en, de) in &table {
            assert_eq!(en.matches("{}").count(), de.matches("{}").count(), "{en}");
            let quoted = serde_json::to_string(en).unwrap();
            assert!(code.contains(&quoted), "not used any more: {en}");
        }
    }

    #[test]
    fn values_are_filled_in_order() {
        assert_eq!(fill("{} of {}: {}", &[&1, &"b{}", &2.5]), "1 of b{}: 2.5");
    }
}
