//! "Start at login" per app, as the XDG Autostart specification has it: the desktop starts
//! every `*.desktop` file in `$XDG_CONFIG_HOME/autostart` and in `$XDG_CONFIG_DIRS/*/autostart`,
//! except those marked `Hidden=true`, and a user file hides a system file of the same name.
//!
//! An entry belongs to an app when it is called `<id>.desktop` or has `X-Flatpak=<id>`: the
//! form xdg-desktop-portal's Background portal writes when an app asks to start at login.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::install::{self, sandboxed};
use crate::keyfile::KeyFile;
use crate::{InstalledRef, Result};

const GROUP: &str = "Desktop Entry";

/// Set on the files emporio writes, to tell them from the user's own entries: only those are
/// ours to delete.
const CREATED_KEY: &str = "X-Emporio-Created";

/// Where autostart entries live: the user's directory and the system ones, in precedence order.
#[derive(Clone, Debug)]
pub struct Dirs {
    pub user: PathBuf,
    pub system: Vec<PathBuf>,
}

impl Dirs {
    /// The directories of this session. Inside a Flatpak sandbox `XDG_CONFIG_HOME` is the
    /// app's private one, so the host's is used, and the host's `/etc` is under `/run/host`.
    pub fn current() -> Option<Dirs> {
        let env = |key: &str| {
            std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let sandboxed = sandboxed();
        let config_home = if sandboxed {
            env("HOST_XDG_CONFIG_HOME")
        } else {
            env("XDG_CONFIG_HOME")
        }
        .or_else(|| env("HOME").map(|home| home.join(".config")))?;
        let mut system: Vec<PathBuf> = match std::env::var("XDG_CONFIG_DIRS") {
            Ok(dirs) if !dirs.is_empty() && !sandboxed => dirs
                .split(':')
                .filter(|d| !d.is_empty())
                .map(|d| Path::new(d).join("autostart"))
                .collect(),
            _ => vec![PathBuf::from("/etc/xdg/autostart")],
        };
        if sandboxed {
            system.push(PathBuf::from("/run/host/etc/xdg/autostart"));
        }
        Some(Dirs {
            user: config_home.join("autostart"),
            system,
        })
    }
}

/// One autostart file that is about the app.
struct Entry {
    file: String,
    hidden: bool,
}

/// The files of `dir` that are about `id`, by file name.
fn entries_for(dir: &Path, id: &str) -> Vec<Entry> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let own = format!("{id}.desktop");
    let mut out: Vec<Entry> = read
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().into_string().ok()?;
            if !file.ends_with(".desktop") {
                return None;
            }
            let keyfile = KeyFile::parse(&fs::read_to_string(e.path()).ok()?);
            if file != own && keyfile.get(GROUP, "X-Flatpak") != Some(id) {
                return None;
            }
            Some(Entry {
                hidden: keyfile.get(GROUP, "Hidden") == Some("true"),
                file,
            })
        })
        .collect();
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

/// The system entry called `file`, if any directory has one: a system file hidden by an
/// earlier system directory does not count either.
fn system_entry(dirs: &Dirs, file: &str) -> Option<bool> {
    dirs.system
        .iter()
        .find(|d| d.join(file).is_file())
        .map(|d| {
            fs::read_to_string(d.join(file))
                .map(|t| KeyFile::parse(&t).get(GROUP, "Hidden") == Some("true"))
                .unwrap_or(false)
        })
}

/// Files that make `id` start at login: visible user entries, and visible system entries that
/// no user file of the same name overrides (a hidden one shadows it).
fn active_files(dirs: &Dirs, id: &str) -> Vec<String> {
    let user = entries_for(&dirs.user, id);
    let mut files: Vec<String> = user
        .iter()
        .filter(|e| !e.hidden)
        .map(|e| e.file.clone())
        .collect();
    let mut seen: Vec<String> = Vec::new();
    for dir in &dirs.system {
        for entry in entries_for(dir, id) {
            if seen.contains(&entry.file) {
                continue;
            }
            seen.push(entry.file.clone());
            // A user file of the name hides it, whether or not it is about the app.
            let shadowed = dirs.user.join(&entry.file).exists();
            // The first system directory with the file decides whether it is hidden.
            if !shadowed && system_entry(dirs, &entry.file) == Some(false) {
                files.push(entry.file);
            }
        }
    }
    files
}

/// Whether `id` starts at login.
pub fn is_enabled_in(dirs: &Dirs, id: &str) -> bool {
    !active_files(dirs, id).is_empty()
}

/// Starts the app the way its metadata says to. A `--command` taken from there would be split
/// into arguments by the desktop, letting an app add `flatpak run` options.
fn exec_line(id: &str) -> String {
    format!("flatpak run {id}")
}

/// What the desktop file says: a plain entry that starts the app with `flatpak run`.
fn entry_text(id: &str, name: &str, hidden: bool) -> String {
    let mut keys = vec![
        ("Type".to_string(), "Application".to_string()),
        ("Name".to_string(), name.replace(['\n', '\r'], " ")),
    ];
    if hidden {
        keys.push(("Hidden".to_string(), "true".to_string()));
    } else {
        keys.push(("Exec".to_string(), exec_line(id)));
    }
    keys.push(("X-Flatpak".to_string(), id.to_string()));
    keys.push((CREATED_KEY.to_string(), "true".to_string()));
    KeyFile {
        groups: vec![(GROUP.to_string(), keys)],
    }
    .serialize()
}

