//! emporio-core: everything emporio knows about Flatpak, with no UI types.
//!
//! - [`install`]: the user and system installations, their remotes and installed refs,
//!   read straight from disk (`repo/config`, `app/`, `runtime/`).
//! - [`appstream`]: the catalog, parsed from each remote's cached
//!   `appstream/<remote>/<arch>/active/appstream.xml.gz`, plus search.
//! - [`flathub`]: the Flathub web API (collections, search, per-app appstream, summary).
//! - [`permissions`], [`safety`]: sandbox permissions (installed metadata plus overrides, or Flathub's
//!   summary) and their safety rating; [`addons`]: appstream add-ons and extension points.
//! - [`overrides`]: editing the user's override files, and what an update would grant;
//!   [`portal`]: the portal permissions xdg-desktop-portal stores per app.
//! - [`transaction`]: install, update and uninstall through the `flatpak` CLI, with progress
//!   parsed from its non-tty output.
//! - [`config`]: distributor configuration in Bazaar's formats (blocklists, curated page,
//!   EOL overrides) and file watching.
//! - [`flatpakref`]: `.flatpakref` files and the URIs (`flatpak+https:`, paths) that name them.
//! - [`bundle`]: `.flatpak` single-file bundles: the app's id, branch, appstream data and metadata
//!   read from the file's header.
//! - [`preinstall`]: the distributor's list of apps to install (`*.preinstall` files), and which are missing.
//! - [`provider`]: the result sets of GNOME Shell's search provider, from the catalog and blocklists.
//! - [`account`]: the Flathub account: sign-in, the session in the keyring, bookmarks (favorites).
//! - [`sysupdate`]: OS updates through systemd-sysupdate's D-Bus API (`org.freedesktop.sysupdate1`),
//!   plus the `os-release` identity of the running system.
//! - [`rpmostree`]: OS updates through the `rpm-ostree` command.
//! - [`login`]: restarting and shutting down through logind.
//! - [`extensions`]: the system and configuration extension images, their merge state and
//!   switching the ones added by hand.
//! - [`fwupd`]: firmware updates through fwupd's D-Bus API (`org.freedesktop.fwupd`): devices,
//!   releases, remotes, history and the host security (HSI) attributes.
//! - [`system_apps`]: the apps that ship with the OS image, from the system's appstream data and
//!   desktop files, and starting them through the host.
//! - [`mime`]: default applications for file types and URL schemes (`mimeapps.list`), and what
//!   an installed app can open.
//! - [`images`]: a disk cache for remote icons and screenshots.
//! - [`odrs`]: ratings and reviews from the Open Desktop Ratings Service, as GNOME Software
//!   reads and writes them.
//!
//! Every call here blocks; the frontend runs them on a background executor.

pub mod account;
pub mod addons;
pub mod appstream;
pub mod autostart;
pub mod bundle;
pub mod config;
pub mod content_rating;
pub mod extensions;
pub mod flathub;
pub mod flatpakref;
pub mod fwupd;
pub mod i18n;
pub mod images;
pub mod install;
pub mod keyfile;
pub mod login;
pub mod mime;
pub mod model;
pub mod odrs;
pub mod overrides;
pub mod permissions;
pub mod portal;
pub mod prefs;
pub mod preinstall;
pub mod provider;
pub mod refresh;
pub mod remote_info;
pub mod rpmostree;
pub mod safety;
pub mod size;
pub mod system_apps;
pub mod sysupdate;
pub mod transaction;

pub use model::*;

/// `bytes` in lowercase hex, as checksums are written.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// Every fallible call in this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// Malformed appstream XML, keyfile or API JSON.
    Parse(String),
    /// HTTP failure talking to Flathub or fetching an image.
    Http(String),
    /// The `flatpak` CLI failed; carries its last error line.
    Flatpak(String),
    /// Flathub refused or could not finish a sign-in; carries a message for the user.
    Auth(String),
    /// A call that needs a Flathub session was made without one, or Flathub no longer
    /// accepts the stored session (it lasts 24 hours from the sign-in).
    Unauthorized,
    /// The system bus, systemd-sysupdated, systemd or rpm-ostree failed a request; carries
    /// a message for the user.
    SysUpdate(String),
    /// The system bus or fwupd failed a request; carries a message for the user.
    Firmware(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Parse(e) => write!(f, "{}", crate::fl!("core-error-parse", detail = e.as_str())),
            Error::Http(e) => write!(
                f,
                "{}",
                crate::fl!("core-error-network", detail = e.as_str())
            ),
            Error::Flatpak(e) => write!(
                f,
                "{}",
                crate::fl!("core-error-flatpak", detail = e.as_str())
            ),
            Error::Auth(e) => write!(f, "{e}"),
            Error::Unauthorized => write!(f, "{}", crate::fl!("core-error-unauthorized")),
            Error::SysUpdate(e) => write!(
                f,
                "{}",
                crate::fl!("core-error-sysupdate", detail = e.as_str())
            ),
            Error::Firmware(e) => write!(
                f,
                "{}",
                crate::fl!("core-error-firmware", detail = e.as_str())
            ),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
