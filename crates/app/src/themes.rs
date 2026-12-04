//! Farbschemata: eingebaute plus eigene TOML-Dateien im Einstellungsordner,
//! die beim Speichern sofort neu geladen werden.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use anyhow::{Context, Result};
use cam_render::Theme;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::config::config_dir;

pub struct ThemeLibrary {
    pub themes: Vec<Theme>,
    /// Ordner für eigene Farbschemata.
    pub user_dir: Option<PathBuf>,
    pub errors: Vec<String>,
    rx: Option<Receiver<notify::Result<notify::Event>>>,
    _watcher: Option<RecommendedWatcher>,
}

pub fn themes_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("themes"))
}

impl ThemeLibrary {
    pub fn load() -> ThemeLibrary {
        let user_dir = themes_dir();
        let mut lib = ThemeLibrary {
            themes: Vec::new(),
            user_dir: user_dir.clone(),
            errors: Vec::new(),
            rx: None,
            _watcher: None,
        };
        lib.reload();
        if let Some(dir) = user_dir
            && std::fs::create_dir_all(&dir).is_ok()
        {
            let (tx, rx) = channel();
            match notify::recommended_watcher(tx) {
                Ok(mut w) => {
                    if w.watch(&dir, RecursiveMode::NonRecursive).is_ok() {
                        lib.rx = Some(rx);
                        lib._watcher = Some(w);
                    }
                }
                Err(e) => tracing::debug!("Farbschema-Überwachung nicht möglich: {e}"),
            }
        }
        lib
    }

    /// Eingebaute und eigene Farbschemata neu einlesen. Eigene ersetzen
    /// gleichnamige eingebaute.
    pub fn reload(&mut self) {
        let mut themes = Theme::builtin();
        self.errors.clear();
        if let Some(dir) = &self.user_dir {
            let (user, errors) = load_dir(dir);
            self.errors = errors;
            for t in user {
                match themes
                    .iter_mut()
                    .find(|x| x.name.eq_ignore_ascii_case(&t.name))
                {
                    Some(slot) => *slot = t,
                    None => themes.push(t),
                }
            }
        }
        for e in &self.errors {
            tracing::warn!("{e}");
        }
        self.themes = themes;
    }

    /// Prüft, ob sich eigene Farbschemata geändert haben.
    pub fn poll_reload(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let mut changed = false;
        while let Ok(ev) = rx.try_recv() {
            if let Ok(ev) = ev
                && (ev.kind.is_modify() || ev.kind.is_create() || ev.kind.is_remove())
            {
                changed = true;
            }
        }
        if changed {
            self.reload();
        }
        changed
    }

    pub fn get(&self, name: &str) -> &Theme {
        self.themes
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
            .unwrap_or(&self.themes[0])
    }

    pub fn get_mut(&mut self, name: &str) -> &mut Theme {
        let i = self
            .themes
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(name))
            .unwrap_or(0);
        &mut self.themes[i]
    }

    pub fn names(&self) -> Vec<String> {
        self.themes.iter().map(|t| t.name.clone()).collect()
    }

    pub fn next_name(&self, current: &str) -> String {
        let i = self
            .themes
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(current))
            .map(|i| i + 1)
            .unwrap_or(0);
        self.themes[i % self.themes.len()].name.clone()
    }

    /// Speichert ein Farbschema als eigene Datei (zum Weiterbearbeiten).
    pub fn save_user(&self, theme: &Theme) -> Result<PathBuf> {
        let dir = self
            .user_dir
            .as_ref()
            .context("kein Einstellungsordner verfügbar")?;
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!("{}.toml", slug(&theme.name)));
        std::fs::write(&path, toml::to_string_pretty(theme)?)?;
        Ok(path)
    }
}

fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| match c {
            'ä' => 'a',
            'ö' => 'o',
            'ü' => 'u',
            'ß' => 's',
            c if c.is_alphanumeric() => c.to_ascii_lowercase(),
            _ => '-',
        })
        .collect();
    if s.trim_matches('-').is_empty() {
        "farbschema".into()
    } else {
        s
    }
}

fn load_dir(dir: &Path) -> (Vec<Theme>, Vec<String>) {
    let mut themes = Vec::new();
    let mut errors = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (themes, errors);
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    paths.sort();
    for p in paths {
        match Theme::load(&p) {
            Ok(t) => themes.push(t),
            Err(e) => errors.push(format!("{e:#}")),
        }
    }
    (themes, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_theme_overrides_builtin() {
        let dir = std::env::temp_dir().join(format!("cam-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut t = Theme::builtin()[0].clone();
        t.bloom.intensity = 3.0;
        std::fs::write(dir.join("eigen.toml"), toml::to_string_pretty(&t).unwrap()).unwrap();
        let mut t2 = t.clone();
        t2.name = "Mein Schema".into();
        std::fs::write(dir.join("mein.toml"), toml::to_string_pretty(&t2).unwrap()).unwrap();
        std::fs::write(dir.join("kaputt.toml"), "name = 3").unwrap();
        let mut lib = ThemeLibrary {
            themes: Vec::new(),
            user_dir: Some(dir.clone()),
            errors: Vec::new(),
            rx: None,
            _watcher: None,
        };
        lib.reload();
        assert_eq!(lib.get(&t.name).bloom.intensity, 3.0);
        assert_eq!(lib.get("mein schema").name, "Mein Schema");
        assert_eq!(lib.errors.len(), 1);
        assert_eq!(lib.themes.len(), Theme::builtin().len() + 1);
        assert_eq!(lib.next_name("Mein Schema"), lib.themes[0].name);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Lagerfeuer"), "lagerfeuer");
        assert_eq!(slug("Grün & Blau"), "grun---blau");
        assert_eq!(slug("!!"), "farbschema");
    }
}
