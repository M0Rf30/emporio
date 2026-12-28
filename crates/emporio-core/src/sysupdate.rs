//! OS updates through systemd-sysupdate's D-Bus API (`org.freedesktop.sysupdate1`, systemd
//! 257 or later), and the `os-release` identity of the running system.
//!
//! [`Client`] reads targets (the host, system extensions, ...), their versions and optional
//! features, and works out an update [`Status`]. The long jobs (downloading and installing an
//! update, vacuuming, toggling a feature) go through the transaction queue as
//! [`Op::SystemUpdate`](crate::transaction::Op::SystemUpdate) and friends, so they report
//! [`Event`]s like a `flatpak` process does.
//!
//! zbus 6 has no blocking API: every call here blocks the calling thread on its async one.
//! Run them on a background executor.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use futures_lite::StreamExt;
use futures_lite::future::{block_on, or};
use serde::Deserialize;
use serde::Serialize;
use zbus::OwnedObjectPath;
use zbus::message::Type;
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties, MethodFlags};
use zbus::zvariant::DynamicType;
use zbus::{Connection, MatchRule, MessageStream, Proxy, fdo};

use crate::transaction::{Event, Op};
use crate::{Error, Result};

/// The well-known name of systemd-sysupdated.
pub const SERVICE: &str = "org.freedesktop.sysupdate1";
const MANAGER_PATH: &str = "/org/freedesktop/sysupdate1";
const MANAGER: &str = "org.freedesktop.sysupdate1.Manager";
const TARGET: &str = "org.freedesktop.sysupdate1.Target";
const JOB: &str = "org.freedesktop.sysupdate1.Job";

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
const SYSTEMD_UNIT: &str = "org.freedesktop.systemd1.Unit";
const SYSTEMD_TIMER: &str = "org.freedesktop.systemd1.Timer";

/// Timer units that run the automatic update, upstream's name last.
const TIMERS: [&str; 2] = ["systemd-sysupdate-update.timer", "systemd-sysupdate.timer"];

/// `SD_SYSUPDATE_OFFLINE`: answer from what is installed, without asking the network.
const OFFLINE: u64 = 1;

/// How long to wait for the bus to say whether sysupdated exists.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// How often a running job's `cancelled` flag is looked at.
const CANCEL_INTERVAL: Duration = Duration::from_millis(250);

const CANCELLED: &str = "Cancelled";

// ---------------------------------------------------------------------------------------------
// os-release

/// The fields of `os-release(5)` the store shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OsRelease {
    pub name: Option<String>,
    pub pretty_name: Option<String>,
    /// `IMAGE_ID`: the image-based OS, as opposed to the distribution it derives from.
    pub image_id: Option<String>,
    /// `IMAGE_VERSION`: the version that is booted right now.
    pub image_version: Option<String>,
    pub version_id: Option<String>,
    pub home_url: Option<String>,
    pub support_url: Option<String>,
    pub bug_report_url: Option<String>,
    /// `LOGO`: an icon name.
    pub logo: Option<String>,
    /// `ANSI_COLOR` as RGB, when it is a truecolor sequence (`38:2:R:G:B` or `38;2;R;G;B`).
    pub ansi_color: Option<[u8; 3]>,
}

impl OsRelease {
    /// `PRETTY_NAME`, else `NAME`.
    pub fn display_name(&self) -> Option<&str> {
        self.pretty_name.as_deref().or(self.name.as_deref())
    }

    pub fn parse(text: &str) -> OsRelease {
        let mut os = OsRelease::default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = unquote(value.trim());
            if value.is_empty() {
                continue;
            }
            match key.trim() {
                "NAME" => os.name = Some(value),
                "PRETTY_NAME" => os.pretty_name = Some(value),
                "IMAGE_ID" => os.image_id = Some(value),
                "IMAGE_VERSION" => os.image_version = Some(value),
                "VERSION_ID" => os.version_id = Some(value),
                "HOME_URL" => os.home_url = Some(value),
                "SUPPORT_URL" => os.support_url = Some(value),
                "BUG_REPORT_URL" => os.bug_report_url = Some(value),
                "LOGO" => os.logo = Some(value),
                "ANSI_COLOR" => os.ansi_color = parse_ansi_color(&value),
                _ => {}
            }
        }
        os
    }
}

/// One shell word: `'literal'`, `"with \" escapes"`, or bare text up to the first blank.
fn unquote(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars();
    let (mut single, mut double) = (false, false);
    while let Some(c) = chars.next() {
        match c {
            '\'' if single => single = false,
            _ if single => out.push(c),
            '\'' if !double => single = true,
            '"' => double = !double,
            '\\' => match chars.next() {
                Some(n) if !double || matches!(n, '"' | '\\' | '$' | '`') => out.push(n),
                Some(n) => {
                    out.push('\\');
                    out.push(n);
                }
                None => {}
            },
            c if c.is_whitespace() && !double => break,
            _ => out.push(c),
        }
    }
    out
}

/// The foreground colour of an SGR sequence such as `38:2:252:186:3;1;49` or `38;2;252;186;3`.
fn parse_ansi_color(sequence: &str) -> Option<[u8; 3]> {
    let rgb = |fields: &[&str]| -> Option<[u8; 3]> {
        let n: Vec<u8> = fields
            .iter()
            .map(|f| f.parse().ok())
            .collect::<Option<_>>()?;
        Some([n[0], n[1], n[2]])
    };
    let params: Vec<&str> = sequence.split(';').collect();
    for (i, param) in params.iter().enumerate() {
        if let Some(rest) = param.strip_prefix("38:2:") {
            let fields: Vec<&str> = rest.split(':').collect();
            // ITU T.416 puts a colour space id before the channels: `38:2::R:G:B`.
            match fields.len() {
                3 => return rgb(&fields),
                n if n > 3 => return rgb(&fields[n - 3..]),
                _ => {}
            }
        } else if *param == "38" && params.get(i + 1) == Some(&"2") && params.len() >= i + 5 {
            return rgb(&params[i + 2..i + 5]);
        }
    }
    None
}

/// `os-release` of the running system: `/run/host/os-release` inside a Flatpak sandbox (the
/// host's), else `/etc/os-release`, else `/usr/lib/os-release`.
pub fn os_release() -> Option<OsRelease> {
    [
        "/run/host/os-release",
        "/etc/os-release",
        "/usr/lib/os-release",
    ]
    .iter()
    .find_map(|path| std::fs::read_to_string(path).ok())
    .map(|text| OsRelease::parse(&text))
}

// ---------------------------------------------------------------------------------------------
// Versions

/// Orders two version strings like systemd's `strverscmp_improved`
/// ([UAPI.10](https://uapi-group.org/specifications/specs/version_format_specification/)):
/// numbers compare numerically, `~` sorts before everything (even the end), `^` just above
/// the end, `-` and `.` separate parts, and any other character is a separator.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    fn significant(c: u8) -> bool {
        c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'~' | b'^')
    }
    fn skip(s: &[u8]) -> &[u8] {
        let n = s.iter().take_while(|c| !significant(**c)).count();
        &s[n..]
    }
    // `first` starts with `c` and `second` does not: `first` compares lower.
    fn lower_if(c: u8, a: &[u8], b: &[u8]) -> Option<Ordering> {
        match (a.first() == Some(&c), b.first() == Some(&c)) {
            (true, false) => Some(Ordering::Less),
            (false, true) => Some(Ordering::Greater),
            _ => None,
        }
    }

    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        a = skip(a);
        b = skip(b);
        if let Some(order) = lower_if(b'~', a, b) {
            return order;
        }
        if a.first() == Some(&b'~') {
            a = &a[1..];
            b = &b[1..];
            continue;
        }
        match (a.is_empty(), b.is_empty()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            _ => {}
        }
        let mut skipped = false;
        for sep in *b"-^." {
            if let Some(order) = lower_if(sep, a, b) {
                return order;
            }
            if a.first() == Some(&sep) {
                a = &a[1..];
                b = &b[1..];
                skipped = true;
                break;
            }
        }
        if skipped {
            continue;
        }
        if a[0].is_ascii_digit() || b[0].is_ascii_digit() {
            let digits = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_digit()).count();
            let (na, nb) = (digits(a), digits(b));
            let number = |s: &[u8], n: usize| {
                let s = &s[..n];
                let zeros = s.iter().take_while(|c| **c == b'0').count();
                s[zeros..].to_vec()
            };
            let (x, y) = (number(a, na), number(b, nb));
            let order = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
            if order != Ordering::Equal {
                return order;
            }
            a = &a[na..];
            b = &b[nb..];
            continue;
        }
        // Both start with a letter.
        let letters = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_alphabetic()).count();
        let (na, nb) = (letters(a), letters(b));
        let order = a[..na].cmp(&b[..nb]);
        if order != Ordering::Equal {
            return order;
        }
        a = &a[na..];
        b = &b[nb..];
    }
}

/// What `Target.Describe()` says about one version. Missing keys read as `false`/empty and
/// unknown keys are ignored.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct VersionInfo {
    pub version: String,
    /// The latest version available for the target.
    pub newest: bool,
    /// Can be downloaded.
    pub available: bool,
    pub installed: bool,
    pub partial: bool,
    /// Downloaded (staged) but not installed yet.
    pub pending: bool,
    /// Disallowed from installing.
    pub obsolete: bool,
    /// Exempt from vacuuming.
    pub protected: bool,
    /// Installed but missing a file; repaired by acquiring and installing it again.
    pub incomplete: bool,
    pub changelog_urls: Vec<String>,
}

/// An optional feature of a target (`Target.DescribeFeature()`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Feature {
    pub id: String,
    pub description: Option<String>,
    pub enabled: bool,
    /// Whether the distribution suggests enabling it; `None` when it could not be determined.
    pub suggested: Option<bool>,
    pub documentation: Vec<String>,
    #[serde(rename = "appStream", alias = "appstream")]
    pub appstream: Option<String>,
    /// The transfer definitions that belong to the feature.
    pub transfers: Vec<String>,
}

/// Where a target stands, from the user's point of view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    UpToDate,
    /// A newer version can be downloaded.
    Available(String),
    /// A newer version is downloaded and waits to be installed.
    Downloaded(String),
    /// A download of a newer version was interrupted: what is on disk cannot be continued, it
    /// is vacuumed and fetched again.
    Interrupted(String),
    /// The newest version is installed but the system still runs an older one.
    RestartNeeded(String),
    /// The current version is installed but incomplete: acquire and install it again.
    Incomplete(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// The newest version that is installed for good (neither staged nor partial), not
    /// necessarily the one running.
    pub current: Option<String>,
    /// The newest version the server offers, or the newest installed one when offline.
    pub newest: Option<VersionInfo>,
    pub state: State,
}

/// [`Client::overview`]: the status of a target and its versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overview {
    pub status: Status,
    /// Newest first.
    pub versions: Vec<VersionInfo>,
    /// The versions come from the disk: the server could not be asked.
    pub offline: bool,
}

/// What a sysupdated job does to a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    /// Downloads a version (`Target.Acquire`).
    Acquire,
    /// Puts a downloaded version in place (`Target.Install`).
    Install,
    /// Deletes old versions (`Target.Vacuum`).
    Vacuum,
}

