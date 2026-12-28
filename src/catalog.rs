//! The themes and plugins from Omnivapor's own repositories. Whatever is on their main branch is offered in the window
//! and installed after a click. One download per repository holds everything, so list and files always match.
use crate::plugin::Plugin;
use crate::theme::Theme;
use serde_json::Value;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Theme,
    Plugin,
}

impl Kind {
    fn manifest(self) -> &'static str {
        match self {
            Kind::Theme => "skin.json",
            Kind::Plugin => "plugin.json",
        }
    }

    /// Folder in the settings folder that new ones are put into.
    fn folder(self) -> &'static str {
        match self {
            Kind::Theme => "themes",
            Kind::Plugin => "plugins",
        }
    }
}

#[derive(Clone)]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    author: String,
    /// Oldest version of Omnivapor that it works with, from `needs` in the manifest.
    needs: String,
    /// Paths inside the item's folder. The manifest comes last.
    files: Vec<(PathBuf, Vec<u8>)>,
}

#[derive(PartialEq, Debug)]
pub enum State {
    New,
    Current,
    /// The folders that hold an older version.
    Old(Vec<PathBuf>),
    /// Something else with the same name is installed.
    Taken,
}

/// Numbers of a version such as "1.4" or "1.2.0".
fn numbers(v: &str) -> Option<Vec<u32>> {
    let mut n = v.trim().split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u32>>>()?;
    while n.last() == Some(&0) {
        n.pop();
    }
    Some(n)
}

fn older(a: &str, b: &str) -> bool {
    match (numbers(a), numbers(b)) {
        (Some(a), Some(b)) => a < b,
        // A copy without a readable version is from before versions were kept.
        (None, Some(_)) => true,
        _ => false,
    }
}

impl Item {
    /// The needed version of Omnivapor, if this one is too old.
    pub fn too_new(&self) -> Option<&str> {
        older(env!("CARGO_PKG_VERSION"), &self.needs).then_some(&self.needs)
    }

    pub fn state(&self, themes: &[Theme], plugins: &[Plugin]) -> State {
        // Folder, version and whether it is really this one and not a namesake.
        let found: Vec<(&PathBuf, &str, bool)> = match self.kind {
            Kind::Theme => themes.iter().filter(|t| t.id.eq_ignore_ascii_case(&self.id)).map(|t| (&t.dir, t.version.as_str(), t.author == self.author)).collect(),
            Kind::Plugin => plugins.iter().filter(|p| p.id == self.id).map(|p| (&p.dir, p.version.as_str(), p.name == self.name)).collect(),
        };
        if found.is_empty() {
            return State::New;
        }
        if found.iter().any(|f| !f.2) {
            return State::Taken;
        }
        let old: Vec<PathBuf> = found.iter().filter(|f| older(f.1, &self.version)).map(|f| f.0.clone()).collect();
        if old.is_empty() { State::Current } else { State::Old(old) }
    }

    /// Installs it for the first time.
    pub fn install(&self, config: &Path) -> Result<(), String> {
        let dir = config.join(self.kind.folder()).join(&self.id);
        if dir.exists() {
            return Err(t!("The folder {} already exists. Nothing was changed.", dir.display()));
        }
        self.write(&dir).inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&dir);
        })
    }

    /// Puts the files into the folder. If one fails, all old ones come back. Files that are not part of the item stay.
    /// The folder itself is not swapped, because a running Lua part keeps it in use.
    pub fn write(&self, dir: &Path) -> Result<(), String> {
        let staging = dir.join(".omnivapor");
        let (new, old) = (staging.join("new"), staging.join("old"));
        let mut moved: Vec<(&Path, bool)> = Vec::new();
        let mut run = || -> std::io::Result<()> {
            if staging.exists() {
                std::fs::remove_dir_all(&staging)?;
            }
            for (p, data) in &self.files {
                for base in [&new, &old, &dir.to_path_buf()] {
                    std::fs::create_dir_all(base.join(p).parent().unwrap_or(base))?;
                }
                std::fs::write(new.join(p), data)?;
            }
            for (p, _) in &self.files {
                let before = dir.join(p).exists();
                if before {
                    std::fs::rename(dir.join(p), old.join(p))?;
                }
                moved.push((p, before));
                std::fs::rename(new.join(p), dir.join(p))?;
            }
            Ok(())
        };
        let done = run();
        let mut back = true;
        if done.is_err() {
            for (p, before) in moved {
                let _ = std::fs::remove_file(dir.join(p));
                back &= !before || std::fs::rename(old.join(p), dir.join(p)).is_ok();
            }
        }
        if back {
            let _ = std::fs::remove_dir_all(&staging);
        }
        done.map_err(|e| t!("{} could not be installed: {}", self.name, e))
    }
}

