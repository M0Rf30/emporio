//! The user's own settings (look, text size, language, background), kept in
//! `$XDG_CONFIG_HOME/emporio/settings.json`.
//!
//! Not `config.yaml`: that is the distributor's configuration, and a user copy of it would
//! shadow the one in `/etc`. Fields that are `None` follow the system, or the distributor.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::Result;

/// Which colours to use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    /// The desktop's choice.
    #[default]
    System,
    Light,
    Dark,
}

/// What the user chose in Settings; a missing field or file is the default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Prefs {
    pub style: Style,
    /// Text scale; `None` follows the system's.
    pub text_scale: Option<f32>,
    /// A language tag such as `it`; `None` follows the system's.
    pub language: Option<String>,
    /// `None` follows the distributor's configuration.
    pub run_in_background: Option<bool>,
}

impl Prefs {
    /// `<config dir>/emporio/settings.json` for the given environment lookup.
    fn path_in(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
        let dir = env("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                env("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|home| PathBuf::from(home).join(".config"))
            })?;
        Some(dir.join("emporio/settings.json"))
    }

    fn path() -> Option<PathBuf> {
        Self::path_in(|key| std::env::var_os(key))
    }

    /// The saved settings; the defaults when there is no file or it cannot be read.
    pub fn load() -> Prefs {
        Self::path().map_or_else(Prefs::default, |p| Self::load_from(&p))
    }

    fn load_from(path: &Path) -> Prefs {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Prefs::default(),
            Err(e) => {
                log::warn!("reading {}: {e}", path.display());
                return Prefs::default();
            }
        };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            log::warn!("ignoring {}: {e}", path.display());
            Prefs::default()
        })
    }

    /// Writes the settings; a crash midway leaves the old file.
    pub fn save(&self) -> Result<()> {
        let path = Self::path().ok_or_else(|| std::io::Error::other("no home directory"))?;
        self.save_to(&path)
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("json.tmp");
        std::fs::write(
            &temp,
            serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?,
        )?;
        std::fs::rename(&temp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("emporio-prefs-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("emporio/settings.json")
    }

    #[test]
    fn round_trip() {
        let path = temp_file("round");
        let prefs = Prefs {
            style: Style::Dark,
            text_scale: Some(1.25),
            language: Some("it".into()),
            run_in_background: Some(true),
        };
        prefs.save_to(&path).unwrap();
        assert_eq!(Prefs::load_from(&path), prefs);
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn missing_fields_default_and_unknown_are_ignored() {
        let path = temp_file("partial");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"style":"light","future":1}"#).unwrap();
        let prefs = Prefs::load_from(&path);
        assert_eq!(
            prefs,
            Prefs {
                style: Style::Light,
                ..Prefs::default()
            }
        );
    }

    #[test]
    fn corrupt_or_missing_file_is_the_default() {
        let path = temp_file("corrupt");
        assert_eq!(Prefs::load_from(&path), Prefs::default());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(Prefs::load_from(&path), Prefs::default());
    }

    #[test]
    fn path_follows_xdg_then_home() {
        let env = |xdg: Option<&'static str>| {
            move |k: &str| match k {
                "XDG_CONFIG_HOME" => xdg.map(OsString::from),
                "HOME" => Some("/home/u".into()),
                _ => None,
            }
        };
        assert_eq!(
            Prefs::path_in(env(Some("/x"))),
            Some("/x/emporio/settings.json".into())
        );
        assert_eq!(
            Prefs::path_in(env(Some(""))),
            Some("/home/u/.config/emporio/settings.json".into())
        );
        assert_eq!(
            Prefs::path_in(env(None)),
            Some("/home/u/.config/emporio/settings.json".into())
        );
    }
}
