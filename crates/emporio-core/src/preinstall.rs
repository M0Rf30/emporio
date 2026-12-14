//! The distributor's preinstall list: `*.preinstall` files that name the apps and runtimes
//! the operating system wants installed (`flatpak-preinstall(5)`, Flatpak 1.16 and newer).
//!
//! Read as `flatpak preinstall` does: the files of `/usr/share/flatpak/preinstall.d` in name
//! order, then those of `/etc/flatpak/preinstall.d`; a group named like an earlier one
//! overrides its keys, and `Install=false` drops it. Inside a Flatpak sandbox the host's
//! directories are under `/run/host`.
//!
//! flatpak keeps, per installation, the refs it preinstalled (`xa.preinstalled` in
//! `repo/config`). A listed ref that is on that list but no longer installed was removed by
//! the user, which opts out of it: it is never installed again, so it is not missing.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::keyfile::KeyFile;
use crate::{Installation, InstalledRef, RefKind, Scope};

const FILE_EXT: &str = ".preinstall";
const GROUP_PREFIX: &str = "Flatpak Preinstall ";
const DIR: &str = "preinstall.d";
/// `repo/config` key (in `[core]`) with the refs flatpak preinstalled, separated by `;`.
const MARKED_KEY: &str = "xa.preinstalled";
const DEFAULT_BRANCH: &str = "master";

/// One app or runtime the system wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub branch: String,
    pub runtime: bool,
    /// The collection ID the remote it comes from must have.
    pub collection_id: Option<String>,
}

impl Entry {
    /// `app/org.gnome.Loupe/x86_64/stable`.
    pub fn flatpak_ref(&self, arch: &str) -> String {
        let kind = if self.runtime { "runtime" } else { "app" };
        format!("{kind}/{}/{arch}/{}", self.id, self.branch)
    }

    /// Whether `r` is this ref installed.
    fn is_installed_as(&self, r: &InstalledRef, arch: &str) -> bool {
        let kind = if self.runtime {
            RefKind::Runtime
        } else {
            RefKind::App
        };
        r.kind == kind && r.id == self.id && r.branch == self.branch && r.arch == arch
    }
}

/// The directories flatpak reads, in the order they are applied (later ones win).
pub fn dirs() -> Vec<PathBuf> {
    let root = if crate::install::sandboxed() {
        Path::new("/run/host")
    } else {
        Path::new("/")
    };
    dirs_in(root)
}

fn dirs_in(root: &Path) -> Vec<PathBuf> {
    vec![
        root.join("usr/share/flatpak").join(DIR),
        root.join("etc/flatpak").join(DIR),
    ]
}

/// What the files in `dirs` say, applied in order, sorted by id. Unreadable directories and
/// files are skipped, as flatpak does; no files gives an empty list.
pub fn load(dirs: &[PathBuf]) -> Vec<Entry> {
    let mut configs: BTreeMap<String, Config> = BTreeMap::new();
    for dir in dirs {
        let Ok(read) = fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<(String, PathBuf)> = read
            .filter_map(|e| e.ok())
            .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
            .filter(|(name, path)| name.ends_with(FILE_EXT) && path.is_file())
            .collect();
        files.sort();
        for (_, path) in files {
            if let Ok(text) = fs::read_to_string(&path) {
                apply(&text, &mut configs);
            }
        }
    }
    configs
        .into_iter()
        .filter(|(_, c)| c.install)
        .filter(|(id, c)| valid_name(id) && valid_branch(&c.branch))
        .map(|(id, c)| Entry {
            id,
            branch: c.branch,
            runtime: c.is_runtime,
            collection_id: c.collection_id,
        })
        .collect()
}

/// A group as the files so far describe it.
struct Config {
    branch: String,
    is_runtime: bool,
    collection_id: Option<String>,
    install: bool,
}

/// Merges the groups of one file into `configs`: a key that is present replaces the value
/// an earlier file gave, one that is absent leaves it.
fn apply(text: &str, configs: &mut BTreeMap<String, Config>) {
    let keys = KeyFile::parse(text);
    for (group, _) in &keys.groups {
        let Some(id) = group.strip_prefix(GROUP_PREFIX).filter(|id| !id.is_empty()) else {
            continue;
        };
        let config = configs.entry(id.to_string()).or_insert_with(|| Config {
            branch: DEFAULT_BRANCH.to_string(),
            is_runtime: false,
            collection_id: None,
            install: true,
        });
        if let Some(branch) = keys.get(group, "Branch") {
            config.branch = if branch.is_empty() {
                DEFAULT_BRANCH.to_string()
            } else {
                branch.to_string()
            };
        }
        if let Some(value) = keys.get(group, "IsRuntime").and_then(parse_bool) {
            config.is_runtime = value;
        }
        if let Some(collection) = keys.get(group, "CollectionID") {
            config.collection_id = Some(collection.to_string()).filter(|c| !c.is_empty());
        }
        if let Some(value) = keys.get(group, "Install").and_then(parse_bool) {
            config.install = value;
        }
    }
}