/// A path from an archive, if it stays inside the target folder and Windows can write it.
fn safe(p: &Path) -> bool {
    p.components().all(|c| matches!(c, Component::Normal(n) if n.to_str().is_some_and(|n| !n.contains(['\\', ':']))))
}

/// Reads a repository packed by GitHub: one folder around everything, below `root` one folder per item.
fn read(kind: Kind, root: &str, packed: &[u8]) -> Result<Vec<Item>, String> {
    // Far more than ever needed, but a broken archive cannot fill the memory.
    let plain = flate2::read::GzDecoder::new(packed).take(300 * 1024 * 1024);
    let mut archive = tar::Archive::new(plain);
    let mut folders: Vec<(String, Vec<(PathBuf, Vec<u8>)>)> = Vec::new();
    for e in archive.entries().map_err(|e| e.to_string())? {
        let mut e = e.map_err(|e| e.to_string())?;
        if !e.header().entry_type().is_file() {
            continue;
        }
        let path = e.path().map_err(|e| e.to_string())?.into_owned();
        let Ok(path) = path.components().skip(1).collect::<PathBuf>().strip_prefix(root).map(Path::to_path_buf) else { continue };
        let mut parts = path.components();
        let Some(id) = parts.next().and_then(|c| c.as_os_str().to_str()).map(String::from) else { continue };
        let inner = parts.as_path().to_path_buf();
        // Tests are for developers only.
        if !safe(&path) || inner.as_os_str().is_empty() || id.starts_with('.') || inner.starts_with("test") {
            continue;
        }
        let mut data = Vec::new();
        e.read_to_end(&mut data).map_err(|e| e.to_string())?;
        match folders.iter_mut().find(|f| f.0 == id) {
            Some(f) => f.1.push((inner, data)),
            None => folders.push((id, vec![(inner, data)])),
        }
    }
    let mut out: Vec<Item> = folders.into_iter().filter_map(|(id, files)| item(kind, id, files)).collect();
    out.sort_by_key(|i| i.name.to_lowercase());
    Ok(out)
}

fn item(kind: Kind, id: String, mut files: Vec<(PathBuf, Vec<u8>)>) -> Option<Item> {
    let manifest = Path::new(kind.manifest());
    // Last, so that an interrupted update still counts as the old version and is offered again.
    files.sort_by_key(|f| f.0 == manifest);
    let v: Value = serde_json::from_slice(&files.last().filter(|f| f.0 == manifest)?.1).ok()?;
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let named = Some(text(if kind == Kind::Theme { "name" } else { "common_name" })).filter(|n| !n.is_empty());
    let id = if kind == Kind::Plugin { Some(text("name")).filter(|n| *n == id)? } else { id };
    numbers(&text("version"))?;
    Some(Item {
        name: named.unwrap_or_else(|| id.clone()),
        description: text("description"),
        version: text("version"),
        author: text("author"),
        needs: text("needs"),
        kind,
        id,
        files,
    })
}