impl JobKind {
    fn method(self) -> &'static str {
        match self {
            JobKind::Acquire => "Acquire",
            JobKind::Install => "Install",
            JobKind::Vacuum => "Vacuum",
        }
    }

    /// What the job is doing, for a step of the queue.
    pub(crate) fn label(self) -> String {
        match self {
            JobKind::Acquire => crate::fl!("core-sysupdate-downloading"),
            JobKind::Install => crate::fl!("core-sysupdate-installing"),
            JobKind::Vacuum => crate::fl!("core-sysupdate-vacuuming"),
        }
    }

    fn parse(kind: &str) -> Option<JobKind> {
        match kind {
            "acquire" => Some(JobKind::Acquire),
            "install" => Some(JobKind::Install),
            "vacuum" => Some(JobKind::Vacuum),
            _ => None,
        }
    }
}

/// A job that sysupdated is running (`Manager.ListJobs`), whoever started it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningJob {
    pub id: u64,
    pub kind: JobKind,
    /// Percent.
    pub progress: u32,
    /// The D-Bus object path of the job.
    pub path: String,
}

/// `current` and `newest` are the descriptions of the installed (neither staged nor partial)
/// and the newest version; `booted` is the running version, known for the host only.
///
/// sysupdated reports a downloaded version that waits for `Install` as `installed` *and*
/// `pending`, and an interrupted download as `installed` *and* `partial`, so those flags
/// decide, not `installed`. A version with both is half downloaded: `partial` wins.
fn derive_state(
    booted: Option<&str>,
    current: Option<&VersionInfo>,
    newest: Option<&VersionInfo>,
) -> State {
    if let Some(n) = newest
        && !n.obsolete
        && current.is_none_or(|c| compare_versions(&n.version, &c.version) == Ordering::Greater)
    {
        if n.partial {
            return State::Interrupted(n.version.clone());
        }
        if n.pending {
            return State::Downloaded(n.version.clone());
        }
        if !n.installed {
            return State::Available(n.version.clone());
        }
    }
    if let Some(c) = current {
        if c.incomplete {
            return State::Incomplete(c.version.clone());
        }
        if let Some(booted) = booted
            && compare_versions(&c.version, booted) == Ordering::Greater
        {
            return State::RestartNeeded(c.version.clone());
        }
    }
    State::UpToDate
}

// ---------------------------------------------------------------------------------------------
// Targets

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetClass {
    Host,
    Sysext,
    Confext,
    Portable,
    Machine,
    Component,
    Other(String),
}

impl TargetClass {
    fn parse(class: &str) -> TargetClass {
        match class {
            "host" => TargetClass::Host,
            "sysext" => TargetClass::Sysext,
            "confext" => TargetClass::Confext,
            "portable" => TargetClass::Portable,
            "machine" => TargetClass::Machine,
            "component" => TargetClass::Component,
            other => TargetClass::Other(other.to_string()),
        }
    }
}

/// Something sysupdate can update: the host, a system extension, a container image...
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub class: TargetClass,
    pub name: String,
    /// The D-Bus object path.
    pub path: String,
    /// The `Path` property: an image file, or the name of a `sysupdate.d` directory.
    pub location: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timer {
    /// The timer unit, e.g. `systemd-sysupdate-update.timer`.
    pub unit: String,
    /// Next elapse, unix seconds; `None` when the timer is not scheduled.
    pub next: Option<i64>,
    /// Last run, unix seconds.
    pub last: Option<i64>,
}

// ---------------------------------------------------------------------------------------------
// Errors

/// A zbus failure in words for the user.
pub(crate) fn describe(e: &zbus::Error) -> String {
    match e {
        zbus::Error::FDO(f)
            if matches!(
                **f,
                fdo::Error::AccessDenied(_) | fdo::Error::InteractiveAuthorizationRequired(_)
            ) =>
        {
            crate::fl!("core-sysupdate-not-authorized")
        }
        zbus::Error::MethodError(_, Some(detail), _) if !detail.is_empty() => detail.clone(),
        zbus::Error::FDO(f) => match &**f {
            fdo::Error::Failed(detail) if !detail.is_empty() => detail.clone(),
            other => other.to_string(),
        },
        other => other.to_string(),
    }
}

fn sys(e: zbus::Error) -> Error {
    Error::SysUpdate(describe(&e))
}

/// What a finished job's `JobRemoved` status means: an exit code, or a negated errno.
fn status_message(status: i32) -> String {
    if status > 0 {
        crate::fl!("core-sysupdate-exit-status", code = status)
    } else {
        let text = std::io::Error::from_raw_os_error(-status).to_string();
        // `Input/output error (os error 5)`: the number is noise here.
        match text.split_once(" (os error") {
            Some((message, _)) => message.to_string(),
            None => text,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Client

/// A connection to the system bus, to talk to systemd-sysupdated and systemd.
#[derive(Clone, Debug)]
pub struct Client {
    conn: Connection,
    cancel_interval: Duration,
}

async fn with_timeout<T>(limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    or(async { Some(work.await) }, async {
        async_io::Timer::after(limit).await;
        None
    })
    .await
}

pub(crate) async fn proxy(
    conn: &Connection,
    destination: &'static str,
    path: &str,
    interface: &'static str,
) -> zbus::Result<Proxy<'static>> {
    ProxyBuilder::<Proxy>::new(conn)
        .destination(destination)
        .path(path.to_owned())
        .interface(interface)
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

/// A call that may need the user to authenticate (polkit), so it carries the flag that lets
/// the service wait for the prompt.
pub(crate) async fn call_interactive<B, R>(
    proxy: &Proxy<'_>,
    method: &'static str,
    body: &B,
) -> zbus::Result<R>
where
    B: Serialize + DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    proxy
        .call_with_flags(method, MethodFlags::ALLOW_INTERACTIVE_AUTH, body)
        .await?
        .ok_or_else(|| zbus::Error::Failure(format!("{method} sent no reply")))
}

async fn vacuum(conn: &Connection, target: &Target) -> zbus::Result<(u32, u32)> {
    let t = proxy(conn, SERVICE, &target.path, TARGET).await?;
    call_interactive(&t, "Vacuum", &()).await
}

async fn set_feature_enabled(
    conn: &Connection,
    target: &Target,
    feature: &str,
    enabled: Option<bool>,
) -> zbus::Result<()> {
    let t = proxy(conn, SERVICE, &target.path, TARGET).await?;
    let enabled: i32 = match enabled {
        Some(true) => 1,
        Some(false) => 0,
        None => -1,
    };
    call_interactive(&t, "SetFeatureEnabled", &(feature, enabled, 0u64)).await
}

impl Client {
    /// Connects to the system bus. `None` when sysupdated is neither running nor
    /// activatable, i.e. this OS has no systemd-sysupdate. Gives up after a few seconds.
    pub fn system() -> Result<Option<Client>> {
        let probe = with_timeout(PROBE_TIMEOUT, async {
            let conn = Connection::system().await?;
            let bus = fdo::DBusProxy::new(&conn).await?;
            let name = zbus::names::BusName::try_from(SERVICE)?;
            let present = bus.name_has_owner(name).await?
                || bus
                    .list_activatable_names()
                    .await?
                    .iter()
                    .any(|n| n.as_str() == SERVICE);
            Ok::<_, zbus::Error>(present.then_some(conn))
        });
        match block_on(probe) {
            Some(found) => Ok(found.map_err(sys)?.map(Client::new)),
            None => Err(Error::SysUpdate(crate::fl!("core-sysupdate-timeout"))),
        }
    }

    /// A client over any connection, for tests that serve sysupdate themselves.
    pub fn new(conn: Connection) -> Client {
        Client {
            conn,
            cancel_interval: CANCEL_INTERVAL,
        }
    }

    #[cfg(test)]
    fn with_cancel_interval(mut self, interval: Duration) -> Client {
        self.cancel_interval = interval;
        self
    }

    fn block<T>(&self, call: impl Future<Output = zbus::Result<T>>) -> Result<T> {
        block_on(call).map_err(sys)
    }

    async fn target(&self, target: &Target) -> zbus::Result<Proxy<'static>> {
        proxy(&self.conn, SERVICE, &target.path, TARGET).await
    }

    pub fn targets(&self) -> Result<Vec<Target>> {
        self.block(async {
            let manager = proxy(&self.conn, SERVICE, MANAGER_PATH, MANAGER).await?;
            let listed: Vec<(String, String, OwnedObjectPath)> =
                manager.call("ListTargets", &()).await?;
            let mut targets = Vec::with_capacity(listed.len());
            for (class, name, path) in listed {
                let location = proxy(&self.conn, SERVICE, path.as_str(), TARGET)
                    .await?
                    .get_property::<String>("Path")
                    .await?;
                targets.push(Target {
                    class: TargetClass::parse(&class),
                    name,
                    path: path.to_string(),
                    location,
                });
            }
            Ok(targets)
        })
    }

    /// The newest installed version (not necessarily the booted one).
    pub fn version(&self, target: &Target) -> Result<Option<String>> {
        let version: String =
            self.block(async { self.target(target).await?.call("GetVersion", &()).await })?;
        Ok((!version.is_empty()).then_some(version))
    }

    /// The versions of a target, newest first. `offline` lists only what is installed;
    /// otherwise the network is asked, which can take a while and fail.
    pub fn versions(&self, target: &Target, offline: bool) -> Result<Vec<String>> {
        let flags = if offline { OFFLINE } else { 0 };
        let mut versions: Vec<String> =
            self.block(async { self.target(target).await?.call("List", &flags).await })?;
        versions.sort_by(|a, b| compare_versions(b, a));
        Ok(versions)
    }

    pub fn describe(&self, target: &Target, version: &str, offline: bool) -> Result<VersionInfo> {
        let flags = if offline { OFFLINE } else { 0 };
        let json: String = self.block(async {
            self.target(target)
                .await?
                .call("Describe", &(version, flags))
                .await
        })?;
        serde_json::from_str(&json).map_err(|e| Error::Parse(e.to_string()))
    }

    /// The version a fresh update would install, asking the network.
    pub fn check_new(&self, target: &Target) -> Result<Option<String>> {
        let version: String =
            self.block(async { self.target(target).await?.call("CheckNew", &()).await })?;
        Ok((!version.is_empty()).then_some(version))
    }

    /// URLs of the target's appstream catalogs.
    pub fn appstream(&self, target: &Target) -> Result<Vec<String>> {
        self.block(async { self.target(target).await?.call("GetAppStream", &()).await })
    }

    pub fn features(&self, target: &Target) -> Result<Vec<Feature>> {
        self.block(async {
            let t = self.target(target).await?;
            let ids: Vec<String> = t.call("ListFeatures", &0u64).await?;
            let mut features = Vec::with_capacity(ids.len());
            for id in ids {
                let json: String = t.call("DescribeFeature", &(id.as_str(), 0u64)).await?;
                let mut feature: Feature =
                    serde_json::from_str(&json).map_err(|e| zbus::Error::Failure(e.to_string()))?;
                if feature.id.is_empty() {
                    feature.id = id;
                }
                features.push(feature);
            }
            Ok(features)
        })
    }

    /// Where `target` stands. See [`Client::overview`].
    pub fn status(&self, target: &Target, booted: Option<&str>) -> Result<Status> {
        self.overview(target, booted, 0).map(|o| o.status)
    }

    /// Where `target` stands and the newest `limit` versions, described.
    ///
    /// `booted` is the running version (see [`OsRelease::image_version`]) and only means
    /// something for the host. Asks the network once (`List`), falling back to what is
    /// installed when that fails. The versions on disk are described offline, only the
    /// others online, as each online call downloads the checksums again.
    pub fn overview(
        &self,
        target: &Target,
        booted: Option<&str>,
        limit: usize,
    ) -> Result<Overview> {
        let installed = self.versions(target, true)?;
        let (names, offline) = match self.versions(target, false) {
            Ok(names) => (names, false),
            Err(e) => {
                log::debug!("listing versions of {}: {e}", target.name);
                (installed.clone(), true)
            }
        };
        let mut described: HashMap<String, VersionInfo> = HashMap::new();
        let mut describe = |version: &str| -> Result<VersionInfo> {
            if let Some(info) = described.get(version) {
                return Ok(info.clone());
            }
            let local = offline || installed.iter().any(|v| v == version);
            let info = match self.describe(target, version, local) {
                Ok(info) => info,
                Err(e) if !local => {
                    log::debug!("describing {version}: {e}");
                    self.describe(target, version, true)?
                }
                Err(e) => return Err(e),
            };
            described.insert(version.to_string(), info.clone());
            Ok(info)
        };
        let newest = match names.first() {
            Some(version) => Some(describe(version)?),
            None => None,
        };
        // A staged or half downloaded version is "installed" for sysupdated but not in place.
        let current = installed.iter().find_map(|version| {
            describe(version)
                .inspect_err(|e| log::debug!("describing {version}: {e}"))
                .ok()
                .filter(|info| info.installed && !info.pending && !info.partial)
        });
        let versions = names
            .iter()
            .take(limit)
            .filter_map(|version| {
                describe(version)
                    .inspect_err(|e| log::debug!("describing {version}: {e}"))
                    .ok()
            })
            .collect();
        let state = derive_state(booted, current.as_ref(), newest.as_ref());
        Ok(Overview {
            status: Status {
                current: current.map(|c| c.version),
                newest,
                state,
            },
            versions,
            offline,
        })
    }

    /// The jobs sysupdated is running that change a target: downloads, installs and vacuums.
    /// The jobs are not told apart by target.
    pub fn running_jobs(&self) -> Result<Vec<RunningJob>> {
        self.block(self.list_jobs())
    }

    /// Deletes old installed versions; returns how many instances were removed. Needs
    /// administrator authentication.
    pub fn vacuum(&self, target: &Target) -> Result<u32> {
        self.block(vacuum(&self.conn, target)).map(|(n, _)| n)
    }

    /// Enables, disables or (`None`) resets a feature to the distribution's default. Only
    /// changes configuration; an update applies it. Needs administrator authentication.
    pub fn set_feature_enabled(
        &self,
        target: &Target,
        feature: &str,
        enabled: Option<bool>,
    ) -> Result<()> {
        self.block(set_feature_enabled(&self.conn, target, feature, enabled))
    }

    /// The automatic update timer.
    pub fn update_timer(&self) -> Result<Option<Timer>> {
        self.block(find_timer(&self.conn, &TIMERS))
    }
}

/// [`find_timer`] on the system bus.
pub(crate) fn system_timer(units: &[&str]) -> Result<Option<Timer>> {
    let find = async { find_timer(&Connection::system().await?, units).await };
    match block_on(with_timeout(PROBE_TIMEOUT, find)) {
        Some(found) => found.map_err(sys),
        None => Err(Error::SysUpdate(crate::fl!("core-sysupdate-timeout"))),
    }
}

/// Whichever of the timer `units` is loaded, preferring one that is scheduled.
async fn find_timer(conn: &Connection, units: &[&str]) -> zbus::Result<Option<Timer>> {
    let manager = proxy(conn, SYSTEMD, SYSTEMD_PATH, SYSTEMD_MANAGER).await?;
    let mut found: Option<Timer> = None;
    for unit in units {
        let path: OwnedObjectPath = match manager.call("GetUnit", unit).await {
            Ok(path) => path,
            // Not loaded: the OS has no such timer.
            Err(zbus::Error::MethodError(name, ..))
                if name.as_str() == "org.freedesktop.systemd1.NoSuchUnit" =>
            {
                continue;
            }
            Err(e) => return Err(e),
        };
        let timer = proxy(conn, SYSTEMD, path.as_str(), SYSTEMD_TIMER).await?;
        let unit_props = proxy(conn, SYSTEMD, path.as_str(), SYSTEMD_UNIT).await?;
        let state: String = unit_props.get_property("LoadState").await?;
        if state != "loaded" {
            continue;
        }
        // A timer may have calendar and monotonic (`OnBootSec`, `OnUnitActiveSec`)
        // triggers: whichever comes first runs it.
        let next = next_elapse(
            timer.get_property("NextElapseUSecRealtime").await?,
            timer.get_property("NextElapseUSecMonotonic").await?,
            realtime_usec(),
            monotonic_usec(),
        );
        let last: u64 = timer.get_property("LastTriggerUSec").await?;
        let candidate = Timer {
            unit: unit.to_string(),
            next,
            last: timer_value(last).map(|v| (v / 1_000_000) as i64),
        };
        if candidate.next.is_some() {
            return Ok(Some(candidate));
        }
        found.get_or_insert(candidate);
    }
    Ok(found)
}

/// systemd writes 0 or the maximum for a time that is not set.
fn timer_value(usec: u64) -> Option<u64> {
    (usec != 0 && usec != u64::MAX).then_some(usec)
}

/// The earlier of a timer's next elapses, in unix seconds. `realtime` is wall clock time,
/// `monotonic` is on `CLOCK_MONOTONIC`; the two "now"s convert it.
fn next_elapse(realtime: u64, monotonic: u64, now_real: u64, now_mono: u64) -> Option<i64> {
    let monotonic =
        timer_value(monotonic).map(|at| now_real.saturating_add(at.saturating_sub(now_mono)));
    timer_value(realtime)
        .into_iter()
        .chain(monotonic)
        .min()
        .map(|usec| (usec / 1_000_000) as i64)
}

fn realtime_usec() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64)
}

