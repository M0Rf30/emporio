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
}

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

impl InstalledRef {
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
    /// `flathub::verification::verified` custom key.
    pub verified: bool,
    /// Set when the app or its runtime is end-of-life, with the reason.
    pub eol: Option<String>,
}

impl App {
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
