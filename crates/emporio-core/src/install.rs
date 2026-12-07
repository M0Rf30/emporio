//! Installations, remotes and installed refs, read from disk.

use std::fs;
use std::path::{Path, PathBuf};

use crate::keyfile::KeyFile;
use crate::{InstalledRef, Installation, RefKind, Remote, Result, Scope};

const FLATPAK_INFO: &str = "/.flatpak-info";
const HOST_SYSTEM_DIR: &str = "/run/host/var/lib/flatpak";

/// The user (`$XDG_DATA_HOME/flatpak`, default `~/.local/share/flatpak`) and system
/// (`/var/lib/flatpak`, or `$FLATPAK_SYSTEM_DIR`) installations that exist, user first.
/// Inside a Flatpak sandbox the host paths are `/run/host/...` / the user's real home.
pub fn installations() -> Vec<Installation> {
    let sandboxed = Path::new(FLATPAK_INFO).exists();
    let env = |key: &str| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    let host_system = Path::new(HOST_SYSTEM_DIR).is_dir();
    candidates(env, sandboxed, host_system)
        .into_iter()
        .filter(|i| i.path.is_dir())
        .collect()
}

/// Installation directories before the existence check. Inside a sandbox `XDG_DATA_HOME`
/// points at the app's private data, so the host's value (`HOST_XDG_DATA_HOME`) or the
/// real home is used instead.
fn candidates(
    env: impl Fn(&str) -> Option<PathBuf>,
    sandboxed: bool,
    host_system: bool,
) -> Vec<Installation> {
    let data_home = if sandboxed { env("HOST_XDG_DATA_HOME") } else { env("XDG_DATA_HOME") }
        .or_else(|| env("HOME").map(|h| h.join(".local/share")));
    let system = match env("FLATPAK_SYSTEM_DIR") {
        Some(dir) => dir,
        None if sandboxed && host_system => PathBuf::from(HOST_SYSTEM_DIR),
        None => PathBuf::from("/var/lib/flatpak"),
    };
    let mut out = Vec::new();
    if let Some(data_home) = data_home {
        out.push(Installation { scope: Scope::User, path: data_home.join("flatpak") });
    }
    out.push(Installation { scope: Scope::System, path: system });
    out
}

/// Remotes from `<installation>/repo/config` (`[remote "name"]` groups).
pub fn remotes(installation: &Installation) -> Result<Vec<Remote>> {
    let text = fs::read_to_string(installation.path.join("repo/config"))?;
    let keyfile = KeyFile::parse(&text);
    let is_true = |group: &[(String, String)], key: &str| {
        group.iter().any(|(k, v)| k == key && v == "true")
    };
    Ok(keyfile
        .groups
        .iter()
        .filter_map(|(group, keys)| {
            let name = group.strip_prefix("remote \"")?.strip_suffix('"')?;
            let get = |key: &str| keys.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.clone());
            Some(Remote {
                scope: installation.scope,
                name: name.to_string(),
                title: get("xa.title").filter(|t| !t.is_empty()),
                url: get("url").unwrap_or_default(),
                enabled: !is_true(keys, "xa.disable") && !is_true(keys, "xa.noenumerate"),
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
                    if let Some(r) = read_ref(installation.scope, kind, &id, &arch, &branch, &arch_dir) {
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
    let commit = fs::read_link(&active).ok()?.file_name()?.to_string_lossy().into_owned();
    let runtime = (kind == RefKind::App)
        .then(|| fs::read_to_string(active.join("metadata")).ok())
        .flatten()
        .and_then(|text| KeyFile::parse(&text).get("Application", "runtime").map(str::to_string));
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

/// Names of the subdirectories of `dir`; empty when it does not exist.
fn subdirs(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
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
        let env = |key: &str| match key {
            "XDG_DATA_HOME" => Some(PathBuf::from("/xdg")),
            "HOME" => Some(PathBuf::from("/home/u")),
            "FLATPAK_SYSTEM_DIR" => Some(PathBuf::from("/sys/fp")),
            "HOST_XDG_DATA_HOME" => Some(PathBuf::from("/hostxdg")),
            _ => None,
        };
        let c = candidates(env, false, false);
        assert_eq!(c[0].path, Path::new("/xdg/flatpak"));
        assert_eq!(c[1].path, Path::new("/sys/fp"));
        assert_eq!(candidates(env, true, true)[0].path, Path::new("/hostxdg/flatpak"));

        let bare = |key: &str| (key == "HOME").then(|| PathBuf::from("/home/u"));
        let c = candidates(bare, false, false);
        assert_eq!(c[0].path, Path::new("/home/u/.local/share/flatpak"));
        assert_eq!(c[1].path, Path::new("/var/lib/flatpak"));
        assert_eq!(candidates(bare, true, true)[1].path, Path::new(HOST_SYSTEM_DIR));
        assert_eq!(candidates(bare, true, false)[1].path, Path::new("/var/lib/flatpak"));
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
        let inst = Installation { scope: Scope::User, path: root.clone() };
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
        fs::write(commit.join("metadata"), "[Application]\nname=org.x.App\nruntime=org.gnome.Platform/x86_64/47\n").unwrap();
        fs::write(commit.join("deploy"), b"flathub\0\x01\x02rest").unwrap();
        let rt = root.join("runtime/org.gnome.Platform/x86_64/47/def456");
        fs::create_dir_all(&rt).unwrap();
        symlink("def456", root.join("runtime/org.gnome.Platform/x86_64/47/active")).unwrap();

        let inst = Installation { scope: Scope::User, path: root.clone() };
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
}
