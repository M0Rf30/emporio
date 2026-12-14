//! System and configuration extensions (`systemd-sysext`, `systemd-confext`): the images
//! systemd finds, which of them are merged right now, and switching the ones a user dropped
//! into `/var/lib/extensions` or `/var/lib/confexts` on and off. The extensions
//! systemd-sysupdate keeps up to date are listed by [`crate::sysupdate`] as targets; here they
//! are only recognised (see [`Extension::source`]).
//!
//! Everything runs the host's `systemd-sysext` / `systemd-confext` (through
//! `flatpak-spawn --host` inside a sandbox) and parses `--json=short`:
//!
//! - `list` is an array of `{"name","type","path","time"}`. A symlink such as
//!   `foo.raw -> foo_1.2.raw` is listed twice, as `foo` and `foo_1.2`, with the same
//!   resolved `path`.
//! - `status` is an array of `{"hierarchy","extensions","since"}`, one per hierarchy
//!   (`/usr` and `/opt` for sysext, `/etc` for confext); `extensions` holds the names merged.
//!
//! systemd has no "enabled" flag for an image: it is used when it is in one of its search
//! directories. Disabling therefore moves the image to a sibling `*.disabled` directory that
//! systemd does not look in, and enabling moves it back, each followed by a `refresh`.
//!
//! The move needs root. The whole action (move and refresh) is one `run0` call on the host,
//! or `pkexec` where `run0` is missing, so that it asks for authentication once. systemd
//! also offers a polkit-checked `io.systemd.sysext.Refresh` over Varlink, but it cannot move
//! the image, would make a second prompt, and its socket (`/run/systemd`) is not reachable
//! from the sandbox, so the plain command line is the one boring path for every action.

use std::{
    path::Path,
    process::{Command, Output, Stdio},
};

use serde::Deserialize;
use serde_json::Value;

use crate::{
    install::sandboxed,
    sysupdate::{Target, TargetClass},
};

/// The two concepts: extensions of `/usr` and `/opt`, and of `/etc`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Sysext,
    Confext,
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Sysext, Kind::Confext];

    fn tool(self) -> &'static str {
        match self {
            Kind::Sysext => "systemd-sysext",
            Kind::Confext => "systemd-confext",
        }
    }

    /// The writable directory an administrator puts images in.
    fn dir(self) -> &'static str {
        match self {
            Kind::Sysext => "/var/lib/extensions",
            Kind::Confext => "/var/lib/confexts",
        }
    }

    /// Where disabled images wait: not a directory systemd searches.
    fn disabled_dir(self) -> &'static str {
        match self {
            Kind::Sysext => "/var/lib/extensions.disabled",
            Kind::Confext => "/var/lib/confexts.disabled",
        }
    }

    /// Inside a directory image: where `extension-release.<name>` lives.
    fn release_dir(self) -> &'static str {
        match self {
            Kind::Sysext => "usr/lib/extension-release.d",
            Kind::Confext => "etc/extension-release.d",
        }
    }

    fn version_key(self) -> &'static str {
        match self {
            Kind::Sysext => "SYSEXT_VERSION_ID",
            Kind::Confext => "CONFEXT_VERSION_ID",
        }
    }

    fn target_class(self) -> TargetClass {
        match self {
            Kind::Sysext => TargetClass::Sysext,
            Kind::Confext => TargetClass::Confext,
        }
    }
}

