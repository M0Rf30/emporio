//! Default applications for file types and URL schemes: the user's side of the XDG MIME
//! Applications specification.
//!
//! What an installed app can open comes from the `MimeType=` of its exported desktop files
//! (`<installation>/exports/share/applications/<id>*.desktop`). Who opens a type now is
//! resolved in the spec's order: `$XDG_CONFIG_HOME`, `$XDG_CONFIG_DIRS`, then the deprecated
//! `$XDG_DATA_HOME/applications` and `$XDG_DATA_DIRS/applications`, where each directory's
//! `<desktop>-mimeapps.list` comes before its `mimeapps.list`, and the first listed desktop id
//! that exists wins. Making an app the default edits `$XDG_CONFIG_HOME/mimeapps.list` in
//! place and keeps every other line (comments, unknown groups and keys) as it was.
//!
//! Inside a Flatpak sandbox the system directories are read under `/run/host`, and the user's
//! files are the ones granted by `--filesystem=xdg-config/mimeapps.list`. That grant is a
//! single-file bind mount: it exists only if the file did when the app started, and the file
//! cannot be renamed over. So the file is rewritten by truncating it, and a user file the
//! sandbox cannot see is read and written on the host through `flatpak-spawn --host`.

use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::OsStr,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use i18n_embed::LanguageLoader;

use crate::{Error, Installation, Result, install, keyfile::KeyFile};

const DEFAULTS: &str = "Default Applications";
const REMOVED: &str = "Removed Associations";
const LIST: &str = "mimeapps.list";
/// Where a sandbox sees the host's `/etc` and `/usr` (`host-etc`, `host-os`).
const HOST_ROOT: &str = "/run/host";

// ───────────────────────────── mimeapps.list ─────────────────────────────

/// A `mimeapps.list` file kept as its lines, so that editing a key leaves everything else
/// (comments, blank lines, groups and keys this module does not know) byte for byte.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MimeApps {
    /// Each line with its terminator, if it has one.
    lines: Vec<String>,
}

/// The `[group]` a line opens.
fn group_of(line: &str) -> Option<&str> {
    line.trim().strip_prefix('[')?.strip_suffix(']')
}

/// `key=value` of an entry line; `None` for comments, blanks and group headers.
fn entry_of(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim_end(), value.trim_start()))
}

/// The desktop ids of a list value, in order.
fn ids_of(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

impl MimeApps {
    pub fn parse(text: &str) -> MimeApps {
        MimeApps {
            lines: text.split_inclusive('\n').map(str::to_string).collect(),
        }
    }

    pub fn to_text(&self) -> String {
        self.lines.concat()
    }

    /// The line holding `key` (the last one, as GKeyFile reads a repeated key) in the groups
    /// named `group`, and where a new key of that group goes: after its last entry.
    fn locate(&self, group: &str, key: &str) -> (Option<usize>, Option<usize>) {
        let (mut entry, mut insert_at) = (None, None);
        let mut inside = false;
        for (ix, line) in self.lines.iter().enumerate() {
            if let Some(name) = group_of(line) {
                inside = name == group;
                if inside {
                    insert_at = Some(ix + 1);
                }
            } else if inside && let Some((k, _)) = entry_of(line) {
                insert_at = Some(ix + 1);
                if k == key {
                    entry = Some(ix);
                }
            }
        }
        (entry, insert_at)
    }

    /// The desktop ids listed for `key` in `group`.
    pub fn get(&self, group: &str, key: &str) -> Vec<String> {
        self.locate(group, key)
            .0
            .and_then(|ix| entry_of(&self.lines[ix]))
            .map(|(_, value)| ids_of(value))
            .unwrap_or_default()
    }

    /// The desktop ids `[Default Applications]` lists for `mime`, best first.
    pub fn defaults(&self, mime: &str) -> Vec<String> {
        self.get(DEFAULTS, mime)
    }

    /// Lists `ids` for `key` in `group`: the key's line is rewritten (or removed when `ids`
    /// is empty), or added to the group, which is created at the end when missing.
    /// Returns whether the text changed.
    pub fn set(&mut self, group: &str, key: &str, ids: &[String]) -> bool {
        let (entry, insert_at) = self.locate(group, key);
        let current = entry
            .and_then(|ix| entry_of(&self.lines[ix]))
            .map(|(_, value)| ids_of(value));
        if current.as_deref().unwrap_or_default() == ids {
            return false;
        }
        match (entry, ids.is_empty()) {
            (Some(ix), true) => {
                self.lines.remove(ix);
            }
            (Some(ix), false) => {
                let end = line_end(&self.lines[ix]);
                self.lines[ix] = format!("{key}={}{end}", join(ids));
            }
            (None, true) => {}
            (None, false) => {
                let line = format!("{key}={}\n", join(ids));
                match insert_at {
                    Some(at) => {
                        self.terminate_before(at);
                        self.lines.insert(at, line);
                    }
                    None => {
                        self.terminate_before(self.lines.len());
                        if self.lines.last().is_some_and(|l| !l.trim().is_empty()) {
                            self.lines.push("\n".to_string());
                        }
                        self.lines.push(format!("[{group}]\n"));
                        self.lines.push(line);
                    }
                }
            }
        }
        true
    }

    /// Gives the line before `at` a terminator, so that a line can follow it.
    fn terminate_before(&mut self, at: usize) {
        if let Some(prev) = at.checked_sub(1).and_then(|ix| self.lines.get_mut(ix))
            && !prev.ends_with('\n')
        {
            prev.push('\n');
        }
    }

    /// Makes `id` the default for `mime`: first in the list, the other entries kept behind
    /// it as fallbacks, and no longer in `[Removed Associations]`. With `create` false a
    /// file that lists no default for `mime` is left alone.
    pub fn make_default(&mut self, mime: &str, id: &str, create: bool) -> bool {
        let current = self.defaults(mime);
        if !create && current.is_empty() {
            return false;
        }
        let mut next = vec![id.to_string()];
        next.extend(current.into_iter().filter(|other| other != id));
        let mut changed = self.set(DEFAULTS, mime, &next);
        if create {
            let removed: Vec<String> = self
                .get(REMOVED, mime)
                .into_iter()
                .filter(|other| other != id)
                .collect();
            changed |= self.set(REMOVED, mime, &removed);
        }
        changed
    }
}

fn join(ids: &[String]) -> String {
    let mut out = ids.join(";");
    out.push(';');
    out
}

/// The terminator of `line`, so a rewritten line keeps its style.
fn line_end(line: &str) -> &'static str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

// ───────────────────────────── where the files are ─────────────────────────────

/// The directories the specification names, as this process sees them.
#[derive(Clone, Debug)]
pub struct Layout {
    pub config_home: PathBuf,
    pub config_dirs: Vec<PathBuf>,
    pub data_home: PathBuf,
    pub data_dirs: Vec<PathBuf>,
    /// `$XDG_CURRENT_DESKTOP`, lower-cased, in order of preference.
    pub desktops: Vec<String>,
    /// Application directories that are not in `$XDG_DATA_DIRS` here: Flatpak's exports.
    pub extra_apps: Vec<PathBuf>,
    pub sandboxed: bool,
}

/// One `mimeapps.list` a lookup consults.
struct Source {
    path: PathBuf,
    /// Under the user's home, so on the host when we are sandboxed and cannot see it.
    user: bool,
}

/// An absolute path, or `None` for anything else, as the XDG specs say to ignore.
fn absolute(value: Option<String>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|p| p.is_absolute())
}

