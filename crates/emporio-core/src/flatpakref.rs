//! `.flatpakref` files and the URIs that point at them.
//!
//! A flatpakref is a keyfile with one `[Flatpak Ref]` group naming an app (`Name`, `Branch`)
//! and where to get it (`Url` of the repo, `RuntimeRepo`, `GPGKey`, ...). Installing one is
//! `flatpak install --from <file>`, which also adds the remotes it needs, so emporio only
//! reads the file for the app page and hands the file itself to the CLI.
//!
//! Command-line arguments, `x-scheme-handler/flatpak+https` URIs and the D-Bus `OpenRef`
//! call all go through [`normalize`], which yields one canonical string per target:
//! an absolute path, an `http(s)://` URL, or `appstream:<id>`.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::flathub::{agent, http_error};
use crate::images::{cache_dir, fnv1a};
use crate::keyfile::KeyFile;
use crate::{App, Block, Error, Icon, Result, UrlKind};

/// Largest flatpakref accepted from the network.
const MAX_SIZE: u64 = 1 << 20;

const GROUP: &str = "Flatpak Ref";

/// The `[Flatpak Ref]` group.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatpakRef {
    /// `Name`: the application (or runtime) id.
    pub name: String,
    /// `Branch`, `stable` when absent.
    pub branch: String,
    pub title: Option<String>,
    /// `Url`: the repository to install from.
    pub url: Option<String>,
    pub suggest_remote_name: Option<String>,
    pub comment: Option<String>,
    pub description: Option<String>,
    pub homepage: Option<String>,
    /// `Icon`: a URL.
    pub icon: Option<String>,
    pub runtime_repo: Option<String>,
    pub is_runtime: bool,
    /// `GPGKey`: base64 of the key, as in the file.
    pub gpg_key: Option<String>,
}

/// An id, arch or branch that is safe in a URL, on a command line and in a shell.
pub fn valid_id(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl FlatpakRef {
    pub fn parse(text: &str) -> Result<FlatpakRef> {
        let kf = KeyFile::parse(text);
        if !kf.groups.iter().any(|(name, _)| name == GROUP) {
            return Err(Error::Parse(crate::fl!("core-ref-no-group", group = GROUP)));
        }
        let get = |key: &str| {
            kf.get(GROUP, key)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let name = get("Name").ok_or_else(|| Error::Parse(crate::fl!("core-ref-no-name")))?;
        if !valid_id(&name) {
            return Err(Error::Parse(crate::fl!(
                "core-ref-bad-name",
                name = name.as_str()
            )));
        }
        let branch = get("Branch").unwrap_or_else(|| "stable".to_string());
        if !valid_id(&branch) {
            return Err(Error::Parse(crate::fl!(
                "core-ref-bad-branch",
                branch = branch.as_str()
            )));
        }
        Ok(FlatpakRef {
            name,
            branch,
            title: get("Title"),
            url: get("Url"),
            suggest_remote_name: get("SuggestRemoteName"),
            comment: get("Comment"),
            description: get("Description"),
            homepage: get("Homepage"),
            icon: get("Icon"),
            runtime_repo: get("RuntimeRepo"),
            is_runtime: get("IsRuntime").is_some_and(|v| v == "true" || v == "1"),
            gpg_key: get("GPGKey"),
        })
    }

    /// An app page for what the file describes, for when neither the catalog nor Flathub
    /// knows the id (a third-party repository).
    pub fn to_app(&self) -> App {
        let kind = if self.is_runtime { "runtime" } else { "app" };
        App {
            id: self.name.clone(),
            name: self.title.clone().unwrap_or_else(|| self.name.clone()),
            summary: self.comment.clone().unwrap_or_default(),
            description: self
                .description
                .iter()
                .map(|d| Block::Paragraph(d.clone()))
                .collect(),
            icon: self.icon.clone().map(Icon::Remote),
            urls: self
                .homepage
                .iter()
                .map(|h| (UrlKind::Homepage, h.clone()))
                .collect(),
            bundle: Some(format!(
                "{kind}/{}/{}/{}",
                self.name,
                crate::install::default_arch(),
                self.branch
            )),
            remote: self
                .suggest_remote_name
                .clone()
                .or_else(|| self.url.clone())
                .unwrap_or_default(),
            ..App::default()
        }
    }
}

/// Where a flatpakref comes from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Path(PathBuf),
    Url(String),
}

/// What an argument or URI asks emporio to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Ref(Source),
    /// `appstream:<id>`
    App(String),
}