/// GKeyFile's booleans: exactly `true`, `false`, `1` and `0`; anything else is ignored.
fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// An application or runtime name: two or more dot-separated elements of letters, digits,
/// `_` and `-`, none empty or starting with a digit.
fn valid_name(name: &str) -> bool {
    let mut elements = 0;
    for element in name.split('.') {
        elements += 1;
        let mut chars = element.chars();
        match chars.next() {
            Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '-' => {}
            _ => return false,
        }
        if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return false;
        }
    }
    elements >= 2 && name.len() <= 255
}

fn valid_branch(branch: &str) -> bool {
    !branch.is_empty()
        && !branch.starts_with('.')
        && branch
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// The refs flatpak preinstalled into `installation` (`app/<id>/<arch>/<branch>`), which are
/// now under the user's control. Empty when it has recorded none.
pub fn marked(installation: &Installation) -> Vec<String> {
    let Ok(text) = fs::read_to_string(installation.path.join("repo/config")) else {
        return Vec::new();
    };
    KeyFile::parse(&text)
        .get("core", MARKED_KEY)
        .map(|value| {
            value
                .split(';')
                .filter(|r| !r.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The entries `flatpak preinstall` would install into the system installation: not installed
/// there, and not in `marked` (installed before and removed since).
pub fn missing<'a>(
    entries: &'a [Entry],
    arch: &str,
    installed: &[InstalledRef],
    marked: &[String],
) -> Vec<&'a Entry> {
    entries
        .iter()
        .filter(|e| {
            !installed
                .iter()
                .any(|r| r.scope == Scope::System && e.is_installed_as(r, arch))
                && !marked.contains(&e.flatpak_ref(arch))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "emporio-test-preinstall-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, text: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(name), text).unwrap();
    }

    fn entry(id: &str, branch: &str) -> Entry {
        Entry {
            id: id.to_string(),
            branch: branch.to_string(),
            runtime: false,
            collection_id: None,
        }
    }

    #[test]
    fn defaults_and_every_key() {
        let root = scratch("keys");
        let dirs = dirs_in(&root);
        write(
            &dirs[0],
            "a.preinstall",
            "[Flatpak Preinstall org.gnome.Loupe]\n\
             [Flatpak Preinstall org.gnome.Platform]\nBranch=47\nIsRuntime=true\nCollectionID=org.flathub.Stable\n\
             [Flatpak Preinstall dev.zed.Zed]\nBranch=stable\n\
             [Something else]\nBranch=x\n\
             [Flatpak Preinstall ]\nBranch=x\n",
        );
        let entries = load(&dirs);
        assert_eq!(
            entries,
            [
                entry("dev.zed.Zed", "stable"),
                entry("org.gnome.Loupe", "master"),
                Entry {
                    id: "org.gnome.Platform".into(),
                    branch: "47".into(),
                    runtime: true,
                    collection_id: Some("org.flathub.Stable".into()),
                },
            ]
        );
        assert_eq!(
            entries[2].flatpak_ref("x86_64"),
            "runtime/org.gnome.Platform/x86_64/47"
        );
    }

    #[test]
    fn later_files_and_directories_override_key_by_key() {
        let root = scratch("override");
        let dirs = dirs_in(&root);
        write(
            &dirs[0],
            "10-base.preinstall",
            "[Flatpak Preinstall org.a.App]\nBranch=stable\nCollectionID=org.example\n\
             [Flatpak Preinstall org.b.App]\nBranch=stable\n",
        );
        // Name order, not directory order: `20` comes after `10`.
        write(
            &dirs[0],
            "20-more.preinstall",
            "[Flatpak Preinstall org.a.App]\nBranch=beta\n",
        );
        // /etc comes after /usr: it changes the branch and says nothing of the collection.
        write(
            &dirs[1],
            "local.preinstall",
            "[Flatpak Preinstall org.b.App]\nBranch=beta\n\
             [Flatpak Preinstall org.c.App]\nBranch=stable\n",
        );
        let entries = load(&dirs);
        let ids: Vec<_> = entries
            .iter()
            .map(|e| (e.id.as_str(), e.branch.as_str()))
            .collect();
        assert_eq!(
            ids,
            [
                ("org.a.App", "beta"),
                ("org.b.App", "beta"),
                ("org.c.App", "stable")
            ]
        );
        assert_eq!(entries[0].collection_id.as_deref(), Some("org.example"));
    }

    #[test]
    fn install_false_removes_and_a_later_true_restores() {
        let root = scratch("remove");
        let dirs = dirs_in(&root);
        write(
            &dirs[0],
            "a.preinstall",
            "[Flatpak Preinstall org.a.App]\nBranch=stable\n\
             [Flatpak Preinstall org.b.App]\nBranch=stable\n\
             [Flatpak Preinstall org.c.App]\nBranch=stable\n",
        );
        write(
            &dirs[1],
            "off.preinstall",
            "[Flatpak Preinstall org.a.App]\nInstall=false\n\
             [Flatpak Preinstall org.b.App]\nInstall=0\n",
        );
        write(
            &dirs[1],
            "zz.preinstall",
            "[Flatpak Preinstall org.b.App]\nInstall=true\n\
             [Flatpak Preinstall org.c.App]\nInstall=maybe\n",
        );
        let entries = load(&dirs);
        let ids: Vec<_> = entries.iter().map(|e| e.id.as_str()).collect();
        // org.a is off; org.b was switched back on; "maybe" is not a boolean, so it is ignored.
        assert_eq!(ids, ["org.b.App", "org.c.App"]);
        // The other keys of a removed group survive a later Install=true.
        assert_eq!(entries[0].branch, "stable");
    }

    #[test]
    fn other_files_invalid_names_and_branches_are_skipped() {
        let root = scratch("skip");
        let dirs = dirs_in(&root);
        write(&dirs[0], "notes.txt", "[Flatpak Preinstall org.a.App]\n");
        write(
            &dirs[0],
            "a.preinstall.bak",
            "[Flatpak Preinstall org.a.App]\n",
        );
        write(
            &dirs[0],
            "b.preinstall",
            "[Flatpak Preinstall noDots]\n\
             [Flatpak Preinstall 1org.a.App]\n\
             [Flatpak Preinstall org..App]\n\
             [Flatpak Preinstall org.bad.Branch]\nBranch=a/b\n\
             [Flatpak Preinstall org.empty.Branch]\nBranch=\n\
             [Flatpak Preinstall org.ok.App]\nBranch=stable\n",
        );
        fs::create_dir_all(dirs[0].join("dir.preinstall")).unwrap();
        let ids: Vec<_> = load(&dirs).into_iter().map(|e| (e.id, e.branch)).collect();
        // An empty Branch falls back to master, as flatpak does.
        assert_eq!(
            ids,
            [
                ("org.empty.Branch".to_string(), "master".to_string()),
                ("org.ok.App".to_string(), "stable".to_string())
            ]
        );
    }

    #[test]
    fn no_files_or_directories_is_an_empty_list() {
        let root = scratch("none");
        assert!(load(&dirs_in(&root)).is_empty());
        write(&dirs_in(&root)[0], "empty.preinstall", "");
        assert!(load(&dirs_in(&root)).is_empty());
    }

    #[test]
    fn the_host_directories_are_under_the_root() {
        assert_eq!(
            dirs_in(Path::new("/run/host")),
            [
                PathBuf::from("/run/host/usr/share/flatpak/preinstall.d"),
                PathBuf::from("/run/host/etc/flatpak/preinstall.d")
            ]
        );
    }

    fn installed(scope: Scope, kind: RefKind, id: &str, branch: &str) -> InstalledRef {
        InstalledRef {
            scope,
            kind,
            id: id.to_string(),
            arch: "x86_64".to_string(),
            branch: branch.to_string(),
            origin: "flathub".to_string(),
            commit: String::new(),
            runtime: None,
            installed_size: None,
        }
    }

    #[test]
    fn missing_is_what_is_neither_installed_in_the_system_nor_opted_out() {
        let entries = [
            entry("org.a.App", "stable"),
            entry("org.b.App", "stable"),
            entry("org.c.App", "stable"),
            entry("org.d.App", "stable"),
            Entry {
                runtime: true,
                ..entry("org.e.Runtime", "1")
            },
        ];
        let installed = [
            installed(Scope::System, RefKind::App, "org.a.App", "stable"),
            // The user copy does not count: preinstall targets the system installation.
            installed(Scope::User, RefKind::App, "org.b.App", "stable"),
            // Another branch is another ref.
            installed(Scope::System, RefKind::App, "org.d.App", "beta"),
            // An app is not the runtime of the same name.
            installed(Scope::System, RefKind::App, "org.e.Runtime", "1"),
        ];
        let marked = vec!["app/org.c.App/x86_64/stable".to_string()];
        let ids: Vec<_> = missing(&entries, "x86_64", &installed, &marked)
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids, ["org.b.App", "org.d.App", "org.e.Runtime"]);
    }

    #[test]
    fn marked_reads_the_installations_config() {
        let root = scratch("marked");
        let installation = Installation {
            scope: Scope::System,
            path: root.clone(),
        };
        assert!(marked(&installation).is_empty());
        write(
            &root.join("repo"),
            "config",
            "[core]\nrepo_version=1\nxa.preinstalled=app/dev.zed.Zed/x86_64/stable;app/org.a.App/x86_64/master;\n\
             [remote \"flathub\"]\nxa.preinstalled=nope\n",
        );
        assert_eq!(
            marked(&installation),
            [
                "app/dev.zed.Zed/x86_64/stable",
                "app/org.a.App/x86_64/master"
            ]
        );
    }
}
