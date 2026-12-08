//! Sandbox permissions: the `[Context]` of an app's `metadata`, merged with the user's and
//! the system's overrides, or the same data as Flathub publishes it for apps not installed.
//!
//! Semantics follow `flatpak_context_merge`: list entries prefixed with `!` take away what
//! an earlier layer granted, a later bus policy replaces an earlier one, a `!host:reset`
//! filesystem entry forgets every earlier filesystem.

use std::collections::BTreeMap;
use std::fs;

use serde::Deserialize;

use crate::addons::ExtensionPoint;
use crate::keyfile::KeyFile;
use crate::{Error, Installation, InstalledRef, Result, Scope};

/// How much of a path an app gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsMode {
    ReadOnly,
    ReadWrite,
    /// Read/write, and the directory is created when missing.
    Create,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filesystem {
    /// `host`, `home`, `xdg-download`, `/mnt/data`, `home/.ssh`, ... (`~` is spelled `home`).
    pub path: String,
    pub mode: FsMode,
}

/// What an app may do with a D-Bus name. Later variants include the earlier ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BusPolicy {
    None,
    See,
    Talk,
    Own,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusName {
    pub name: String,
    pub policy: BusPolicy,
}

/// Everything an app is granted, after merging; only what is allowed is listed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Permissions {
    /// `network`, `ipc`
    pub shared: Vec<String>,
    /// `x11`, `fallback-x11`, `wayland`, `pulseaudio`, `session-bus`, `ssh-auth`, ...
    pub sockets: Vec<String>,
    /// `all`, `dri`, `kvm`, `usb`, ...
    pub devices: Vec<String>,
    /// `devel`, `multiarch`, `bluetooth`, `canbus`, ...
    pub features: Vec<String>,
    pub filesystems: Vec<Filesystem>,
    pub session_bus: Vec<BusName>,
    pub system_bus: Vec<BusName>,
    /// Home-relative paths that persist in the sandbox's home.
    pub persistent: Vec<String>,
    /// An override file changed something.
    pub overridden: bool,
}

impl Permissions {
    pub fn has_shared(&self, name: &str) -> bool {
        self.shared.iter().any(|s| s == name)
    }

    pub fn has_socket(&self, name: &str) -> bool {
        self.sockets.iter().any(|s| s == name)
    }

    pub fn has_device(&self, name: &str) -> bool {
        self.devices.iter().any(|s| s == name)
    }

    pub fn has_feature(&self, name: &str) -> bool {
        self.features.iter().any(|s| s == name)
    }

    /// Whether the app opens X11 windows: `x11`, or `fallback-x11` when there is no Wayland.
    pub fn uses_x11(&self) -> bool {
        self.has_socket("x11") || (self.has_socket("fallback-x11") && !self.has_socket("wayland"))
    }

    /// True when nothing is granted at all.
    pub fn is_empty(&self) -> bool {
        self.shared.is_empty()
            && self.sockets.is_empty()
            && self.devices.is_empty()
            && self.features.is_empty()
            && self.filesystems.is_empty()
            && self.session_bus.is_empty()
            && self.system_bus.is_empty()
            && self.persistent.is_empty()
    }
}

/// One layer of permissions, before merging. Maps keep denied entries (`false`, `None`) so
/// that a later layer can take away what an earlier one granted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    shared: BTreeMap<String, bool>,
    sockets: BTreeMap<String, bool>,
    devices: BTreeMap<String, bool>,
    features: BTreeMap<String, bool>,
    persistent: BTreeMap<String, bool>,
    filesystems: BTreeMap<String, Option<FsMode>>,
    reset_filesystems: bool,
    session_bus: BTreeMap<String, BusPolicy>,
    system_bus: BTreeMap<String, BusPolicy>,
}

/// `a;!b;c` as `(a, true), (b, false), (c, true)`.
fn flags(value: &str) -> impl Iterator<Item = (&str, bool)> {
    value
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.strip_prefix('!').map_or((s, true), |name| (name, false)))
}

fn set_flag(map: &mut BTreeMap<String, bool>, entry: &str) {
    let entry = entry.trim();
    if entry.is_empty() {
        return;
    }
    let (name, on) = entry
        .strip_prefix('!')
        .map_or((entry, true), |name| (name, false));
    map.insert(name.to_string(), on);
}