fn dirs_of(value: Option<String>, default: &[&str], prefix: &str) -> Vec<PathBuf> {
    let listed: Vec<PathBuf> = value
        .as_deref()
        .unwrap_or_default()
        .split(':')
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .collect();
    let dirs = if listed.is_empty() {
        default.iter().map(PathBuf::from).collect()
    } else {
        listed
    };
    dirs.into_iter()
        .map(|d| {
            if prefix.is_empty() {
                d
            } else {
                Path::new(prefix).join(d.strip_prefix("/").unwrap_or(&d))
            }
        })
        .collect()
}

impl Layout {
    /// From the environment. In a sandbox the host's user directories come from
    /// `HOST_XDG_*_HOME` (flatpak overrides the plain variables with the app's private ones),
    /// and the host's own `XDG_*_DIRS` are not known, so their defaults are used.
    pub fn detect() -> Result<Layout> {
        let exports = install::installations()
            .iter()
            .map(exports_dir)
            .collect::<Vec<_>>();
        Layout::from_env(
            |key| std::env::var(key).ok().filter(|v| !v.is_empty()),
            install::sandboxed(),
            exports,
        )
    }

    fn from_env(
        env: impl Fn(&str) -> Option<String>,
        sandboxed: bool,
        extra_apps: Vec<PathBuf>,
    ) -> Result<Layout> {
        let home = absolute(env("HOME"))
            .ok_or_else(|| Error::Io(io::Error::new(io::ErrorKind::NotFound, "HOME is not set")))?;
        let user_dir = |var: &str, host_var: &str, fallback: &str| {
            absolute(env(if sandboxed { host_var } else { var })).unwrap_or(home.join(fallback))
        };
        let prefix = if sandboxed { HOST_ROOT } else { "" };
        let (config_dirs, data_dirs) = if sandboxed {
            (None, None)
        } else {
            (env("XDG_CONFIG_DIRS"), env("XDG_DATA_DIRS"))
        };
        Ok(Layout {
            config_home: user_dir("XDG_CONFIG_HOME", "HOST_XDG_CONFIG_HOME", ".config"),
            config_dirs: dirs_of(config_dirs, &["/etc/xdg"], prefix),
            data_home: user_dir("XDG_DATA_HOME", "HOST_XDG_DATA_HOME", ".local/share"),
            data_dirs: dirs_of(data_dirs, &["/usr/local/share", "/usr/share"], prefix),
            desktops: env("XDG_CURRENT_DESKTOP")
                .unwrap_or_default()
                .split(':')
                .filter(|d| !d.is_empty())
                .map(str::to_lowercase)
                .collect(),
            extra_apps,
            sandboxed,
        })
    }

    /// `<desktop>-mimeapps.list` for each desktop, then `mimeapps.list`, in `dir`.
    fn lists_in(&self, dir: &Path) -> Vec<PathBuf> {
        self.desktops
            .iter()
            .map(|d| dir.join(format!("{d}-{LIST}")))
            .chain([dir.join(LIST)])
            .collect()
    }

    /// Every file a lookup reads, strongest first.
    fn sources(&self) -> Vec<Source> {
        let mut out = Vec::new();
        let mut add = |dir: PathBuf, user: bool| {
            out.extend(
                self.lists_in(&dir)
                    .into_iter()
                    .map(|path| Source { path, user }),
            );
        };
        add(self.config_home.clone(), true);
        for dir in &self.config_dirs {
            add(dir.clone(), false);
        }
        // Deprecated, but still read by GLib and others.
        add(self.data_home.join("applications"), true);
        for dir in &self.data_dirs {
            add(dir.join("applications"), false);
        }
        out
    }

    /// Where the user's choices are written.
    fn user_list(&self) -> PathBuf {
        self.config_home.join(LIST)
    }

    /// Where `.desktop` files are looked up, first match wins.
    fn application_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.data_home.join("applications")];
        dirs.extend(self.data_dirs.iter().map(|d| d.join("applications")));
        for dir in &self.extra_apps {
            if !dirs.contains(dir) {
                dirs.push(dir.clone());
            }
        }
        dirs
    }
}

/// The directory where flatpak exports the desktop files of an installation's apps.
pub fn exports_dir(installation: &Installation) -> PathBuf {
    installation.path.join("exports/share/applications")
}

// ───────────────────────────── reading and writing files ─────────────────────────────

