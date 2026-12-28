//! Distributor configuration, compatible with Bazaar's formats.
//!
//! - [`Config`]: the main YAML file that points at everything else.
//! - [`blocklist`]: YAML and TXT blocklists composed into a [`Policy`], plus EOL overrides.
//! - [`curated`]: the "Curated" page model.
//! - [`markdown`]: the markdown subset of curated articles and section subtitles.
//! - [`watch`]: file watching, so edits show up without a restart.
//!
//! [`Distribution`] bundles them: loading it again is the reload.

pub mod blocklist;
pub mod curated;
pub mod markdown;
pub mod watch;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

pub use blocklist::Policy;
pub use curated::Curated;

use crate::{Error, Result};

/// Overrides the main config location.
pub const CONFIG_ENV: &str = "EMPORIO_CONFIG";

type VarLookup = dyn Fn(&str) -> Option<String> + Send + Sync;

/// What blocklist conditions and translated strings are evaluated against: environment
/// variables and the user's language names (`en_US.UTF-8`, `en_US`, `en`, `C`).
#[derive(Clone)]
pub struct Environment {
    pub locales: Vec<String>,
    var: Arc<VarLookup>,
}

impl Environment {
    /// The process environment.
    pub fn system() -> Environment {
        let get = |name: &str| std::env::var(name).ok();
        Environment {
            locales: language_names(&get),
            var: Arc::new(get),
        }
    }

    /// A fixed environment, for tests and tools.
    pub fn fixed(locales: &[&str], vars: &[(&str, &str)]) -> Environment {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Environment {
            locales: locales.iter().map(|s| s.to_string()).collect(),
            var: Arc::new(move |name| vars.get(name).cloned()),
        }
    }

    pub fn var(&self, name: &str) -> Option<String> {
        (self.var)(name)
    }
}

/// GLib's `g_get_language_names()`: `LANGUAGE`, else the first of `LC_ALL`, `LC_MESSAGES`,
/// `LANG`; every entry expanded to its variants (`en_US.UTF-8@euro` yields itself, then
/// the forms without modifier, codeset, territory, in that significance order); `C` last.
fn language_names(get: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let non_empty = |name: &str| get(name).filter(|v| !v.is_empty());
    let value = non_empty("LANGUAGE")
        .or_else(|| non_empty("LC_ALL"))
        .or_else(|| non_empty("LC_MESSAGES"))
        .or_else(|| non_empty("LANG"))
        .unwrap_or_else(|| "C".to_string());
    let mut names = Vec::new();
    for entry in value.split(':').filter(|e| !e.is_empty()) {
        names.extend(locale_variants(entry));
    }
    if !names.iter().any(|n| n == "C") {
        names.push("C".to_string());
    }
    names
}