/// An extension image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extension {
    pub kind: Kind,
    /// The image's name as systemd knows it, and `status` lists it.
    pub name: String,
    /// `name` without a trailing `_<version>`: what to call it.
    pub title: String,
    /// From the image's `extension-release` (directories only) or the `<name>_<version>` file
    /// name.
    pub version: Option<String>,
    /// The image file or directory; for a disabled one, where it waits.
    pub path: String,
    /// In use right now.
    pub merged: bool,
    /// Systemd finds it (false: parked in the `.disabled` directory).
    pub enabled: bool,
    /// The entry in `/var/lib/extensions` (`/var/lib/confexts`), or in the disabled directory,
    /// that holds it: the thing a switch moves. `None` for an image elsewhere (`/usr/lib`,
    /// `/etc`, `/run`), which is not ours to move.
    pub file: Option<String>,
    /// Every entry a switch moves together: a `foo.raw` symlink and the `foo_1.2.raw` it points
    /// at, so that neither is left behind active or dangling. Contains `file`; empty when
    /// `file` is `None`.
    pub files: Vec<String>,
}

/// Who put an extension there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// systemd-sysupdate keeps it up to date; it is a feature of the OS page above.
    Sysupdate,
    /// Added by hand to `/var/lib`: can be switched on and off.
    Manual,
    /// Shipped by the OS or placed in `/etc` or `/run`: read-only here.
    System,
}

impl Extension {
    /// Whether `targets` (what sysupdate manages) include this extension, else whether it can
    /// be moved.
    pub fn source(&self, targets: &[Target]) -> Source {
        let class = self.kind.target_class();
        if targets
            .iter()
            .any(|t| t.class == class && (t.name == self.name || t.name == self.title))
        {
            Source::Sysupdate
        } else if self.file.is_some() {
            Source::Manual
        } else {
            Source::System
        }
    }
}

/// Everything read from the host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    /// Sysext first, then confext; by name.
    pub extensions: Vec<Extension>,
    /// Neither `systemd-sysext` nor `systemd-confext` exists.
    pub missing: bool,
    /// The first failure, in words; what could be read is in `extensions` regardless.
    pub error: Option<String>,
}

/// Lists the images and the merge state; blocks on the host's commands.
pub fn list() -> Listing {
    let mut out = Listing::default();
    let mut absent = 0;
    for kind in Kind::ALL {
        match read_kind(kind) {
            Ok(Some(extensions)) => out.extensions.extend(extensions),
            Ok(None) => absent += 1,
            Err(e) => {
                out.error.get_or_insert(e);
            }
        }
    }
    out.missing = absent == Kind::ALL.len();
    out
}

/// `None` when the tool is not installed.
fn read_kind(kind: Kind) -> Result<Option<Vec<Extension>>, String> {
    let Some(images) = run_tool(kind, "list")? else {
        return Ok(None);
    };
    let merged = match run_tool(kind, "status")? {
        Some(status) => parse_status(&status)?,
        None => Vec::new(),
    };
    let mut extensions = build(
        kind,
        parse_list(&images)?,
        &merged,
        &dir_entries(kind.dir()),
        &dir_entries(kind.disabled_dir()),
    );
    for e in &mut extensions {
        if e.version.is_none() && Path::new(&e.path).is_dir() {
            e.version = release_version(kind, Path::new(&e.path), &e.name);
        }
    }
    Ok(Some(extensions))
}

/// Switches a manually added extension: moves `files` (see [`Extension::files`]) between the
/// directory systemd searches and the disabled one, then refreshes, as one privileged command.
pub fn set_enabled(kind: Kind, files: &[String], enable: bool) -> Result<(), String> {
    let (from, to) = if enable {
        (kind.disabled_dir(), kind.dir())
    } else {
        (kind.dir(), kind.disabled_dir())
    };
    let mut args = vec![from, to, kind.tool()];
    args.extend(files.iter().map(String::as_str));
    privileged(
        // $1 source dir, $2 destination dir, $3 tool, then the entries. Refusing to overwrite
        // is the script's, so that the check and the moves are one step as root, and nothing
        // is moved when the tool is missing. Entries move together, in the given order; links
        // are relative, so they stay valid as long as their target moves too.
        r#"from=$1 to=$2 tool=$3; shift 3
command -v "$tool" >/dev/null 2>&1 || exit 71
mkdir -p -- "$to" || exit
for f; do if [ -e "$to/$f" ] || [ -L "$to/$f" ]; then exit 70; fi; done
for f; do mv -- "$from/$f" "$to/$f" || exit; done
exec "$tool" refresh"#,
        &args,
    )
    .map_err(|e| match e {
        Failure::Exit(EXISTS, _) => crate::fl!(
            "ext-error-exists",
            name = files.first().map(String::as_str).unwrap_or_default()
        ),
        Failure::Exit(MISSING_TOOL, _) => crate::fl!("ext-error-missing", tool = kind.tool()),
        other => other.describe(),
    })
}