/// `CLOCK_MONOTONIC`, which systemd's monotonic times count on; `std` does not give its
/// value.
fn monotonic_usec() -> u64 {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    time.tv_sec as u64 * 1_000_000 + time.tv_nsec as u64 / 1_000
}

// ---------------------------------------------------------------------------------------------
// Jobs

/// How many times a step looks for a job of somebody else to follow, or retries after the
/// target turned out to be busy, before giving up.
const MAX_ATTEMPTS: u32 = 8;

/// How long a job may be unknown to the bus without its removal being announced.
const LOST_GRACE: Duration = Duration::from_secs(2);

const DBUS: &str = "org.freedesktop.DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const NO_CANDIDATE: &str = "org.freedesktop.sysupdate1.NoCandidate";
const EBUSY: &str = "System.Error.EBUSY";

/// The target has nothing to do for this step: it is downloaded, installed or off already.
fn is_no_candidate(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::MethodError(name, ..) if name.as_str() == NO_CANDIDATE)
}

/// Another job of the target is running (sysupdated keeps one at a time per target).
fn is_busy(e: &zbus::Error) -> bool {
    match e {
        zbus::Error::MethodError(name, detail, _) => {
            name.as_str() == EBUSY || detail.as_deref().is_some_and(|d| d.contains("busy"))
        }
        zbus::Error::FDO(f) => {
            matches!(&**f, fdo::Error::Failed(detail) if detail.contains("busy"))
        }
        _ => false,
    }
}

fn is_unknown_object(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::FDO(f) if matches!(**f, fdo::Error::UnknownObject(_)))
}

fn lost() -> zbus::Error {
    zbus::Error::Failure(crate::fl!("core-sysupdate-lost"))
}

/// How a step ended without a failure.
enum Done {
    /// A job ran (ours or one that was already running) and succeeded.
    Job,
    /// There was nothing to do.
    NoWork,
    /// A vacuum ran and removed this many versions.
    Vacuumed(u32),
}

/// Runs a [`Op::SystemUpdate`], [`Op::SystemVacuum`], [`Op::SystemFollow`] or
/// [`Op::SystemFeature`] to the end,
/// reporting on `events`. `cancelled` is polled to cancel the running job; `commit` is called
/// before the step that cannot be cancelled and answers whether it may go on.
pub(crate) fn run(
    client: &Client,
    op: &Op,
    events: &Sender<Event>,
    cancelled: &AtomicBool,
    commit: &dyn Fn() -> bool,
) -> std::result::Result<(), String> {
    let say = |event: Event| {
        // Nobody listening anymore does not stop the job: it runs on in the daemon.
        let _ = events.send(event);
    };
    let step = |index: u32, total: u32, label: String| {
        say(Event::Step {
            index,
            total,
            label,
        })
    };
    let vacuumed = |done: Done| {
        if let Done::Vacuumed(count) = done {
            say(Event::Log(if count == 0 {
                crate::fl!("core-sysupdate-vacuumed-none")
            } else {
                crate::fl!("core-sysupdate-vacuumed", count = count)
            }));
        }
    };
    block_on(async {
        match op {
            Op::SystemUpdate {
                target,
                version,
                vacuum_first,
                download,
                install,
            } => {
                let steps: Vec<JobKind> = [
                    (*vacuum_first, JobKind::Vacuum),
                    (*download, JobKind::Acquire),
                    (*install, JobKind::Install),
                ]
                .into_iter()
                .filter(|(wanted, _)| *wanted)
                .map(|(_, kind)| kind)
                .collect();
                let total = steps.len() as u32;
                let requested = version.as_deref().unwrap_or("");
                for (index, kind) in steps.into_iter().enumerate() {
                    if cancelled.load(AtomicOrdering::SeqCst) {
                        return Err(CANCELLED.to_string());
                    }
                    // Past this point the update is being put in place, which cannot stop
                    // half way.
                    if kind == JobKind::Install && !commit() {
                        return Err(CANCELLED.to_string());
                    }
                    step(index as u32 + 1, total, kind.label());
                    let done = client
                        .run_step(target, kind, requested, events, cancelled, commit)
                        .await?;
                    if cancelled.load(AtomicOrdering::SeqCst) {
                        return Err(CANCELLED.to_string());
                    }
                    vacuumed(done);
                }
                Ok(())
            }
            Op::SystemVacuum { target } => {
                step(1, 1, crate::fl!("core-sysupdate-vacuuming"));
                let done = client
                    .run_step(target, JobKind::Vacuum, "", events, cancelled, commit)
                    .await?;
                vacuumed(done);
                Ok(())
            }
            Op::SystemFollow => {
                let mut followed = 0;
                loop {
                    followed += 1;
                    if followed > MAX_ATTEMPTS {
                        return Err(crate::fl!("core-sysupdate-busy"));
                    }
                    let mut watch = client.watch_jobs().await.map_err(|e| describe(&e))?;
                    let jobs = client.list_jobs().await.map_err(|e| describe(&e))?;
                    let Some(job) = jobs.first() else {
                        return Ok(());
                    };
                    if job.kind == JobKind::Install && !commit() {
                        return Err(CANCELLED.to_string());
                    }
                    step(followed, followed, job.kind.label());
                    let status = client
                        .wait_for_job(&mut watch, job.id, &job.path, events, cancelled)
                        .await
                        .map_err(|e| describe(&e))?;
                    if cancelled.load(AtomicOrdering::SeqCst) {
                        return Err(CANCELLED.to_string());
                    }
                    if status != 0 {
                        return Err(status_message(status));
                    }
                }
            }
            Op::SystemFeature {
                target,
                feature,
                enabled,
            } => {
                step(1, 1, crate::fl!("core-sysupdate-feature"));
                set_feature_enabled(&client.conn, target, feature, *enabled)
                    .await
                    .map_err(|e| describe(&e))
            }
            _ => unreachable!("only system update operations are run through sysupdated"),
        }
    })
}

