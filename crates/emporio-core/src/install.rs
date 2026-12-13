//! Installations, remotes and installed refs, read from disk.

use std::fs;
use std::path::{Path, PathBuf};

use crate::appstream::Catalog;
use crate::keyfile::KeyFile;
use crate::{
    App, DEFAULT_PRIORITY, Icon, Installation, InstalledRef, RefKind, Remote, Result, Scope,
};

const FLATPAK_INFO: &str = ".flatpak-info";
const SYSTEM_DIR: &str = "var/lib/flatpak";
/// Where `--filesystem=host` (or `/var`) maps the host's system installation.
const HOST_SYSTEM_DIR: &str = "run/host/var/lib/flatpak";

/// Whether this process runs inside a Flatpak sandbox.
pub fn sandboxed() -> bool {
    sandboxed_in(Path::new("/"))
}

fn sandboxed_in(root: &Path) -> bool {
    root.join(FLATPAK_INFO).exists()
}

/// The user (`$XDG_DATA_HOME/flatpak`, default `~/.local/share/flatpak`) and system
/// (`/var/lib/flatpak`, or `$FLATPAK_SYSTEM_DIR`) installations that exist, user first.
/// Inside a Flatpak sandbox the host paths are the user's real home and `/var/lib/flatpak`
/// (or `/run/host/var/lib/flatpak`), granted read-only by the manifest.
pub fn installations() -> Vec<Installation> {
    candidates(Path::new("/"), env_path)
        .into_iter()
        .filter(|i| i.path.is_dir())
        .collect()
}

/// What to watch to learn that installed refs or remotes changed behind our back: flatpak
/// touches `<installation>/.changed` after every deploy and uninstall (it is what libflatpak's
/// monitors watch), and `flatpak remote-modify` (title, priority, enabled) or `remote-add`
/// rewrites `<installation>/repo/config`. An installation that does not exist yet is
/// represented by its own directory, so its creation is noticed too.
pub fn watch_paths() -> Vec<PathBuf> {
    watch_paths_in(candidates(Path::new("/"), env_path))
}

fn watch_paths_in(installations: Vec<Installation>) -> Vec<PathBuf> {
    installations
        .into_iter()
        .flat_map(|i| {
            if i.path.is_dir() {
                vec![i.path.join(".changed"), i.path.join(REMOTES_CONFIG)]
            } else {
                vec![i.path]
            }
        })
        .collect()
}

/// An installation's remotes, relative to its directory.
const REMOTES_CONFIG: &str = "repo/config";

/// A non-empty environment variable as a path.
fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Whether `id` keeps settings or data in `~/.var/app/<id>`, what `--delete-data` removes.
/// A sandbox cannot see other apps' data, so the host is asked there; when it cannot be
/// asked the data is assumed to exist, so deleting it stays possible.
pub fn has_user_data(id: &str) -> bool {
    let Some(dir) = env_path("HOME").map(|home| home.join(".var/app").join(id)) else {
        return false;
    };
    if !sandboxed() {
        return dir.is_dir();
    }
    std::process::Command::new("flatpak-spawn")
        .args(["--host", "test", "-d"])
        .arg(&dir)
        .status()
        .map_or(true, |status| status.success())
}

/// The user installation's directory, whether or not it exists yet: where user overrides
/// are written.
pub fn user_dir() -> Option<PathBuf> {
    candidates(Path::new("/"), env_path)
        .into_iter()
        .find(|i| i.scope == Scope::User)
        .map(|i| i.path)
}