fn read_direct(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// `flatpak-spawn --host sh -c <script> sh <args>`.
fn host_sh(script: &str, args: &[&OsStr]) -> Command {
    let mut command = Command::new("flatpak-spawn");
    command
        .args(["--host", "sh", "-c", script, "sh"])
        .args(args);
    command
}

fn failed(what: &str, stderr: &[u8]) -> Error {
    Error::Io(io::Error::other(format!(
        "{what}: {}",
        String::from_utf8_lossy(stderr).trim()
    )))
}

/// Files of the host the sandbox cannot see, in one call: each file's text, or `None` for a
/// file that does not exist.
fn host_read(paths: &[&Path]) -> Result<Vec<Option<String>>> {
    // Each file is announced by RS (0x1e) and its path's end by US (0x1f); `-e` tells a
    // missing file from an empty one.
    const SCRIPT: &str = r#"for f in "$@"; do printf '\036'; if [ -e "$f" ]; then printf 'y\037'; cat -- "$f"; else printf 'n\037'; fi; done"#;
    let args: Vec<&OsStr> = paths.iter().map(|p| p.as_os_str()).collect();
    let output = host_sh(SCRIPT, &args).output()?;
    if !output.status.success() {
        return Err(failed("reading on the host", &output.stderr));
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|e| Error::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
    let parts: Vec<Option<String>> = text
        .split('\x1e')
        .skip(1)
        .map(|chunk| match chunk.split_once('\x1f') {
            Some(("y", body)) => Some(body.to_string()),
            _ => None,
        })
        .collect();
    if parts.len() != paths.len() {
        return Err(failed("reading on the host", b"unexpected output"));
    }
    Ok(parts)
}

fn host_write(path: &Path, text: &str) -> Result<()> {
    let mut child = host_sh(
        r#"mkdir -p -- "$(dirname -- "$1")" && cat > "$1""#,
        &[path.as_os_str()],
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .spawn()?;
    let sent = child
        .stdin
        .take()
        .map_or(Ok(()), |mut stdin| stdin.write_all(text.as_bytes()));
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(failed("writing on the host", &output.stderr));
    }
    sent?;
    Ok(())
}

/// Truncates and rewrites the file instead of renaming a new one over it: a single-file
/// bind mount cannot be replaced, and a symlink (a dotfile manager's) keeps pointing.
fn write_in_place(path: &Path, text: &str) -> Result<()> {
    if !path.exists()
        && let Some(dir) = path.parent()
    {
        fs::create_dir_all(dir)?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    file.write_all(text.as_bytes())?;
    Ok(())
}

/// The text of each source, `None` for a file that does not exist. A user's file the sandbox
/// cannot see is asked of the host, all of them in one call.
fn read_sources(layout: &Layout, sources: &[Source]) -> Result<Vec<Option<String>>> {
    let mut texts = sources
        .iter()
        .map(|s| read_direct(&s.path))
        .collect::<Result<Vec<_>>>()?;
    if layout.sandboxed {
        let hidden: Vec<usize> = (0..sources.len())
            .filter(|&ix| texts[ix].is_none() && sources[ix].user)
            .collect();
        if !hidden.is_empty() {
            let paths: Vec<&Path> = hidden
                .iter()
                .map(|&ix| sources[ix].path.as_path())
                .collect();
            for (ix, text) in hidden.into_iter().zip(host_read(&paths)?) {
                texts[ix] = text;
            }
        }
    }
    Ok(texts)
}

/// Writes a user file: in place when this process can see it, on the host when it cannot.
fn write_user_file(layout: &Layout, path: &Path, text: &str) -> Result<()> {
    if layout.sandboxed && !path.exists() {
        host_write(path, text)
    } else {
        write_in_place(path, text)
    }
}

// ───────────────────────────── desktop files ─────────────────────────────

/// The desktop files of the system, found by desktop id.
struct Applications {
    dirs: Vec<PathBuf>,
    found: RefCell<HashMap<String, Option<PathBuf>>>,
}

/// `dir/id`, or the file the id names in a subdirectory: `kde-foo.desktop` is
/// `dir/kde/foo.desktop`.
fn find_in(dir: &Path, id: &str) -> Option<PathBuf> {
    let direct = dir.join(id);
    if direct.is_file() {
        return Some(direct);
    }
    id.match_indices('-').find_map(|(ix, _)| {
        let sub = dir.join(&id[..ix]);
        sub.is_dir().then(|| find_in(&sub, &id[ix + 1..])).flatten()
    })
}

impl Applications {
    fn new(layout: &Layout) -> Applications {
        Applications {
            dirs: layout.application_dirs(),
            found: RefCell::default(),
        }
    }

    fn find(&self, id: &str) -> Option<PathBuf> {
        self.found
            .borrow_mut()
            .entry(id.to_string())
            .or_insert_with(|| self.dirs.iter().find_map(|dir| find_in(dir, id)))
            .clone()
    }

    /// The name of the app `id`, in `lang` when its file has one; the id without `.desktop`
    /// when the file is gone.
    fn name(&self, id: &str, lang: &str) -> String {
        self.find(id)
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| name_of(&text, lang))
            .unwrap_or_else(|| id.strip_suffix(".desktop").unwrap_or(id).to_string())
    }
}

fn name_of(text: &str, lang: &str) -> Option<String> {
    let file = KeyFile::parse(text);
    [format!("Name[{lang}]"), "Name".to_string()]
        .iter()
        .find_map(|key| file.get("Desktop Entry", key))
        .filter(|n| !n.is_empty())
        .map(str::to_string)
}

/// A desktop file of an app and the types it opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handler {
    pub desktop_id: String,
    pub mime_types: Vec<String>,
}

/// The exported desktop files of app `app_id` in `dir`: `<id>.desktop` first, then any other
/// `<id>.*.desktop` (flatpak exports those too) by name. Hidden entries and entries that
/// open nothing are left out.
pub fn handlers_in(dir: &Path, app_id: &str) -> Vec<Handler> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let own = format!("{app_id}.desktop");
    let prefix = format!("{app_id}.");
    let mut files: Vec<String> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| *n == own || (n.starts_with(&prefix) && n.ends_with(".desktop")))
        .collect();
    files.sort_by(|a, b| (*b == own).cmp(&(*a == own)).then_with(|| a.cmp(b)));
    files
        .into_iter()
        .filter_map(|desktop_id| {
            let text = fs::read_to_string(dir.join(&desktop_id)).ok()?;
            let file = KeyFile::parse(&text);
            if file.get("Desktop Entry", "Hidden") == Some("true") {
                return None;
            }
            let mut mime_types: Vec<String> = Vec::new();
            for t in ids_of(file.get("Desktop Entry", "MimeType").unwrap_or_default()) {
                if valid_mime(&t) && !mime_types.contains(&t) {
                    mime_types.push(t);
                }
            }
            (!mime_types.is_empty()).then_some(Handler {
                desktop_id,
                mime_types,
            })
        })
        .collect()
}

