//! Installations, remotes and installed refs, read from disk.

use std::fs;
use std::path::{Path, PathBuf};

use crate::keyfile::KeyFile;
use crate::{App, Icon, Installation, InstalledRef, RefKind, Remote, Result, Scope};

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

/// A non-empty environment variable as a path.
fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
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
    let text = fs::read_to_string(installation.path.join("repo/config"))?;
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

/// A minimal [`App`] for an installed app whose remote has no appstream, from the
/// `[Desktop Entry]` (`Name`, `Comment`, `Icon`) and icon that flatpak exported into
/// `active/export/share`. `None` when the app has no desktop file.
pub fn desktop_app(installation: &Installation, r: &InstalledRef) -> Option<App> {
    if r.kind != RefKind::App {
        return None;
    }
    let export = installation
        .path
        .join("app")
        .join(&r.id)
        .join(&r.arch)
        .join(&r.branch)
        .join("active/export/share");
    let text = fs::read_to_string(
        export
            .join("applications")
            .join(format!("{}.desktop", r.id)),
    )
    .ok()?;
    let keyfile = KeyFile::parse(&text);
    let get = |key: &str| keyfile.get("Desktop Entry", key).filter(|v| !v.is_empty());
    let icon = get("Icon").and_then(|icon| {
        let hicolor = export.join("icons/hicolor");
        let direct = Path::new(icon);
        if direct.is_absolute() {
            return direct.is_file().then(|| direct.to_path_buf());
        }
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
    });
    Some(App {
        id: r.id.clone(),
        name: get("Name").unwrap_or(&r.id).to_string(),
        summary: get("Comment").unwrap_or_default().to_string(),
        icon: icon.map(Icon::Local),
        bundle: Some(r.flatpak_ref()),
        runtime: r.runtime.clone(),
        remote: r.origin.clone(),
        ..App::default()
    })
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
            "[Application]\nname=io.github.m0rf30.Emporio\n",
        )
        .unwrap();
        assert!(sandboxed_in(&root));
        // XDG_DATA_HOME is the app's private dir; the installations are in the real home.
        let env = |key: &str| match key {
            "XDG_DATA_HOME" => Some(PathBuf::from(
                "/home/u/.var/app/io.github.m0rf30.Emporio/data",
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
             [remote \"off\"]\nurl=https://x/\nxa.disable=true\n",
        )
        .unwrap();
        let inst = Installation {
            scope: Scope::User,
            path: root.clone(),
        };
        let remotes = remotes(&inst).unwrap();
        assert_eq!(remotes.len(), 2);
        assert_eq!(remotes[0].name, "flathub");
        assert_eq!(remotes[0].title.as_deref(), Some("Flathub"));
        assert!(remotes[0].enabled);
        assert!(!remotes[1].enabled);
        assert_eq!(remotes[1].title, None);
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
        let app = desktop_app(&inst, &r).unwrap();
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
        assert!(desktop_app(&inst, &r).is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