/// Unmerges and merges both kinds again, for images changed by hand.
pub fn refresh() -> Result<(), String> {
    privileged(
        r#"ran=0; for t in "$@"; do command -v "$t" >/dev/null 2>&1 || continue; ran=1; "$t" refresh || exit $?; done; [ $ran -eq 1 ] || exit 71"#,
        &[Kind::Sysext.tool(), Kind::Confext.tool()],
    )
    .map_err(|e| match e {
        Failure::Exit(MISSING_TOOL, _) => crate::fl!("ext-error-missing", tool = Kind::Sysext.tool()),
        other => other.describe(),
    })
}

// ---------------------------------------------------------------------------------------------
// Parsing

#[derive(Deserialize)]
struct ListEntry {
    name: String,
    path: Option<String>,
}

fn parse_list(json: &str) -> Result<Vec<ListEntry>, String> {
    // An old systemd prints a sentence instead of `[]` when there is nothing.
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(json).map_err(|e| crate::fl!("core-error-parse", detail = e.to_string()))
}

/// The names merged in any hierarchy. `extensions` is an array, `"none"` in older systemd.
fn parse_status(json: &str) -> Result<Vec<String>, String> {
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    let hierarchies: Vec<Value> = serde_json::from_str(json)
        .map_err(|e| crate::fl!("core-error-parse", detail = e.to_string()))?;
    Ok(hierarchies
        .iter()
        .filter_map(|h| h.get("extensions")?.as_array())
        .flatten()
        .filter_map(|n| n.as_str().map(str::to_owned))
        .collect())
}

/// The image's name without `.raw`.
fn stem(file: &str) -> &str {
    file.strip_suffix(".raw").unwrap_or(file)
}

/// `foo_1.2` is `foo` at `1.2`: the name, an underscore and a version starting with a digit.
fn split_version(name: &str) -> (&str, Option<&str>) {
    name.char_indices()
        .filter(|&(_, c)| c == '_')
        .find_map(|(i, _)| {
            let rest = &name[i + 1..];
            (i > 0 && rest.starts_with(|c: char| c.is_ascii_digit()))
                .then(|| (&name[..i], Some(rest)))
        })
        .unwrap_or((name, None))
}

/// Title and version of an image called `name` stored as `file_stem`; the file name is where
/// a symlinked `foo` gets its version from.
fn title_version<'a>(name: &'a str, file_stem: &'a str) -> (&'a str, Option<&'a str>) {
    if file_stem == name {
        split_version(name)
    } else if let Some(version) = file_stem
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('_'))
        .filter(|v| !v.is_empty())
    {
        (name, Some(version))
    } else {
        (name, None)
    }
}

fn is_system_path(path: &str) -> bool {
    ["/etc/", "/run/", "/usr/"]
        .iter()
        .any(|prefix| path.starts_with(prefix))
}