/// A type that can be a key of a `mimeapps.list` line.
fn valid_mime(mime: &str) -> bool {
    mime.contains('/')
        && !mime.contains(|c: char| c.is_whitespace() || c.is_control() || "=;[]".contains(c))
}

fn valid_desktop_id(id: &str) -> bool {
    id.ends_with(".desktop") && !id.contains(|c: char| c.is_control() || "=;/".contains(c))
}

// ───────────────────────────── categories ─────────────────────────────

/// What a person calls a group of types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Browser,
    Email,
    Pdf,
    Documents,
    Images,
    Video,
    Audio,
    Text,
    Archives,
    Other,
}

impl Category {
    pub const ALL: [Category; 10] = [
        Category::Browser,
        Category::Email,
        Category::Pdf,
        Category::Documents,
        Category::Images,
        Category::Video,
        Category::Audio,
        Category::Text,
        Category::Archives,
        Category::Other,
    ];
}

fn is_archive(mime: &str) -> bool {
    let Some(sub) = mime.strip_prefix("application/") else {
        return false;
    };
    let sub = sub.strip_prefix("x-").unwrap_or(sub);
    matches!(
        sub,
        "zip"
            | "zip-compressed"
            | "gzip"
            | "tar"
            | "7z-compressed"
            | "rar"
            | "rar-compressed"
            | "bzip"
            | "bzip2"
            | "xz"
            | "zstd"
            | "lzma"
            | "lzip"
            | "lzop"
            | "cpio"
            | "compress"
            | "archive"
            | "arj"
            | "lha"
            | "lzh"
            | "ar"
            | "deb"
            | "rpm"
            | "vnd.rar"
            | "vnd.ms-cab-compressed"
            | "cabinet"
            | "java-archive"
    ) || sub.ends_with("-compressed-tar")
        || sub.starts_with("compressed-tar")
        || sub.starts_with("tar")
}

fn is_document(mime: &str) -> bool {
    const PREFIXES: [&str; 5] = [
        "application/vnd.oasis.opendocument.",
        "application/vnd.openxmlformats-officedocument.",
        "application/vnd.ms-",
        "application/vnd.sun.xml.",
        "application/vnd.stardivision.",
    ];
    const EXACT: [&str; 16] = [
        "application/msword",
        "application/rtf",
        "application/epub+zip",
        "application/postscript",
        "application/x-mobipocket-ebook",
        "application/x-abiword",
        "application/x-fictionbook+xml",
        "application/x-cbz",
        "application/x-cbr",
        "application/x-cb7",
        "application/x-cbt",
        "application/x-djvu",
        "application/vnd.djvu",
        "image/vnd.djvu",
        "image/vnd.djvu+multipage",
        "application/x-dvi",
    ];
    EXACT.contains(&mime) || PREFIXES.iter().any(|p| mime.starts_with(p))
}

/// The group `mime` belongs to.
pub fn category_of(mime: &str) -> Category {
    match mime {
        "x-scheme-handler/http"
        | "x-scheme-handler/https"
        | "text/html"
        | "application/xhtml+xml" => return Category::Browser,
        "x-scheme-handler/mailto" => return Category::Email,
        "application/pdf"
        | "application/x-pdf"
        | "application/x-bzpdf"
        | "application/x-gzpdf"
        | "application/x-xzpdf" => return Category::Pdf,
        "application/ogg" | "application/x-ogg" => return Category::Audio,
        "application/json" | "application/xml" | "application/x-shellscript" => {
            return Category::Text;
        }
        _ => {}
    }
    if is_archive(mime) {
        return Category::Archives;
    }
    if is_document(mime) {
        return Category::Documents;
    }
    match mime.split_once('/') {
        Some(("image", _)) => Category::Images,
        Some(("video", _)) => Category::Video,
        Some(("audio", _)) => Category::Audio,
        Some(("text", _)) => Category::Text,
        _ => Category::Other,
    }
}

fn is_web_scheme(mime: &str) -> bool {
    matches!(mime, "x-scheme-handler/http" | "x-scheme-handler/https")
}

// ───────────────────────────── who opens what ─────────────────────────────

/// The layers of `mimeapps.list` files and the desktop files they point at.
struct Resolver {
    layers: Vec<MimeApps>,
    apps: Applications,
    lang: String,
}

impl Resolver {
    fn load(layout: &Layout) -> Result<Resolver> {
        let sources = layout.sources();
        let layers = read_sources(layout, &sources)?
            .into_iter()
            .flatten()
            .map(|text| MimeApps::parse(&text))
            .collect();
        let lang = crate::i18n::LANGUAGE_LOADER
            .current_language()
            .language
            .to_string();
        Ok(Resolver {
            layers,
            apps: Applications::new(layout),
            lang,
        })
    }

    /// The first desktop id some layer lists for `mime` whose desktop file exists.
    fn default_for(&self, mime: &str) -> Option<String> {
        self.layers
            .iter()
            .flat_map(|layer| layer.defaults(mime))
            .find(|id| self.apps.find(id).is_some())
    }
}