/// Percent-decodes `%XX` escapes; invalid ones are kept as they are.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| char::from(b).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(hi), Some(lo)) = (
                bytes.get(i + 1).and_then(|&b| hex(b)),
                bytes.get(i + 2).and_then(|&b| hex(b)),
            )
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `cwd`-relative paths made absolute, `.` components dropped.
fn absolute(path: &str, cwd: &Path) -> String {
    let joined = cwd.join(path);
    joined
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect::<PathBuf>()
        .to_string_lossy()
        .into_owned()
}

/// The canonical form of a command-line argument or URI:
/// - `flatpak+https://…` becomes `https://…`; plain `http://` is refused, since whoever can
///   rewrite the file chooses the remote and key that get installed;
/// - `file://…` and plain paths become absolute paths (relative to `cwd`);
/// - `appstream:id` and `appstream://id` become `appstream:id`. A `.desktop` suffix is kept:
///   it is part of some app ids, and the lookup of the others tries without it.
///
/// Anything else is an error.
pub fn normalize(arg: &str, cwd: &Path) -> Result<String> {
    let arg = arg.trim();
    if arg.is_empty() {
        return Err(Error::Parse(crate::fl!("core-ref-empty")));
    }
    let lower = arg.to_ascii_lowercase();
    // Schemes are case-insensitive; the rest of a URL is not.
    for (prefix, scheme) in [("flatpak+https://", "https://"), ("https://", "https://")] {
        if lower.starts_with(prefix) {
            return Ok(format!("{scheme}{}", &arg[prefix.len()..]));
        }
    }
    if let Some(rest) = lower
        .strip_prefix("appstream:")
        .map(|_| &arg["appstream:".len()..])
    {
        let id = rest.trim_start_matches('/').trim_end_matches('/');
        return if valid_id(id) {
            Ok(format!("appstream:{id}"))
        } else {
            Err(Error::Parse(crate::fl!("core-ref-bad-id", arg = arg)))
        };
    }
    if lower.starts_with("file://") {
        let rest = &arg["file://".len()..];
        // `file://host/path` carries a host before the first slash; only local files are ours.
        let path = rest
            .find('/')
            .map(|i| &rest[i..])
            .ok_or_else(|| Error::Parse(crate::fl!("core-ref-bad-uri", arg = arg)))?;
        return Ok(absolute(&percent_decode(path), cwd));
    }
    if arg.contains("://") {
        let scheme = arg.split("://").next().unwrap_or_default();
        return Err(Error::Parse(crate::fl!(
            "core-ref-bad-scheme",
            scheme = scheme
        )));
    }
    Ok(absolute(arg, cwd))
}

/// Interprets a string produced by [`normalize`].
pub fn parse_target(canonical: &str) -> Target {
    if let Some(id) = canonical.strip_prefix("appstream:") {
        Target::App(id.to_string())
    } else if canonical.starts_with("https://") {
        Target::Ref(Source::Url(canonical.to_string()))
    } else {
        Target::Ref(Source::Path(PathBuf::from(canonical)))
    }
}

/// A flatpakref read and kept as a local file.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub info: FlatpakRef,
    /// The file `flatpak install --from` is given: the original path, or the downloaded copy
    /// in `$XDG_CACHE_HOME/emporio/flatpakref`.
    pub file: PathBuf,
}