/// Joins `list`, `status` and the contents of the two directories into extensions.
///
/// `managed` and `disabled` are the entry names of `/var/lib/extensions` and of its disabled
/// sibling. Entries that resolve to the same file (a `foo.raw` symlink and the versioned file it
/// points at) are one extension, called by the shortest name.
fn build(
    kind: Kind,
    listed: Vec<ListEntry>,
    merged: &[String],
    managed: &[String],
    disabled: &[String],
) -> Vec<Extension> {
    let mut groups: Vec<(Option<String>, Vec<String>)> = Vec::new();
    for entry in listed {
        match groups
            .iter_mut()
            .find(|(path, _)| path.is_some() && *path == entry.path)
        {
            Some((_, names)) => names.push(entry.name),
            None => groups.push((entry.path, vec![entry.name])),
        }
    }
    let mut out: Vec<Extension> = groups
        .into_iter()
        .map(|(path, names)| {
            let names_all = names.clone();
            let is_merged = names.iter().any(|n| merged.contains(n));
            let name = names
                .into_iter()
                .reduce(|best, n| if n.len() < best.len() { n } else { best })
                .unwrap_or_default();
            let path = path.unwrap_or_default();
            let file_stem = path
                .rsplit('/')
                .next()
                .map(stem)
                .unwrap_or_default()
                .to_owned();
            let (title, version) = title_version(&name, &file_stem);
            let (title, version) = (title.to_owned(), version.map(str::to_owned));
            let (file, files) = if is_system_path(&path) {
                (None, Vec::new())
            } else {
                movable_group(kind, &path, &names_all, managed)
            };
            Extension {
                kind,
                title,
                version,
                name,
                path,
                merged: is_merged,
                enabled: true,
                file,
                files,
            }
        })
        .collect();
    // A parked symlink and its target are listed separately (nothing resolves them any more);
    // versions of one name go back together so that a link is never restored dangling.
    let mut parked: Vec<(&str, Vec<&String>)> = Vec::new();
    for file in disabled {
        let title = split_version(stem(file)).0;
        match parked.iter_mut().find(|(t, _)| *t == title) {
            Some((_, files)) => files.push(file),
            None => parked.push((title, vec![file])),
        }
    }
    for (title, files) in parked {
        let name = files
            .iter()
            .map(|f| stem(f))
            .min_by_key(|n| n.len())
            .unwrap_or_default();
        let version = files.iter().find_map(|f| split_version(stem(f)).1);
        let key = files.iter().find(|f| stem(f) == name).unwrap_or(&files[0]);
        out.push(Extension {
            kind,
            name: name.to_owned(),
            title: title.to_owned(),
            version: version.map(str::to_owned),
            path: format!("{}/{key}", kind.disabled_dir()),
            merged: false,
            enabled: false,
            file: Some((*key).clone()),
            files: files.iter().map(|f| (*f).clone()).collect(),
        });
    }
    out.sort_by_cached_key(|e| (e.kind, e.title.to_lowercase(), e.name.clone()));
    out
}

/// The entry a switch is keyed by and every entry it moves, for an image resolving to `path`
/// and known as `names`; `(None, [])` when it is not ours to move: a symlink in the managed
/// directory whose target lives elsewhere would stay active after its link is moved away.
fn movable_group(
    kind: Kind,
    path: &str,
    names: &[String],
    managed: &[String],
) -> (Option<String>, Vec<String>) {
    let mut files: Vec<String> = managed
        .iter()
        .filter(|f| names.iter().any(|n| n == stem(f)))
        .cloned()
        .collect();
    let Some((parent, base)) = path.rsplit_once('/') else {
        return (None, Vec::new());
    };
    let target_here = parent.ends_with(kind.dir()) && managed.iter().any(|f| f == base);
    if target_here && !files.iter().any(|f| f == base) {
        files.push(base.to_owned());
    }
    let Some(key) = files.first().cloned() else {
        return (None, Vec::new());
    };
    // A link was found but its target is not in the directory: moving the link alone would
    // not stop the image.
    if !target_here {
        return (None, Vec::new());
    }
    (Some(key), files)
}

/// `VERSION_ID` of a directory image's `extension-release.<name>`, the kind's own key first.
fn release_version(kind: Kind, image: &Path, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(
        image
            .join(kind.release_dir())
            .join(format!("extension-release.{name}")),
    )
    .ok()?;
    release_value(&text, kind.version_key()).or_else(|| release_value(&text, "VERSION_ID"))
}