/// Installation directories before the existence check, for a filesystem rooted at `root`.
/// Inside a sandbox `XDG_DATA_HOME` points at the app's private data (`~/.var/app/<id>/data`),
/// so the host's value (`HOST_XDG_DATA_HOME`) or the real home is used instead.
fn candidates(root: &Path, env: impl Fn(&str) -> Option<PathBuf>) -> Vec<Installation> {
    let sandboxed = sandboxed_in(root);
    let data_home = if sandboxed {
        env("HOST_XDG_DATA_HOME")
    } else {
        env("XDG_DATA_HOME")
    }
    .or_else(|| env("HOME").map(|h| h.join(".local/share")));
    let system = match env("FLATPAK_SYSTEM_DIR") {
        Some(dir) => dir,
        None => {
            let direct = root.join(SYSTEM_DIR);
            let host = root.join(HOST_SYSTEM_DIR);
            // The sandbox has an unrelated `/var/lib`: tell the grant apart by its `repo`.
            if sandboxed && !direct.join("repo").is_dir() && host.join("repo").is_dir() {
                host
            } else {
                direct
            }
        }
    };
    let mut out = Vec::new();
    if let Some(data_home) = data_home {
        out.push(Installation {
            scope: Scope::User,
            path: data_home.join("flatpak"),
        });
    }
    out.push(Installation {
        scope: Scope::System,
        path: system,
    });
    out
}

/// Remotes from `<installation>/repo/config` (`[remote "name"]` groups).
pub fn remotes(installation: &Installation) -> Result<Vec<Remote>> {
    let text = fs::read_to_string(installation.path.join(REMOTES_CONFIG))?;
    let keyfile = KeyFile::parse(&text);
    let is_true =
        |group: &[(String, String)], key: &str| group.iter().any(|(k, v)| k == key && v == "true");
    Ok(keyfile
        .groups
        .iter()
        .filter_map(|(group, keys)| {
            let name = group.strip_prefix("remote \"")?.strip_suffix('"')?;
            let get = |key: &str| {
                keys.iter()
                    .rev()
                    .find(|(k, _)| k == key)
                    .map(|(_, v)| v.clone())
            };
            Some(Remote {
                scope: installation.scope,
                name: name.to_string(),
                title: get("xa.title").filter(|t| !t.is_empty()),
                url: get("url").unwrap_or_default(),
                enabled: !is_true(keys, "xa.disable") && !is_true(keys, "xa.noenumerate"),
                disabled: is_true(keys, "xa.disable"),
                priority: get("xa.prio")
                    .and_then(|p| p.trim().parse().ok())
                    .unwrap_or(DEFAULT_PRIORITY),
            })
        })
        .collect())
}

/// Every deployed app and runtime of one installation.
pub fn installed(installation: &Installation) -> Result<Vec<InstalledRef>> {
    let mut refs = Vec::new();
    for (dir, kind) in [("app", RefKind::App), ("runtime", RefKind::Runtime)] {
        for id in subdirs(&installation.path.join(dir)) {
            // `<id>/current` is a symlink to one of the `<arch>/<branch>` pairs.
            for arch in subdirs(&installation.path.join(dir).join(&id)) {
                if arch == "current" {
                    continue;
                }
                let arch_dir = installation.path.join(dir).join(&id).join(&arch);
                for branch in subdirs(&arch_dir) {
                    if let Some(r) =
                        read_ref(installation.scope, kind, &id, &arch, &branch, &arch_dir)
                    {
                        refs.push(r);
                    }
                }
            }
        }
    }
    Ok(refs)
}

fn read_ref(
    scope: Scope,
    kind: RefKind,
    id: &str,
    arch: &str,
    branch: &str,
    arch_dir: &Path,
) -> Option<InstalledRef> {
    let branch_dir = arch_dir.join(branch);
    let active = branch_dir.join("active");
    let commit = fs::read_link(&active)
        .ok()?
        .file_name()?
        .to_string_lossy()
        .into_owned();
    let runtime = (kind == RefKind::App)
        .then(|| fs::read_to_string(active.join("metadata")).ok())
        .flatten()
        .and_then(|text| {
            KeyFile::parse(&text)
                .get("Application", "runtime")
                .map(str::to_string)
        });
    Some(InstalledRef {
        scope,
        kind,
        id: id.to_string(),
        arch: arch.to_string(),
        branch: branch.to_string(),
        origin: read_origin(&active.join("deploy")).unwrap_or_default(),
        commit,
        runtime,
        installed_size: None,
    })
}