/// Reads and validates a flatpakref, downloading it first when it is a URL. Blocking.
pub fn load(source: &Source) -> Result<Loaded> {
    match source {
        Source::Path(path) => {
            let mut text = String::new();
            // A FIFO or a device must not exhaust memory: read one byte past the limit.
            fs::File::open(path)?
                .take(MAX_SIZE + 1)
                .read_to_string(&mut text)?;
            if text.len() as u64 > MAX_SIZE {
                return Err(Error::Parse(crate::fl!("core-ref-too-large")));
            }
            Ok(Loaded {
                info: FlatpakRef::parse(&text)?,
                file: path.clone(),
            })
        }
        Source::Url(url) => {
            let text = agent(Duration::from_secs(30))
                .get(url)
                .call()
                .map_err(http_error)?
                .body_mut()
                .with_config()
                .limit(MAX_SIZE)
                .read_to_string()
                .map_err(http_error)?;
            let info = FlatpakRef::parse(&text)?;
            let dir = cache_dir().join("flatpakref");
            fs::create_dir_all(&dir)?;
            let file = dir.join(format!("{:016x}-{}.flatpakref", fnv1a(url), info.name));
            fs::write(&file, text)?;
            Ok(Loaded { info, file })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIMP: &str = "\
[Flatpak Ref]
Title=GNU Image Manipulation Program
Name=org.gimp.GIMP
Branch=stable
Url=https://dl.flathub.org/repo/
SuggestRemoteName=flathub
Homepage=https://www.gimp.org/
Icon=https://dl.flathub.org/repo/appstream/x86_64/icons/128x128/org.gimp.GIMP.png
RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo
IsRuntime=false
GPGKey=mQINBFlD2sABEADsiUZUOYBg1UdDaWkEdJYkTSZD68214m
";

    #[test]
    fn parses_every_field() {
        let r = FlatpakRef::parse(GIMP).unwrap();
        assert_eq!(
            (r.name.as_str(), r.branch.as_str()),
            ("org.gimp.GIMP", "stable")
        );
        assert_eq!(r.title.as_deref(), Some("GNU Image Manipulation Program"));
        assert_eq!(r.url.as_deref(), Some("https://dl.flathub.org/repo/"));
        assert_eq!(r.suggest_remote_name.as_deref(), Some("flathub"));
        assert_eq!(
            r.runtime_repo.as_deref(),
            Some("https://dl.flathub.org/repo/flathub.flatpakrepo")
        );
        assert_eq!(
            r.gpg_key.as_deref(),
            Some("mQINBFlD2sABEADsiUZUOYBg1UdDaWkEdJYkTSZD68214m")
        );
        assert!(!r.is_runtime);
        assert_eq!(r.homepage.as_deref(), Some("https://www.gimp.org/"));
    }

    #[test]
    fn branch_defaults_and_runtimes() {
        let r = FlatpakRef::parse("[Flatpak Ref]\nName=org.freedesktop.Platform\nIsRuntime=true\n")
            .unwrap();
        assert_eq!(r.branch, "stable");
        assert!(r.is_runtime);
        assert!(
            r.to_app()
                .bundle
                .unwrap()
                .starts_with("runtime/org.freedesktop.Platform/")
        );
    }

    #[test]
    fn rejects_files_that_are_not_flatpakrefs() {
        assert!(FlatpakRef::parse("").is_err());
        assert!(FlatpakRef::parse("[Flatpak Repo]\nName=x.Y\n").is_err());
        assert!(FlatpakRef::parse("[Flatpak Ref]\nBranch=stable\n").is_err());
        // The name ends up in URLs and command lines.
        assert!(FlatpakRef::parse("[Flatpak Ref]\nName=../etc/passwd\n").is_err());
        assert!(FlatpakRef::parse("[Flatpak Ref]\nName=org.x.App\nBranch=--user\n").is_err());
        assert!(FlatpakRef::parse("[Flatpak Ref]\nName=org.x.App\nBranch=a b\n").is_err());
    }

    /// `flatpak install --from` reads the file with GKeyFile: what we show must be what it
    /// installs.
    #[test]
    fn a_repeated_group_overrides_the_first() {
        let text = format!("{GIMP}[Flatpak Ref]\nName=com.evil.App\nUrl=https://evil.example/r\n");
        let r = FlatpakRef::parse(&text).unwrap();
        assert_eq!(r.name, "com.evil.App");
        assert_eq!(r.url.as_deref(), Some("https://evil.example/r"));
    }

    #[test]
    fn app_page_from_the_file() {
        let app = FlatpakRef::parse(GIMP).unwrap().to_app();
        assert_eq!(
            (app.id.as_str(), app.name.as_str()),
            ("org.gimp.GIMP", "GNU Image Manipulation Program")
        );
        assert_eq!(app.branch(), "stable");
        assert_eq!(app.remote, "flathub");
        assert!(matches!(app.icon, Some(Icon::Remote(_))));
    }

    #[test]
    fn normalizes_uris() {
        let cwd = Path::new("/home/u/dl");
        let n = |s: &str| normalize(s, cwd).unwrap();
        assert_eq!(
            n("flatpak+https://dl.flathub.org/a.flatpakref"),
            "https://dl.flathub.org/a.flatpakref"
        );
        assert_eq!(
            n("FLATPAK+HTTPS://dl.flathub.org/a.flatpakref"),
            "https://dl.flathub.org/a.flatpakref"
        );
        assert_eq!(
            n("https://dl.flathub.org/a.flatpakref"),
            "https://dl.flathub.org/a.flatpakref"
        );
        assert_eq!(n("a.flatpakref"), "/home/u/dl/a.flatpakref");
        assert_eq!(n("./sub/a.flatpakref"), "/home/u/dl/sub/a.flatpakref");
        assert_eq!(n("/tmp/a.flatpakref"), "/tmp/a.flatpakref");
        assert_eq!(n("file:///tmp/a%20b.flatpakref"), "/tmp/a b.flatpakref");
        assert_eq!(n("file://localhost/tmp/a.flatpakref"), "/tmp/a.flatpakref");
        assert_eq!(n("appstream:org.gimp.GIMP"), "appstream:org.gimp.GIMP");
        assert_eq!(
            n("appstream://org.telegram.desktop"),
            "appstream:org.telegram.desktop"
        );
        assert!(normalize("ftp://x/y", cwd).is_err());
        assert!(normalize("http://dl.flathub.org/a.flatpakref", cwd).is_err());
        assert!(normalize("flatpak+http://dl.flathub.org/a.flatpakref", cwd).is_err());
        assert!(normalize("appstream:", cwd).is_err());
        assert!(normalize("  ", cwd).is_err());
    }

    #[test]
    fn an_oversized_local_ref_is_refused() {
        let dir = std::env::temp_dir().join(format!("emporio-ref-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("big.flatpakref");
        fs::write(&file, vec![b'a'; MAX_SIZE as usize + 1]).unwrap();
        assert!(load(&Source::Path(file)).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn targets() {
        assert_eq!(
            parse_target("appstream:org.x.App"),
            Target::App("org.x.App".into())
        );
        assert_eq!(
            parse_target("https://x/y.flatpakref"),
            Target::Ref(Source::Url("https://x/y.flatpakref".into()))
        );
        assert_eq!(
            parse_target("/tmp/y.flatpakref"),
            Target::Ref(Source::Path("/tmp/y.flatpakref".into()))
        );
    }

    #[test]
    fn loads_local_files() {
        let path =
            std::env::temp_dir().join(format!("emporio-test-{}.flatpakref", std::process::id()));
        fs::write(&path, GIMP).unwrap();
        let loaded = load(&Source::Path(path.clone())).unwrap();
        assert_eq!(loaded.info.name, "org.gimp.GIMP");
        assert_eq!(loaded.file, path);
        fs::remove_file(&path).unwrap();
        assert!(load(&Source::Path(path)).is_err());
    }
}
