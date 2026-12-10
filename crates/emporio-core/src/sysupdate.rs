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
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::mpsc::Sender;
use std::time::Duration;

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

const LOGIN: &str = "org.freedesktop.login1";
const LOGIN_PATH: &str = "/org/freedesktop/login1";
const LOGIN_MANAGER: &str = "org.freedesktop.login1.Manager";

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

/// How often a running job's progress is read.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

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
    /// The newest version is installed but the system still runs an older one.
    RestartNeeded(String),
    /// The current version is installed but incomplete: acquire and install it again.
    Incomplete(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// The newest installed version (`GetVersion`), not necessarily the one running.
    pub current: Option<String>,
    /// The newest version the server offers, or the newest installed one when offline.
    pub newest: Option<VersionInfo>,
    pub state: State,
}

/// `current` and `newest` are the descriptions of the installed and the newest version;
/// `booted` is the running version, known for the host only.
fn derive_state(
    booted: Option<&str>,
    current: Option<&VersionInfo>,
    newest: Option<&VersionInfo>,
) -> State {
    if let Some(n) = newest
        && !n.installed
        && !n.obsolete
        && current.is_none_or(|c| compare_versions(&n.version, &c.version) == Ordering::Greater)
    {
        return if n.pending {
            State::Downloaded(n.version.clone())
        } else {
            State::Available(n.version.clone())
        };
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
fn describe(e: &zbus::Error) -> String {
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

/// A connection to the system bus, to talk to systemd-sysupdated, logind and systemd.
#[derive(Clone, Debug)]
pub struct Client {
    conn: Connection,
    progress_interval: Duration,
}

async fn with_timeout<T>(limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    or(async { Some(work.await) }, async {
        async_io::Timer::after(limit).await;
        None
    })
    .await
}

async fn proxy(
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
async fn call_interactive<B, R>(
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
            progress_interval: PROGRESS_INTERVAL,
        }
    }

    #[cfg(test)]
    fn with_progress_interval(mut self, interval: Duration) -> Client {
        self.progress_interval = interval;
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

    /// Where `target` stands. `booted` is the running version (see
    /// [`OsRelease::image_version`]) and only means something for the host. Asks the network
    /// for the newest version, falling back to what is installed when that fails.
    pub fn status(&self, target: &Target, booted: Option<&str>) -> Result<Status> {
        let current = self.version(target)?;
        let (versions, offline) = match self.versions(target, false) {
            Ok(versions) => (versions, false),
            Err(e) => {
                log::debug!("listing versions of {}: {e}", target.name);
                (self.versions(target, true)?, true)
            }
        };
        let newest = match versions.first() {
            Some(version) => Some(self.describe(target, version, offline)?),
            None => None,
        };
        let current_info = match &current {
            Some(c) if newest.as_ref().is_some_and(|n| n.version == *c) => newest.clone(),
            Some(c) => self.describe(target, c, true).ok(),
            None => None,
        };
        let state = derive_state(booted, current_info.as_ref(), newest.as_ref());
        Ok(Status {
            current,
            newest,
            state,
        })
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

    /// Reboots the machine through logind, asking for authentication when needed.
    pub fn reboot(&self) -> Result<()> {
        self.block(async {
            let manager = proxy(&self.conn, LOGIN, LOGIN_PATH, LOGIN_MANAGER).await?;
            call_interactive(&manager, "Reboot", &true).await
        })
    }

    /// The automatic update timer: whichever of the known units is loaded, preferring one
    /// that is scheduled.
    pub fn update_timer(&self) -> Result<Option<Timer>> {
        self.block(async {
            let manager = proxy(&self.conn, SYSTEMD, SYSTEMD_PATH, SYSTEMD_MANAGER).await?;
            let mut found: Option<Timer> = None;
            for unit in TIMERS {
                let path: OwnedObjectPath = match manager.call("GetUnit", &unit).await {
                    Ok(path) => path,
                    // Not loaded: the OS has no such timer.
                    Err(zbus::Error::MethodError(name, ..))
                        if name.as_str() == "org.freedesktop.systemd1.NoSuchUnit" =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let timer = proxy(&self.conn, SYSTEMD, path.as_str(), SYSTEMD_TIMER).await?;
                let unit_props = proxy(&self.conn, SYSTEMD, path.as_str(), SYSTEMD_UNIT).await?;
                let state: String = unit_props.get_property("LoadState").await?;
                if state != "loaded" {
                    continue;
                }
                let micros = |v: u64| (v != 0).then_some((v / 1_000_000) as i64);
                let candidate = Timer {
                    unit: unit.to_string(),
                    next: micros(timer.get_property("NextElapseUSecRealtime").await?),
                    last: micros(timer.get_property("LastTriggerUSec").await?),
                };
                if candidate.next.is_some() {
                    return Ok(Some(candidate));
                }
                found.get_or_insert(candidate);
            }
            Ok(found)
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Jobs

/// Runs a [`Op::SystemUpdate`], [`Op::SystemVacuum`] or [`Op::SystemFeature`] to the end,
/// reporting on `events`. `cancelled` is polled to cancel the running job.
pub(crate) fn run(
    client: &Client,
    op: &Op,
    events: &Sender<Event>,
    cancelled: &AtomicBool,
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
    block_on(async {
        match op {
            Op::SystemUpdate {
                target,
                version,
                download,
                install,
            } => {
                let total = u32::from(*download) + u32::from(*install);
                let mut index = 0;
                let t = proxy(&client.conn, SERVICE, &target.path, TARGET)
                    .await
                    .map_err(|e| describe(&e))?;
                // Subscribe before the call that starts a job: it can end before we look.
                let mut removed = client.job_removed().await.map_err(|e| describe(&e))?;
                let requested = version.as_deref().unwrap_or("");
                for (wanted, method, label) in [
                    (
                        *download,
                        "Acquire",
                        crate::fl!("core-sysupdate-downloading"),
                    ),
                    (*install, "Install", crate::fl!("core-sysupdate-installing")),
                ] {
                    if !wanted {
                        continue;
                    }
                    if cancelled.load(AtomicOrdering::SeqCst) {
                        return Err(CANCELLED.to_string());
                    }
                    index += 1;
                    step(index, total, label);
                    let (_version, id, path): (String, u64, OwnedObjectPath) =
                        call_interactive(&t, method, &(requested, 0u64))
                            .await
                            .map_err(|e| describe(&e))?;
                    let status = client
                        .wait_for_job(&mut removed, id, path.as_str(), events, cancelled)
                        .await
                        .map_err(|e| describe(&e))?;
                    if cancelled.load(AtomicOrdering::SeqCst) {
                        return Err(CANCELLED.to_string());
                    }
                    if status != 0 {
                        return Err(status_message(status));
                    }
                }
                Ok(())
            }
            Op::SystemVacuum { target } => {
                step(1, 1, crate::fl!("core-sysupdate-vacuuming"));
                let (removed, _disabled) = vacuum(&client.conn, target)
                    .await
                    .map_err(|e| describe(&e))?;
                say(Event::Log(if removed == 0 {
                    crate::fl!("core-sysupdate-vacuumed-none")
                } else {
                    crate::fl!("core-sysupdate-vacuumed", count = removed)
                }));
                Ok(())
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

impl Client {
    /// The `JobRemoved` signals of sysupdated.
    async fn job_removed(&self) -> zbus::Result<MessageStream> {
        let mut rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .path(MANAGER_PATH)
            .interface(MANAGER)
            .member("JobRemoved");
        if self.conn.is_bus() {
            // Signals carry the sender's unique name: wake the service (it is activated on
            // demand) and match that, so no other process can end our job.
            let manager = proxy(&self.conn, SERVICE, MANAGER_PATH, MANAGER).await?;
            let _: Vec<(u64, String, u32, OwnedObjectPath)> = manager.call("ListJobs", &()).await?;
            let bus = fdo::DBusProxy::new(&self.conn).await?;
            let owner = bus
                .get_name_owner(zbus::names::BusName::try_from(SERVICE)?)
                .await?;
            rule = rule.sender(owner.to_string());
        }
        MessageStream::for_match_rule(rule.build()?, &self.conn, None).await
    }

    /// Waits for job `id` to be removed and returns its status, sending its progress as it
    /// changes and cancelling the job when `cancelled` turns true.
    async fn wait_for_job(
        &self,
        removed: &mut MessageStream,
        id: u64,
        path: &str,
        events: &Sender<Event>,
        cancelled: &AtomicBool,
    ) -> zbus::Result<i32> {
        enum Tick {
            Signal(Option<zbus::Result<zbus::Message>>),
            Poll,
        }
        let job = proxy(&self.conn, SERVICE, path, JOB).await?;
        let mut cancel_sent = false;
        let mut last = None;
        loop {
            if !cancel_sent && cancelled.load(AtomicOrdering::SeqCst) {
                cancel_sent = true;
                // The job may be gone already; its removal is what we wait for.
                let _ = job.call::<_, _, ()>("Cancel", &()).await;
            }
            // Gone or not reporting: the signal tells how it ended.
            if let Ok(percent) = job.get_property::<u32>("Progress").await
                && last != Some(percent)
            {
                last = Some(percent);
                let _ = events.send(Event::Progress {
                    percent: percent.min(100) as u8,
                    speed: None,
                });
            }
            let tick = or(async { Tick::Signal(removed.next().await) }, async {
                async_io::Timer::after(self.progress_interval).await;
                Tick::Poll
            })
            .await;
            match tick {
                Tick::Poll => {}
                Tick::Signal(None) => {
                    return Err(zbus::Error::Failure(crate::fl!("core-sysupdate-lost")));
                }
                Tick::Signal(Some(message)) => {
                    let message = message?;
                    let (job_id, _path, status): (u64, OwnedObjectPath, i32) =
                        message.body().deserialize()?;
                    if job_id == id {
                        return Ok(status);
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
        let staged = VersionInfo {
            pending: true,
            partial: true,
            ..new.clone()
        };
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&staged)),
            State::Downloaded("3".into())
        );
        // Nothing installed yet.
        assert_eq!(
            derive_state(None, None, Some(&new)),
            State::Available("3".into())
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
        let staged = VersionInfo {
            pending: true,
            ..newer
        };
        assert_eq!(
            derive_state(Some("2"), Some(&cur), Some(&staged)),
            State::Downloaded("4".into())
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

    #[derive(Default)]
    struct Calls {
        /// `Method(arguments)` in the order they arrived.
        log: Mutex<Vec<String>>,
    }

    impl Calls {
        fn push(&self, call: impl Into<String>) {
            self.log.lock().unwrap().push(call.into());
        }

        fn snapshot(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    struct MockManager;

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
            Vec::new()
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
        /// Starts a job object that obeys the test's script until it finishes.
        async fn start_job(
            &self,
            conn: &Connection,
            method: &str,
            version: &str,
        ) -> (String, u64, ObjectPath<'static>) {
            self.calls.push(format!("{method}({version})"));
            let id = u64::from(self.next_job.fetch_add(1, AtomicOrdering::SeqCst));
            let path = format!("/org/freedesktop/sysupdate1/job/_{id}");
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
            thread::spawn(move || {
                let commands = commands.lock().unwrap();
                while let Ok(command) = commands.recv() {
                    match command {
                        Script::Progress(p) => progress.store(p, AtomicOrdering::SeqCst),
                        Script::Finish(status) => {
                            block_on(async {
                                let path = ObjectPath::try_from(job_path.as_str()).unwrap();
                                conn.object_server()
                                    .remove::<MockJob, _>(job_path.as_str())
                                    .await
                                    .unwrap();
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
            (
                if version.is_empty() {
                    "20261211.1"
                } else {
                    version
                }
                .to_string(),
                id,
                ObjectPath::try_from(path).unwrap(),
            )
        }
    }

    #[zbus::interface(name = "org.freedesktop.sysupdate1.Target")]
    impl MockTarget {
        async fn acquire(
            &self,
            version: String,
            flags: u64,
            #[zbus(connection)] conn: &Connection,
        ) -> (String, u64, ObjectPath<'static>) {
            assert_eq!(flags, 0);
            self.start_job(conn, "Acquire", &version).await
        }

        async fn install(
            &self,
            version: String,
            flags: u64,
            #[zbus(connection)] conn: &Connection,
        ) -> (String, u64, ObjectPath<'static>) {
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
            "20261210.1237".into()
        }

        fn check_new(&self) -> String {
            String::new()
        }

        fn list(&self, flags: u64) -> Vec<String> {
            if flags & OFFLINE != 0 {
                vec!["20261209.2342".into(), "20261210.1237".into()]
            } else {
                vec![
                    "20261209.2342".into(),
                    "20261211.1".into(),
                    "20261210.1237".into(),
                ]
            }
        }

        fn describe(&self, version: String, _flags: u64) -> String {
            let (installed, pending) = match version.as_str() {
                "20261211.1" => (false, true),
                _ => (true, false),
            };
            format!(
                r#"{{"version":"{version}","newest":{n},"available":true,"installed":{installed},"partial":{pending},"pending":{pending},"obsolete":false,"protected":false,"incomplete":false,"changelogUrls":[],"contents":[]}}"#,
                n = version == "20261211.1"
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
        // Keeps the serving side of the connection alive.
        _server: Connection,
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
        let (server, client) = block_on(async {
            futures_lite::future::zip(
                async {
                    Builder::unix_stream(server_end)
                        .server(guid)
                        .p2p()
                        .serve_at(MANAGER_PATH, MockManager)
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
            client: Client::new(client).with_progress_interval(Duration::from_millis(10)),
            calls,
            script,
            target: Target {
                class: TargetClass::Host,
                name: "host".into(),
                path: "/org/freedesktop/sysupdate1/target/host".into(),
                location: "host".into(),
            },
            _server: server,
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

    #[test]
    fn the_mock_answers_reads() {
        let mock = mock();
        let client = &mock.client;
        assert_eq!(client.targets().unwrap(), [mock.target.clone()][..]);
        assert_eq!(
            client.version(&mock.target).unwrap().as_deref(),
            Some("20261210.1237")
        );
        assert_eq!(client.check_new(&mock.target).unwrap(), None);
        assert_eq!(
            client.versions(&mock.target, false).unwrap(),
            ["20261211.1", "20261210.1237", "20261209.2342"]
        );
        assert_eq!(
            client.versions(&mock.target, true).unwrap(),
            ["20261210.1237", "20261209.2342"]
        );
        let features = client.features(&mock.target).unwrap();
        assert_eq!(features.len(), 1);
        assert_eq!(features[0].id, "devel");
        assert_eq!(features[0].suggested, Some(false));
        assert_eq!(features[0].transfers, ["60-devel"]);

        let status = client.status(&mock.target, Some("20261209.2342")).unwrap();
        assert_eq!(status.current.as_deref(), Some("20261210.1237"));
        // The staged newer version wins over the restart the installed one needs.
        assert_eq!(status.state, State::Downloaded("20261211.1".into()));
        assert_eq!(status.newest.unwrap().version, "20261211.1");
    }

    #[test]
    fn a_fresh_update_downloads_then_installs() {
        let mock = mock();
        let op = Op::SystemUpdate {
            target: mock.target.clone(),
            version: None,
            download: true,
            install: true,
        };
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
    fn a_failed_job_reports_its_errno() {
        let mock = mock();
        let op = Op::SystemUpdate {
            target: mock.target.clone(),
            version: None,
            download: true,
            install: true,
        };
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
        let op = Op::SystemUpdate {
            target: mock.target.clone(),
            version: None,
            download: true,
            install: false,
        };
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
        let op = Op::SystemUpdate {
            target: mock.target.clone(),
            version: None,
            download: true,
            install: true,
        };
        let mut running = transaction::spawn_system(mock.client.clone(), &op);
        let canceller = running.canceller();
        mock.script.send(Script::Progress(20)).unwrap();
        until(&mut running, progress(20));
        canceller.cancel();
        assert_eq!(
            running.next(),
            Some(Event::Finished(Err("Cancelled".into())))
        );
        assert_eq!(running.next(), None);

        // The worker tells the daemon within a poll; it then does not start the install.
        for _ in 0..500 {
            if mock.calls.snapshot().iter().any(|c| c == "Job.Cancel") {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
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