/// What tells that a job is over, or that its daemon is not there to end it.
struct JobWatch {
    /// `JobRemoved` of any sysupdated.
    removed: MessageStream,
    /// `NameOwnerChanged` of sysupdated's name.
    owner: MessageStream,
}

/// Which of the three signals a wait woke up for.
enum Tick {
    Removed(Option<zbus::Result<zbus::Message>>),
    Owner(Option<zbus::Result<zbus::Message>>),
    Progress(Option<zbus::Result<zbus::Message>>),
    /// Time to look at `cancelled`.
    Poll,
}

impl Client {
    /// Subscribes to the signals that end a job. Do it before the call that starts one (or
    /// the list that finds one): a job can end before the next line runs, and the signal
    /// then waits in the stream.
    ///
    /// Nothing is pinned to the daemon that runs now: sysupdated exits when idle and a later
    /// step is served by a new instance with another unique name. [`Client::wait_for_job`]
    /// checks who sent what once it knows which instance owns the job.
    async fn watch_jobs(&self) -> zbus::Result<JobWatch> {
        let removed = MatchRule::builder()
            .msg_type(Type::Signal)
            .path(MANAGER_PATH)
            .interface(MANAGER)
            .member("JobRemoved")
            .build()?;
        let mut owner = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(DBUS)
            .member("NameOwnerChanged")
            .arg(0, SERVICE);
        if self.conn.is_bus() {
            owner = owner.sender(DBUS);
        }
        Ok(JobWatch {
            removed: MessageStream::for_match_rule(removed, &self.conn, None).await?,
            owner: MessageStream::for_match_rule(owner.build()?, &self.conn, None).await?,
        })
    }

    /// The unique name of the sysupdated that runs now. `None` on a connection that is not a
    /// bus: its one peer is the daemon.
    async fn service_owner(&self) -> zbus::Result<Option<String>> {
        if !self.conn.is_bus() {
            return Ok(None);
        }
        let bus = fdo::DBusProxy::new(&self.conn).await?;
        let owner = bus
            .get_name_owner(zbus::names::BusName::try_from(SERVICE)?)
            .await
            .map_err(|_| lost())?;
        Ok(Some(owner.to_string()))
    }

    async fn list_jobs(&self) -> zbus::Result<Vec<RunningJob>> {
        let manager = proxy(&self.conn, SERVICE, MANAGER_PATH, MANAGER).await?;
        let listed: Vec<(u64, String, u32, OwnedObjectPath)> =
            manager.call("ListJobs", &()).await?;
        Ok(listed
            .into_iter()
            .filter_map(|(id, kind, progress, path)| {
                Some(RunningJob {
                    id,
                    kind: JobKind::parse(&kind)?,
                    progress,
                    path: path.to_string(),
                })
            })
            .collect())
    }

    /// Runs one step to its end: follows the jobs of somebody else that are in the way, then
    /// starts the step's own. A step that has nothing to do is done.
    async fn run_step(
        &self,
        target: &Target,
        kind: JobKind,
        version: &str,
        events: &Sender<Event>,
        cancelled: &AtomicBool,
        commit: &dyn Fn() -> bool,
    ) -> std::result::Result<Done, String> {
        for _ in 0..MAX_ATTEMPTS {
            let mut watch = self.watch_jobs().await.map_err(|e| describe(&e))?;
            // A running job would only make the call fail, after asking the user to
            // authenticate. Jobs carry no target, so how one ends says nothing about our
            // step: wait for it, then ask for ourselves.
            let jobs = self.list_jobs().await.map_err(|e| describe(&e))?;
            let other = jobs
                .iter()
                .find(|j| j.kind == kind)
                .or_else(|| jobs.first());
            if let Some(job) = other {
                // An install that has started cannot be stopped, whoever started it.
                if job.kind == JobKind::Install && !commit() {
                    return Err(CANCELLED.to_string());
                }
                let status = self
                    .wait_for_job(&mut watch, job.id, &job.path, events, cancelled)
                    .await
                    .map_err(|e| describe(&e))?;
                if cancelled.load(AtomicOrdering::SeqCst) {
                    return Err(CANCELLED.to_string());
                }
                if status != 0 {
                    log::debug!("job {} of another client ended with {status}", job.id);
                }
                // The step may be done now, which the target tells us.
                continue;
            }
            let started = match kind {
                JobKind::Vacuum => vacuum(&self.conn, target)
                    .await
                    .map(|(removed, _)| (None, removed)),
                _ => {
                    let t = proxy(&self.conn, SERVICE, &target.path, TARGET).await;
                    match t {
                        Ok(t) => call_interactive(&t, kind.method(), &(version, 0u64))
                            .await
                            .map(|(_, id, path): (String, u64, OwnedObjectPath)| {
                                (Some((id, path)), 0)
                            }),
                        Err(e) => Err(e),
                    }
                }
            };
            match started {
                Ok((None, removed)) => return Ok(Done::Vacuumed(removed)),
                Ok((Some((id, path)), _)) => {
                    let status = self
                        .wait_for_job(&mut watch, id, path.as_str(), events, cancelled)
                        .await
                        .map_err(|e| describe(&e))?;
                    if cancelled.load(AtomicOrdering::SeqCst) {
                        return Err(CANCELLED.to_string());
                    }
                    return if status == 0 {
                        Ok(Done::Job)
                    } else {
                        Err(status_message(status))
                    };
                }
                // Already downloaded, installed, or switched off: nothing to wait for.
                Err(e) if is_no_candidate(&e) => return Ok(Done::NoWork),
                // Started by somebody between the list and the call: follow it.
                Err(e) if is_busy(&e) => {}
                Err(e) => return Err(describe(&e)),
            }
        }
        Err(crate::fl!("core-sysupdate-busy"))
    }