/// `g_get_locale_variants()`.
fn locale_variants(locale: &str) -> Vec<String> {
    let (rest, modifier) = match locale.split_once('@') {
        Some((rest, m)) => (rest, Some(m)),
        None => (locale, None),
    };
    let (rest, codeset) = match rest.split_once('.') {
        Some((rest, c)) => (rest, Some(c)),
        None => (rest, None),
    };
    let (language, territory) = match rest.split_once('_') {
        Some((l, t)) => (l, Some(t)),
        None => (rest, None),
    };
    // GLib's component bits: codeset 1, territory 2, modifier 4.
    let mask = u8::from(codeset.is_some())
        | u8::from(territory.is_some()) << 1
        | u8::from(modifier.is_some()) << 2;
    let mut out = Vec::new();
    for i in (0..=mask).rev() {
        if i & !mask != 0 {
            continue;
        }
        let mut s = language.to_string();
        if let (true, Some(t)) = (i & 2 != 0, territory) {
            s.push('_');
            s.push_str(t);
        }
        if let (true, Some(c)) = (i & 1 != 0, codeset) {
            s.push('.');
            s.push_str(c);
        }
        if let (true, Some(m)) = (i & 4 != 0, modifier) {
            s.push('@');
            s.push_str(m);
        }
        out.push(s);
    }
    out
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct RawConfig {
    yaml_blocklist_paths: Option<Vec<PathBuf>>,
    txt_blocklist_paths: Option<Vec<PathBuf>>,
    curated_config_paths: Option<Vec<PathBuf>>,
    start_on_curated: Option<bool>,
    hide_auto_update_options: Option<bool>,
    override_eol_markings: Option<Vec<String>>,
    run_in_background: Option<bool>,
    update_check_interval: Option<u32>,
}

/// Minutes between background update checks unless `update-check-interval` says otherwise.
pub const DEFAULT_UPDATE_CHECK_INTERVAL: u32 = 360;

/// The main config file. Relative paths in it are relative to the file's directory.
/// Keys emporio has no use for (Bazaar's `hooks`, `search-biases`, versions) are ignored.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Where it was read from.
    pub source: Option<PathBuf>,
    pub yaml_blocklist_paths: Vec<PathBuf>,
    pub txt_blocklist_paths: Vec<PathBuf>,
    pub curated_config_paths: Vec<PathBuf>,
    /// Open the Curated page at startup instead of Explore.
    pub start_on_curated: bool,
    /// Bazaar hides the automatic-update switches in its preferences dialog; emporio has none
    /// yet, so this is parsed and exposed for when it does.
    pub hide_auto_update_options: bool,
    /// App ids whose end-of-life warning is not shown.
    pub override_eol_markings: Vec<String>,
    /// Keep the process (D-Bus service, search provider, update checks) alive after the last
    /// window closes.
    pub run_in_background: bool,
    /// Minutes between update checks in the running process; 0 turns them off.
    pub update_check_interval: u32,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            source: None,
            yaml_blocklist_paths: Vec::new(),
            txt_blocklist_paths: Vec::new(),
            curated_config_paths: Vec::new(),
            start_on_curated: false,
            hide_auto_update_options: false,
            override_eol_markings: Vec::new(),
            run_in_background: false,
            update_check_interval: DEFAULT_UPDATE_CHECK_INTERVAL,
        }
    }
}

impl Config {
    /// `$EMPORIO_CONFIG` when set (even if the file is missing), else the first existing of
    /// `$XDG_CONFIG_HOME/emporio/config.yaml`, `/etc/emporio/config.yaml`, inside a
    /// Flatpak with `host-etc` `/run/host/etc/emporio/config.yaml`, then the vendor defaults
    /// `/usr/share/emporio/config.yaml` and, inside a Flatpak with `host-os`,
    /// `/run/host/usr/share/emporio/config.yaml` (image-based systems ship them in `/usr`).
    pub fn locate() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os(CONFIG_ENV).filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(path));
        }
        let user = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|home| PathBuf::from(home).join(".config"))
            })
            .map(|dir| dir.join("emporio/config.yaml"));
        user.into_iter()
            .chain([
                PathBuf::from("/etc/emporio/config.yaml"),
                PathBuf::from("/run/host/etc/emporio/config.yaml"),
                PathBuf::from("/usr/share/emporio/config.yaml"),
                PathBuf::from("/run/host/usr/share/emporio/config.yaml"),
            ])
            .find(|p| p.is_file())
    }

    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path)?;
        let mut config = Config::parse(&text, path.parent().unwrap_or(Path::new("")))?;
        config.source = Some(path.to_path_buf());
        Ok(config)
    }

    /// Parses config text; relative paths are joined to `base`.
    pub fn parse(text: &str, base: &Path) -> Result<Config> {
        let raw: Option<RawConfig> =
            serde_saphyr::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
        let raw = raw.unwrap_or_default();
        let resolve = |paths: Option<Vec<PathBuf>>| -> Vec<PathBuf> {
            paths
                .unwrap_or_default()
                .into_iter()
                .map(|p| base.join(p))
                .collect()
        };
        Ok(Config {
            source: None,
            yaml_blocklist_paths: resolve(raw.yaml_blocklist_paths),
            txt_blocklist_paths: resolve(raw.txt_blocklist_paths),
            curated_config_paths: resolve(raw.curated_config_paths),
            start_on_curated: raw.start_on_curated.unwrap_or(false),
            hide_auto_update_options: raw.hide_auto_update_options.unwrap_or(false),
            override_eol_markings: raw.override_eol_markings.unwrap_or_default(),
            run_in_background: raw.run_in_background.unwrap_or(false),
            update_check_interval: raw
                .update_check_interval
                .unwrap_or(DEFAULT_UPDATE_CHECK_INTERVAL),
        })
    }
}