/// Writes `file` in the user's directory through a temporary file, so the desktop never
/// reads half an entry.
fn write_user(dirs: &Dirs, file: &str, text: &str) -> io::Result<()> {
    fs::create_dir_all(&dirs.user)?;
    let tmp = dirs.user.join(format!(".{file}.tmp"));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, dirs.user.join(file))
}

/// Whether the user's `file` was written by emporio.
fn created_by_us(dirs: &Dirs, file: &str) -> bool {
    fs::read_to_string(dirs.user.join(file))
        .is_ok_and(|t| KeyFile::parse(&t).get(GROUP, CREATED_KEY) == Some("true"))
}

/// `text` without the `Hidden` key of its main group and with `line` added to that group;
/// every other line, comments included, stays as the user wrote it.
fn edit_entry(text: &str, line: Option<&str>) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let (mut main, mut found) = (false, false);
    for raw in text.split_inclusive('\n') {
        let trimmed = raw.trim();
        let header = trimmed.strip_prefix('[').and_then(|l| l.strip_suffix(']'));
        if let Some(group) = header {
            main = group == GROUP;
        } else if main
            && trimmed
                .split_once('=')
                .is_some_and(|(key, _)| key.trim_end() == "Hidden")
        {
            continue;
        }
        out.push_str(raw);
        if main && header.is_some() && !found {
            found = true;
            if let Some(line) = line {
                if !raw.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    if !found && let Some(line) = line {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("[{GROUP}]\n{line}\n"));
    }
    out
}

/// Whether the user's `file` is one emporio must not rewrite or delete.
fn is_the_users(dirs: &Dirs, file: &str) -> bool {
    dirs.user.join(file).exists() && !created_by_us(dirs, file)
}

/// Makes `id` start at login (`enabled`) or not.
///
/// The user's own entries are only edited in place: disabling sets `Hidden=true`, enabling
/// removes it. Where there is none, enabling writes `<id>.desktop`, and disabling removes the
/// entries emporio wrote and hides each system one with a same-named `Hidden=true` entry.
pub fn set_enabled_in(dirs: &Dirs, id: &str, name: &str, enabled: bool) -> io::Result<()> {
    let files = active_files(dirs, id);
    if enabled {
        if !files.is_empty() {
            return Ok(());
        }
        // One entry is enough: the app's own name first, else another of the user's.
        let own = format!("{id}.desktop");
        let users = if is_the_users(dirs, &own) {
            Some(own.clone())
        } else {
            entries_for(&dirs.user, id)
                .into_iter()
                .map(|e| e.file)
                .find(|file| !created_by_us(dirs, file))
        };
        let Some(file) = users else {
            return write_user(dirs, &own, &entry_text(id, name, false));
        };
        let text = fs::read_to_string(dirs.user.join(&file))?;
        // A bare `Hidden=true` override of a system entry has nothing to start.
        let exec = KeyFile::parse(&text)
            .get(GROUP, "Exec")
            .is_none()
            .then(|| format!("Exec={}", exec_line(id)));
        return write_user(dirs, &file, &edit_entry(&text, exec.as_deref()));
    }
    for file in files {
        if is_the_users(dirs, &file) {
            let text = fs::read_to_string(dirs.user.join(&file))?;
            write_user(dirs, &file, &edit_entry(&text, Some("Hidden=true")))?;
        } else if system_entry(dirs, &file).is_some() {
            write_user(dirs, &file, &entry_text(id, name, true))?;
        } else {
            match fs::remove_file(dirs.user.join(&file)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Whether the installed app `id` starts at login in this session.
pub fn is_enabled(id: &str) -> bool {
    Dirs::current().is_some_and(|dirs| is_enabled_in(&dirs, id))
}

/// Turns "start at login" on or off for the installed app `r`, naming the entry the way its
/// own desktop file does.
pub fn set_enabled(r: &InstalledRef, enabled: bool) -> Result<()> {
    let dirs = Dirs::current().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "no user configuration directory")
    })?;
    let installation = install::installations()
        .into_iter()
        .find(|i| i.scope == r.scope);
    let name = installation
        .as_ref()
        .and_then(|i| install::local_app(i, r))
        .map(|a| a.name)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| r.id.clone());
    set_enabled_in(&dirs, &r.id, &name, enabled)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(name: &str) -> Dirs {
        let root =
            std::env::temp_dir().join(format!("emporio-autostart-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let system = root.join("etc/autostart");
        fs::create_dir_all(&system).unwrap();
        Dirs {
            user: root.join("home/autostart"),
            system: vec![system],
        }
    }

    fn put(dir: &Path, file: &str, body: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join(file),
            format!("[Desktop Entry]\nType=Application\n{body}"),
        )
        .unwrap();
    }

    const ID: &str = "org.example.App";

    #[test]
    fn nothing_means_disabled() {
        assert!(!is_enabled_in(&dirs("none"), ID));
    }

    #[test]
    fn enable_writes_entry_and_disable_removes_it() {
        let d = dirs("toggle");
        set_enabled_in(&d, ID, "Example", true).unwrap();
        let text = fs::read_to_string(d.user.join(format!("{ID}.desktop"))).unwrap();
        let kf = KeyFile::parse(&text);
        assert_eq!(kf.get(GROUP, "Name"), Some("Example"));
        // No `--command`: the app's metadata could put `flatpak run` options in it.
        assert_eq!(kf.get(GROUP, "Exec"), Some("flatpak run org.example.App"));
        assert_eq!(kf.get(GROUP, "X-Flatpak"), Some(ID));
        assert!(is_enabled_in(&d, ID));
        set_enabled_in(&d, ID, "Example", false).unwrap();
        assert!(!d.user.join(format!("{ID}.desktop")).exists());
        assert!(!is_enabled_in(&d, ID));
    }

    #[test]
    fn hidden_user_entry_is_disabled_and_enabling_unhides_it() {
        let d = dirs("hidden");
        put(&d.user, &format!("{ID}.desktop"), "Hidden=true\n");
        assert!(!is_enabled_in(&d, ID));
        set_enabled_in(&d, ID, "Example", true).unwrap();
        assert!(is_enabled_in(&d, ID));
        let text = fs::read_to_string(d.user.join(format!("{ID}.desktop"))).unwrap();
        assert!(text.contains("Exec=flatpak run org.example.App\n"));
        assert!(!text.contains("Hidden"));
    }

    #[test]
    fn portal_entry_with_x_flatpak_matches() {
        let d = dirs("portal");
        put(
            &d.user,
            "portal-made.desktop",
            &format!("X-Flatpak={ID}\nExec=x\n"),
        );
        assert!(is_enabled_in(&d, ID));
        assert!(!is_enabled_in(&d, "org.example.Other"));
        set_enabled_in(&d, ID, "Example", false).unwrap();
        // Not written by emporio: kept, hidden in place.
        let text = fs::read_to_string(d.user.join("portal-made.desktop")).unwrap();
        let kf = KeyFile::parse(&text);
        assert_eq!(kf.get(GROUP, "Hidden"), Some("true"));
        assert_eq!(kf.get(GROUP, "Exec"), Some("x"));
        assert!(!is_enabled_in(&d, ID));
    }

    #[test]
    fn system_entry_is_shadowed_by_hidden_user_entry() {
        let d = dirs("system");
        put(&d.system[0], &format!("{ID}.desktop"), "Exec=x\n");
        assert!(is_enabled_in(&d, ID));
        // Enabling what is already on changes nothing.
        set_enabled_in(&d, ID, "Example", true).unwrap();
        assert!(!d.user.exists());
        set_enabled_in(&d, ID, "Example", false).unwrap();
        let shadow = fs::read_to_string(d.user.join(format!("{ID}.desktop"))).unwrap();
        assert_eq!(KeyFile::parse(&shadow).get(GROUP, "Hidden"), Some("true"));
        assert!(!is_enabled_in(&d, ID));
        assert!(d.system[0].join(format!("{ID}.desktop")).exists());
        set_enabled_in(&d, ID, "Example", true).unwrap();
        assert!(is_enabled_in(&d, ID));
    }

    #[test]
    fn hidden_system_entry_does_not_start_the_app() {
        let d = dirs("syshidden");
        put(
            &d.system[0],
            "other.desktop",
            &format!("X-Flatpak={ID}\nHidden=true\n"),
        );
        assert!(!is_enabled_in(&d, ID));
    }

    #[test]
    fn system_x_flatpak_entry_is_shadowed_by_its_own_file_name() {
        let d = dirs("sysxf");
        put(&d.system[0], "boot.desktop", &format!("X-Flatpak={ID}\n"));
        assert!(is_enabled_in(&d, ID));
        set_enabled_in(&d, ID, "Example", false).unwrap();
        assert!(d.user.join("boot.desktop").exists());
        assert!(!is_enabled_in(&d, ID));
    }

    #[test]
    fn the_users_own_entry_is_only_toggled_in_place() {
        let d = dirs("custom");
        let file = format!("{ID}.desktop");
        let mine = "# mine\n[Desktop Entry]\nType=Application\nName[it]=Mia\n\
                    Exec=flatpak run org.example.App --quiet\n\n[Desktop Action x]\nHidden=false\n";
        fs::create_dir_all(&d.user).unwrap();
        fs::write(d.user.join(&file), mine).unwrap();
        put(&d.system[0], &file, "Exec=x\n");
        let read = || fs::read_to_string(d.user.join(&file)).unwrap();
        set_enabled_in(&d, ID, "Example", false).unwrap();
        assert_eq!(
            read(),
            mine.replace("[Desktop Entry]\n", "[Desktop Entry]\nHidden=true\n")
        );
        assert!(!is_enabled_in(&d, ID));
        set_enabled_in(&d, ID, "Example", true).unwrap();
        assert_eq!(read(), mine);
    }
}