/// What making one app the default means for one group of types.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub category: Category,
    /// The desktop file that becomes the default.
    pub desktop_id: String,
    /// The types of the category that file opens.
    pub types: Vec<String>,
    /// For how many of `types` the app is the default now.
    pub defaults: usize,
    /// The names of the other apps that are the default for the rest, without repeats.
    pub others: Vec<String>,
}

impl Row {
    pub fn is_default(&self) -> bool {
        self.defaults == self.types.len()
    }
}

/// The types of `category` that `handler` opens; a browser needs to open web links.
fn types_in(handler: &Handler, category: Category) -> Vec<&String> {
    let types: Vec<&String> = handler
        .mime_types
        .iter()
        .filter(|t| category_of(t) == category)
        .collect();
    if category == Category::Browser && !types.iter().any(|t| is_web_scheme(t)) {
        return Vec::new();
    }
    types
}

fn rows_of(handlers: &[Handler], resolver: &Resolver) -> Vec<Row> {
    let own = |id: &str| handlers.iter().any(|h| h.desktop_id == id);
    Category::ALL
        .into_iter()
        .filter_map(|category| {
            // The file that opens most of the group stands for the app; the first on a tie.
            let (handler, types) = handlers
                .iter()
                .map(|h| (h, types_in(h, category)))
                .reduce(|best, next| {
                    if next.1.len() > best.1.len() {
                        next
                    } else {
                        best
                    }
                })
                .filter(|(_, types)| !types.is_empty())?;
            let mut defaults = 0;
            let mut others: Vec<String> = Vec::new();
            for mime in &types {
                match resolver.default_for(mime) {
                    Some(id) if own(&id) => defaults += 1,
                    Some(id) => {
                        let name = resolver.apps.name(&id, &resolver.lang);
                        if !others.contains(&name) {
                            others.push(name);
                        }
                    }
                    None => {}
                }
            }
            Some(Row {
                category,
                desktop_id: handler.desktop_id.clone(),
                types: types.into_iter().cloned().collect(),
                defaults,
                others,
            })
        })
        .collect()
}

/// What app `app_id` can be the default for, from its desktop files in `exports`, and how
/// it stands now.
pub fn rows(app_id: &str, exports: &Path) -> Result<Vec<Row>> {
    let handlers = handlers_in(exports, app_id);
    if handlers.is_empty() {
        return Ok(Vec::new());
    }
    let resolver = Resolver::load(&Layout::detect()?)?;
    Ok(rows_of(&handlers, &resolver))
}

/// Makes `desktop_id` the default for `types`, in the user's `mimeapps.list`. A
/// `<desktop>-mimeapps.list` of the user's that already names a default for one of the types
/// says it too, or it would still win.
pub fn set_default(desktop_id: &str, types: &[String]) -> Result<()> {
    set_default_in(&Layout::detect()?, desktop_id, types)
}

