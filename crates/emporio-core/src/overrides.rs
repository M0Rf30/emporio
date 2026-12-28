//! Editing the user's override files, `overrides/<app id>` and `overrides/global` in the user
//! installation: the files `flatpak override --user` writes and every `flatpak run` reads.
//!
//! An [`Editor`] holds the user's file as a [`Context`] layer next to everything flatpak
//! applies below it (the app's metadata, the system overrides, the user's global file). A
//! setting equal to that base is dropped from the file instead of being written, so the file
//! only ever holds real changes. Groups and keys emporio does not edit are kept as they are.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::keyfile::KeyFile;
use crate::permissions::{self, BusPolicy, Context, FsMode, Permissions, normalize_path};
use crate::safety::path_label;
use crate::{Error, Installation, InstalledRef, Result, Scope};

/// Whose permissions an [`Editor`] changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// `overrides/global`: every app.
    Global,
    App(String),
}

impl Target {
    fn file_name(&self) -> &str {
        match self {
            Target::Global => "global",
            Target::App(id) => id,
        }
    }
}

/// The `[Context]` lists of plain names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Flag {
    Shared,
    Sockets,
    Devices,
    Features,
}

impl Flag {
    pub const ALL: [Flag; 4] = [Flag::Shared, Flag::Sockets, Flag::Devices, Flag::Features];

    pub fn title(self) -> String {
        match self {
            Flag::Shared => crate::fl!("core-flag-shared"),
            Flag::Sockets => crate::fl!("core-flag-sockets"),
            Flag::Devices => crate::fl!("core-flag-devices"),
            Flag::Features => crate::fl!("core-flag-features"),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Flag::Shared => "shared",
            Flag::Sockets => "sockets",
            Flag::Devices => "devices",
            Flag::Features => "features",
        }
    }

    /// The names flatpak knows, with a description, in the order the editor lists them.
    pub fn known(self) -> Vec<(&'static str, String)> {
        match self {
            Flag::Shared => vec![
                ("network", crate::fl!("core-known-shared-network")),
                ("ipc", crate::fl!("core-known-shared-ipc")),
            ],
            Flag::Sockets => vec![
                ("wayland", crate::fl!("core-known-sockets-wayland")),
                ("x11", crate::fl!("core-known-sockets-x11")),
                (
                    "fallback-x11",
                    crate::fl!("core-known-sockets-fallback-x11"),
                ),
                ("pulseaudio", crate::fl!("core-known-sockets-pulseaudio")),
                ("session-bus", crate::fl!("core-known-sockets-session-bus")),
                ("system-bus", crate::fl!("core-known-sockets-system-bus")),
                ("ssh-auth", crate::fl!("core-known-sockets-ssh-auth")),
                ("gpg-agent", crate::fl!("core-known-sockets-gpg-agent")),
                ("pcsc", crate::fl!("core-known-sockets-pcsc")),
                ("cups", crate::fl!("core-known-sockets-cups")),
                (
                    "inherit-wayland-socket",
                    crate::fl!("core-known-sockets-inherit-wayland-socket"),
                ),
            ],
            Flag::Devices => vec![
                ("dri", crate::fl!("core-known-devices-dri")),
                ("input", crate::fl!("core-known-devices-input")),
                ("usb", crate::fl!("core-known-devices-usb")),
                ("kvm", crate::fl!("core-known-devices-kvm")),
                ("shm", crate::fl!("core-known-devices-shm")),
                ("all", crate::fl!("core-known-devices-all")),
            ],
            Flag::Features => vec![
                ("devel", crate::fl!("core-known-features-devel")),
                ("multiarch", crate::fl!("core-known-features-multiarch")),
                ("bluetooth", crate::fl!("core-known-features-bluetooth")),
                ("canbus", crate::fl!("core-known-features-canbus")),
                (
                    "per-app-dev-shm",
                    crate::fl!("core-known-features-per-app-dev-shm"),
                ),
            ],
        }
    }
}

/// The two message buses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bus {
    Session,
    System,
}

impl Bus {
    pub fn title(self) -> String {
        match self {
            Bus::Session => crate::fl!("core-bus-session"),
            Bus::System => crate::fl!("core-bus-system"),
        }
    }

    fn group(self) -> &'static str {
        match self {
            Bus::Session => "Session Bus Policy",
            Bus::System => "System Bus Policy",
        }
    }
}

/// Paths every editor lists, granted or not.
pub const KNOWN_FILESYSTEMS: &[&str] = &["host", "host-os", "host-etc", "home"];

/// The `[Context]` keys this module rewrites; others in the group are kept.
const CONTEXT_KEYS: [&str; 7] = [
    "shared",
    "sockets",
    "devices",
    "features",
    "persistent",
    "filesystems",
    "unset-environment",
];

/// `home/Docs` as `~/Docs`: the spelling flatpak accepts in a filesystem entry.
fn spell_path(path: &str) -> String {
    match path.strip_prefix("home/") {
        Some(rest) => format!("~/{rest}"),
        None => path.to_string(),
    }
}

fn mode_suffix(mode: FsMode) -> &'static str {
    match mode {
        FsMode::ReadOnly => ":ro",
        FsMode::ReadWrite => "",
        FsMode::Create => ":create",
    }
}