/// Downloads both repositories.
pub fn load() -> Result<Vec<Item>, String> {
    let get = |kind, name: &str, root: &str| {
        let url = format!("{}-{name}/archive/refs/heads/main.tar.gz", env!("CARGO_PKG_REPOSITORY"));
        crate::update::fetch(&url, 100 * 1024 * 1024).and_then(|b| read(kind, root, &b)).map_err(|e| t!("The catalog could not be loaded: {}", e))
    };
    let mut out = get(Kind::Theme, "themes", "")?;
    out.extend(get(Kind::Plugin, "plugins", "plugins")?);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(files: &[(&str, &str)]) -> Vec<u8> {
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (p, text) in files {
            let mut h = tar::Header::new_gnu();
            // Written directly, because the library refuses paths with "..".
            h.as_old_mut().name[..p.len()].copy_from_slice(p.as_bytes());
            h.set_size(text.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append(&h, text.as_bytes()).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn versions() {
        assert!(older("1.4", "1.4.1") && older("1.9", "1.10") && older("", "1.0"));
        assert!(!older("1.4.0", "1.4") && !older("2", "1.9.9") && !older("1", ""));
    }

    #[test]
    fn only_complete_items_are_offered() {
        let raw = pack(&[
            ("r-main/README.md", "x"),
            ("r-main/plugins/a/plugin.json", r#"{"name":"a","common_name":"A","version":"1.0.0","needs":"99.0"}"#),
            ("r-main/plugins/a/dist/index.js", "js"),
            ("r-main/plugins/a/test/scene.js", "js"),
            ("r-main/plugins/a/../../evil", "x"),
            ("r-main/plugins/b/plugin.json", r#"{"name":"../b","version":"1.0.0"}"#),
            ("r-main/plugins/c/dist/index.js", "js"),
        ]);
        let l = read(Kind::Plugin, "plugins", &raw).unwrap();
        assert_eq!(l.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["a"]);
        let files: Vec<_> = l[0].files.iter().map(|f| f.0.to_str().unwrap()).collect();
        assert_eq!(files, ["dist/index.js", "plugin.json"]);
        assert_eq!(l[0].too_new(), Some("99.0"));
        assert!(read(Kind::Plugin, "plugins", b"<html>").is_err());
        assert!(read(Kind::Plugin, "plugins", &raw[..raw.len() / 2]).is_err());
    }

    #[test]
    fn installs_updates_and_undoes() {
        let d = std::env::temp_dir().join(format!("omnivapor-catalog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let make = |v: &str, css: &str| {
            let skin = format!(r#"{{"name":"T","author":"Me","version":"{v}"}}"#);
            read(Kind::Theme, "", &pack(&[("r/T/skin.json", &skin), ("r/T/sub/a.css", css), ("r/T/z.css", css)])).unwrap().remove(0)
        };
        let themes = || crate::theme::list(&[d.join("themes")]).0;
        let dir = d.join("themes").join("T");
        let css = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
        let (one, two) = (make("1.0", "one"), make("1.1", "two"));
        assert_eq!(one.state(&themes(), &[]), State::New);
        one.install(&d).unwrap();
        assert!(one.install(&d).is_err());
        assert_eq!(one.state(&themes(), &[]), State::Current);
        assert_eq!(two.state(&themes(), &[]), State::Old(vec![dir.clone()]));

        std::fs::write(dir.join("own.css"), "mine").unwrap();
        two.write(&dir).unwrap();
        assert_eq!((css("sub/a.css"), css("z.css"), css("own.css")), ("two".into(), "two".into(), "mine".into()));
        assert_eq!(two.state(&themes(), &[]), State::Current);
        assert_eq!(one.state(&themes(), &[]), State::Current, "never back to an older version");
        assert!(!dir.join(".omnivapor").exists());

        // If a file cannot be replaced, the ones before it come back too.
        std::fs::remove_file(dir.join("z.css")).unwrap();
        std::fs::create_dir_all(dir.join("z.css").join("x")).unwrap();
        let mut three = make("1.2", "three");
        three.files.insert(2, (PathBuf::from("z.css/x/y/skin.json"), b"x".to_vec()));
        assert!(three.write(&dir).is_err());
        assert_eq!(css("sub/a.css"), "two");
        assert_eq!(three.state(&themes(), &[]), State::Old(vec![dir.clone()]));

        std::fs::write(dir.join("skin.json"), r#"{"name":"T","author":"Someone","version":"0.1"}"#).unwrap();
        assert_eq!(two.state(&themes(), &[]), State::Taken);
        std::fs::remove_dir_all(d).unwrap();
    }
}