/// Held across the read-modify-write of the user's lists: the UI sets defaults of several
/// groups from separate threads, and an unserialized pair would drop one of the changes.
static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn set_default_in(layout: &Layout, desktop_id: &str, types: &[String]) -> Result<()> {
    if !valid_desktop_id(desktop_id) || types.is_empty() || !types.iter().all(|t| valid_mime(t)) {
        return Err(Error::Parse(format!("{desktop_id}: {types:?}")));
    }
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let user = layout.user_list();
    let mut targets: Vec<(PathBuf, bool)> = layout
        .desktops
        .iter()
        .map(|d| (layout.config_home.join(format!("{d}-{LIST}")), false))
        .collect();
    targets.push((user, true));
    let sources: Vec<Source> = targets
        .iter()
        .map(|(path, _)| Source {
            path: path.clone(),
            user: true,
        })
        .collect();
    for ((path, create), text) in targets.iter().zip(read_sources(layout, &sources)?) {
        if text.is_none() && !create {
            continue;
        }
        let text = text.unwrap_or_default();
        let mut file = MimeApps::parse(&text);
        let mut changed = false;
        for mime in types {
            changed |= file.make_default(mime, desktop_id, *create);
        }
        if changed {
            write_user_file(layout, path, &file.to_text())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST_TEXT: &str = "\
# Written by hand
[Default Applications]
text/html=firefox.desktop
x-scheme-handler/http=firefox.desktop;chromium.desktop
; odd comment
x-unknown/thing=thing.desktop

[Added Associations]
text/html=firefox.desktop;
text/plain=gedit.desktop

[Removed Associations]
x-scheme-handler/https=helium.desktop;firefox.desktop;

[Custom Group]
Setting = value
";

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(ToString::to_string).collect()
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("emporio-mime-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn untouched_file_round_trips_byte_for_byte() {
        for text in [LIST_TEXT, "", "no newline at end=x", "[a]\r\nk=v\r\n\r\n"] {
            assert_eq!(MimeApps::parse(text).to_text(), text);
        }
    }

    #[test]
    fn reads_lists_with_or_without_trailing_semicolon() {
        let f = MimeApps::parse(LIST_TEXT);
        assert_eq!(f.defaults("text/html"), s(&["firefox.desktop"]));
        assert_eq!(
            f.defaults("x-scheme-handler/http"),
            s(&["firefox.desktop", "chromium.desktop"])
        );
        assert_eq!(
            f.get("Added Associations", "text/html"),
            s(&["firefox.desktop"])
        );
        assert!(f.defaults("image/png").is_empty());
        // The same key in another group is not a default.
        assert!(f.defaults("text/plain").is_empty());
    }

    #[test]
    fn make_default_edits_only_the_lines_it_must() {
        let mut f = MimeApps::parse(LIST_TEXT);
        assert!(f.make_default("x-scheme-handler/https", "helium.desktop", true));
        assert!(f.make_default("x-scheme-handler/http", "helium.desktop", true));
        assert!(f.make_default("image/png", "viewer.desktop", true));
        let out = f.to_text();
        let expected = LIST_TEXT
            .replace(
                "x-scheme-handler/http=firefox.desktop;chromium.desktop\n",
                "x-scheme-handler/http=helium.desktop;firefox.desktop;chromium.desktop;\n",
            )
            // The new default goes at the end of its group, before the blank line.
            .replace(
                "x-unknown/thing=thing.desktop\n",
                "x-unknown/thing=thing.desktop\nx-scheme-handler/https=helium.desktop;\nimage/png=viewer.desktop;\n",
            )
            // No longer removed for the type, the other removed entry stays.
            .replace(
                "x-scheme-handler/https=helium.desktop;firefox.desktop;",
                "x-scheme-handler/https=firefox.desktop;",
            );
        assert_eq!(out, expected);
    }

    #[test]
    fn default_moves_to_the_front_without_duplicates() {
        let mut f = MimeApps::parse("[Default Applications]\na/b=x.desktop;y.desktop;z.desktop\n");
        assert!(f.make_default("a/b", "z.desktop", true));
        assert_eq!(
            f.defaults("a/b"),
            s(&["z.desktop", "x.desktop", "y.desktop"])
        );
        // Already first: nothing to write.
        assert!(!f.make_default("a/b", "z.desktop", true));
        assert_eq!(
            f.to_text(),
            "[Default Applications]\na/b=z.desktop;x.desktop;y.desktop;\n"
        );
    }

    #[test]
    fn missing_group_and_missing_final_newline() {
        let mut f = MimeApps::parse("[Added Associations]\na/b=x.desktop");
        assert!(f.make_default("a/b", "y.desktop", true));
        assert_eq!(
            f.to_text(),
            "[Added Associations]\na/b=x.desktop\n\n[Default Applications]\na/b=y.desktop;\n"
        );
        let mut empty = MimeApps::default();
        assert!(empty.make_default("a/b", "y.desktop", true));
        assert_eq!(empty.to_text(), "[Default Applications]\na/b=y.desktop;\n");
    }

    #[test]
    fn existing_line_keeps_its_line_ending_and_comments_stay_put() {
        let mut f = MimeApps::parse("[Default Applications]\r\n# keep\r\na/b=x.desktop\r\n");
        f.make_default("a/b", "y.desktop", true);
        assert_eq!(
            f.to_text(),
            "[Default Applications]\r\n# keep\r\na/b=y.desktop;x.desktop;\r\n"
        );
    }

    #[test]
    fn without_create_a_file_that_names_no_default_is_left_alone() {
        let mut f = MimeApps::parse("[Default Applications]\na/b=x.desktop\n");
        assert!(!f.make_default("c/d", "y.desktop", false));
        assert!(f.make_default("a/b", "y.desktop", false));
        assert_eq!(f.defaults("a/b"), s(&["y.desktop", "x.desktop"]));
    }

    #[test]
    fn setting_an_empty_list_removes_the_key() {
        let mut f = MimeApps::parse("[Removed Associations]\na/b=x.desktop;\nc/d=y.desktop;\n");
        assert!(f.set("Removed Associations", "a/b", &[]));
        assert_eq!(f.to_text(), "[Removed Associations]\nc/d=y.desktop;\n");
        assert!(!f.set("Removed Associations", "a/b", &[]));
    }

    #[test]
    fn categories() {
        use Category::*;
        for (mime, want) in [
            ("x-scheme-handler/https", Browser),
            ("text/html", Browser),
            ("x-scheme-handler/mailto", Email),
            ("application/pdf", Pdf),
            ("image/png", Images),
            ("image/vnd.djvu", Documents),
            ("video/mp4", Video),
            ("audio/flac", Audio),
            ("application/ogg", Audio),
            ("text/plain", Text),
            ("text/x-python", Text),
            ("application/zip", Archives),
            ("application/x-compressed-tar", Archives),
            ("application/vnd.ms-cab-compressed", Archives),
            ("application/vnd.oasis.opendocument.text", Documents),
            ("application/epub+zip", Documents),
            ("x-scheme-handler/zed", Other),
            ("inode/directory", Other),
        ] {
            assert_eq!(category_of(mime), want, "{mime}");
        }
    }

    /// A user's home, a system `/usr/share`, one `/etc/xdg` and a Flatpak exports directory.
    struct Fixture {
        root: PathBuf,
        layout: Layout,
    }

    impl Fixture {
        fn new(name: &str, desktops: &[&str]) -> Fixture {
            let root = scratch(name);
            let layout = Layout {
                config_home: root.join("home/.config"),
                config_dirs: vec![root.join("etc/xdg")],
                data_home: root.join("home/.local/share"),
                data_dirs: vec![root.join("usr/share")],
                desktops: desktops.iter().map(ToString::to_string).collect(),
                extra_apps: vec![root.join("exports")],
                sandboxed: false,
            };
            Fixture { root, layout }
        }

        fn desktop(&self, dir: &str, id: &str, name: &str, mimes: &str) {
            put(
                &self.root.join(dir).join(id),
                &format!("[Desktop Entry]\nName={name}\nName[it]={name} (it)\nMimeType={mimes}\n"),
            );
        }
    }

    #[test]
    fn precedence_follows_the_specification() {
        let fx = Fixture::new("precedence", &["niri", "gnome"]);
        for id in ["a", "b", "c", "d", "e", "f", "g"] {
            fx.desktop(
                "usr/share/applications",
                &format!("{id}.desktop"),
                id,
                "x/y;",
            );
        }
        let at = |p: &str, text: &str| put(&fx.root.join(p), text);
        let list = |id: &str| format!("[Default Applications]\nx/y={id}.desktop\n");
        at("usr/share/applications/mimeapps.list", &list("g"));
        let resolve = |fx: &Fixture| Resolver::load(&fx.layout).unwrap().default_for("x/y");
        assert_eq!(resolve(&fx).as_deref(), Some("g.desktop"));
        at("usr/share/applications/gnome-mimeapps.list", &list("f"));
        assert_eq!(resolve(&fx).as_deref(), Some("f.desktop"));
        at("etc/xdg/mimeapps.list", &list("e"));
        assert_eq!(resolve(&fx).as_deref(), Some("e.desktop"));
        at("etc/xdg/gnome-mimeapps.list", &list("d"));
        assert_eq!(resolve(&fx).as_deref(), Some("d.desktop"));
        at("home/.config/mimeapps.list", &list("c"));
        assert_eq!(resolve(&fx).as_deref(), Some("c.desktop"));
        // The first desktop in $XDG_CURRENT_DESKTOP beats the second, and both beat the
        // plain file of the same directory.
        at("home/.config/gnome-mimeapps.list", &list("b"));
        assert_eq!(resolve(&fx).as_deref(), Some("b.desktop"));
        at("home/.config/niri-mimeapps.list", &list("a"));
        assert_eq!(resolve(&fx).as_deref(), Some("a.desktop"));
    }

    #[test]
    fn a_default_whose_desktop_file_is_gone_is_skipped() {
        let fx = Fixture::new("stale", &[]);
        fx.desktop("exports", "new.desktop", "New", "x/y;");
        put(
            &fx.root.join("home/.config/mimeapps.list"),
            "[Default Applications]\nx/y=gone.desktop;new.desktop\n",
        );
        put(
            &fx.root.join("etc/xdg/mimeapps.list"),
            "[Default Applications]\nx/y=also-gone.desktop\n",
        );
        let r = Resolver::load(&fx.layout).unwrap();
        assert_eq!(r.default_for("x/y").as_deref(), Some("new.desktop"));
        assert_eq!(r.default_for("z/z"), None);
    }

    #[test]
    fn handlers_are_the_apps_own_files() {
        let fx = Fixture::new("handlers", &[]);
        let dir = fx.root.join("exports");
        fx.desktop(
            "exports",
            "org.x.App.desktop",
            "App",
            "image/png;image/png;bad;a=b/c;",
        );
        fx.desktop("exports", "org.x.App.Extra.desktop", "Extra", "image/jpeg;");
        fx.desktop("exports", "org.x.App.Empty.desktop", "Empty", "");
        fx.desktop(
            "exports",
            "org.x.AppOther.desktop",
            "Other app",
            "image/gif;",
        );
        put(
            &dir.join("org.x.App.Gone.desktop"),
            "[Desktop Entry]\nName=Gone\nHidden=true\nMimeType=image/bmp;\n",
        );
        assert_eq!(
            handlers_in(&dir, "org.x.App"),
            vec![
                Handler {
                    desktop_id: "org.x.App.desktop".into(),
                    mime_types: s(&["image/png"]),
                },
                Handler {
                    desktop_id: "org.x.App.Extra.desktop".into(),
                    mime_types: s(&["image/jpeg"]),
                },
            ]
        );
    }

    #[test]
    fn rows_say_who_else_is_default_by_name() {
        let fx = Fixture::new("rows", &[]);
        fx.desktop(
            "exports",
            "net.x.Browser.desktop",
            "Helium",
            "x-scheme-handler/http;x-scheme-handler/https;text/html;image/png;",
        );
        fx.desktop(
            "usr/share/applications",
            "firefox.desktop",
            "Firefox",
            "text/html;",
        );
        put(
            &fx.root.join("home/.config/mimeapps.list"),
            "[Default Applications]\n\
             x-scheme-handler/http=net.x.Browser.desktop\n\
             x-scheme-handler/https=firefox.desktop\n\
             text/html=firefox.desktop\n",
        );
        let handlers = handlers_in(&fx.root.join("exports"), "net.x.Browser");
        let rows = rows_of(&handlers, &Resolver::load(&fx.layout).unwrap());
        assert_eq!(rows.len(), 2);
        let browser = &rows[0];
        assert_eq!(browser.category, Category::Browser);
        assert_eq!(browser.defaults, 1);
        assert!(!browser.is_default());
        assert_eq!(browser.others, s(&["Firefox"]));
        assert_eq!(browser.types.len(), 3);
        assert_eq!(rows[1].category, Category::Images);
        assert_eq!(rows[1].defaults, 0);
        assert!(rows[1].others.is_empty());
    }

    #[test]
    fn only_a_browser_gets_the_browser_row() {
        let fx = Fixture::new("not-browser", &[]);
        fx.desktop(
            "exports",
            "org.x.Editor.desktop",
            "Editor",
            "text/html;text/plain;",
        );
        let handlers = handlers_in(&fx.root.join("exports"), "org.x.Editor");
        let rows = rows_of(&handlers, &Resolver::load(&fx.layout).unwrap());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].category, Category::Text);
        assert_eq!(rows[0].types, s(&["text/plain"]));
    }

    #[test]
    fn names_are_localised_with_a_fallback() {
        assert_eq!(
            name_of("[Desktop Entry]\nName=A\nName[it]=B\n", "it").as_deref(),
            Some("B")
        );
        assert_eq!(
            name_of("[Desktop Entry]\nName=A\nName[it]=B\n", "de").as_deref(),
            Some("A")
        );
        let fx = Fixture::new("names", &[]);
        let apps = Applications::new(&fx.layout);
        assert_eq!(apps.name("missing.desktop", "it"), "missing");
    }

    #[test]
    fn set_default_writes_the_user_file_and_keeps_the_rest() {
        let fx = Fixture::new("write", &[]);
        let path = fx.root.join("home/.config/mimeapps.list");
        put(&path, LIST_TEXT);
        set_default_in(
            &fx.layout,
            "helium.desktop",
            &s(&["x-scheme-handler/https", "text/html"]),
        )
        .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let f = MimeApps::parse(&text);
        assert_eq!(
            f.defaults("text/html"),
            s(&["helium.desktop", "firefox.desktop"])
        );
        assert_eq!(f.defaults("x-scheme-handler/https"), s(&["helium.desktop"]));
        assert_eq!(
            f.get(REMOVED, "x-scheme-handler/https"),
            s(&["firefox.desktop"])
        );
        // Everything that was not asked for is as it was.
        for line in [
            "# Written by hand\n",
            "; odd comment\n",
            "Setting = value\n",
            "[Custom Group]\n",
        ] {
            assert!(text.contains(line), "{line}");
        }
        assert_eq!(
            f.get("Added Associations", "text/plain"),
            s(&["gedit.desktop"])
        );
        assert_eq!(f.defaults("x-unknown/thing"), s(&["thing.desktop"]));
    }

    #[test]
    fn concurrent_set_default_calls_keep_both_changes() {
        let fx = Fixture::new("concurrent", &[]);
        let path = fx.root.join("home/.config/mimeapps.list");
        put(&path, LIST_TEXT);
        for round in 0..20 {
            std::thread::scope(|scope| {
                let layout = &fx.layout;
                let a = scope.spawn(move || {
                    set_default_in(layout, &format!("a{round}.desktop"), &s(&["x/a"]))
                });
                let b = scope.spawn(move || {
                    set_default_in(layout, &format!("b{round}.desktop"), &s(&["x/b"]))
                });
                a.join().unwrap().unwrap();
                b.join().unwrap().unwrap();
            });
            let f = MimeApps::parse(&fs::read_to_string(&path).unwrap());
            assert_eq!(f.defaults("x/a")[0], format!("a{round}.desktop"));
            assert_eq!(f.defaults("x/b")[0], format!("b{round}.desktop"));
        }
    }

    #[test]
    fn set_default_creates_the_file_and_the_directory() {
        let fx = Fixture::new("create", &[]);
        set_default_in(&fx.layout, "a.desktop", &s(&["x/y"])).unwrap();
        assert_eq!(
            fs::read_to_string(fx.root.join("home/.config/mimeapps.list")).unwrap(),
            "[Default Applications]\nx/y=a.desktop;\n"
        );
    }

    #[test]
    fn a_desktop_specific_user_file_that_names_the_type_is_updated_too() {
        let fx = Fixture::new("desktop-specific", &["niri", "cosmic"]);
        let dir = fx.root.join("home/.config");
        put(
            &dir.join("niri-mimeapps.list"),
            "[Default Applications]\nx/y=old.desktop\n",
        );
        put(
            &dir.join("cosmic-mimeapps.list"),
            "[Default Applications]\nother/type=old.desktop\n",
        );
        set_default_in(&fx.layout, "new.desktop", &s(&["x/y"])).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("niri-mimeapps.list")).unwrap(),
            "[Default Applications]\nx/y=new.desktop;old.desktop;\n"
        );
        // Not named there: left as it was, and no file is invented for a missing one.
        assert_eq!(
            fs::read_to_string(dir.join("cosmic-mimeapps.list")).unwrap(),
            "[Default Applications]\nother/type=old.desktop\n"
        );
        assert!(dir.join("mimeapps.list").exists());
    }

    #[test]
    fn writing_keeps_the_inode_and_follows_a_symlink() {
        use std::os::unix::fs::MetadataExt;
        let fx = Fixture::new("inplace", &[]);
        let real = fx.root.join("dotfiles/mimeapps.list");
        put(&real, LIST_TEXT);
        let link = fx.root.join("home/.config/mimeapps.list");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let before = fs::metadata(&real).unwrap().ino();
        set_default_in(&fx.layout, "a.desktop", &s(&["x/y"])).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::metadata(&real).unwrap().ino(), before);
        assert!(
            fs::read_to_string(&real)
                .unwrap()
                .contains("x/y=a.desktop;")
        );
    }

    #[test]
    fn set_default_refuses_what_would_corrupt_the_file() {
        let fx = Fixture::new("refuse", &[]);
        for (id, types) in [
            ("a.desktop", s(&["x/y=z"])),
            ("a.desktop", s(&["x/y\nz"])),
            ("a.desktop", s(&["xy"])),
            ("a.desktop", vec![]),
            ("a;b.desktop", s(&["x/y"])),
            ("noext", s(&["x/y"])),
        ] {
            assert!(
                set_default_in(&fx.layout, id, &types).is_err(),
                "{id} {types:?}"
            );
        }
        assert!(!fx.root.join("home").exists());
    }

    #[test]
    fn layout_from_the_environment() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                vars.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        let plain = Layout::from_env(
            env(&[
                ("HOME", "/home/u"),
                ("XDG_CONFIG_DIRS", "/a:relative:/b"),
                ("XDG_CURRENT_DESKTOP", "Niri:GNOME"),
            ]),
            false,
            vec![],
        )
        .unwrap();
        assert_eq!(plain.config_home, Path::new("/home/u/.config"));
        assert_eq!(
            plain.config_dirs,
            [PathBuf::from("/a"), PathBuf::from("/b")]
        );
        assert_eq!(plain.data_home, Path::new("/home/u/.local/share"));
        assert_eq!(
            plain.data_dirs,
            [
                PathBuf::from("/usr/local/share"),
                PathBuf::from("/usr/share")
            ]
        );
        assert_eq!(plain.desktops, ["niri", "gnome"]);

        // In a sandbox XDG_CONFIG_HOME is the app's private one: the host's is used.
        let sandbox = Layout::from_env(
            env(&[
                ("HOME", "/home/u"),
                ("XDG_CONFIG_HOME", "/home/u/.var/app/x/config"),
                ("HOST_XDG_CONFIG_HOME", "/home/u/cfg"),
                ("XDG_DATA_DIRS", "/app/share:/usr/share"),
            ]),
            true,
            vec![],
        )
        .unwrap();
        assert_eq!(sandbox.config_home, Path::new("/home/u/cfg"));
        assert_eq!(sandbox.data_home, Path::new("/home/u/.local/share"));
        assert_eq!(sandbox.config_dirs, [PathBuf::from("/run/host/etc/xdg")]);
        assert_eq!(
            sandbox.data_dirs,
            [
                PathBuf::from("/run/host/usr/local/share"),
                PathBuf::from("/run/host/usr/share")
            ]
        );
        assert!(Layout::from_env(env(&[]), false, vec![]).is_err());
    }
}