fn release_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| line.trim().split_once('='))
        .filter(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().trim_matches(['"', '\'']).to_owned())
        .find(|v| !v.is_empty())
}

// ---------------------------------------------------------------------------------------------
// Running commands on the host

/// `program` on the host: directly, or through `flatpak-spawn --host` in a sandbox.
fn host_command(program: &str) -> Command {
    if sandboxed() {
        let mut c = Command::new("flatpak-spawn");
        c.args(["--host", program]);
        c
    } else {
        Command::new(program)
    }
}

/// The tool's stdout; `None` when it is not installed (not an error: the host may not have
/// systemd's extension tools).
fn run_tool(kind: Kind, verb: &str) -> Result<Option<String>, String> {
    let output = match host_command(kind.tool())
        .args([verb, "--json=short"])
        .stdin(Stdio::null())
        .output()
    {
        Ok(output) => output,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !output.status.success() {
        return Err(crate::fl!(
            "ext-error-tool",
            tool = kind.tool(),
            detail = last_line(&output)
        ));
    }
    Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
}

/// The entry names of a host directory; empty when it does not exist.
fn dir_entries(dir: &str) -> Vec<String> {
    let mut names = if sandboxed() {
        host_command("sh")
            .args([
                "-c",
                r#"[ -d "$1" ] && find "$1" -mindepth 1 -maxdepth 1 -printf '%f\0'; exit 0"#,
                "sh",
                dir,
            ])
            .stdin(Stdio::null())
            .output()
            .map(|o| split_names(&o.stdout))
            .unwrap_or_default()
    } else {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default()
    };
    names.sort();
    names
}

/// NUL-separated names, as `find -printf '%f\0'` prints them.
fn split_names(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|&b| b == 0)
        .filter(|n| !n.is_empty())
        .map(|n| String::from_utf8_lossy(n).into_owned())
        .collect()
}

fn last_line(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_owned()
}

enum Failure {
    /// The user dismissed the authentication or is not allowed (`pkexec` exits 126 or 127).
    Denied,
    /// The command ended with this code (-1: by a signal) and this last line of stderr, or
    /// could not start.
    Exit(i32, String),
}

impl Failure {
    fn describe(self) -> String {
        match self {
            Failure::Denied => crate::fl!("ext-error-denied"),
            Failure::Exit(code, detail) if detail.is_empty() => {
                crate::fl!("ext-error-exit", code = code)
            }
            Failure::Exit(_, detail) => crate::fl!("ext-error-failed", detail = detail),
        }
    }
}

/// Exit code the move script uses for "destination exists".
const EXISTS: i32 = 70;
/// Exit code the scripts use for "the systemd tool is not installed": `sh` itself would say 127,
/// which is also what `pkexec` says when it is denied.
const MISSING_TOOL: i32 = 71;