/// `a;!b;` from a name map.
fn flag_list(map: &BTreeMap<String, bool>) -> Option<String> {
    (!map.is_empty()).then(|| {
        map.iter()
            .map(|(name, on)| {
                if *on {
                    format!("{name};")
                } else {
                    format!("!{name};")
                }
            })
            .collect()
    })
}

impl Context {
    fn flags(&self, flag: Flag) -> &BTreeMap<String, bool> {
        match flag {
            Flag::Shared => &self.shared,
            Flag::Sockets => &self.sockets,
            Flag::Devices => &self.devices,
            Flag::Features => &self.features,
        }
    }

    fn flags_mut(&mut self, flag: Flag) -> &mut BTreeMap<String, bool> {
        match flag {
            Flag::Shared => &mut self.shared,
            Flag::Sockets => &mut self.sockets,
            Flag::Devices => &mut self.devices,
            Flag::Features => &mut self.features,
        }
    }

    fn buses(&self, bus: Bus) -> &BTreeMap<String, BusPolicy> {
        match bus {
            Bus::Session => &self.session_bus,
            Bus::System => &self.system_bus,
        }
    }

    fn buses_mut(&mut self, bus: Bus) -> &mut BTreeMap<String, BusPolicy> {
        match bus {
            Bus::Session => &mut self.session_bus,
            Bus::System => &mut self.system_bus,
        }
    }

    /// `Some(true)` granted, `Some(false)` taken away, `None` not mentioned.
    pub fn flag(&self, flag: Flag, name: &str) -> Option<bool> {
        self.flags(flag).get(name).copied()
    }

    pub fn set_flag(&mut self, flag: Flag, name: &str, value: Option<bool>) {
        match value {
            Some(on) => _ = self.flags_mut(flag).insert(name.to_string(), on),
            None => _ = self.flags_mut(flag).remove(name),
        }
    }

    /// `Some(Some(mode))` granted, `Some(None)` taken away, `None` not mentioned.
    pub fn path(&self, path: &str) -> Option<Option<FsMode>> {
        self.filesystems.get(path).copied()
    }

    pub fn set_path(&mut self, path: &str, value: Option<Option<FsMode>>) {
        match value {
            Some(mode) => _ = self.filesystems.insert(path.to_string(), mode),
            None => _ = self.filesystems.remove(path),
        }
    }

    pub fn bus(&self, bus: Bus, name: &str) -> Option<BusPolicy> {
        self.buses(bus).get(name).copied()
    }

    pub fn set_bus(&mut self, bus: Bus, name: &str, value: Option<BusPolicy>) {
        match value {
            Some(policy) => _ = self.buses_mut(bus).insert(name.to_string(), policy),
            None => _ = self.buses_mut(bus).remove(name),
        }
    }

    /// `Some(Some(value))` set, `Some(None)` unset, `None` not mentioned.
    pub fn env(&self, name: &str) -> Option<Option<&str>> {
        self.environment.get(name).map(Option::as_deref)
    }

    pub fn set_env(&mut self, name: &str, value: Option<Option<String>>) {
        match value {
            Some(value) => _ = self.environment.insert(name.to_string(), value),
            None => _ = self.environment.remove(name),
        }
    }

    pub fn persists(&self, path: &str) -> bool {
        self.persistent.get(path).copied().unwrap_or(false)
    }