/// Everything the distributor configured, loaded. Cheap to rebuild: [`Distribution::load`]
/// is the reload.
#[derive(Debug, Default)]
pub struct Distribution {
    pub config: Config,
    pub policy: Policy,
    pub curated: Curated,
}

impl Distribution {
    /// Loads the config found by [`Config::locate`]; no config means no customization.
    /// Problems are logged and the affected part is left out.
    pub fn load() -> Distribution {
        Distribution::load_from(Config::locate().as_deref(), &Environment::system())
    }

    /// Like [`Distribution::load`], but a config or blocklist that cannot be read or parsed
    /// is an error, so a reload can keep the last good distribution instead of dropping the
    /// distributor's blocklists.
    pub fn try_load() -> Result<Distribution> {
        Distribution::try_load_from(Config::locate().as_deref(), &Environment::system())
    }

    /// First load: whatever can be read applies. A broken blocklist is logged and left out,
    /// the others stay in force; only a broken config means no customization. Both are still
    /// watched, so that fixing them takes effect.
    pub fn load_from(path: Option<&Path>, env: &Environment) -> Distribution {
        let config = Distribution::config_at(path).unwrap_or_else(|e| {
            log::warn!("{e}");
            Config {
                source: path.map(Path::to_path_buf),
                ..Config::default()
            }
        });
        let policy = Policy::load(&config, env);
        Distribution::with_policy(config, policy, env)
    }

    pub fn try_load_from(path: Option<&Path>, env: &Environment) -> Result<Distribution> {
        let config = Distribution::config_at(path)?;
        let policy = Policy::try_load(&config, env)?;
        Ok(Distribution::with_policy(config, policy, env))
    }

    fn config_at(path: Option<&Path>) -> Result<Config> {
        match path {
            None => Ok(Config::default()),
            Some(path) => Config::load(path)
                .map_err(|e| Error::Parse(format!("config {}: {e}", path.display()))),
        }
    }

    fn with_policy(config: Config, policy: Policy, env: &Environment) -> Distribution {
        Distribution {
            curated: Curated::load(&config.curated_config_paths, env),
            policy,
            config,
        }
    }

    /// Whether the Curated page exists: at least one curated config is configured.
    pub fn has_curated(&self) -> bool {
        !self.config.curated_config_paths.is_empty()
    }

    /// Every file whose change should trigger a reload.
    pub fn watched_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = self.config.source.iter().cloned().collect();
        files.extend(self.config.yaml_blocklist_paths.iter().cloned());
        files.extend(self.config.txt_blocklist_paths.iter().cloned());
        files.extend(self.config.curated_config_paths.iter().cloned());
        files.extend(self.curated.local_files.iter().cloned());
        files.sort();
        files.dedup();
        files
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_config_from_bazaar_docs() {
        let text = "\
yaml-blocklist-paths:
  - /path/to/yaml/blocklist.yaml
  # Flatpak path with host-etc permission
  - /run/host/etc/bazaar/blocklist.yaml
txt-blocklist-paths:
  - /path/to/txt/blocklist.txt
curated-config-paths:
  - /path/to/yaml/file.yaml
  - curated.yaml
start-on-curated: true
hide-auto-update-options: true
run-in-background: true
update-check-interval: 90
override-eol-markings:
  - com.obsproject.Studio
  - net.lutris.Lutris
hooks:
  - id: handle-jetbrains
    when: before-transaction
    dialogs:
      - id: jetbrains-warning
        options:
          - id: cancel
            string: \"Cancel\"
    shell: exec /absolute/path/to/hook.bash
search-biases:
  - regex: \\bsmb\\b
    convert-to: samba
";
        let c = Config::parse(text, Path::new("/etc/emporio")).unwrap();
        assert_eq!(
            c.yaml_blocklist_paths,
            [
                PathBuf::from("/path/to/yaml/blocklist.yaml"),
                PathBuf::from("/run/host/etc/bazaar/blocklist.yaml")
            ]
        );
        assert_eq!(
            c.txt_blocklist_paths,
            [PathBuf::from("/path/to/txt/blocklist.txt")]
        );
        assert_eq!(
            c.curated_config_paths,
            [
                PathBuf::from("/path/to/yaml/file.yaml"),
                PathBuf::from("/etc/emporio/curated.yaml")
            ]
        );
        assert!(c.start_on_curated && c.hide_auto_update_options && c.run_in_background);
        assert_eq!(c.update_check_interval, 90);
        assert_eq!(
            c.override_eol_markings,
            ["com.obsproject.Studio", "net.lutris.Lutris"]
        );
    }