/// Runs `sh -c script sh args…` as root on the host: `run0`, else `pkexec`.
fn privileged(script: &str, args: &[&str]) -> Result<(), Failure> {
    let output = host_command("sh")
        .args([
            "-c",
            r#"if command -v run0 >/dev/null 2>&1; then exec run0 --pipe sh -c "$@"; else exec pkexec sh -c "$@"; fi"#,
            "sh",
            script,
            "sh",
        ])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Failure::Exit(-1, e.to_string()))?;
    match output.status.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => Err(Failure::Denied),
        code => Err(Failure::Exit(code.unwrap_or(-1), last_line(&output))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `systemd-sysext list --json=short --root=<dir>` (systemd 262) over a directory image,
    // a raw image and a `foo.raw -> foo_1.2.raw` symlink.
    const LIST: &str = r#"[{"name":"dirext","type":"directory","path":"/tmp/extt/var/lib/extensions/dirext","time":1797253646391420},{"name":"foo","type":"raw","path":"/tmp/extt/var/lib/extensions/foo_1.2.raw","time":1797253646393548},{"name":"foo_1.2","type":"raw","path":"/tmp/extt/var/lib/extensions/foo_1.2.raw","time":1797253646393548}]"#;
    const CONFEXT_LIST: &str = r#"[{"name":"conf","type":"raw","path":"/tmp/extt/var/lib/confexts/conf.raw","time":1797253646394333}]"#;
    // `status --json=short` with nothing merged, as captured, and the same with `foo` merged
    // into `/usr`.
    const STATUS_NONE: &str = r#"[{"hierarchy":"/usr","extensions":[],"since":null}]"#;
    const STATUS_MERGED: &str = r#"[{"hierarchy":"/usr","extensions":["foo"],"since":1797253646391420},{"hierarchy":"/opt","extensions":["foo"],"since":1797253646391420}]"#;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_symlink_and_its_target_are_one_extension() {
        let list = parse_list(LIST).unwrap();
        assert_eq!(list.len(), 3);
        let merged = parse_status(STATUS_MERGED).unwrap();
        let ext = build(
            Kind::Sysext,
            list,
            &merged,
            &names(&["dirext", "foo.raw", "foo_1.2.raw"]),
            &[],
        );
        assert_eq!(ext.len(), 2);
        let foo = &ext[1];
        assert_eq!(
            (
                foo.name.as_str(),
                foo.title.as_str(),
                foo.version.as_deref()
            ),
            ("foo", "foo", Some("1.2"))
        );
        assert!(foo.merged && foo.enabled);
        assert_eq!(foo.file.as_deref(), Some("foo.raw"));
        let dir = &ext[0];
        assert_eq!(
            (dir.name.as_str(), dir.version.as_deref()),
            ("dirext", None)
        );
        assert!(!dir.merged);
        assert_eq!(dir.file.as_deref(), Some("dirext"));
    }

    #[test]
    fn a_symlink_moves_with_its_target_in_the_managed_directory() {
        let ext = build(
            Kind::Sysext,
            parse_list(LIST).unwrap(),
            &[],
            &names(&["dirext", "foo.raw", "foo_1.2.raw", "other.raw"]),
            &[],
        );
        assert_eq!(ext[1].files, names(&["foo.raw", "foo_1.2.raw"]));
        assert_eq!(ext[0].files, names(&["dirext"]));
    }

    #[test]
    fn a_symlink_to_elsewhere_is_not_toggleable() {
        let list = parse_list(
            r#"[{"name":"foo","type":"raw","path":"/opt/images/foo_1.2.raw","time":1}]"#,
        )
        .unwrap();
        let ext = build(Kind::Sysext, list, &[], &names(&["foo.raw"]), &[]);
        assert_eq!(ext[0].file, None);
        assert!(ext[0].files.is_empty());
        assert_eq!(ext[0].source(&[]), Source::System);
    }

    #[test]
    fn parked_versions_of_a_name_come_back_together() {
        let ext = build(
            Kind::Sysext,
            Vec::new(),
            &[],
            &[],
            &names(&["foo.raw", "foo_1.2.raw"]),
        );
        assert_eq!(ext.len(), 1);
        assert_eq!(ext[0].files, names(&["foo.raw", "foo_1.2.raw"]));
        assert_eq!(ext[0].file.as_deref(), Some("foo.raw"));
    }

    #[test]
    fn nothing_listed_and_nothing_merged() {
        assert!(parse_list("[]").unwrap().is_empty());
        assert!(parse_list("").unwrap().is_empty());
        assert!(parse_status(STATUS_NONE).unwrap().is_empty());
        // Older systemd wrote the word "none" where there are no extensions.
        assert!(
            parse_status(r#"[{"hierarchy":"/usr","extensions":"none","since":null}]"#)
                .unwrap()
                .is_empty()
        );
        assert!(parse_list("not json").is_err());
    }

    #[test]
    fn images_outside_var_lib_are_not_ours_to_move() {
        let list = parse_list(
            r#"[{"name":"vendor","type":"raw","path":"/usr/lib/extensions/vendor.raw","time":1},
                {"name":"local","type":"raw","path":"/etc/extensions/local.raw","time":1}]"#,
        )
        .unwrap();
        // A same-named file in /var/lib is shadowed by those and must not count.
        let ext = build(
            Kind::Sysext,
            list,
            &[],
            &names(&["vendor.raw", "local.raw"]),
            &[],
        );
        assert!(ext.iter().all(|e| e.file.is_none()));
        assert!(ext.iter().all(|e| e.source(&[]) == Source::System));
    }

    #[test]
    fn disabled_images_come_from_the_parked_directory() {
        let ext = build(
            Kind::Confext,
            parse_list(CONFEXT_LIST).unwrap(),
            &[],
            &names(&["conf.raw"]),
            &names(&["tweaks_3.raw", "plain"]),
        );
        let off: Vec<_> = ext.iter().filter(|e| !e.enabled).collect();
        assert_eq!(off.len(), 2);
        assert_eq!(off[0].name, "plain");
        assert_eq!(off[0].path, "/var/lib/confexts.disabled/plain");
        assert_eq!(off[1].title, "tweaks");
        assert_eq!(off[1].version.as_deref(), Some("3"));
        assert_eq!(off[1].file.as_deref(), Some("tweaks_3.raw"));
        assert!(off.iter().all(|e| !e.merged));
        assert_eq!(ext[0].kind, Kind::Confext);
    }

    #[test]
    fn sysupdate_targets_mark_their_extension() {
        let ext = build(
            Kind::Sysext,
            parse_list(LIST).unwrap(),
            &[],
            &names(&["dirext", "foo.raw", "foo_1.2.raw"]),
            &[],
        );
        let target = |class, name: &str| Target {
            class,
            name: name.into(),
            path: String::new(),
            location: String::new(),
        };
        let targets = [target(TargetClass::Sysext, "foo")];
        assert_eq!(ext[1].source(&targets), Source::Sysupdate);
        assert_eq!(ext[0].source(&targets), Source::Manual);
        // A configuration extension of the same name is another thing.
        assert_eq!(
            ext[1].source(&[target(TargetClass::Confext, "foo")]),
            Source::Manual
        );
    }

    #[test]
    fn versions_split_at_an_underscore_before_a_digit() {
        assert_eq!(split_version("docker_24.0.7"), ("docker", Some("24.0.7")));
        assert_eq!(split_version("my_tool"), ("my_tool", None));
        assert_eq!(split_version("my_tool_2"), ("my_tool", Some("2")));
        assert_eq!(split_version("_1"), ("_1", None));
        assert_eq!(title_version("foo", "foo_1.2"), ("foo", Some("1.2")));
        assert_eq!(title_version("foo", "foobar_1"), ("foo", None));
        assert_eq!(title_version("foo", "foo_"), ("foo", None));
    }

    #[test]
    fn a_directory_image_tells_its_version_in_extension_release() {
        let root = std::env::temp_dir().join(format!("emporio-test-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("usr/lib/extension-release.d");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("extension-release.tools"),
            "# a comment\nID=_any\nVERSION_ID=\"7\"\nSYSEXT_VERSION_ID=1.4\n",
        )
        .unwrap();
        assert_eq!(
            release_version(Kind::Sysext, &root, "tools").as_deref(),
            Some("1.4")
        );
        std::fs::write(dir.join("extension-release.tools"), "VERSION_ID='7'\n").unwrap();
        assert_eq!(
            release_version(Kind::Sysext, &root, "tools").as_deref(),
            Some("7")
        );
        assert_eq!(release_version(Kind::Confext, &root, "tools"), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn host_directory_listing_splits_on_nul() {
        assert_eq!(split_names(b"a.raw\0b c\0"), names(&["a.raw", "b c"]));
        assert!(split_names(b"").is_empty());
    }
}