    pub fn set_persistent(&mut self, path: &str, on: bool) {
        if on {
            self.persistent.insert(path.to_string(), true);
        } else {
            self.persistent.remove(path);
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Context::default()
    }

    /// Replaces the parts of `file` this layer describes, keeping every other group and key.
    fn write_into(&self, file: &mut KeyFile) {
        for (group, keys) in &mut file.groups {
            if group == "Context" {
                keys.retain(|(key, _)| !CONTEXT_KEYS.contains(&key.as_str()));
            }
        }
        file.groups.retain(|(group, keys)| {
            !matches!(
                group.as_str(),
                "Session Bus Policy" | "System Bus Policy" | "Environment"
            ) && !(group == "Context" && keys.is_empty())
        });

        let mut context: Vec<(String, String)> = Vec::new();
        for flag in Flag::ALL {
            if let Some(list) = flag_list(self.flags(flag)) {
                context.push((flag.key().to_string(), list));
            }
        }
        let persistent: BTreeMap<String, bool> = self
            .persistent
            .iter()
            .filter(|(_, on)| **on)
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        if let Some(list) = flag_list(&persistent) {
            context.push(("persistent".into(), list));
        }
        if self.reset_filesystems || !self.filesystems.is_empty() {
            let mut list = String::new();
            if self.reset_filesystems {
                list.push_str("!host:reset;");
            }
            for (path, mode) in &self.filesystems {
                match mode {
                    Some(mode) => {
                        list.push_str(&format!("{}{};", spell_path(path), mode_suffix(*mode)))
                    }
                    None => list.push_str(&format!("!{};", spell_path(path))),
                }
            }
            context.push(("filesystems".into(), list));
        }
        let unset: String = self
            .environment
            .iter()
            .filter(|(_, v)| v.is_none())
            .map(|(name, _)| format!("{name};"))
            .collect();
        if !unset.is_empty() {
            context.push(("unset-environment".into(), unset));
        }
        if !context.is_empty() {
            match file.groups.iter_mut().find(|(group, _)| group == "Context") {
                Some((_, keys)) => keys.extend(context),
                None => file.groups.insert(0, ("Context".into(), context)),
            }
        }
        for bus in [Bus::Session, Bus::System] {
            let keys: Vec<(String, String)> = self
                .buses(bus)
                .iter()
                .map(|(name, policy)| (name.clone(), policy.as_str().to_string()))
                .collect();
            if !keys.is_empty() {
                file.groups.push((bus.group().to_string(), keys));
            }
        }
        // An unset variable is also written empty, as flatpak does for its older readers.
        let set: Vec<(String, String)> = self
            .environment
            .iter()
            .map(|(name, value)| (name.clone(), value.clone().unwrap_or_default()))
            .collect();
        if !set.is_empty() {
            file.groups.push(("Environment".into(), set));
        }
    }
}

/// One name of a [`Flag`] list in the editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlagRow {
    pub name: String,
    /// Description of a name flatpak documents.
    pub label: Option<String>,
    /// Granted without the user's file.
    pub default: bool,
    /// Granted with it.
    pub value: bool,
    /// The user's file mentions it.
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathRow {
    pub path: String,
    /// `Downloads`, `~/Games`, ...
    pub label: String,
    pub default: Option<FsMode>,
    pub value: Option<FsMode>,
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusRow {
    pub name: String,
    pub default: BusPolicy,
    pub value: BusPolicy,
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvRow {
    pub name: String,
    pub default: Option<String>,
    pub value: Option<String>,
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistRow {
    pub path: String,
    /// Persisted by the app itself: cannot be taken away.
    pub default: bool,
    pub changed: bool,
}

/// The user's override file of one [`Target`], with what it applies on top of.
#[derive(Clone, Debug)]
pub struct Editor {
    pub target: Target,
    /// Every layer flatpak applies before the user's file.
    pub base: Context,
    /// The user's file.
    pub user: Context,
    file: KeyFile,
    path: PathBuf,
}

fn read_file(path: &Path) -> Result<KeyFile> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(KeyFile::parse(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(KeyFile::default()),
        Err(e) => Err(e.into()),
    }
}

impl Editor {
    fn new(target: Target, base: Context, user_dir: &Path) -> Result<Editor> {
        let path = user_dir.join("overrides").join(target.file_name());
        let file = read_file(&path)?;
        Ok(Editor {
            target,
            base,
            user: Context::from_keyfile(&file),
            file,
            path,
        })
    }

    /// `overrides/global` of the user installation at `user_dir`, on top of the system's.
    pub fn global(installations: &[Installation], user_dir: &Path) -> Result<Editor> {
        let base = installations
            .iter()
            .find(|i| i.scope == Scope::System)
            .map(|i| permissions::override_layer(i, "global"))
            .unwrap_or_default();
        Editor::new(Target::Global, base, user_dir)
    }

    /// `overrides/<id>` of an installed app, on top of its metadata and the other overrides.
    pub fn app(
        installations: &[Installation],
        user_dir: &Path,
        installed: &InstalledRef,
    ) -> Result<Editor> {
        let base = permissions::load_layers(installations, installed)?.below_user_app();
        Editor::new(Target::App(installed.id.clone()), base, user_dir)
    }

    fn merged(&self) -> Context {
        let mut ctx = self.base.clone();
        ctx.merge(&self.user);
        ctx
    }

    /// What the app gets with the user's file applied.
    pub fn effective(&self) -> Permissions {
        let mut permissions = self.merged().permissions();
        permissions.overridden = !self.user.is_empty();
        permissions
    }

    /// Whether the user's file changes anything.
    pub fn changed(&self) -> bool {
        !self.user.is_empty()
    }

    pub fn flag_rows(&self, flag: Flag) -> Vec<FlagRow> {
        let merged = self.merged();
        let mut names: Vec<(String, Option<String>)> = flag
            .known()
            .iter()
            .map(|(name, label)| (name.to_string(), Some(label.clone())))
            .collect();
        let extra: std::collections::BTreeSet<&String> = self
            .base
            .flags(flag)
            .keys()
            .chain(self.user.flags(flag).keys())
            .filter(|name| !flag.known().iter().any(|(known, _)| known == name))
            .collect();
        names.extend(extra.into_iter().map(|name| (name.clone(), None)));
        names
            .into_iter()
            .map(|(name, label)| FlagRow {
                default: self.base.flag(flag, &name) == Some(true),
                value: merged.flag(flag, &name) == Some(true),
                changed: self.user.flag(flag, &name).is_some(),
                label,
                name,
            })
            .collect()
    }

    /// The base's grant of `path`, as the user's file sees it (a reset forgets all of them).
    fn base_path(&self, path: &str) -> Option<FsMode> {
        if self.user.reset_filesystems {
            return None;
        }
        self.base.path(path).flatten()
    }

    pub fn path_rows(&self) -> Vec<PathRow> {
        let merged = self.merged();
        let mut paths: Vec<String> = KNOWN_FILESYSTEMS.iter().map(|p| p.to_string()).collect();
        let extra: std::collections::BTreeSet<&String> = self
            .base
            .filesystems
            .keys()
            .chain(self.user.filesystems.keys())
            .filter(|p| !KNOWN_FILESYSTEMS.contains(&p.as_str()))
            .collect();
        paths.extend(extra.into_iter().cloned());
        paths
            .into_iter()
            .map(|path| PathRow {
                label: path_label(&path),
                default: self.base_path(&path),
                value: merged.path(&path).flatten(),
                changed: self.user.path(&path).is_some(),
                path,
            })
            .collect()
    }

    pub fn bus_rows(&self, bus: Bus) -> Vec<BusRow> {
        let merged = self.merged();
        let names: std::collections::BTreeSet<&String> = self
            .base
            .buses(bus)
            .keys()
            .chain(self.user.buses(bus).keys())
            .collect();
        names
            .into_iter()
            .map(|name| BusRow {
                default: self.base.bus(bus, name).unwrap_or(BusPolicy::None),
                value: merged.bus(bus, name).unwrap_or(BusPolicy::None),
                changed: self.user.bus(bus, name).is_some(),
                name: name.clone(),
            })
            .collect()
    }

    pub fn env_rows(&self) -> Vec<EnvRow> {
        let merged = self.merged();
        let names: std::collections::BTreeSet<&String> = self
            .base
            .environment
            .keys()
            .chain(self.user.environment.keys())
            .collect();
        names
            .into_iter()
            .map(|name| EnvRow {
                default: self.base.env(name).flatten().map(str::to_string),
                value: merged.env(name).flatten().map(str::to_string),
                changed: self.user.env(name).is_some(),
                name: name.clone(),
            })
            .collect()
    }

    pub fn persist_rows(&self) -> Vec<PersistRow> {
        let names: std::collections::BTreeSet<&String> = self
            .base
            .persistent
            .iter()
            .chain(self.user.persistent.iter())
            .filter(|(_, on)| **on)
            .map(|(name, _)| name)
            .collect();
        names
            .into_iter()
            .map(|path| PersistRow {
                default: self.base.persists(path),
                changed: self.user.persists(path),
                path: path.clone(),
            })
            .collect()
    }

    /// Grants or takes away `name`; the user's file only mentions it when that differs
    /// from the base.
    pub fn set_flag(&mut self, flag: Flag, name: &str, on: bool) {
        let default = self.base.flag(flag, name) == Some(true);
        self.user
            .set_flag(flag, name, (on != default).then_some(on));
    }

    /// `None` takes the path away.
    pub fn set_path(&mut self, path: &str, mode: Option<FsMode>) {
        let value = (mode != self.base_path(path)).then_some(mode);
        self.user.set_path(path, value);
    }

    pub fn set_bus(&mut self, bus: Bus, name: &str, policy: BusPolicy) {
        let default = self.base.bus(bus, name).unwrap_or(BusPolicy::None);
        self.user
            .set_bus(bus, name, (policy != default).then_some(policy));
    }

    /// `None` unsets the variable.
    pub fn set_env(&mut self, name: &str, value: Option<String>) {
        let default = self.base.env(name).flatten();
        let value = (value.as_deref() != default).then_some(value);
        self.user.set_env(name, value);
    }

    /// Persists `path` in the sandbox's home, or stops doing so for a path the user added.
    pub fn set_persistent(&mut self, path: &str, on: bool) {
        self.user
            .set_persistent(path, on && !self.base.persists(path));
    }

    /// Takes away each of `grants` in the user's file, keeping what was there before.
    pub fn restrict(&mut self, grants: &[Grant]) {
        for grant in grants {
            match grant {
                Grant::Flag { flag, name } => self.user.set_flag(*flag, name, Some(false)),
                Grant::Path { path, old, .. } => self.user.set_path(path, Some(*old)),
                Grant::Bus { bus, name, old, .. } => self.user.set_bus(*bus, name, Some(*old)),
            }
        }
    }

    /// Reads the user's file again, applies `change` to it and writes it, so that what
    /// `flatpak override` or another tool wrote since this editor was loaded survives.
    pub fn rewrite(&mut self, change: impl FnOnce(&mut Editor)) -> Result<()> {
        self.file = read_file(&self.path)?;
        self.user = Context::from_keyfile(&self.file);
        change(self);
        self.save()
    }

    /// Writes the user's file, or deletes it when nothing is left in it.
    pub fn save(&mut self) -> Result<()> {
        self.user.write_into(&mut self.file);
        if self.file.groups.iter().all(|(_, keys)| keys.is_empty()) {
            return match fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        let dir = self
            .path
            .parent()
            .ok_or_else(|| Error::Parse("override path has no directory".into()))?;
        fs::create_dir_all(dir)?;
        let tmp = dir.join(format!(".{}.tmp", self.target.file_name()));
        fs::write(&tmp, self.file.serialize())?;
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    /// Forgets every change: saving then deletes the file, as `flatpak override --reset`
    /// does.
    pub fn clear(&mut self) {
        self.user = Context::default();
        self.file = KeyFile::default();
    }
}

// Input checks for entries the user types.

const XDG_DIRS: [&str; 13] = [
    "xdg-desktop",
    "xdg-documents",
    "xdg-download",
    "xdg-music",
    "xdg-pictures",
    "xdg-public-share",
    "xdg-templates",
    "xdg-videos",
    "xdg-config",
    "xdg-cache",
    "xdg-data",
    "xdg-state",
    "xdg-run",
];

fn clean_text(text: &str) -> bool {
    !text.is_empty() && !text.contains(';') && !text.chars().any(char::is_control)
}

fn no_parent_dirs(path: &str) -> bool {
    !path.split('/').any(|c| c == "..")
}

/// A filesystem entry as typed (`~/Games`, `/mnt/data:ro`, `xdg-download/x:create`),
/// normalized like flatpak stores it. Without a mode the path is read and write.
pub fn parse_path(text: &str) -> std::result::Result<(String, FsMode), String> {
    let text = text.trim();
    let (path, mode) = match text.rsplit_once(':') {
        Some((path, mode)) => (
            path,
            permissions::parse_mode(mode).ok_or_else(|| crate::fl!("core-parse-mode"))?,
        ),
        None => (text, FsMode::ReadWrite),
    };
    if !clean_text(path) || path.contains(':') {
        return Err(crate::fl!("core-parse-path-chars"));
    }
    if !no_parent_dirs(path) {
        return Err(crate::fl!("core-parse-path-parent"));
    }
    let head = path.split('/').next().unwrap_or_default();
    let valid = path.starts_with('/')
        || head == "~"
        || head == "home"
        || ["host", "host-os", "host-etc"].contains(&path)
        || XDG_DIRS.contains(&head);
    if !valid {
        return Err(crate::fl!("core-parse-path-form"));
    }
    Ok((normalize_path(path), mode))
}

/// A D-Bus name, or a prefix ending in `.*`.
pub fn parse_bus_name(text: &str) -> std::result::Result<String, String> {
    let name = text.trim();
    let elements: Vec<&str> = name.split('.').collect();
    let last = elements.len() - 1;
    let valid = name.len() <= 255
        && elements.len() >= 2
        && elements.iter().enumerate().all(|(i, e)| {
            (i == last && *e == "*")
                || (!e.is_empty()
                    && !e.starts_with(|c: char| c.is_ascii_digit())
                    && e.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        });
    if valid {
        Ok(name.to_string())
    } else {
        Err(crate::fl!("core-parse-bus-name"))
    }
}

/// `NAME=value` (an empty value is allowed).
pub fn parse_env(text: &str) -> std::result::Result<(String, String), String> {
    let (name, value) = text
        .trim()
        .split_once('=')
        .ok_or_else(|| crate::fl!("core-parse-env-form"))?;
    let valid_name = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid_name {
        return Err(crate::fl!("core-parse-env-name"));
    }
    if value.chars().any(char::is_control) {
        return Err(crate::fl!("core-parse-env-value"));
    }
    // A keyfile value loses its surrounding spaces when read back (by flatpak too), so the
    // value kept is the one that takes effect.
    Ok((name.to_string(), value.trim().to_string()))
}

/// A path relative to the sandbox's home (`.mozilla`, `Games/saves`).
pub fn parse_persistent(text: &str) -> std::result::Result<String, String> {
    let path = text.trim().trim_end_matches('/');
    if !clean_text(path) || path.starts_with('/') || path.starts_with('~') || !no_parent_dirs(path)
    {
        return Err(crate::fl!("core-parse-persistent"));
    }
    Ok(path.to_string())
}

// What an update adds.

/// Something an update grants that the installed version did not have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grant {
    Flag {
        flag: Flag,
        name: String,
    },
    /// A new path, or write access to one that was read-only.
    Path {
        path: String,
        old: Option<FsMode>,
        new: FsMode,
    },
    Bus {
        bus: Bus,
        name: String,
        old: BusPolicy,
        new: BusPolicy,
    },
}

impl Grant {
    pub fn label(&self) -> String {
        match self {
            Grant::Flag { flag, name } => {
                match flag.known().into_iter().find(|(known, _)| known == name) {
                    Some((_, label)) => {
                        crate::fl!("core-grant-named", label = label, name = name.as_str())
                    }
                    None => crate::fl!(
                        "core-grant-flag-other",
                        group = flag.title(),
                        name = name.as_str()
                    ),
                }
            }
            Grant::Path { path, old, new } => {
                let path = path_label(path);
                match (old, new) {
                    (Some(_), _) => crate::fl!("core-grant-path-write", path = path),
                    (None, FsMode::ReadOnly) => crate::fl!("core-grant-path-read", path = path),
                    (None, _) => crate::fl!("core-grant-path-read-write", path = path),
                }
            }
            Grant::Bus { bus, name, new, .. } => match bus {
                Bus::Session => {
                    crate::fl!(
                        "core-grant-bus-session",
                        name = name.as_str(),
                        policy = new.as_str()
                    )
                }
                Bus::System => {
                    crate::fl!(
                        "core-grant-bus-system",
                        name = name.as_str(),
                        policy = new.as_str()
                    )
                }
            },
        }
    }
}

fn writes(mode: FsMode) -> bool {
    mode != FsMode::ReadOnly
}

/// Where `host` reaches among absolute paths: the system's own directories are not in it.
const HOST_DIRS: [&str; 7] = [
    "/home",
    "/var/home",
    "/media",
    "/run/media",
    "/mnt",
    "/opt",
    "/srv",
];

/// Length of the part of `path` naming a folder flatpak hides even from apps that may read
/// what contains it: the user installation with its overrides, and other apps' data.
fn hidden_root(path: &str) -> Option<usize> {
    const XDG: &str = "xdg-data/flatpak";
    let ends = |end: usize| matches!(path.as_bytes().get(end), None | Some(b'/'));
    if path.starts_with(XDG) && ends(XDG.len()) {
        return Some(XDG.len());
    }
    ["/.local/share/flatpak", "/.var/app"]
        .iter()
        .find_map(|dir| {
            path.match_indices(dir)
                .map(|(at, _)| at + dir.len())
                .find(|&end| ends(end))
        })
}

/// The mode `p` already gives `path`: by its own entry, else the nearest one containing it.
fn access_to(p: &Permissions, path: &str) -> Option<FsMode> {
    let entry = |path: &str| {
        p.filesystems
            .iter()
            .find(|f| f.path == path)
            .map(|f| f.mode)
    };
    let hidden = hidden_root(path);
    let mut parent = Some(path);
    while let Some(dir) = parent {
        if hidden.is_some_and(|root| dir.len() < root) {
            return None;
        }
        if let Some(mode) = entry(dir) {
            return Some(mode);
        }
        parent = dir.rsplit_once('/').map(|(head, _)| head);
    }
    let head = path.split('/').next().unwrap_or_default();
    let in_home = head == "home" || (head != "xdg-run" && XDG_DIRS.contains(&head));
    let in_host = in_home
        || HOST_DIRS.iter().any(|dir| {
            path.strip_prefix(dir)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        });
    in_home
        .then(|| entry("home"))
        .flatten()
        .or_else(|| in_host.then(|| entry("host")).flatten())
}

/// What `new` grants beyond `old`.
pub fn new_grants(old: &Permissions, new: &Permissions) -> Vec<Grant> {
    let mut grants = Vec::new();
    let lists = [
        (Flag::Shared, &old.shared, &new.shared),
        (Flag::Sockets, &old.sockets, &new.sockets),
        (Flag::Devices, &old.devices, &new.devices),
        (Flag::Features, &old.features, &new.features),
    ];
    for (flag, before, after) in lists {
        grants.extend(
            after
                .iter()
                .filter(|name| !before.contains(name))
                .map(|name| Grant::Flag {
                    flag,
                    name: name.clone(),
                }),
        );
    }
    for fs in &new.filesystems {
        let old_mode = access_to(old, &fs.path);
        let wider = match old_mode {
            None => true,
            Some(before) => writes(fs.mode) && !writes(before),
        };
        if wider {
            grants.push(Grant::Path {
                path: fs.path.clone(),
                old: old_mode,
                new: fs.mode,
            });
        }
    }
    for (bus, before, after) in [
        (Bus::Session, &old.session_bus, &new.session_bus),
        (Bus::System, &old.system_bus, &new.system_bus),
    ] {
        for name in after {
            let old_policy = before
                .iter()
                .find(|b| b.name == name.name)
                .map_or(BusPolicy::None, |b| b.policy);
            if name.policy > old_policy {
                grants.push(Grant::Bus {
                    bus,
                    name: name.name.clone(),
                    old: old_policy,
                    new: name.policy,
                });
            }
        }
    }
    grants
}

/// What updating `installed` to a version with `new_metadata` would grant, overrides applied
/// to both sides.
pub fn update_grants(
    installations: &[Installation],
    installed: &InstalledRef,
    new_metadata: &str,
) -> Result<Vec<Grant>> {
    let layers = permissions::load_layers(installations, installed)?;
    Ok(new_grants(
        &layers.permissions(),
        &layers.with_metadata(new_metadata).permissions(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(text: &str) -> Context {
        Context::from_keyfile(&KeyFile::parse(text))
    }

    fn editor(base: &str, user: &str) -> (Editor, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "emporio-overrides-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join("overrides")).unwrap();
        if !user.is_empty() {
            fs::write(dir.join("overrides/org.x.App"), user).unwrap();
        }
        let editor = Editor::new(Target::App("org.x.App".into()), ctx(base), &dir).unwrap();
        (editor, dir)
    }

    const BASE: &str = "[Context]\nshared=network;ipc;\nsockets=x11;wayland;\nfilesystems=xdg-download;home:ro;\n\
                        [Session Bus Policy]\norg.freedesktop.Flatpak=talk\n[Environment]\nFOO=1\n";

    #[test]
    fn setting_back_to_the_default_drops_the_entry() {
        let (mut e, dir) = editor(BASE, "");
        e.set_flag(Flag::Shared, "network", false);
        assert_eq!(e.user.flag(Flag::Shared, "network"), Some(false));
        assert!(!e.effective().has_shared("network"));
        e.set_flag(Flag::Shared, "network", true);
        assert_eq!(e.user.flag(Flag::Shared, "network"), None);
        assert!(!e.changed());

        e.set_path("home", Some(FsMode::ReadWrite));
        e.set_path("home", Some(FsMode::ReadOnly));
        assert_eq!(e.user.path("home"), None);
        e.set_bus(Bus::Session, "org.freedesktop.Flatpak", BusPolicy::None);
        assert_eq!(
            e.user.bus(Bus::Session, "org.freedesktop.Flatpak"),
            Some(BusPolicy::None)
        );
        e.set_env("FOO", Some("1".into()));
        assert_eq!(e.user.env("FOO"), None);
        e.set_env("FOO", None);
        assert_eq!(e.user.env("FOO"), Some(None));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_round_trips_and_keeps_unknown_keys() {
        let user = "[Context]\nshared=!network;\nfoo=bar;\n[Extra]\nkeep=me\n";
        let (mut e, dir) = editor(BASE, user);
        assert_eq!(e.user.flag(Flag::Shared, "network"), Some(false));
        e.set_path("home/Games", Some(FsMode::Create));
        e.set_path("xdg-download", None);
        e.set_bus(Bus::System, "org.freedesktop.login1", BusPolicy::Talk);
        e.set_env("BAR", Some("a b".into()));
        e.set_env("FOO", None);
        e.set_persistent(".local/share/x", true);
        e.save().unwrap();

        let text = fs::read_to_string(dir.join("overrides/org.x.App")).unwrap();
        let file = KeyFile::parse(&text);
        assert_eq!(file.get("Context", "foo"), Some("bar;"));
        assert_eq!(file.get("Extra", "keep"), Some("me"));
        assert_eq!(file.get("Context", "shared"), Some("!network;"));
        assert_eq!(
            file.get("Context", "filesystems"),
            Some("~/Games:create;!xdg-download;")
        );
        assert_eq!(file.get("Context", "unset-environment"), Some("FOO;"));
        assert_eq!(file.get("Context", "persistent"), Some(".local/share/x;"));
        assert_eq!(
            file.get("System Bus Policy", "org.freedesktop.login1"),
            Some("talk")
        );
        assert_eq!(file.get("Environment", "BAR"), Some("a b"));
        assert_eq!(file.get("Environment", "FOO"), Some(""));
        // What was written reads back as the same layer.
        assert_eq!(Context::from_keyfile(&file), e.user);

        let p = e.effective();
        assert!(p.filesystems.iter().all(|f| f.path != "xdg-download"));
        assert!(
            p.filesystems
                .iter()
                .any(|f| f.path == "home/Games" && f.mode == FsMode::Create)
        );
        assert_eq!(p.environment, [("BAR".to_string(), "a b".to_string())]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_change_keeps_what_was_written_since_loading() {
        let (mut e, dir) = editor(BASE, "");
        let file = dir.join("overrides/org.x.App");
        fs::write(&file, "[Context]\ndevices=all;\n").unwrap();
        e.rewrite(|e| e.set_flag(Flag::Shared, "network", false))
            .unwrap();
        assert_eq!(e.user.flag(Flag::Devices, "all"), Some(true));
        let written = fs::read_to_string(&file).unwrap();
        assert!(written.contains("devices=all;") && written.contains("shared=!network;"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn access_through_a_parent_is_not_a_new_grant() {
        let perms = |list: &str| ctx(&format!("[Context]\nfilesystems={list}\n")).permissions();
        let old = perms("home:ro;");
        assert!(new_grants(&old, &perms("home:ro;home/Docs:ro;xdg-download:ro;")).is_empty());
        assert_eq!(
            new_grants(&old, &perms("home:ro;home/Docs;")),
            [Grant::Path {
                path: "home/Docs".into(),
                old: Some(FsMode::ReadOnly),
                new: FsMode::ReadWrite,
            }]
        );
        let host = perms("host;");
        assert!(new_grants(&host, &perms("host;xdg-download;/mnt/data;")).is_empty());
        assert_eq!(
            new_grants(&host, &perms("host;/usr/share;xdg-run/x;")).len(),
            2
        );
    }

    #[test]
    fn reset_and_emptied_files_are_deleted() {
        let (mut e, dir) = editor(BASE, "[Context]\nsockets=!x11;\n");
        let file = dir.join("overrides/org.x.App");
        e.set_flag(Flag::Sockets, "x11", true);
        e.save().unwrap();
        assert!(!file.exists());

        e.set_flag(Flag::Devices, "all", true);
        e.save().unwrap();
        assert!(file.exists());
        e.rewrite(Editor::clear).unwrap();
        assert!(!file.exists());
        assert!(!e.changed());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rows_show_defaults_values_and_changes() {
        let (mut e, dir) = editor(BASE, "");
        e.set_flag(Flag::Sockets, "x11", false);
        e.set_flag(Flag::Sockets, "custom-socket", true);
        let rows = e.flag_rows(Flag::Sockets);
        let x11 = rows.iter().find(|r| r.name == "x11").unwrap();
        assert!(x11.default && !x11.value && x11.changed);
        let pulse = rows.iter().find(|r| r.name == "pulseaudio").unwrap();
        assert!(!pulse.default && !pulse.value && !pulse.changed);
        let custom = rows.last().unwrap();
        assert_eq!(custom.name, "custom-socket");
        assert!(custom.label.is_none() && custom.value);

        let paths = e.path_rows();
        assert_eq!(paths[0].path, "host");
        let home = paths.iter().find(|r| r.path == "home").unwrap();
        assert_eq!(home.default, Some(FsMode::ReadOnly));
        assert!(
            paths
                .iter()
                .any(|r| r.path == "xdg-download" && r.label == "Downloads")
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_filesystem_reset_hides_the_base_paths() {
        let (mut e, dir) = editor(BASE, "[Context]\nfilesystems=!host:reset;\n");
        assert!(e.effective().filesystems.is_empty());
        // Granting back what the base had still has to be written.
        e.set_path("xdg-download", Some(FsMode::ReadWrite));
        assert_eq!(e.user.path("xdg-download"), Some(Some(FsMode::ReadWrite)));
        e.save().unwrap();
        let text = fs::read_to_string(dir.join("overrides/org.x.App")).unwrap();
        assert!(text.contains("filesystems=!host:reset;xdg-download;"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn typed_entries_are_checked() {
        assert_eq!(
            parse_path("~/Games:ro"),
            Ok(("home/Games".to_string(), FsMode::ReadOnly))
        );
        assert_eq!(
            parse_path("/mnt/data/"),
            Ok(("/mnt/data".to_string(), FsMode::ReadWrite))
        );
        assert_eq!(
            parse_path("xdg-config/foo:create"),
            Ok(("xdg-config/foo".to_string(), FsMode::Create))
        );
        assert!(parse_path("Games").is_err());
        assert!(parse_path("/a/../etc").is_err());
        assert!(parse_path("/a;b").is_err());
        assert!(parse_path("/a:wat").is_err());

        assert!(parse_bus_name("org.kde.StatusNotifierWatcher").is_ok());
        assert!(parse_bus_name("org.mpris.MediaPlayer2.*").is_ok());
        assert!(parse_bus_name("org").is_err());
        assert!(parse_bus_name("org.*.x").is_err());
        assert!(parse_bus_name("org.1x").is_err());

        assert_eq!(
            parse_env("GTK_THEME=Adwaita:dark"),
            Ok(("GTK_THEME".to_string(), "Adwaita:dark".to_string()))
        );
        assert_eq!(
            parse_env("EMPTY="),
            Ok(("EMPTY".to_string(), String::new()))
        );
        assert_eq!(
            parse_env("PADDED=  a b"),
            Ok(("PADDED".to_string(), "a b".to_string()))
        );
        assert!(parse_env("1X=a").is_err());
        assert!(parse_env("NOVALUE").is_err());

        assert_eq!(parse_persistent(".mozilla/"), Ok(".mozilla".to_string()));
        assert!(parse_persistent("/abs").is_err());
        assert!(parse_persistent("../x").is_err());
    }

    #[test]
    fn update_grants_and_restricting_them() {
        let old = ctx("[Context]\nshared=ipc;\nfilesystems=xdg-music:ro;\n[Session Bus Policy]\norg.a.B=see\n")
            .permissions();
        let new = ctx(
            "[Context]\nshared=ipc;network;\nfilesystems=xdg-music;home;\n\
             [Session Bus Policy]\norg.a.B=talk\norg.c.D=own\n",
        )
        .permissions();
        let grants = new_grants(&old, &new);
        assert_eq!(
            grants,
            [
                Grant::Flag {
                    flag: Flag::Shared,
                    name: "network".into()
                },
                Grant::Path {
                    path: "home".into(),
                    old: None,
                    new: FsMode::ReadWrite
                },
                Grant::Path {
                    path: "xdg-music".into(),
                    old: Some(FsMode::ReadOnly),
                    new: FsMode::ReadWrite
                },
                Grant::Bus {
                    bus: Bus::Session,
                    name: "org.a.B".into(),
                    old: BusPolicy::See,
                    new: BusPolicy::Talk
                },
                Grant::Bus {
                    bus: Bus::Session,
                    name: "org.c.D".into(),
                    old: BusPolicy::None,
                    new: BusPolicy::Own
                },
            ]
        );
        assert!(new_grants(&new, &old).is_empty());

        // Restricting on top of the new version gives back the old permissions.
        let (mut e, dir) = editor(
            "[Context]\nshared=ipc;network;\nfilesystems=xdg-music;home;\n\
             [Session Bus Policy]\norg.a.B=talk\norg.c.D=own\n",
            "",
        );
        e.restrict(&grants);
        let restricted = e.effective();
        assert!(new_grants(&old, &restricted).is_empty());
        assert_eq!(
            restricted.filesystems, old.filesystems,
            "music is back to read-only, home is gone"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn folders_flatpak_hides_are_not_covered_by_what_contains_them() {
        let grants = |old: &str, new: &str| {
            let read = |fs: &str| {
                permissions::from_metadata(&format!("[Context]\nfilesystems={fs};\n")).permissions
            };
            new_grants(&read(old), &read(new)).len()
        };
        for old in ["home", "host", "xdg-data"] {
            assert_eq!(grants(old, "xdg-data/flatpak/overrides:create"), 1, "{old}");
        }
        assert_eq!(grants("home", "~/.local/share/flatpak"), 1);
        assert_eq!(grants("host", "~/.var/app/org.other.App"), 1);
        assert_eq!(grants("host", "/home/me/.var/app"), 1);
        // Access inside the hidden folder covers what is below it.
        assert_eq!(grants("xdg-data/flatpak", "xdg-data/flatpak/overrides"), 0);
        // Only those folders, not names that start alike.
        assert_eq!(grants("xdg-data", "xdg-data/flatpak-builder"), 0);
        assert_eq!(grants("home", "~/.var/apps"), 0);
    }
}
