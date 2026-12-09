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
//! - [`provider`]: the result sets of GNOME Shell's search provider, from the catalog and blocklists.
//! - [`account`]: the Flathub account: sign-in, the session in the keyring, bookmarks (favorites).
//! - [`images`]: a disk cache for remote icons and screenshots.
//!
//! Every call here blocks; the frontend runs them on a background executor.

pub mod account;
pub mod addons;
pub mod appstream;
pub mod bundle;
pub mod config;
pub mod flathub;
pub mod flatpakref;
pub mod images;
pub mod install;
pub mod i18n;
pub mod keyfile;
pub mod model;
pub mod overrides;
pub mod permissions;
pub mod portal;
pub mod provider;
pub mod safety;
pub mod size;
pub mod transaction;

pub use model::*;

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
    /// accepts the stored session (it lasts 24 hours from the last request).
    Unauthorized,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Parse(e) => write!(f, "parse error: {e}"),
            Error::Http(e) => write!(f, "network error: {e}"),
            Error::Flatpak(e) => write!(f, "flatpak: {e}"),
            Error::Auth(e) => write!(f, "{e}"),
            Error::Unauthorized => write!(f, "not signed in to Flathub, or the session expired"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
