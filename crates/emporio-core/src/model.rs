//! Plain data shared by the backend modules and the frontend.

use std::path::PathBuf;

/// Which Flatpak installation a ref, remote or operation belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// `~/.local/share/flatpak`, `flatpak --user`.
    User,
    /// `/var/lib/flatpak`, `flatpak --system` (polkit asks for authorization).
    System,
}

/// One installation directory that exists on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    pub scope: Scope,
    pub path: PathBuf,
}

/// A remote configured in an installation's `repo/config`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub scope: Scope,
    /// `flathub`
    pub name: String,
    /// `xa.title`, e.g. "Flathub".
    pub title: Option<String>,
    pub url: String,
    /// `xa.disable` / `xa.noenumerate` remotes are skipped by the catalog.
    pub enabled: bool,
    /// `xa.disable`: switched off by the user (`flatpak remote-modify --disable`).
    pub disabled: bool,
    /// `xa.prio` (`flatpak remote-modify --prio`): of two remotes offering an app, the higher
    /// one is the default source. [`DEFAULT_PRIORITY`] when the remote sets none.
    pub priority: i32,
}

/// The priority of a remote that sets no `xa.prio`, as in libflatpak.
pub const DEFAULT_PRIORITY: i32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefKind {
    App,
    Runtime,
}

/// A deployed ref, read from `<installation>/{app,runtime}/<id>/<arch>/<branch>/active`.
#[derive(Clone, Debug)]
pub struct InstalledRef {
    pub scope: Scope,
    pub kind: RefKind,
    pub id: String,
    pub arch: String,
    pub branch: String,
    /// Remote it was installed from: `active/deploy` is the GVariant `(ssasta{sv})` whose
    /// first member, the origin, is the NUL-terminated string at offset 0. Empty when unknown.
    pub origin: String,
    /// Commit checksum: the `active` symlink target.
    pub commit: String,
    /// `[Application] runtime=` from `active/metadata`, for apps.
    pub runtime: Option<String>,
    /// Bytes on disk of `active/files`, when computed.
    pub installed_size: Option<u64>,
}

/// Which ref something is about: an id on a branch in one installation. A part that is `None`
/// stands for every value, so a key can also mean "any copy of this id".
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RefKey {
    pub scope: Option<Scope>,
    pub id: String,
    pub branch: Option<String>,
}

impl RefKey {
    pub fn new(scope: Scope, id: &str, branch: &str) -> RefKey {
        RefKey {
            scope: Some(scope),
            id: id.to_string(),
            branch: Some(branch.to_string()),
        }
    }

    /// Every copy of `id`, in any installation and on any branch.
    pub fn any(id: &str) -> RefKey {
        RefKey {
            scope: None,
            id: id.to_string(),
            branch: None,
        }
    }

    /// Whether `scope`, `id` and `branch` are what this key names. An unknown `branch`
    /// (a file install does not say) could be any.
    pub fn matches(&self, scope: Scope, id: &str, branch: Option<&str>) -> bool {
        self.id == id
            && self.scope.is_none_or(|s| s == scope)
            && match (self.branch.as_deref(), branch) {
                (Some(wanted), Some(branch)) => wanted == branch,
                _ => true,
            }
    }
}

impl InstalledRef {
    /// Whether this is an app the key names.
    pub fn is(&self, key: &RefKey) -> bool {
        self.kind == RefKind::App && key.matches(self.scope, &self.id, Some(&self.branch))
    }

    /// `app/org.gimp.GIMP/x86_64/stable`
    pub fn flatpak_ref(&self) -> String {
        let kind = match self.kind {
            RefKind::App => "app",
            RefKind::Runtime => "runtime",
        };
        format!("{kind}/{}/{}/{}", self.id, self.arch, self.branch)
    }
}

/// A paragraph-level block of an appstream `<description>`.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(String),
    List { ordered: bool, items: Vec<String> },
}

/// Where an icon comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    /// Cached file, e.g. `appstream/flathub/x86_64/active/icons/128x128/org.gimp.GIMP.png`.
    Local(PathBuf),
    /// URL to fetch through [`crate::images::ImageCache`].
    Remote(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screenshot {
    pub caption: Option<String>,
    /// Largest `source`/`image` URL.
    pub full: String,
    /// Smallest thumbnail at least 224px wide, if any.
    pub thumbnail: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// Unix seconds.
    pub timestamp: Option<i64>,
    pub description: Vec<Block>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlKind {
    Homepage,
    BugTracker,
    Donation,
    Help,
    Translate,
    VcsBrowser,
    Contact,
    Other,
}

/// The age an app's OARS content rating asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct AgeRating {
    /// Years.
    pub minimum_age: u32,
    /// "Early Childhood", "Teen", ...
    pub label: Option<String>,
    /// Content categories rated above "none".
    pub flags: usize,
}

/// One catalog entry: an appstream `desktop-application` (or console app) component.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// Appstream id without a trailing `.desktop`, e.g. `org.gimp.GIMP`.
    pub id: String,
    pub name: String,
    pub summary: String,
    pub description: Vec<Block>,
    /// `<developer><name>` or `<developer_name>`.
    pub developer: Option<String>,
    pub license: Option<String>,
    pub categories: Vec<String>,
    pub keywords: Vec<String>,
    pub icon: Option<Icon>,
    pub screenshots: Vec<Screenshot>,
    /// Newest first.
    pub releases: Vec<Release>,
    pub urls: Vec<(UrlKind, String)>,
    /// `<bundle type="flatpak">`: `app/org.gimp.GIMP/x86_64/stable`.
    pub bundle: Option<String>,
    /// `<bundle runtime="…">`.
    pub runtime: Option<String>,
    /// Remote whose appstream (or the Flathub API) supplied this entry.
    pub remote: String,
    /// The installation of that remote; `None` for an entry from no remote of ours.
    pub scope: Option<Scope>,
    /// `flathub::verification::verified` custom key.
    pub verified: bool,
    /// Set when the app or its runtime is end-of-life, with the reason.
    pub eol: Option<String>,
    /// The age its `<content_rating>` asks for, when the entry has one.
    pub age_rating: Option<AgeRating>,
    /// `<launchable type="desktop-id">`: the desktop file that starts the app. For an app of
    /// the operating system ([`App::system`]) it names the file in `/usr/share/applications`.
    pub launchable: Option<String>,
    /// Ships with the operating system image rather than from a Flatpak remote: always
    /// installed, never removable, updated with the OS (see [`crate::system_apps`]).
    pub system: bool,
}

impl App {
    /// The ref this entry stands for.
    /// Its branch in the installation of the remote that lists it (any installation for an
    /// entry from no remote of ours, Flathub's API say).
    pub fn ref_key(&self) -> RefKey {
        RefKey {
            scope: self.scope,
            id: self.id.clone(),
            branch: Some(self.branch().to_string()),
        }
    }

    /// Branch from [`App::bundle`], defaulting to `stable`.
    pub fn branch(&self) -> &str {
        self.bundle
            .as_deref()
            .and_then(|b| b.split('/').nth(3))
            .unwrap_or("stable")
    }
}

/// An installed ref with a newer commit on its remote.
#[derive(Clone, Debug)]
pub struct Update {
    pub scope: Scope,
    pub kind: RefKind,
    pub id: String,
    pub arch: String,
    pub branch: String,
    pub remote: String,
    /// Download size in bytes, when `flatpak` reports it.
    pub download_size: Option<u64>,
}