/// Icon sizes tried for an exported icon, best first.
const ICON_DIRS: [&str; 4] = ["128x128", "scalable", "256x256", "64x64"];

/// An [`App`] for an installed app, built from its own deploy rather than a remote's
/// appstream: for apps the catalog does not list (installed from a bundle file, or from a
/// remote without appstream).
///
/// The description comes from the appstream data the app ships: the composed
/// `files/share/app-info/xmls/<id>.xml.gz`, else `files/share/metainfo/<id>.metainfo.xml`
/// (or `.appdata.xml`). Missing name, summary and icon fall back to the exported
/// `[Desktop Entry]` (`Name`, `Comment`, `Icon`) and hicolor icons. `None` when the app has
/// neither appstream data nor a desktop file.
pub fn local_app(installation: &Installation, r: &InstalledRef) -> Option<App> {
    if r.kind != RefKind::App {
        return None;
    }
    let active = installation
        .path
        .join("app")
        .join(&r.id)
        .join(&r.arch)
        .join(&r.branch)
        .join("active");
    let desktop = desktop_entry(&active, &r.id);
    let mut app = match shipped_appstream(&active, r) {
        Some(app) => app,
        None if desktop.is_some() => App {
            id: r.id.clone(),
            ..App::default()
        },
        None => return None,
    };
    if app.name.is_empty() {
        app.name = desktop
            .as_ref()
            .map(|d| d.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| r.id.clone());
    }
    if app.summary.is_empty()
        && let Some(d) = &desktop
    {
        app.summary = d.comment.clone();
    }
    if !matches!(app.icon, Some(Icon::Local(_))) {
        let theme_name = desktop
            .as_ref()
            .and_then(|d| d.icon.as_deref())
            .unwrap_or(&r.id);
        let local = flatpak_icon(&active, &r.id)
            .or_else(|| exported_icon(&active, &active.join("export/share"), theme_name));
        app.icon = local.map(Icon::Local).or(app.icon);
    }
    app.bundle = Some(r.flatpak_ref());
    app.runtime = r.runtime.clone();
    app.remote = r.origin.clone();
    app.scope = Some(r.scope);
    Some(app)
}

/// The `active` deploy directory of `r` in `installation`.
fn active_dir(installation: &Installation, r: &InstalledRef) -> PathBuf {
    deploy_dir(installation, r.kind, &r.id, &r.arch, &r.branch)
}

fn deploy_dir(
    installation: &Installation,
    kind: RefKind,
    id: &str,
    arch: &str,
    branch: &str,
) -> PathBuf {
    let dir = match kind {
        RefKind::App => "app",
        RefKind::Runtime => "runtime",
    };
    installation
        .path
        .join(dir)
        .join(id)
        .join(arch)
        .join(branch)
        .join("active")
}

/// The image digest (`xa.alt-id`) recorded in the deployed commit of `kind/id/arch/branch`,
/// for refs installed from an OCI remote. Flatpak rebuilds an OCI image into a local commit
/// with a checksum of its own, so such a remote names its refs by this digest instead.
pub fn deployed_alt_id(
    installation: &Installation,
    kind: RefKind,
    id: &str,
    arch: &str,
    branch: &str,
) -> Option<String> {
    let commit = fs::read_link(deploy_dir(installation, kind, id, arch, branch)).ok()?;
    let commit = commit.file_name()?.to_str()?;
    if commit.len() < 3 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let object = installation
        .path
        .join("repo/objects")
        .join(&commit[..2])
        .join(format!("{}.commit", &commit[2..]));
    alt_id(&fs::read(object).ok()?)
}

/// `xa.alt-id` of a serialized ostree commit. Its metadata is a GVariant `a{sv}`, where the
/// entry is the NUL-terminated key, NUL padding up to the value's alignment, then the
/// value: here a NUL-terminated hex string.
fn alt_id(commit: &[u8]) -> Option<String> {
    const KEY: &[u8] = b"xa.alt-id\0";
    let start = commit.windows(KEY.len()).position(|w| w == KEY)? + KEY.len();
    let rest = &commit[start..];
    let rest = &rest[rest.iter().position(|&b| b != 0)?..];
    let value = &rest[..rest.iter().position(|&b| b == 0)?];
    value
        .iter()
        .all(u8::is_ascii_hexdigit)
        .then(|| String::from_utf8_lossy(value).into_owned())
}