    /// Waits for job `id` to be removed and returns its status, sending its progress as it
    /// changes and cancelling the job when `cancelled` turns true. Fails when the daemon that
    /// serves the job goes away: nothing would announce the end then.
    async fn wait_for_job(
        &self,
        watch: &mut JobWatch,
        id: u64,
        path: &str,
        events: &Sender<Event>,
        cancelled: &AtomicBool,
    ) -> zbus::Result<i32> {
        // The instance of sysupdated that runs the job: only its signals count.
        let owner = self.service_owner().await?;
        let from_owner = |message: &zbus::Message| match &owner {
            Some(owner) => message
                .header()
                .sender()
                .is_some_and(|sender| sender.as_str() == owner),
            None => true,
        };
        let job = proxy(&self.conn, SERVICE, path, JOB).await?;
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .path(path.to_owned())
            .interface(PROPERTIES)
            .member("PropertiesChanged")
            .arg(0, JOB)
            .build()?;
        let mut changes = MessageStream::for_match_rule(rule, &self.conn, None).await?;

        let report = |percent: u32| {
            let _ = events.send(Event::Progress {
                percent: percent.min(100) as u8,
                speed: None,
            });
        };
        // Where it is now; later changes come as signals.
        let mut gone_since = None;
        match job.get_property::<u32>("Progress").await {
            Ok(percent) => report(percent),
            // Removed already: its `JobRemoved` is on the way, or never comes.
            Err(e) if is_unknown_object(&e) => gone_since = Some(Instant::now()),
            Err(_) => {}
        }
        let mut cancel_sent = false;
        loop {
            if !cancel_sent && cancelled.load(AtomicOrdering::SeqCst) {
                cancel_sent = true;
                // The job may be gone already; its removal is what we wait for.
                let _ = job.call::<_, _, ()>("Cancel", &()).await;
            }
            if gone_since.is_some_and(|since| since.elapsed() > LOST_GRACE) {
                return Err(lost());
            }
            let tick = or(
                or(async { Tick::Removed(watch.removed.next().await) }, async {
                    Tick::Owner(watch.owner.next().await)
                }),
                or(async { Tick::Progress(changes.next().await) }, async {
                    async_io::Timer::after(self.cancel_interval).await;
                    Tick::Poll
                }),
            )
            .await;
            match tick {
                Tick::Poll => {}
                Tick::Removed(None) | Tick::Owner(None) | Tick::Progress(None) => {
                    return Err(lost());
                }
                Tick::Removed(Some(message)) => {
                    let message = message?;
                    if !from_owner(&message) {
                        continue;
                    }
                    let (job_id, _path, status): (u64, OwnedObjectPath, i32) =
                        message.body().deserialize()?;
                    if job_id == id {
                        return Ok(status);
                    }
                }
                Tick::Owner(Some(message)) => {
                    let message = message?;
                    let (name, old, _new): (String, String, String) =
                        message.body().deserialize()?;
                    // Our instance left, whether or not another took the name.
                    if name == SERVICE
                        && !old.is_empty()
                        && owner.as_ref().is_none_or(|owner| *owner == old)
                    {
                        return Err(lost());
                    }
                }
                Tick::Progress(Some(message)) => {
                    let message = message?;
                    if !from_owner(&message) {
                        continue;
                    }
                    let (interface, changed, _invalidated): (
                        String,
                        HashMap<String, zbus::OwnedVariant>,
                        Vec<String>,
                    ) = message.body().deserialize()?;
                    if interface == JOB
                        && let Some(percent) = changed.get("Progress")
                        && let Ok(percent) = u32::try_from(percent)
                    {
                        report(percent);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::AtomicU32;
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Arc, Mutex};
    use std::thread;

    use zbus::ObjectPath;
    use zbus::connection::Builder;
    use zbus::object_server::SignalEmitter;

    use crate::transaction::{self, Running};

    fn cmp(a: &str, b: &str) -> Ordering {
        compare_versions(a, b)
    }

    #[test]
    fn versions_compare_like_the_uapi_specification() {
        // The specification's examples.
        for (a, b) in [
            ("11", "11"),
            ("systemd-123", "systemd-123"),
            ("11α", "11β"),
            ("1_", "1"),
            ("_1", "1"),
            ("1+", "1"),
            ("+1", "1"),
            ("", ""),
        ] {
            assert_eq!(cmp(a, b), Ordering::Equal, "{a:?} == {b:?}");
        }
        for (low, high) in [
            ("bar-123", "foo-123"),
            ("123", "123a"),
            ("123", "123.a"),
            ("123.a", "123.b"),
            ("123.a", "123a"),
            ("B", "a"),
            ("", "0"),
            ("0", "0."),
            ("0", "0.0"),
            ("~", "0"),
            ("~", ""),
            ("1_", "1.2"),
            ("1.3.3", "1_2_3"),
            ("1+", "1.2"),
            ("1.3.3", "1+2+3"),
        ] {
            assert_eq!(cmp(low, high), Ordering::Less, "{low:?} < {high:?}");
            assert_eq!(cmp(high, low), Ordering::Greater, "{high:?} > {low:?}");
        }
        // The specification's chain: each entry sorts below every entry to its right.
        let chain = [
            "122.1",
            "123~rc1-1",
            "123",
            "123-a",
            "123-a.1",
            "123-1",
            "123-1.1",
            "123^post1",
            "123.a-1",
            "123.1-1",
            "123a-1",
            "124-1",
        ];
        for (i, low) in chain.iter().enumerate() {
            for high in &chain[i + 1..] {
                assert_eq!(cmp(low, high), Ordering::Less, "{low} < {high}");
                assert_eq!(cmp(high, low), Ordering::Greater, "{high} > {low}");
            }
        }
    }

    #[test]
    fn image_versions_compare_numerically() {
        assert_eq!(cmp("20261210.1237", "20261209.2342"), Ordering::Greater);
        assert_eq!(cmp("20261210.1237", "20261210.1237"), Ordering::Equal);
        assert_eq!(cmp("20261210.1237", "20261210.12370"), Ordering::Less);
        // Leading zeros do not count, and 9 < 10.
        assert_eq!(cmp("1.09", "1.9"), Ordering::Equal);
        assert_eq!(cmp("1.9", "1.10"), Ordering::Less);
        assert_eq!(cmp("20261210.0900", "20261210.1237"), Ordering::Less);
    }

    const MORFEOS: &str = r#"NAME="MorfeOS"
PRETTY_NAME="MorfeOS"
ID="arch"
ID_LIKE="morfeos-arch"
VERSION=""
VERSION_ID=""
IMAGE_ID="MorfeOS"
IMAGE_VERSION="20261209.2342"
HOME_URL="https://morfeos.example/"
ANSI_COLOR="38:2:252:186:3;1;49"
"#;

    #[test]
    fn os_release_of_an_image_based_distribution() {
        let os = OsRelease::parse(MORFEOS);
        assert_eq!(os.name.as_deref(), Some("MorfeOS"));
        assert_eq!(os.pretty_name.as_deref(), Some("MorfeOS"));
        assert_eq!(os.image_id.as_deref(), Some("MorfeOS"));
        assert_eq!(os.image_version.as_deref(), Some("20261209.2342"));
        assert_eq!(os.home_url.as_deref(), Some("https://morfeos.example/"));
        assert_eq!(os.ansi_color, Some([252, 186, 3]));
        // Empty values count as unset.
        assert_eq!(os.version_id, None);
        assert_eq!(os.logo, None);
        assert_eq!(os.display_name(), Some("MorfeOS"));
    }

    #[test]
    fn os_release_understands_shell_quoting() {
        let os = OsRelease::parse(
            "# comment\n\
             NAME=Fedora\n\
             PRETTY_NAME=\"Fedora Linux 41 (\\\"Silverblue\\\")\"\n\
             VERSION_ID=41 # trailing\n\
             SUPPORT_URL='https://x.example/a b'\n\
             BUG_REPORT_URL=\"https://bugs.example/\"\n\
             LOGO=fedora-logo-icon\n\
             ANSI_COLOR='0;38;2;60;110;180'\n\
             not a line\n",
        );
        assert_eq!(os.name.as_deref(), Some("Fedora"));
        assert_eq!(
            os.pretty_name.as_deref(),
            Some("Fedora Linux 41 (\"Silverblue\")")
        );
        assert_eq!(os.version_id.as_deref(), Some("41"));
        assert_eq!(os.support_url.as_deref(), Some("https://x.example/a b"));
        assert_eq!(os.bug_report_url.as_deref(), Some("https://bugs.example/"));
        assert_eq!(os.logo.as_deref(), Some("fedora-logo-icon"));
        assert_eq!(os.ansi_color, Some([60, 110, 180]));
    }

    #[test]
    fn ansi_colors() {
        assert_eq!(parse_ansi_color("38:2:252:186:3;1;49"), Some([252, 186, 3]));
        assert_eq!(parse_ansi_color("38;2;1;2;3"), Some([1, 2, 3]));
        assert_eq!(parse_ansi_color("1;38;2;1;2;3"), Some([1, 2, 3]));
        assert_eq!(parse_ansi_color("38:2::9:8:7"), Some([9, 8, 7]));
        // A palette colour, a basic one, and values that are no channels.
        assert_eq!(parse_ansi_color("38;5;208"), None);
        assert_eq!(parse_ansi_color("0;31"), None);
        assert_eq!(parse_ansi_color("38;2;300;1;1"), None);
        assert_eq!(parse_ansi_color("38;2;1;2"), None);
    }

    #[test]
    fn describe_output_parses() {
        let info: VersionInfo = serde_json::from_str(
            r#"{"version":"20261210.1237","newest":true,"available":true,"installed":true,
            "partial":false,"pending":false,"obsolete":false,"protected":false,
            "incomplete":false,"changelogUrls":["https://x.example/log"],
            "contents":[{"type":"regular-file","path":"/boot/x.efi","tries-left":3}],"future":1}"#,
        )
        .unwrap();
        assert_eq!(info.version, "20261210.1237");
        assert!(info.newest && info.available && info.installed);
        assert!(!info.partial && !info.pending && !info.incomplete);
        assert_eq!(info.changelog_urls, ["https://x.example/log"]);

        let sparse: VersionInfo =
            serde_json::from_str(r#"{"version":"2","pending":true,"partial":true}"#).unwrap();
        assert!(sparse.pending && sparse.partial && !sparse.installed);
        assert!(sparse.changelog_urls.is_empty());
    }

    #[test]
    fn feature_output_parses() {
        let feature: Feature = serde_json::from_str(
            r#"{"id":"devel","description":"Development tools","enabled":false,
            "suggested":true,"documentation":["https://x.example/d"],
            "appStream":"https://x.example/a.xml.gz","transfers":["50-devel"]}"#,
        )
        .unwrap();
        assert_eq!(feature.id, "devel");
        assert_eq!(feature.description.as_deref(), Some("Development tools"));
        assert!(!feature.enabled);
        assert_eq!(feature.suggested, Some(true));
        assert_eq!(
            feature.appstream.as_deref(),
            Some("https://x.example/a.xml.gz")
        );
        assert_eq!(feature.transfers, ["50-devel"]);

        let bare: Feature = serde_json::from_str(r#"{"id":"x","enabled":true}"#).unwrap();
        assert!(bare.enabled);
        assert_eq!(bare.suggested, None);
        assert_eq!(bare.description, None);
        assert!(bare.documentation.is_empty() && bare.appstream.is_none());
    }

    fn info(version: &str) -> VersionInfo {
        VersionInfo {
            version: version.to_string(),
            ..VersionInfo::default()
        }
    }

    fn installed(version: &str) -> VersionInfo {
        VersionInfo {
            installed: true,
            available: true,
            newest: true,
            ..info(version)
        }
    }

    #[test]
    fn state_up_to_date() {
        let cur = installed("2");
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&cur)),
            State::UpToDate
        );
        // Not the host: nothing is booted to compare with.
        assert_eq!(derive_state(None, Some(&cur), Some(&cur)), State::UpToDate);
        // A target with nothing installed and nothing offered.
        assert_eq!(derive_state(None, None, None), State::UpToDate);
    }

    /// A version downloaded and waiting for `Install`, as sysupdate 262 describes it.
    fn staged(version: &str) -> VersionInfo {
        VersionInfo {
            installed: true,
            pending: true,
            available: true,
            newest: true,
            ..info(version)
        }
    }

    /// A download that was interrupted, as sysupdate 262 describes it.
    fn interrupted(version: &str) -> VersionInfo {
        VersionInfo {
            installed: true,
            partial: true,
            available: true,
            newest: true,
            ..info(version)
        }
    }

    #[test]
    fn state_available_and_downloaded() {
        let cur = installed("2");
        let new = VersionInfo {
            available: true,
            newest: true,
            ..info("3")
        };
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&new)),
            State::Available("3".into())
        );
        // `installed` does not tell a staged version from one in place: `pending` does.
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&staged("3"))),
            State::Downloaded("3".into())
        );
        // Nothing installed yet.
        assert_eq!(
            derive_state(None, None, Some(&new)),
            State::Available("3".into())
        );
        assert_eq!(
            derive_state(None, None, Some(&staged("3"))),
            State::Downloaded("3".into())
        );
        // An obsolete version may not be installed.
        let obsolete = VersionInfo {
            obsolete: true,
            ..new
        };
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&obsolete)),
            State::UpToDate
        );
    }

    #[test]
    fn state_interrupted() {
        let cur = installed("2");
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&interrupted("3"))),
            State::Interrupted("3".into())
        );
        // Some transfers staged and another one half done: it starts over.
        let both = VersionInfo {
            pending: true,
            ..interrupted("3")
        };
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&both)),
            State::Interrupted("3".into())
        );
        // Whatever `installed` says.
        let not_installed = VersionInfo {
            installed: false,
            ..interrupted("3")
        };
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&not_installed)),
            State::Interrupted("3".into())
        );
        assert_eq!(
            derive_state(None, None, Some(&interrupted("3"))),
            State::Interrupted("3".into())
        );
        // Leftovers of a version that is not newer than the installed one are not news.
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&interrupted("1"))),
            State::UpToDate
        );
    }

    #[test]
    fn state_restart_needed() {
        let cur = installed("3");
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&cur)),
            State::RestartNeeded("3".into())
        );
        // An even newer one wins over the restart.
        let newer = VersionInfo {
            available: true,
            newest: true,
            ..info("4")
        };
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&newer)),
            State::Available("4".into())
        );
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&staged("4"))),
            State::Downloaded("4".into())
        );
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&interrupted("4"))),
            State::Interrupted("4".into())
        );
        // Booted into the current one: nothing to restart for.
        assert_eq!(
            derive_state(Some("3"), Some(&cur), Some(&cur)),
            State::UpToDate
        );
    }

    #[test]
    fn state_incomplete() {
        let broken = VersionInfo {
            incomplete: true,
            ..installed("2")
        };
        assert_eq!(
            derive_state(Some("2"), Some(&broken), Some(&broken)),
            State::Incomplete("2".into())
        );
        // Repairing comes before a restart, but a newer update comes before both.
        assert_eq!(
            derive_state(Some("1"), Some(&broken), Some(&broken)),
            State::Incomplete("2".into())
        );
        let new = VersionInfo {
            available: true,
            ..info("3")
        };
        assert_eq!(
            derive_state(Some("2"), Some(&broken), Some(&new)),
            State::Available("3".into())
        );
    }

    #[test]
    fn errors_read_as_words() {
        assert_eq!(status_message(-5), "Input/output error");
        assert_eq!(status_message(-28), "No space left on device");
        assert_eq!(
            status_message(1),
            crate::fl!("core-sysupdate-exit-status", code = 1)
        );
    }

    // -----------------------------------------------------------------------------------------
    // A mock of systemd-sysupdated served over a peer-to-peer connection.

    /// What the test tells the mock's running job to do next.
    enum Script {
        Progress(u32),
        Finish(i32),
    }

    /// What the mock records and what a test may arrange.
    #[derive(Default)]
    struct Calls {
        /// `Method(arguments)` in the order they arrived.
        log: Mutex<Vec<String>>,
        /// Jobs that run, as `ListJobs` tells: id, type and object path.
        jobs: Mutex<Vec<(u64, String, String)>>,
        /// The next this many `ListJobs` answer that nothing runs: a job that starts between
        /// the list and the call.
        hide_jobs: AtomicU32,
        /// The version is downloaded: `Acquire` has no work. Set by a finished acquire job.
        acquired: AtomicBool,
        /// The version is installed: `Install` has no work. Set by a finished install job.
        installed: AtomicBool,
        /// `Describe` says the staged version is an interrupted download.
        interrupted: AtomicBool,
        /// The server offers a version newer than the staged one.
        offers_newer: AtomicBool,
        /// `List` without the offline flag.
        online_lists: AtomicU32,
        /// `Describe` of each version, with whether it was asked offline.
        describes: Mutex<Vec<(String, bool)>>,
    }

    impl Calls {
        fn push(&self, call: impl Into<String>) {
            self.log.lock().unwrap().push(call.into());
        }

        fn snapshot(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    /// An error reply with a given name, as sysupdated sends them.
    #[derive(Debug)]
    struct MockError {
        name: &'static str,
        detail: &'static str,
    }

    impl zbus::DBusError for MockError {
        fn create_reply(&self, call: &zbus::message::Header<'_>) -> zbus::Result<zbus::Message> {
            zbus::Message::error(call, self.name).build(&self.detail)
        }

        fn name(&self) -> zbus::names::ErrorName<'_> {
            zbus::names::ErrorName::try_from(self.name).unwrap()
        }

        fn description(&self) -> Option<&str> {
            Some(self.detail)
        }
    }

    struct MockManager {
        calls: Arc<Calls>,
    }

    #[zbus::interface(name = "org.freedesktop.sysupdate1.Manager")]
    impl MockManager {
        fn list_targets(&self) -> Vec<(String, String, ObjectPath<'static>)> {
            vec![(
                "host".into(),
                "host".into(),
                ObjectPath::try_from("/org/freedesktop/sysupdate1/target/host").unwrap(),
            )]
        }

        fn list_jobs(&self) -> Vec<(u64, String, u32, ObjectPath<'static>)> {
            let hidden = self
                .calls
                .hide_jobs
                .try_update(AtomicOrdering::SeqCst, AtomicOrdering::SeqCst, |n| {
                    n.checked_sub(1)
                })
                .is_ok();
            if hidden {
                return Vec::new();
            }
            self.calls
                .jobs
                .lock()
                .unwrap()
                .iter()
                .map(|(id, kind, path)| {
                    (
                        *id,
                        kind.clone(),
                        0,
                        ObjectPath::try_from(path.clone()).unwrap(),
                    )
                })
                .collect()
        }

        #[zbus(signal)]
        async fn job_removed(
            emitter: &SignalEmitter<'_>,
            id: u64,
            path: ObjectPath<'_>,
            status: i32,
        ) -> zbus::Result<()>;
    }

    struct MockJob {
        progress: Arc<AtomicU32>,
        script: Sender<Script>,
        calls: Arc<Calls>,
    }

    #[zbus::interface(name = "org.freedesktop.sysupdate1.Job")]
    impl MockJob {
        fn cancel(&self) {
            self.calls.push("Job.Cancel");
            // sysupdated ends a cancelled job with -ECANCELED.
            let _ = self.script.send(Script::Finish(-125));
        }

        #[zbus(property)]
        fn progress(&self) -> u32 {
            self.progress.load(AtomicOrdering::SeqCst)
        }
    }

    struct MockTarget {
        calls: Arc<Calls>,
        script: Sender<Script>,
        commands: Arc<Mutex<Receiver<Script>>>,
        next_job: Arc<AtomicU32>,
    }

    impl MockTarget {
        /// Starts a job object that obeys the test's script until it finishes. A target runs
        /// one job at a time.
        async fn start_job(
            &self,
            conn: &Connection,
            method: &str,
            version: &str,
        ) -> Result<(String, u64, ObjectPath<'static>), MockError> {
            self.calls.push(format!("{method}({version})"));
            let done = match method {
                "Acquire" => &self.calls.acquired,
                _ => &self.calls.installed,
            };
            if !self.calls.jobs.lock().unwrap().is_empty() {
                return Err(MockError {
                    name: "System.Error.EBUSY",
                    detail: "Failed to start job: Device or resource busy",
                });
            }
            if done.load(AtomicOrdering::SeqCst) {
                return Err(MockError {
                    name: "org.freedesktop.sysupdate1.NoCandidate",
                    detail: "Job exited successfully with no work to do, assume already done",
                });
            }
            let id = u64::from(self.next_job.fetch_add(1, AtomicOrdering::SeqCst));
            let path = format!("/org/freedesktop/sysupdate1/job/_{id}");
            self.calls
                .jobs
                .lock()
                .unwrap()
                .push((id, method.to_lowercase(), path.clone()));
            let progress = Arc::new(AtomicU32::new(0));
            conn.object_server()
                .at(
                    path.as_str(),
                    MockJob {
                        progress: progress.clone(),
                        script: self.script.clone(),
                        calls: self.calls.clone(),
                    },
                )
                .await
                .unwrap();
            let commands = self.commands.clone();
            let conn = conn.clone();
            let job_path = path.clone();
            let calls = self.calls.clone();
            let method = method.to_string();
            thread::spawn(move || {
                let commands = commands.lock().unwrap();
                while let Ok(command) = commands.recv() {
                    match command {
                        Script::Progress(p) => block_on(async {
                            progress.store(p, AtomicOrdering::SeqCst);
                            let job = conn
                                .object_server()
                                .interface::<_, MockJob>(job_path.as_str())
                                .await
                                .unwrap();
                            job.get()
                                .await
                                .progress_changed(job.signal_emitter())
                                .await
                                .unwrap();
                        }),
                        Script::Finish(status) => {
                            block_on(async {
                                let path = ObjectPath::try_from(job_path.as_str()).unwrap();
                                conn.object_server()
                                    .remove::<MockJob, _>(job_path.as_str())
                                    .await
                                    .unwrap();
                                calls.jobs.lock().unwrap().clear();
                                if status == 0 {
                                    match method.as_str() {
                                        "Acquire" => {
                                            calls.acquired.store(true, AtomicOrdering::SeqCst)
                                        }
                                        _ => calls.installed.store(true, AtomicOrdering::SeqCst),
                                    }
                                }
                                conn.emit_signal(
                                    None::<&str>,
                                    MANAGER_PATH,
                                    MANAGER,
                                    "JobRemoved",
                                    &(id, path, status),
                                )
                                .await
                                .unwrap();
                            });
                            break;
                        }
                    }
                }
            });
            Ok((
                if version.is_empty() {
                    "20261211.1"
                } else {
                    version
                }
                .to_string(),
                id,
                ObjectPath::try_from(path).unwrap(),
            ))
        }
    }

    #[zbus::interface(name = "org.freedesktop.sysupdate1.Target")]
    impl MockTarget {
        async fn acquire(
            &self,
            version: String,
            flags: u64,
            #[zbus(connection)] conn: &Connection,
        ) -> Result<(String, u64, ObjectPath<'static>), MockError> {
            assert_eq!(flags, 0);
            self.start_job(conn, "Acquire", &version).await
        }

        async fn install(
            &self,
            version: String,
            flags: u64,
            #[zbus(connection)] conn: &Connection,
        ) -> Result<(String, u64, ObjectPath<'static>), MockError> {
            assert_eq!(flags, 0);
            self.start_job(conn, "Install", &version).await
        }

        fn vacuum(&self) -> (u32, u32) {
            self.calls.push("Vacuum");
            (3, 0)
        }

        fn set_feature_enabled(&self, feature: String, enabled: i32, flags: u64) {
            assert_eq!(flags, 0);
            self.calls
                .push(format!("SetFeatureEnabled({feature},{enabled})"));
        }

        fn get_version(&self) -> String {
            // sysupdated counts the staged version as the newest one.
            "20261211.1".into()
        }

        fn check_new(&self) -> String {
            String::new()
        }

        /// The staged version is on disk, so offline lists it too.
        fn list(&self, flags: u64) -> Vec<String> {
            if flags & OFFLINE != 0 {
                vec![
                    "20261209.2342".into(),
                    "20261211.1".into(),
                    "20261210.1237".into(),
                ]
            } else {
                self.calls.online_lists.fetch_add(1, AtomicOrdering::SeqCst);
                let mut versions = vec![
                    "20261209.2342".into(),
                    "20261211.1".into(),
                    "20261210.1237".into(),
                ];
                if self.calls.offers_newer.load(AtomicOrdering::SeqCst) {
                    versions.push("20261212.1".into());
                }
                versions
            }
        }

        fn describe(&self, version: String, flags: u64) -> String {
            self.calls
                .describes
                .lock()
                .unwrap()
                .push((version.clone(), flags & OFFLINE != 0));
            let partial = self.calls.interrupted.load(AtomicOrdering::SeqCst);
            // What systemd 262 says: staged and half downloaded versions are installed too.
            let (installed, pending, partial, newest) = match version.as_str() {
                "20261212.1" => (false, false, false, true),
                "20261211.1" => (
                    true,
                    !partial,
                    partial,
                    !self.calls.offers_newer.load(AtomicOrdering::SeqCst),
                ),
                _ => (true, false, false, false),
            };
            format!(
                r#"{{"version":"{version}","newest":{newest},"available":true,"installed":{installed},"partial":{partial},"pending":{pending},"obsolete":false,"protected":false,"incomplete":false,"changelogUrls":[],"contents":[]}}"#
            )
        }

        fn list_features(&self, _flags: u64) -> Vec<String> {
            vec!["devel".into()]
        }

        fn describe_feature(&self, feature: String, _flags: u64) -> String {
            format!(
                r#"{{"id":"{feature}","description":"Developer tools","enabled":false,"suggested":false,"documentation":[],"transfers":["60-devel"]}}"#
            )
        }

        #[zbus(property, name = "Path")]
        fn path(&self) -> String {
            "host".into()
        }
    }

    struct Mock {
        client: Client,
        calls: Arc<Calls>,
        script: Sender<Script>,
        target: Target,
        // Serves the mock: keeping it alive keeps the connection up.
        server: Connection,
    }

    fn mock() -> Mock {
        let (server_end, client_end) = std::os::unix::net::UnixStream::pair().unwrap();
        let calls = Arc::new(Calls::default());
        let (script, commands) = channel();
        let guid = zbus::Guid::generate();
        let target = MockTarget {
            calls: calls.clone(),
            script: script.clone(),
            commands: Arc::new(Mutex::new(commands)),
            next_job: Arc::new(AtomicU32::new(1)),
        };
        let manager = MockManager {
            calls: calls.clone(),
        };
        let (server, client) = block_on(async {
            futures_lite::future::zip(
                async {
                    Builder::unix_stream(server_end)
                        .server(guid)
                        .p2p()
                        .serve_at(MANAGER_PATH, manager)
                        .serve_at("/org/freedesktop/sysupdate1/target/host", target)
                        .build()
                        .await
                        .unwrap()
                },
                async {
                    Builder::unix_stream(client_end)
                        .p2p()
                        .build()
                        .await
                        .unwrap()
                },
            )
            .await
        });
        Mock {
            client: Client::new(client).with_cancel_interval(Duration::from_millis(10)),
            calls,
            script,
            target: Target {
                class: TargetClass::Host,
                name: "host".into(),
                path: "/org/freedesktop/sysupdate1/target/host".into(),
                location: "host".into(),
            },
            server,
        }
    }

    impl Mock {
        /// Another client starts a job on the target, which then is busy until the script
        /// finishes the job.
        fn start_elsewhere(&self, method: &'static str) {
            let started: zbus::Result<(String, u64, OwnedObjectPath)> = block_on(async {
                proxy(&self.client.conn, SERVICE, &self.target.path, TARGET)
                    .await?
                    .call(method, &("", 0u64))
                    .await
            });
            started.unwrap();
        }

        /// Waits until the mock has seen `count` calls that start with `prefix`.
        fn wait_for_calls(&self, prefix: &str, count: usize) {
            for _ in 0..500 {
                if self
                    .calls
                    .snapshot()
                    .iter()
                    .filter(|c| c.starts_with(prefix))
                    .count()
                    >= count
                {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("{count} calls of {prefix}: {:?}", self.calls.snapshot());
        }
    }

    fn update(mock: &Mock, vacuum_first: bool, download: bool, install: bool) -> Op {
        Op::SystemUpdate {
            target: mock.target.clone(),
            version: None,
            vacuum_first,
            download,
            install,
        }
    }

    /// Events until `done` accepts one, which is returned last.
    fn until(running: &mut Running, done: impl Fn(&Event) -> bool) -> Vec<Event> {
        let mut seen = Vec::new();
        for event in running.by_ref() {
            let stop = done(&event);
            seen.push(event);
            if stop {
                return seen;
            }
        }
        panic!("ended without the expected event: {seen:?}");
    }

    fn progress(percent: u8) -> impl Fn(&Event) -> bool {
        move |e| matches!(e, Event::Progress { percent: p, .. } if *p == percent)
    }

    fn step_event(index: u32, total: u32, label: String) -> impl Fn(&Event) -> bool {
        move |e| {
            *e == Event::Step {
                index,
                total,
                label: label.clone(),
            }
        }
    }

    #[test]
    fn the_mock_answers_reads() {
        let mock = mock();
        let client = &mock.client;
        assert_eq!(client.targets().unwrap(), [mock.target.clone()][..]);
        assert_eq!(
            client.version(&mock.target).unwrap().as_deref(),
            Some("20261211.1")
        );
        assert_eq!(client.check_new(&mock.target).unwrap(), None);
        assert_eq!(
            client.versions(&mock.target, false).unwrap(),
            ["20261211.1", "20261210.1237", "20261209.2342"]
        );
        let features = client.features(&mock.target).unwrap();
        assert_eq!(features.len(), 1);
        assert_eq!(features[0].id, "devel");
        assert_eq!(features[0].suggested, Some(false));
        assert_eq!(features[0].transfers, ["60-devel"]);
    }

    #[test]
    fn a_downloaded_update_is_pending_and_the_installed_one_is_current() {
        let mock = mock();
        let status = mock
            .client
            .status(&mock.target, Some("20261209.2342"))
            .unwrap();
        // `GetVersion` says the staged version; the installed one is the one in place.
        assert_eq!(status.current.as_deref(), Some("20261210.1237"));
        assert_eq!(status.state, State::Downloaded("20261211.1".into()));
        let newest = status.newest.unwrap();
        assert_eq!(newest.version, "20261211.1");
        assert!(newest.installed && newest.pending && !newest.partial);
    }

    #[test]
    fn an_interrupted_download_is_not_a_downloaded_update() {
        let mock = mock();
        mock.calls.interrupted.store(true, AtomicOrdering::SeqCst);
        let status = mock
            .client
            .status(&mock.target, Some("20261209.2342"))
            .unwrap();
        assert_eq!(status.current.as_deref(), Some("20261210.1237"));
        assert_eq!(status.state, State::Interrupted("20261211.1".into()));
    }

    #[test]
    fn a_read_asks_the_network_once_and_only_about_what_is_not_installed() {
        let mock = mock();
        mock.calls.offers_newer.store(true, AtomicOrdering::SeqCst);
        let overview = mock
            .client
            .overview(&mock.target, Some("20261209.2342"), 24)
            .unwrap();
        assert_eq!(overview.status.state, State::Available("20261212.1".into()));
        assert_eq!(overview.status.current.as_deref(), Some("20261210.1237"));
        assert!(!overview.offline);
        let names: Vec<&str> = overview
            .versions
            .iter()
            .map(|v| v.version.as_str())
            .collect();
        assert_eq!(
            names,
            ["20261212.1", "20261211.1", "20261210.1237", "20261209.2342"]
        );
        assert_eq!(mock.calls.online_lists.load(AtomicOrdering::SeqCst), 1);
        // Every version was described once; only the one on the server alone online.
        let mut describes = mock.calls.describes.lock().unwrap().clone();
        describes.sort();
        assert_eq!(
            describes,
            [
                ("20261209.2342".to_string(), true),
                ("20261210.1237".to_string(), true),
                ("20261211.1".to_string(), true),
                ("20261212.1".to_string(), false),
            ]
        );
    }

    #[test]
    fn a_status_does_not_describe_more_than_it_needs() {
        let mock = mock();
        let status = mock.client.status(&mock.target, None).unwrap();
        assert_eq!(status.state, State::Downloaded("20261211.1".into()));
        assert_eq!(mock.calls.online_lists.load(AtomicOrdering::SeqCst), 1);
        // The staged version, then the installed ones until one is in place.
        let describes = mock.calls.describes.lock().unwrap().clone();
        assert_eq!(
            describes,
            [
                ("20261211.1".to_string(), true),
                ("20261210.1237".to_string(), true)
            ]
        );
    }

    #[test]
    fn a_fresh_update_downloads_then_installs() {
        let mock = mock();
        let op = update(&mock, false, true, true);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);

        let seen = until(&mut running, progress(0));
        assert_eq!(
            seen.first(),
            Some(&Event::Step {
                index: 1,
                total: 2,
                label: crate::fl!("core-sysupdate-downloading")
            })
        );
        mock.script.send(Script::Progress(40)).unwrap();
        until(&mut running, progress(40));
        mock.script.send(Script::Progress(100)).unwrap();
        until(&mut running, progress(100));
        mock.script.send(Script::Finish(0)).unwrap();

        // The second job starts only after the first one is removed.
        let seen = until(&mut running, progress(0));
        assert!(seen.contains(&Event::Step {
            index: 2,
            total: 2,
            label: crate::fl!("core-sysupdate-installing")
        }));
        mock.script.send(Script::Progress(70)).unwrap();
        until(&mut running, progress(70));
        mock.script.send(Script::Finish(0)).unwrap();

        assert_eq!(running.next(), Some(Event::Finished(Ok(()))));
        assert_eq!(running.next(), None);
        // An update takes no version, so it needs no administrator.
        assert_eq!(mock.calls.snapshot(), ["Acquire()", "Install()"]);
    }

    #[test]
    fn installing_a_downloaded_update_or_a_given_version() {
        let mock = mock();
        let op = Op::SystemUpdate {
            target: mock.target.clone(),
            version: Some("20261210.1237".into()),
            vacuum_first: false,
            download: false,
            install: true,
        };
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        let seen = until(&mut running, progress(0));
        assert_eq!(
            seen.first(),
            Some(&Event::Step {
                index: 1,
                total: 1,
                label: crate::fl!("core-sysupdate-installing")
            })
        );
        mock.script.send(Script::Finish(0)).unwrap();
        assert_eq!(running.next(), Some(Event::Finished(Ok(()))));
        assert_eq!(mock.calls.snapshot(), ["Install(20261210.1237)"]);
    }

    #[test]
    fn an_update_with_nothing_to_download_goes_on_to_install() {
        let mock = mock();
        mock.calls.acquired.store(true, AtomicOrdering::SeqCst);
        let op = update(&mock, false, true, true);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        let seen = until(&mut running, progress(0));
        assert!(seen.contains(&Event::Step {
            index: 2,
            total: 2,
            label: crate::fl!("core-sysupdate-installing")
        }));
        mock.script.send(Script::Finish(0)).unwrap();
        assert_eq!(running.next(), Some(Event::Finished(Ok(()))));
        assert_eq!(mock.calls.snapshot(), ["Acquire()", "Install()"]);
    }

    #[test]
    fn an_update_with_nothing_to_do_succeeds() {
        // Applying the features of a system that has them applied already.
        let mock = mock();
        mock.calls.acquired.store(true, AtomicOrdering::SeqCst);
        mock.calls.installed.store(true, AtomicOrdering::SeqCst);
        let op = update(&mock, false, true, true);
        let events: Vec<Event> = transaction::spawn_system(mock.client.clone(), &op).collect();
        assert_eq!(events.last(), Some(&Event::Finished(Ok(()))));
        assert_eq!(mock.calls.snapshot(), ["Acquire()", "Install()"]);
    }

    #[test]
    fn a_download_that_was_interrupted_is_cleared_and_started_again() {
        let mock = mock();
        let op = update(&mock, true, true, true);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);

        // The vacuum is a single call: it ends before the download starts.
        let seen = until(
            &mut running,
            step_event(2, 3, crate::fl!("core-sysupdate-downloading")),
        );
        assert!(seen.contains(&Event::Step {
            index: 1,
            total: 3,
            label: crate::fl!("core-sysupdate-vacuuming")
        }));
        assert!(seen.contains(&Event::Log(crate::fl!(
            "core-sysupdate-vacuumed",
            count = 3
        ))));
        until(&mut running, progress(0));
        mock.script.send(Script::Finish(0)).unwrap();
        until(
            &mut running,
            step_event(3, 3, crate::fl!("core-sysupdate-installing")),
        );
        until(&mut running, progress(0));
        mock.script.send(Script::Finish(0)).unwrap();
        assert_eq!(running.next(), Some(Event::Finished(Ok(()))));
        assert_eq!(mock.calls.snapshot(), ["Vacuum", "Acquire()", "Install()"]);
    }

    #[test]
    fn a_job_that_runs_already_is_followed_not_started() {
        let mock = mock();
        mock.start_elsewhere("Acquire");
        let op = update(&mock, false, true, true);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);

        until(&mut running, progress(0));
        mock.script.send(Script::Progress(35)).unwrap();
        until(&mut running, progress(35));
        // Nothing was started by us while the other job ran.
        assert_eq!(mock.calls.snapshot(), ["Acquire()"]);
        mock.script.send(Script::Finish(0)).unwrap();

        // It downloaded what we wanted: the next step is the install.
        let seen = until(&mut running, progress(0));
        assert!(seen.contains(&Event::Step {
            index: 2,
            total: 2,
            label: crate::fl!("core-sysupdate-installing")
        }));
        mock.script.send(Script::Finish(0)).unwrap();
        assert_eq!(running.next(), Some(Event::Finished(Ok(()))));
        // The second `Acquire` is ours: it found nothing to do.
        assert_eq!(
            mock.calls.snapshot(),
            ["Acquire()", "Acquire()", "Install()"]
        );
    }

    #[test]
    fn a_job_that_starts_meanwhile_is_followed_after_the_target_is_busy() {
        let mock = mock();
        mock.start_elsewhere("Acquire");
        // The list does not show it yet; the call finds the target busy.
        mock.calls.hide_jobs.store(1, AtomicOrdering::SeqCst);
        let op = update(&mock, false, true, true);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        mock.wait_for_calls("Acquire", 2);
        until(&mut running, progress(0));
        mock.script.send(Script::Finish(0)).unwrap();
        until(
            &mut running,
            step_event(2, 2, crate::fl!("core-sysupdate-installing")),
        );
        until(&mut running, progress(0));
        mock.script.send(Script::Finish(0)).unwrap();
        assert_eq!(running.next(), Some(Event::Finished(Ok(()))));
        assert_eq!(
            mock.calls.snapshot(),
            ["Acquire()", "Acquire()", "Acquire()", "Install()"]
        );
    }

    #[test]
    fn following_waits_for_the_jobs_of_others_and_starts_none() {
        let mock = mock();
        mock.start_elsewhere("Acquire");
        let mut running = transaction::spawn_system(mock.client.clone(), &Op::SystemFollow);
        let seen = until(&mut running, progress(0));
        assert!(seen.contains(&Event::Step {
            index: 1,
            total: 1,
            label: crate::fl!("core-sysupdate-downloading")
        }));
        mock.script.send(Script::Progress(60)).unwrap();
        until(&mut running, progress(60));
        mock.script.send(Script::Finish(0)).unwrap();
        assert_eq!(running.next(), Some(Event::Finished(Ok(()))));
        assert_eq!(mock.calls.snapshot(), ["Acquire()"]);
    }

    #[test]
    fn following_with_nothing_running_is_done() {
        let mock = mock();
        let events: Vec<Event> =
            transaction::spawn_system(mock.client.clone(), &Op::SystemFollow).collect();
        assert_eq!(events, [Event::Finished(Ok(()))]);
        assert!(mock.calls.snapshot().is_empty());
    }

    #[test]
    fn a_job_of_another_that_fails_does_not_decide_ours() {
        let mock = mock();
        mock.start_elsewhere("Acquire");
        let op = update(&mock, false, true, false);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        until(&mut running, progress(0));
        mock.script.send(Script::Finish(-5)).unwrap();
        // Our own download starts all the same.
        mock.wait_for_calls("Acquire", 2);
        until(&mut running, progress(0));
        mock.script.send(Script::Finish(0)).unwrap();
        assert_eq!(running.next(), Some(Event::Finished(Ok(()))));
        assert_eq!(mock.calls.snapshot(), ["Acquire()", "Acquire()"]);
    }

    #[test]
    fn the_next_check_is_the_earlier_of_calendar_and_monotonic_timers() {
        let s = 1_000_000;
        // Saturday is in 500 s; the monotonic trigger 60 s from now.
        assert_eq!(
            next_elapse(1500 * s, 160 * s, 1000 * s, 100 * s),
            Some(1060)
        );
        assert_eq!(
            next_elapse(1010 * s, 160 * s, 1000 * s, 100 * s),
            Some(1010)
        );
        for unset in [0, u64::MAX] {
            assert_eq!(next_elapse(unset, 160 * s, 1000 * s, 100 * s), Some(1060));
            assert_eq!(next_elapse(1500 * s, unset, 1000 * s, 100 * s), Some(1500));
            assert_eq!(next_elapse(unset, unset, 1000 * s, 100 * s), None);
        }
    }

    struct MockSystemd;

    #[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
    impl MockSystemd {
        fn get_unit(&self, _name: String) -> ObjectPath<'static> {
            ObjectPath::from_static_str_unchecked(MOCK_TIMER)
        }
    }

    const MOCK_TIMER: &str = "/org/freedesktop/systemd1/unit/timer";

    struct MockUnit;

    #[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
    impl MockUnit {
        #[zbus(property)]
        fn load_state(&self) -> String {
            "loaded".into()
        }
    }

    /// Calendar far away, monotonic an hour after the clock's start: long past due.
    struct MockTimer;

    #[zbus::interface(name = "org.freedesktop.systemd1.Timer")]
    impl MockTimer {
        #[zbus(property, name = "NextElapseUSecRealtime")]
        fn realtime(&self) -> u64 {
            u64::MAX - 1
        }

        #[zbus(property, name = "NextElapseUSecMonotonic")]
        fn monotonic(&self) -> u64 {
            1
        }

        #[zbus(property, name = "LastTriggerUSec")]
        fn last_trigger(&self) -> u64 {
            0
        }
    }

    #[test]
    fn a_monotonic_timer_is_read_from_systemd() {
        let mock = mock();
        block_on(async {
            let server = mock.server.object_server();
            server.at(SYSTEMD_PATH, MockSystemd).await.unwrap();
            server.at(MOCK_TIMER, MockUnit).await.unwrap();
            server.at(MOCK_TIMER, MockTimer).await.unwrap();
        });
        let before = (realtime_usec() / 1_000_000) as i64;
        let timer = mock.client.update_timer().unwrap().unwrap();
        let next = timer.next.unwrap();
        assert!((before..=before + 60).contains(&next), "{next}");
        assert_eq!(timer.last, None);
    }

    #[test]
    fn the_install_cannot_be_cancelled_but_the_download_can() {
        let mock = mock();
        let op = update(&mock, false, true, true);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        let canceller = running.canceller();
        until(&mut running, progress(0));
        assert!(running.cancellable());
        mock.script.send(Script::Finish(0)).unwrap();

        until(
            &mut running,
            step_event(2, 2, crate::fl!("core-sysupdate-installing")),
        );
        // The step is announced after the point of no return.
        assert!(!running.cancellable());
        assert!(!canceller.cancel());
        until(&mut running, progress(0));
        mock.script.send(Script::Progress(50)).unwrap();
        until(&mut running, progress(50));
        mock.script.send(Script::Finish(0)).unwrap();
        assert_eq!(running.next(), Some(Event::Finished(Ok(()))));
        assert_eq!(mock.calls.snapshot(), ["Acquire()", "Install()"]);
    }

    #[test]
    fn following_an_install_cannot_be_cancelled_either() {
        let mock = mock();
        mock.calls.acquired.store(true, AtomicOrdering::SeqCst);
        mock.start_elsewhere("Install");
        let op = update(&mock, false, true, true);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        let canceller = running.canceller();
        until(&mut running, progress(0));
        assert!(!canceller.cancel());
        mock.script.send(Script::Finish(0)).unwrap();
        // The install is done, and so is what is left of the update.
        let events: Vec<Event> = running.collect();
        assert_eq!(events.last(), Some(&Event::Finished(Ok(()))));
        assert!(!mock.calls.snapshot().contains(&"Job.Cancel".to_string()));
    }

    #[test]
    fn a_daemon_that_goes_away_ends_the_job_with_an_error() {
        let mock = mock();
        let op = update(&mock, false, true, true);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        until(&mut running, progress(0));
        // The bus tells that the name lost its owner: nobody is left to remove the job.
        block_on(mock.server.emit_signal(
            None::<&str>,
            "/org/freedesktop/DBus",
            DBUS,
            "NameOwnerChanged",
            &(SERVICE, ":1.42", ""),
        ))
        .unwrap();
        assert_eq!(
            running.next(),
            Some(Event::Finished(Err(crate::fl!("core-sysupdate-lost"))))
        );
        assert_eq!(running.next(), None);
    }

    #[test]
    fn a_failed_job_reports_its_errno() {
        let mock = mock();
        let op = update(&mock, false, true, true);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        until(&mut running, progress(0));
        mock.script.send(Script::Finish(-5)).unwrap();
        assert_eq!(
            running.next(),
            Some(Event::Finished(Err("Input/output error".into())))
        );
        assert_eq!(running.next(), None);
        // The install step never started.
        assert_eq!(mock.calls.snapshot(), ["Acquire()"]);
    }

    #[test]
    fn a_job_that_exits_with_a_status_says_so() {
        let mock = mock();
        let op = update(&mock, false, true, false);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        until(&mut running, progress(0));
        mock.script.send(Script::Finish(1)).unwrap();
        assert_eq!(
            running.next(),
            Some(Event::Finished(Err(crate::fl!(
                "core-sysupdate-exit-status",
                code = 1
            ))))
        );
    }

    #[test]
    fn cancelling_cancels_the_job() {
        let mock = mock();
        let op = update(&mock, false, true, true);
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        let canceller = running.canceller();
        mock.script.send(Script::Progress(20)).unwrap();
        until(&mut running, progress(20));
        assert!(canceller.cancel());
        assert_eq!(
            running.next(),
            Some(Event::Finished(Err("Cancelled".into())))
        );
        assert_eq!(running.next(), None);

        // The worker tells the daemon within a poll; it then does not start the install.
        mock.wait_for_calls("Job.Cancel", 1);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(mock.calls.snapshot(), ["Acquire()", "Job.Cancel"]);
    }

    #[test]
    fn vacuum_reports_how_many_versions_went() {
        let mock = mock();
        let op = Op::SystemVacuum {
            target: mock.target.clone(),
        };
        let events: Vec<Event> = transaction::spawn_system(mock.client.clone(), &op).collect();
        assert_eq!(
            events,
            [
                Event::Step {
                    index: 1,
                    total: 1,
                    label: crate::fl!("core-sysupdate-vacuuming")
                },
                Event::Log(crate::fl!("core-sysupdate-vacuumed", count = 3)),
                Event::Finished(Ok(())),
            ]
        );
        assert_eq!(mock.calls.snapshot(), ["Vacuum"]);
    }

    #[test]
    fn features_are_enabled_disabled_and_reset() {
        let mock = mock();
        for (enabled, wire) in [(Some(true), 1), (Some(false), 0), (None, -1)] {
            let op = Op::SystemFeature {
                target: mock.target.clone(),
                feature: "devel".into(),
                enabled,
            };
            let last = transaction::spawn_system(mock.client.clone(), &op).last();
            assert_eq!(last, Some(Event::Finished(Ok(()))));
            assert_eq!(
                mock.calls.snapshot().last().unwrap(),
                &format!("SetFeatureEnabled(devel,{wire})")
            );
        }
    }
}