/// `~`, `~/x`, `/x/`, `xdg-download/` as flatpak spells them internally.
fn normalize_path(path: &str) -> String {
    let path = match path.strip_prefix('~') {
        Some("") => "home".to_string(),
        Some(rest) if rest.starts_with('/') => format!("home{rest}"),
        _ => path.to_string(),
    };
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() && path.starts_with('/') {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_mode(mode: &str) -> Option<FsMode> {
    match mode {
        "ro" => Some(FsMode::ReadOnly),
        "rw" => Some(FsMode::ReadWrite),
        "create" => Some(FsMode::Create),
        _ => None,
    }
}

impl Context {
    /// Adds one `filesystems` entry: `path`, `path:ro|rw|create`, `!path`, `!host:reset`.
    fn set_filesystem(&mut self, entry: &str) {
        let entry = entry.trim();
        if let Some(negated) = entry.strip_prefix('!') {
            if negated == "host:reset" {
                self.reset_filesystems = true;
                self.filesystems.clear();
                return;
            }
            let path = negated
                .rsplit_once(':')
                .filter(|(_, m)| parse_mode(m).is_some())
                .map_or(negated, |(p, _)| p);
            self.filesystems.insert(normalize_path(path), None);
            return;
        }
        let (path, mode) = match entry.rsplit_once(':') {
            Some((path, mode)) if parse_mode(mode).is_some() => (path, parse_mode(mode)),
            _ => (entry, None),
        };
        if path.is_empty() {
            return;
        }
        self.filesystems.insert(
            normalize_path(path),
            Some(mode.unwrap_or(FsMode::ReadWrite)),
        );
    }

    fn set_bus(map: &mut BTreeMap<String, BusPolicy>, name: &str, policy: &str) {
        let policy = match policy.trim() {
            "none" => BusPolicy::None,
            "see" => BusPolicy::See,
            "talk" => BusPolicy::Talk,
            "own" => BusPolicy::Own,
            _ => return,
        };
        if !name.trim().is_empty() {
            map.insert(name.trim().to_string(), policy);
        }
    }

    /// The `[Context]`, `[Session Bus Policy]` and `[System Bus Policy]` groups of a metadata
    /// or override file.
    pub fn from_keyfile(file: &KeyFile) -> Context {
        let mut ctx = Context::default();
        for (group, keys) in &file.groups {
            for (key, value) in keys {
                match (group.as_str(), key.as_str()) {
                    ("Context", "shared") => {
                        flags(value).for_each(|(n, on)| _ = ctx.shared.insert(n.into(), on))
                    }
                    ("Context", "sockets") => {
                        flags(value).for_each(|(n, on)| _ = ctx.sockets.insert(n.into(), on))
                    }
                    ("Context", "devices") => {
                        flags(value).for_each(|(n, on)| _ = ctx.devices.insert(n.into(), on))
                    }
                    ("Context", "features") => {
                        flags(value).for_each(|(n, on)| _ = ctx.features.insert(n.into(), on))
                    }
                    ("Context", "persistent") => {
                        flags(value).for_each(|(n, on)| _ = ctx.persistent.insert(n.into(), on))
                    }
                    ("Context", "filesystems") => {
                        value.split(';').for_each(|e| ctx.set_filesystem(e))
                    }
                    ("Session Bus Policy", name) => {
                        Self::set_bus(&mut ctx.session_bus, name, value)
                    }
                    ("System Bus Policy", name) => Self::set_bus(&mut ctx.system_bus, name, value),
                    _ => {}
                }
            }
        }
        ctx
    }

    /// Layers `other` on top of `self`.
    pub fn merge(&mut self, other: &Context) {
        let lists = [
            (&mut self.shared, &other.shared),
            (&mut self.sockets, &other.sockets),
            (&mut self.devices, &other.devices),
            (&mut self.features, &other.features),
            (&mut self.persistent, &other.persistent),
        ];
        for (mine, theirs) in lists {
            mine.extend(theirs.iter().map(|(k, v)| (k.clone(), *v)));
        }
        if other.reset_filesystems {
            self.filesystems.clear();
        }
        self.filesystems
            .extend(other.filesystems.iter().map(|(k, v)| (k.clone(), *v)));
        self.session_bus
            .extend(other.session_bus.iter().map(|(k, v)| (k.clone(), *v)));
        self.system_bus
            .extend(other.system_bus.iter().map(|(k, v)| (k.clone(), *v)));
    }

    /// What is allowed after merging, sorted.
    pub fn permissions(&self) -> Permissions {
        let on = |map: &BTreeMap<String, bool>| {
            map.iter()
                .filter(|(_, on)| **on)
                .map(|(k, _)| k.clone())
                .collect()
        };
        let bus = |map: &BTreeMap<String, BusPolicy>| {
            map.iter()
                .filter(|(_, policy)| **policy != BusPolicy::None)
                .map(|(name, policy)| BusName {
                    name: name.clone(),
                    policy: *policy,
                })
                .collect()
        };
        Permissions {
            shared: on(&self.shared),
            sockets: on(&self.sockets),
            devices: on(&self.devices),
            features: on(&self.features),
            filesystems: self
                .filesystems
                .iter()
                .filter_map(|(path, mode)| {
                    Some(Filesystem {
                        path: path.clone(),
                        mode: (*mode)?,
                    })
                })
                .collect(),
            session_bus: bus(&self.session_bus),
            system_bus: bus(&self.system_bus),
            persistent: on(&self.persistent),
            overridden: false,
        }
    }
}

/// The `permissions` object of Flathub's `/summary/{id}`: every list may be `null`, and
/// the bus policies are `{"talk": [names], "own": [names]}`.
#[derive(Debug, Default, Deserialize)]
pub struct FlathubPermissions {
    shared: Option<Vec<String>>,
    sockets: Option<Vec<String>>,
    devices: Option<Vec<String>>,
    features: Option<Vec<String>>,
    filesystems: Option<Vec<String>>,
    persistent: Option<Vec<String>>,
    #[serde(rename = "session-bus")]
    session_bus: Option<BTreeMap<String, Option<Vec<String>>>>,
    #[serde(rename = "system-bus")]
    system_bus: Option<BTreeMap<String, Option<Vec<String>>>>,
}

impl From<FlathubPermissions> for Permissions {
    fn from(json: FlathubPermissions) -> Permissions {
        let mut ctx = Context::default();
        let lists = [
            (&mut ctx.shared, json.shared),
            (&mut ctx.sockets, json.sockets),
            (&mut ctx.devices, json.devices),
            (&mut ctx.features, json.features),
            (&mut ctx.persistent, json.persistent),
        ];
        for (map, items) in lists {
            items
                .unwrap_or_default()
                .iter()
                .for_each(|item| set_flag(map, item));
        }
        json.filesystems
            .unwrap_or_default()
            .iter()
            .for_each(|e| ctx.set_filesystem(e));
        for (map, policies) in [
            (&mut ctx.session_bus, json.session_bus),
            (&mut ctx.system_bus, json.system_bus),
        ] {
            for (policy, names) in policies.unwrap_or_default() {
                for name in names.unwrap_or_default() {
                    Context::set_bus(map, &name, &policy);
                }
            }
        }
        ctx.permissions()
    }
}

/// What the installation knows about an installed app: its permissions, and the extension
/// points it declares (for choosing which add-on branch fits).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstalledMetadata {
    pub permissions: Permissions,
    pub extensions: Vec<ExtensionPoint>,
}

/// Reads `active/metadata` of `installed` and layers the system overrides, then the user's
/// (`overrides/global`, then `overrides/<id>` of each).
pub fn load_installed(
    installations: &[Installation],
    installed: &InstalledRef,
) -> Result<InstalledMetadata> {
    let own = installations
        .iter()
        .find(|i| i.scope == installed.scope)
        .ok_or_else(|| Error::Parse(format!("no {:?} installation", installed.scope)))?;
    let kind = match installed.kind {
        crate::RefKind::App => "app",
        crate::RefKind::Runtime => "runtime",
    };
    let metadata = own
        .path
        .join(kind)
        .join(&installed.id)
        .join(&installed.arch)
        .join(&installed.branch)
        .join("active/metadata");
    let keyfile = KeyFile::parse(&fs::read_to_string(metadata)?);
    let mut context = Context::from_keyfile(&keyfile);

    let mut overridden = false;
    for scope in [Scope::System, Scope::User] {
        let Some(installation) = installations.iter().find(|i| i.scope == scope) else {
            continue;
        };
        for name in ["global", installed.id.as_str()] {
            let Ok(text) = fs::read_to_string(installation.path.join("overrides").join(name))
            else {
                continue;
            };
            let layer = Context::from_keyfile(&KeyFile::parse(&text));
            overridden |= layer != Context::default();
            context.merge(&layer);
        }
    }
    let mut permissions = context.permissions();
    permissions.overridden = overridden;
    Ok(InstalledMetadata {
        permissions,
        extensions: ExtensionPoint::from_keyfile(&keyfile),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    const BUILDER: &str = "\
[Application]
name=org.flatpak.Builder
runtime=org.freedesktop.Sdk/x86_64/25.08

[Context]
shared=network;
features=devel;
filesystems=/var/lib/flatpak;host;xdg-data/flatpak;

[Session Bus Policy]
org.freedesktop.Flatpak=talk

[Environment]
GIT_CONFIG_NOSYSTEM=1

[Extension org.flatpak.Builder.Debug]
directory=lib/debug
";

    fn ctx(text: &str) -> Context {
        Context::from_keyfile(&KeyFile::parse(text))
    }

    #[test]
    fn parses_context_and_bus_policy() {
        let p = ctx(BUILDER).permissions();
        assert_eq!(p.shared, ["network"]);
        assert_eq!(p.features, ["devel"]);
        assert!(p.sockets.is_empty() && p.devices.is_empty());
        let fs: Vec<_> = p
            .filesystems
            .iter()
            .map(|f| (f.path.as_str(), f.mode))
            .collect();
        assert_eq!(
            fs,
            [
                ("/var/lib/flatpak", FsMode::ReadWrite),
                ("host", FsMode::ReadWrite),
                ("xdg-data/flatpak", FsMode::ReadWrite)
            ]
        );
        assert_eq!(
            p.session_bus,
            [BusName {
                name: "org.freedesktop.Flatpak".into(),
                policy: BusPolicy::Talk
            }]
        );
        assert!(p.system_bus.is_empty());
    }

    #[test]
    fn filesystem_modes_and_normalization() {
        let p = ctx(
            "[Context]\nfilesystems=~/Docs:ro;xdg-download:create;/srv/;~;!xdg-music;/mnt:rw;\n",
        )
        .permissions();
        let fs: Vec<_> = p
            .filesystems
            .iter()
            .map(|f| (f.path.as_str(), f.mode))
            .collect();
        assert_eq!(
            fs,
            [
                ("/mnt", FsMode::ReadWrite),
                ("/srv", FsMode::ReadWrite),
                ("home", FsMode::ReadWrite),
                ("home/Docs", FsMode::ReadOnly),
                ("xdg-download", FsMode::Create),
            ]
        );
    }

    #[test]
    fn overrides_take_away_and_add() {
        let mut base = ctx(BUILDER);
        base.merge(&ctx(
            "[Context]\nshared=!network;ipc;\nsockets=wayland;\nfilesystems=!host;xdg-config/gtk-3.0:ro;\n\
             [Session Bus Policy]\norg.freedesktop.Flatpak=none\norg.gnome.Shell=see\n",
        ));
        let p = base.permissions();
        assert_eq!(p.shared, ["ipc"]);
        assert_eq!(p.sockets, ["wayland"]);
        let paths: Vec<_> = p.filesystems.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            ["/var/lib/flatpak", "xdg-config/gtk-3.0", "xdg-data/flatpak"]
        );
        // `none` removes the policy, a new name is added.
        assert_eq!(
            p.session_bus,
            [BusName {
                name: "org.gnome.Shell".into(),
                policy: BusPolicy::See
            }]
        );
    }

    #[test]
    fn later_layer_wins_and_reset_clears_filesystems() {
        let mut base =
            ctx("[Context]\nfilesystems=home;xdg-music:ro;\n[Session Bus Policy]\norg.x.Y=own\n");
        base.merge(&ctx(
            "[Context]\nfilesystems=xdg-music:rw;\n[Session Bus Policy]\norg.x.Y=talk\n",
        ));
        let p = base.permissions();
        assert_eq!(
            p.filesystems
                .iter()
                .find(|f| f.path == "xdg-music")
                .unwrap()
                .mode,
            FsMode::ReadWrite
        );
        assert_eq!(p.session_bus[0].policy, BusPolicy::Talk);

        base.merge(&ctx("[Context]\nfilesystems=!host:reset;xdg-download;\n"));
        let paths: Vec<_> = base
            .permissions()
            .filesystems
            .into_iter()
            .map(|f| f.path)
            .collect();
        assert_eq!(paths, ["xdg-download"]);
    }

    #[test]
    fn x11_only_when_no_wayland_fallback() {
        let fallback = ctx("[Context]\nsockets=fallback-x11;wayland;\n").permissions();
        assert!(!fallback.uses_x11());
        let no_wayland = ctx("[Context]\nsockets=fallback-x11;\n").permissions();
        assert!(no_wayland.uses_x11());
        let plain = ctx("[Context]\nsockets=x11;wayland;\n").permissions();
        assert!(plain.uses_x11());
    }

    #[test]
    fn flathub_json_matches_keyfile() {
        let json: FlathubPermissions = serde_json::from_value(serde_json::json!({
            "shared": ["ipc", "network"],
            "sockets": null,
            "devices": ["all"],
            "filesystems": ["xdg-config/GIMP:create", "/tmp", "host:ro"],
            "session-bus": {"talk": ["org.gtk.vfs.*"], "own": ["org.x.*"], "none": null}
        }))
        .unwrap();
        let p = Permissions::from(json);
        assert_eq!(p.shared, ["ipc", "network"]);
        assert!(p.sockets.is_empty());
        assert_eq!(p.devices, ["all"]);
        assert_eq!(
            p.filesystems[0],
            Filesystem {
                path: "/tmp".into(),
                mode: FsMode::ReadWrite
            }
        );
        assert_eq!(
            p.filesystems[1],
            Filesystem {
                path: "host".into(),
                mode: FsMode::ReadOnly
            }
        );
        assert_eq!(
            p.filesystems[2],
            Filesystem {
                path: "xdg-config/GIMP".into(),
                mode: FsMode::Create
            }
        );
        assert_eq!(
            p.session_bus,
            [
                BusName {
                    name: "org.gtk.vfs.*".into(),
                    policy: BusPolicy::Talk
                },
                BusName {
                    name: "org.x.*".into(),
                    policy: BusPolicy::Own
                }
            ]
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("emporio-perm-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// System install with the app, a system override for it, and a user global override.
    #[test]
    fn installed_app_merges_system_and_user_overrides() {
        let root = scratch("installed");
        let (system, user) = (root.join("system"), root.join("user"));
        let branch = system.join("app/org.flatpak.Builder/x86_64/stable");
        fs::create_dir_all(branch.join("abc")).unwrap();
        symlink("abc", branch.join("active")).unwrap();
        fs::write(branch.join("abc/metadata"), BUILDER).unwrap();
        fs::create_dir_all(system.join("overrides")).unwrap();
        fs::write(
            system.join("overrides/org.flatpak.Builder"),
            "[Context]\nsockets=wayland;\n",
        )
        .unwrap();
        fs::create_dir_all(user.join("overrides")).unwrap();
        fs::write(
            user.join("overrides/global"),
            "[Context]\nfilesystems=xdg-config/gtk-3.0:ro;\nshared=!network;\n",
        )
        .unwrap();

        let installations = [
            Installation {
                scope: Scope::User,
                path: user,
            },
            Installation {
                scope: Scope::System,
                path: system,
            },
        ];
        let app = InstalledRef {
            scope: Scope::System,
            kind: crate::RefKind::App,
            id: "org.flatpak.Builder".into(),
            arch: "x86_64".into(),
            branch: "stable".into(),
            origin: "flathub".into(),
            commit: "abc".into(),
            runtime: None,
            installed_size: None,
        };
        let meta = load_installed(&installations, &app).unwrap();
        let p = &meta.permissions;
        assert!(p.overridden);
        assert_eq!(p.sockets, ["wayland"]);
        assert!(p.shared.is_empty(), "the user override removed the network");
        assert!(
            p.filesystems
                .iter()
                .any(|f| f.path == "xdg-config/gtk-3.0" && f.mode == FsMode::ReadOnly)
        );
        assert!(p.filesystems.iter().any(|f| f.path == "host"));
        assert_eq!(meta.extensions.len(), 1);
        assert_eq!(meta.extensions[0].name, "org.flatpak.Builder.Debug");

        // Without any override file nothing is flagged.
        fs::remove_file(installations[1].path.join("overrides/org.flatpak.Builder")).unwrap();
        fs::remove_file(installations[0].path.join("overrides/global")).unwrap();
        assert!(
            !load_installed(&installations, &app)
                .unwrap()
                .permissions
                .overridden
        );
        fs::remove_dir_all(root).unwrap();
    }
}