    #[test]
    fn empty_and_partial_configs() {
        assert_eq!(
            Config::parse("", Path::new("/")).unwrap(),
            Config::default()
        );
        let c = Config::parse(
            "start-on-curated: true\ncurated-config-paths:\n",
            Path::new("/"),
        )
        .unwrap();
        assert!(c.start_on_curated && c.curated_config_paths.is_empty());
        assert!(Config::parse("start-on-curated: [", Path::new("/")).is_err());
        let defaults = Config::default();
        assert!(!defaults.run_in_background);
        assert_eq!(defaults.update_check_interval, 360);
        assert_eq!(
            Config::parse("update-check-interval: 0\n", Path::new("/"))
                .unwrap()
                .update_check_interval,
            0
        );
    }

    #[test]
    fn glib_language_names() {
        let names = |vars: &[(&str, &str)]| {
            let map: HashMap<String, String> = vars
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            language_names(&|n| map.get(n).cloned())
        };
        assert_eq!(
            names(&[("LANG", "en_US.UTF-8")]),
            ["en_US.UTF-8", "en_US", "en.UTF-8", "en", "C"]
        );
        assert_eq!(
            names(&[("LANG", "de_DE@euro"), ("LANGUAGE", "fr:es_ES")]),
            ["fr", "es_ES", "es", "C"]
        );
        assert_eq!(names(&[("LC_ALL", "C"), ("LANG", "it_IT")]), ["C"]);
        assert_eq!(names(&[]), ["C"]);
        assert_eq!(
            locale_variants("sr_RS.UTF-8@latin"),
            [
                "sr_RS.UTF-8@latin",
                "sr_RS@latin",
                "sr.UTF-8@latin",
                "sr@latin",
                "sr_RS.UTF-8",
                "sr_RS",
                "sr.UTF-8",
                "sr"
            ]
        );
    }

    #[test]
    fn broken_config_is_an_error_for_reloads() {
        let dir = std::env::temp_dir().join(format!("emporio-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.yaml");
        std::fs::write(&path, "start-on-curated: [").unwrap();
        let env = Environment::fixed(&["C"], &[]);
        assert!(Distribution::try_load_from(Some(&path), &env).is_err());
        // The first load still starts, and keeps watching the file.
        assert_eq!(
            Distribution::load_from(Some(&path), &env).watched_files(),
            std::slice::from_ref(&path)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_broken_blocklist_keeps_the_others_at_startup() {
        let dir = std::env::temp_dir().join(format!("emporio-cfg-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.yaml");
        std::fs::write(
            &path,
            "txt-blocklist-paths: [good.txt, gone.txt]\nstart-on-curated: true\n",
        )
        .unwrap();
        std::fs::write(dir.join("good.txt"), "a.b.Blocked\n").unwrap();
        let env = Environment::fixed(&["C"], &[]);
        assert!(Distribution::try_load_from(Some(&path), &env).is_err());
        let d = Distribution::load_from(Some(&path), &env);
        assert!(d.policy.is_blocked("a.b.Blocked") && d.config.start_on_curated);
        assert!(d.watched_files().contains(&dir.join("gone.txt")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_config_means_no_customization() {
        let d = Distribution::load_from(None, &Environment::fixed(&["C"], &[]));
        assert!(
            !d.has_curated()
                && !d.policy.is_blocked("com.google.Chrome")
                && d.watched_files().is_empty()
        );
        let d = Distribution::load_from(
            Some(Path::new("/nonexistent/emporio.yaml")),
            &Environment::fixed(&["C"], &[]),
        );
        assert_eq!(
            d.watched_files(),
            [PathBuf::from("/nonexistent/emporio.yaml")]
        );
    }
}