/// The version an installed app's own appstream data names (its newest release), if it
/// ships any. Runtimes have no such data: callers show their branch.
pub fn installed_version(installation: &Installation, r: &InstalledRef) -> Option<String> {
    if r.kind != RefKind::App {
        return None;
    }
    let active = active_dir(installation, r);
    shipped_appstream(&active, r)?
        .releases
        .into_iter()
        .map(|release| release.version)
        .find(|v| !v.is_empty())
}

/// Bytes on disk of an installed ref's files.
pub fn installed_disk_size(installation: &Installation, r: &InstalledRef) -> u64 {
    crate::size::dir_size(&active_dir(installation, r).join("files"))
}

/// What a `.desktop` file says about an app.
struct DesktopEntry {
    name: String,
    comment: String,
    icon: Option<String>,
}

fn desktop_entry(active: &Path, id: &str) -> Option<DesktopEntry> {
    let text = fs::read_to_string(
        active
            .join("export/share/applications")
            .join(format!("{id}.desktop")),
    )
    .ok()?;
    let keyfile = KeyFile::parse(&text);
    let get = |key: &str| {
        keyfile
            .get("Desktop Entry", key)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    Some(DesktopEntry {
        name: get("Name").unwrap_or_default(),
        comment: get("Comment").unwrap_or_default(),
        icon: get("Icon"),
    })
}

/// The component the app ships for itself, with its cached icon when there is one.
fn shipped_appstream(active: &Path, r: &InstalledRef) -> Option<App> {
    let share = active.join("files/share");
    let icons = share.join("app-info/icons/flatpak");
    let candidates = [
        share.join("app-info/xmls").join(format!("{}.xml.gz", r.id)),
        share
            .join("metainfo")
            .join(format!("{}.metainfo.xml", r.id)),
        share.join("metainfo").join(format!("{}.appdata.xml", r.id)),
    ];
    candidates
        .iter()
        .filter(|p| p.is_file())
        .find_map(
            |path| match Catalog::parse_file_with_icons(path, &icons, &r.origin) {
                Ok(parsed) => {
                    let mut apps = parsed.apps.into_iter();
                    let first = apps.next()?;
                    if first.id == r.id {
                        Some(first)
                    } else {
                        std::iter::once(first).chain(apps).find(|a| a.id == r.id)
                    }
                }
                Err(e) => {
                    log::warn!("appstream {}: {e}", path.display());
                    None
                }
            },
        )
}

/// The icon compose cached in the deploy: `files/share/app-info/icons/flatpak/<size>/<id>.png`.
fn flatpak_icon(active: &Path, id: &str) -> Option<PathBuf> {
    ["128x128", "64x64"]
        .iter()
        .map(|size| {
            active
                .join("files/share/app-info/icons/flatpak")
                .join(size)
                .join(format!("{id}.png"))
        })
        .find(|p| p.is_file())
}

/// An icon flatpak exported into `export/share/icons/hicolor`, by theme name (or absolute path).
///
/// The result stays inside `deploy` (the app's deployment): an `Icon=` pointing elsewhere is
/// not followed.
fn exported_icon(deploy: &Path, export: &Path, icon: &str) -> Option<PathBuf> {
    let direct = Path::new(icon);
    if direct.is_absolute() {
        let real = direct.canonicalize().ok()?;
        return (real.is_file() && real.starts_with(deploy.canonicalize().ok()?)).then_some(real);
    }
    if icon.contains('/') || icon.contains("..") {
        return None;
    }
    let hicolor = export.join("icons/hicolor");
    ICON_DIRS
        .iter()
        .flat_map(|size| {
            ["png", "svg"].map(|ext| {
                hicolor
                    .join(size)
                    .join("apps")
                    .join(format!("{icon}.{ext}"))
            })
        })
        .find(|p| p.is_file())
}

/// Where an installed ref's updates come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A remote that can be asked for updates.
    Remote,
    /// Installed from a `.flatpak` bundle: its origin remote has no URL, so nothing can
    /// update it.
    File,
    /// The origin remote is switched off (`xa.disable`).
    Disabled,
}

/// Classifies `r` by its origin remote in `remotes`. A remote that `xa.noenumerate`s itself
/// but has a URL (what a `.flatpakref` install adds) still updates, so it is a [`Origin::Remote`].
pub fn origin_of(remotes: &[Remote], r: &InstalledRef) -> Origin {
    match remotes
        .iter()
        .find(|remote| remote.scope == r.scope && remote.name == r.origin)
    {
        Some(remote) if remote.url.is_empty() => Origin::File,
        Some(remote) if remote.disabled => Origin::Disabled,
        _ => Origin::Remote,
    }
}

/// Names of the subdirectories of `dir`; empty when it does not exist.
fn subdirs(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// The origin remote: the NUL-terminated string at offset 0 of a `deploy` GVariant.
fn read_origin(deploy: &Path) -> Option<String> {
    let bytes = fs::read(deploy).ok()?;
    let end = bytes.iter().position(|&b| b == 0)?;
    String::from_utf8(bytes[..end].to_vec()).ok()
}

/// The host CPU arch in Flatpak's spelling (`x86_64`, `aarch64`, ...).
pub fn default_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86" => "i386",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("emporio-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A commit flatpak built from an OCI image records the image digest the remote lists.
    #[test]
    fn oci_commit_alt_id() {
        let commit = include_bytes!("../tests/fixtures/oci-wordcraft.commit");
        assert_eq!(
            alt_id(commit).as_deref(),
            Some("285c558bff49adbf3d543285f13c94302b7c17fef83ec78a0c217fe5dd525e09")
        );
        assert_eq!(alt_id(b"\0\0xa.ref\0\0\0app/x\0\0s\0"), None);
    }

    #[test]
    fn exported_icons_stay_inside_the_deployment() {
        let root = scratch("icons");
        let deploy = root.join("active");
        let apps = deploy.join("export/share/icons/hicolor/128x128/apps");
        fs::create_dir_all(&apps).unwrap();
        fs::write(apps.join("org.x.App.png"), b"png").unwrap();
        fs::write(root.join("secret.png"), b"x").unwrap();
        let export = deploy.join("export/share");
        assert_eq!(
            exported_icon(&deploy, &export, "org.x.App"),
            Some(apps.join("org.x.App.png"))
        );
        assert_eq!(
            exported_icon(&deploy, &export, "../../../../../../secret"),
            None
        );
        let outside = root.join("secret.png");
        assert_eq!(
            exported_icon(&deploy, &export, outside.to_str().unwrap()),
            None
        );
        let inside = apps.join("org.x.App.png");
        assert_eq!(
            exported_icon(&deploy, &export, inside.to_str().unwrap()),
            Some(inside.canonicalize().unwrap())
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn candidate_paths() {
        let root = scratch("candidates");
        let env = |key: &str| match key {
            "XDG_DATA_HOME" => Some(PathBuf::from("/xdg")),
            "HOME" => Some(PathBuf::from("/home/u")),
            "FLATPAK_SYSTEM_DIR" => Some(PathBuf::from("/sys/fp")),
            "HOST_XDG_DATA_HOME" => Some(PathBuf::from("/hostxdg")),
            _ => None,
        };
        let c = candidates(&root, env);
        assert_eq!(c[0].path, Path::new("/xdg/flatpak"));
        assert_eq!(c[1].path, Path::new("/sys/fp"));

        let bare = |key: &str| (key == "HOME").then(|| PathBuf::from("/home/u"));
        let c = candidates(&root, bare);
        assert_eq!(c[0].path, Path::new("/home/u/.local/share/flatpak"));
        assert_eq!(c[1].path, root.join("var/lib/flatpak"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sandbox_paths_use_the_host_home_and_the_granted_system_dir() {
        let root = scratch("sandbox");
        fs::write(
            root.join(FLATPAK_INFO),
            "[Application]\nname=io.github.m0rf30.emporio\n",
        )
        .unwrap();
        assert!(sandboxed_in(&root));
        // XDG_DATA_HOME is the app's private dir; the installations are in the real home.
        let env = |key: &str| match key {
            "XDG_DATA_HOME" => Some(PathBuf::from(
                "/home/u/.var/app/io.github.m0rf30.emporio/data",
            )),
            "HOME" => Some(PathBuf::from("/home/u")),
            _ => None,
        };
        let user = |c: &[Installation]| {
            c.iter()
                .find(|i| i.scope == Scope::User)
                .unwrap()
                .path
                .clone()
        };
        let system = |c: &[Installation]| {
            c.iter()
                .find(|i| i.scope == Scope::System)
                .unwrap()
                .path
                .clone()
        };
        assert_eq!(
            user(&candidates(&root, env)),
            Path::new("/home/u/.local/share/flatpak")
        );
        // A host XDG_DATA_HOME wins over the home default.
        let env_xdg = |key: &str| match key {
            "HOST_XDG_DATA_HOME" => Some(PathBuf::from("/data/xdg")),
            _ => env(key),
        };
        assert_eq!(
            user(&candidates(&root, env_xdg)),
            Path::new("/data/xdg/flatpak")
        );

        // Nothing granted yet: the plain path is the answer (and is filtered out later).
        assert_eq!(
            system(&candidates(&root, env)),
            root.join("var/lib/flatpak")
        );
        // Granted through `host`: under /run/host.
        fs::create_dir_all(root.join(HOST_SYSTEM_DIR).join("repo")).unwrap();
        assert_eq!(system(&candidates(&root, env)), root.join(HOST_SYSTEM_DIR));
        // Granted as /var/lib/flatpak itself: that one is preferred.
        fs::create_dir_all(root.join("var/lib/flatpak/repo")).unwrap();
        assert_eq!(
            system(&candidates(&root, env)),
            root.join("var/lib/flatpak")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn outside_a_sandbox_run_host_is_ignored() {
        let root = scratch("plain");
        fs::create_dir_all(root.join(HOST_SYSTEM_DIR).join("repo")).unwrap();
        assert!(!sandboxed_in(&root));
        let c = candidates(&root, |key| {
            (key == "HOME").then(|| PathBuf::from("/home/u"))
        });
        assert_eq!(c[1].path, root.join("var/lib/flatpak"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn remotes_from_config() {
        let root = scratch("remotes");
        fs::create_dir_all(root.join("repo")).unwrap();
        fs::write(
            root.join("repo/config"),
            "[core]\nrepo_version=1\n[remote \"flathub\"]\nurl=https://dl.flathub.org/repo/\nxa.title=Flathub\n\
             [remote \"off\"]\nurl=https://x/\nxa.disable=true\n\
             [remote \"mirror\"]\nurl=https://m/\nxa.prio=5\n\
             [remote \"bad\"]\nurl=https://b/\nxa.prio=high\n",
        )
        .unwrap();
        let inst = Installation {
            scope: Scope::User,
            path: root.clone(),
        };
        let remotes = remotes(&inst).unwrap();
        assert_eq!(remotes.len(), 4);
        let priorities: Vec<_> = remotes.iter().map(|r| r.priority).collect();
        // Flatpak's default is 1; a value that is no number counts as none.
        assert_eq!(priorities, [1, 1, 5, 1]);
        assert_eq!(remotes[0].name, "flathub");
        assert_eq!(remotes[0].title.as_deref(), Some("Flathub"));
        assert!(remotes[0].enabled);
        assert!(!remotes[1].enabled);
        assert_eq!(remotes[1].title, None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn watches_each_installations_remote_config() {
        let root = scratch("watch");
        let missing = root.join("missing");
        let paths = watch_paths_in(vec![
            Installation {
                scope: Scope::User,
                path: root.clone(),
            },
            Installation {
                scope: Scope::System,
                path: missing.clone(),
            },
        ]);
        // `remote-modify` rewrites `repo/config`; an installation that is not there yet is
        // watched through its directory.
        assert_eq!(
            paths,
            [root.join(".changed"), root.join("repo/config"), missing]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn installed_refs_and_origin() {
        let root = scratch("installed");
        let branch = root.join("app/org.x.App/x86_64/stable");
        let commit = branch.join("abc123");
        fs::create_dir_all(&commit).unwrap();
        symlink("abc123", branch.join("active")).unwrap();
        symlink("x86_64/stable", root.join("app/org.x.App/current")).unwrap();
        fs::write(
            commit.join("metadata"),
            "[Application]\nname=org.x.App\nruntime=org.gnome.Platform/x86_64/47\n",
        )
        .unwrap();
        fs::write(commit.join("deploy"), b"flathub\0\x01\x02rest").unwrap();
        let rt = root.join("runtime/org.gnome.Platform/x86_64/47/def456");
        fs::create_dir_all(&rt).unwrap();
        symlink(
            "def456",
            root.join("runtime/org.gnome.Platform/x86_64/47/active"),
        )
        .unwrap();

        let inst = Installation {
            scope: Scope::User,
            path: root.clone(),
        };
        let refs = installed(&inst).unwrap();
        assert_eq!(refs.len(), 2);
        let app = &refs[0];
        assert_eq!(app.flatpak_ref(), "app/org.x.App/x86_64/stable");
        assert_eq!(app.commit, "abc123");
        assert_eq!(app.origin, "flathub");
        assert_eq!(app.runtime.as_deref(), Some("org.gnome.Platform/x86_64/47"));
        let runtime = &refs[1];
        assert_eq!(runtime.kind, RefKind::Runtime);
        assert_eq!(runtime.origin, "");
        assert_eq!(runtime.runtime, None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shipped_appstream_describes_an_app_outside_the_catalog() {
        use std::io::Write;
        let root = scratch("shipped");
        let branch = root.join("app/org.x.App/x86_64/stable");
        let files = branch.join("abc/files/share");
        fs::create_dir_all(files.join("metainfo")).unwrap();
        fs::create_dir_all(files.join("app-info/xmls")).unwrap();
        fs::create_dir_all(files.join("app-info/icons/flatpak/64x64")).unwrap();
        symlink("abc", branch.join("active")).unwrap();
        fs::write(branch.join("abc/deploy"), b"x-origin\0rest").unwrap();
        fs::write(
            branch.join("abc/metadata"),
            "[Application]\nname=org.x.App\nruntime=org.gnome.Platform/x86_64/47\n",
        )
        .unwrap();
        fs::write(
            files.join("app-info/icons/flatpak/64x64/org.x.App.png"),
            b"png",
        )
        .unwrap();
        fs::write(
            files.join("metainfo/org.x.App.metainfo.xml"),
            "<component type=\"desktop-application\"><id>org.x.App</id><name>X</name>\
             <summary>From metainfo</summary><description><p>About X.</p></description>\
             <releases><release version=\"2\" date=\"2026-01-02\"/></releases></component>",
        )
        .unwrap();
        let inst = Installation {
            scope: Scope::User,
            path: root.clone(),
        };
        let r = installed(&inst).unwrap().remove(0);

        // Metainfo alone: its text, and the icon compose would have cached under the id.
        let app = local_app(&inst, &r).unwrap();
        assert_eq!(
            (app.name.as_str(), app.summary.as_str()),
            ("X", "From metainfo")
        );
        assert_eq!(
            app.description,
            [crate::Block::Paragraph("About X.".into())]
        );
        assert_eq!(app.releases.len(), 1);
        assert_eq!(
            app.icon,
            Some(Icon::Local(branch.join(
                "active/files/share/app-info/icons/flatpak/64x64/org.x.App.png"
            )))
        );
        assert_eq!(app.remote, "x-origin");
        assert_eq!(app.bundle.as_deref(), Some("app/org.x.App/x86_64/stable"));
        assert_eq!(app.runtime.as_deref(), Some("org.gnome.Platform/x86_64/47"));

        // The composed collection wins over the metainfo.
        let mut gz = flate2::write::GzEncoder::new(
            fs::File::create(files.join("app-info/xmls/org.x.App.xml.gz")).unwrap(),
            flate2::Compression::fast(),
        );
        gz.write_all(
            b"<components><component type=\"desktop-application\"><id>org.x.App</id>\
              <name>X</name><summary>Composed</summary>\
              <icon type=\"cached\" width=\"64\" height=\"64\">org.x.App.png</icon>\
              </component></components>",
        )
        .unwrap();
        gz.finish().unwrap();
        let app = local_app(&inst, &r).unwrap();
        assert_eq!(app.summary, "Composed");
        assert!(matches!(app.icon, Some(Icon::Local(_))));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bundle_and_disabled_origins_do_not_update() {
        let remote = |name: &str, url: &str, noenumerate: bool, disabled: bool| Remote {
            scope: Scope::System,
            name: name.into(),
            title: None,
            url: url.into(),
            enabled: !noenumerate && !disabled,
            disabled,
            priority: DEFAULT_PRIORITY,
        };
        let remotes = [
            remote("flathub", "https://dl.flathub.org/repo/", false, false),
            remote("orf-origin", "", true, false),
            // What `flatpak install --from x.flatpakref` adds: hidden from listings, still updated.
            remote("foo-origin", "https://foo.example/repo/", true, false),
            remote("off", "https://off.example/repo/", false, true),
        ];
        let installed = |origin: &str, scope| InstalledRef {
            scope,
            kind: RefKind::App,
            id: "org.x.App".into(),
            arch: "x86_64".into(),
            branch: "stable".into(),
            origin: origin.into(),
            commit: String::new(),
            runtime: None,
            installed_size: None,
        };
        let origin = |name: &str| origin_of(&remotes, &installed(name, Scope::System));
        assert_eq!(origin("flathub"), Origin::Remote);
        assert_eq!(origin("orf-origin"), Origin::File);
        assert_eq!(origin("foo-origin"), Origin::Remote);
        assert_eq!(origin("off"), Origin::Disabled);
        // A name that exists only in the other installation is not this ref's remote.
        assert_eq!(
            origin_of(&remotes, &installed("orf-origin", Scope::User)),
            Origin::Remote
        );
    }

    #[test]
    fn desktop_file_describes_an_app_without_appstream() {
        let root = scratch("desktop");
        let branch = root.join("app/org.x.App/x86_64/stable");
        let share = branch.join("abc/export/share");
        fs::create_dir_all(share.join("applications")).unwrap();
        fs::create_dir_all(share.join("icons/hicolor/64x64/apps")).unwrap();
        fs::create_dir_all(share.join("icons/hicolor/scalable/apps")).unwrap();
        symlink("abc", branch.join("active")).unwrap();
        fs::write(
            share.join("applications/org.x.App.desktop"),
            "[Desktop Entry]\nName=X App\nName[it]=App X\nComment=Does x\nIcon=org.x.App\nExec=x\n",
        )
        .unwrap();
        fs::write(share.join("icons/hicolor/64x64/apps/org.x.App.png"), b"png").unwrap();
        fs::write(
            share.join("icons/hicolor/scalable/apps/org.x.App.svg"),
            b"svg",
        )
        .unwrap();
        let inst = Installation {
            scope: Scope::User,
            path: root.clone(),
        };
        let r = installed(&inst).unwrap().remove(0);
        let app = local_app(&inst, &r).unwrap();
        assert_eq!(
            (app.name.as_str(), app.summary.as_str()),
            ("X App", "Does x")
        );
        // `scalable` is preferred over `64x64`.
        assert_eq!(
            app.icon,
            Some(Icon::Local(branch.join(
                "active/export/share/icons/hicolor/scalable/apps/org.x.App.svg"
            )))
        );

        // No desktop file: nothing to show.
        fs::remove_file(share.join("applications/org.x.App.desktop")).unwrap();
        assert!(local_app(&inst, &r).is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
