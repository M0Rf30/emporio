//! OS updates through the `rpm-ostree` command (Fedora Atomic desktops, Universal Blue, ...).
//!
//! The command and not the daemon's D-Bus API, because the daemon reports a transaction on a
//! private socket in `/run` that a Flatpak sandbox cannot reach. [`read`] looks for an update
//! and turns `rpm-ostree status --json` into the [`Overview`] systemd-sysupdate has too; the
//! upgrade is [`Op::RpmOstreeUpgrade`](crate::transaction::Op::RpmOstreeUpgrade).
//!
//! Every call here blocks: run them on a background executor.

use std::io::{BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard};
use std::thread;

use rustix::pty::{OpenptFlags, grantpt, ioctl_tiocgptpeer, openpt, unlockpt};
use rustix::termios::{Winsize, tcsetwinsize};
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::sysupdate::{self, JobKind, Overview, State, Status, Timer, VersionInfo};
use crate::transaction::{Event, failure_message, host_tool, pump};
use crate::{Error, Result};

/// The timer that applies `AutomaticUpdatePolicy=` of `rpm-ostreed.conf`.
const TIMER: &str = "rpm-ostreed-automatic.timer";

const PRESENT: &str = "[ -e /run/ostree-booted ] && command -v rpm-ostree >/dev/null";

/// Looks for an update without installing it. A registered update driver (Zincati) only
/// objects to deploying.
const CHECK: &str = "exec rpm-ostree upgrade --check --bypass-driver";

/// The daemon asks polkit with the prompt allowed, even for a check: only go on when it
/// would not show. Fedora lets the local user check and upgrade, others may not.
const QUIET_CHECK: &str = "pkcheck --action-id org.projectatomic.rpmostree1.upgrade --process $$ \
     >/dev/null 2>&1 || exit 100; exec rpm-ostree upgrade --check --bypass-driver";

/// [`QUIET_CHECK`] stopped before a password prompt.
const EXIT_NEEDS_AUTH: i32 = 100;
/// `rpm-ostree upgrade --check` found nothing new.
const EXIT_UNCHANGED: i32 = 77;

/// Held while a check runs: the daemon refuses an upgrade meanwhile.
static CHECKING: Mutex<()> = Mutex::new(());

/// The system rpm-ostree booted, and where it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct System {
    /// The version that is running.
    pub booted: String,
    pub overview: Overview,
    /// Nobody asked the network: that takes an administrator, and this was not a check the
    /// user asked for (or the user dismissed the prompt).
    pub needs_auth: bool,
}

/// Looks for an update and reads the deployments. `None` when rpm-ostree does not manage this
/// system. Only an `interactive` read may ask the user to authenticate.
pub fn read(interactive: bool) -> Result<Option<System>> {
    // A `flatpak-spawn` that fails to run it says no as well.
    if !shell(PRESENT).status().is_ok_and(|s| s.success()) {
        return Ok(None);
    }
    let check = check(interactive);
    let output = host_tool("rpm-ostree", &["status", "--json"])
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() {
        return Err(Error::SysUpdate(failure_message(&output.stderr)));
    }
    let listing =
        serde_json::from_slice(&output.stdout).map_err(|e| Error::Parse(e.to_string()))?;
    Ok(resolve(listing, check))
}

/// When the automatic update runs; `None` when the unit is not loaded.
pub fn update_timer() -> Result<Option<Timer>> {
    sysupdate::system_timer(&[TIMER])
}

/// Waits for a running check to end and keeps the next one from starting.
pub(crate) fn hold_checks() -> MutexGuard<'static, ()> {
    CHECKING.lock().unwrap_or_else(|e| e.into_inner())
}

fn shell(script: &str) -> Command {
    let mut command = host_tool("sh", &["-c", script]);
    command.stdin(Stdio::null());
    command
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Check {
    Done,
    NeedsAuth,
    Failed,
}

fn check(interactive: bool) -> Check {
    let _turn = hold_checks();
    let output = match shell(if interactive { CHECK } else { QUIET_CHECK }).output() {
        Ok(output) => output,
        Err(e) => {
            log::debug!("rpm-ostree: {e}");
            return Check::Failed;
        }
    };
    match output.status.code() {
        Some(0 | EXIT_UNCHANGED) => Check::Done,
        Some(EXIT_NEEDS_AUTH) => Check::NeedsAuth,
        _ => {
            let message = failure_message(&output.stderr);
            log::debug!("rpm-ostree upgrade --check: {message}");
            if is_denied(&message) {
                Check::NeedsAuth
            } else {
                Check::Failed
            }
        }
    }
}

/// `rpmostreed OS operation Upgrade not allowed for user`: polkit said no.
fn is_denied(message: &str) -> bool {
    message.contains("not allowed for user")
}

/// An `error:` line of `rpm-ostree` in words for the user.
pub(crate) fn describe(message: String) -> String {
    if is_denied(&message) {
        crate::fl!("core-sysupdate-not-authorized")
    } else {
        message
    }
}

// ---------------------------------------------------------------------------------------------
// Status

/// `rpm-ostree status --json`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Listing {
    /// In boot order: the first one is what the next boot starts.
    deployments: Vec<Deployment>,
    /// What the daemon is doing, for any client.
    transaction: Option<IgnoredAny>,
    /// What the last check found, against the booted deployment.
    cached_update: Option<CachedUpdate>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Deployment {
    id: String,
    version: Option<String>,
    checksum: String,
    /// The commit below the layered packages, when there are any.
    base_checksum: Option<String>,
    booted: bool,
    pinned: bool,
}

impl Deployment {
    fn base(&self) -> &str {
        self.base_checksum.as_deref().unwrap_or(&self.checksum)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct CachedUpdate {
    version: Option<String>,
    checksum: String,
    /// The deployment an upgrade staged for it.
    deployment: Option<String>,
    /// `checksum` is a new base commit. False for new layered packages, and for a container
    /// image that was only looked up: `checksum` is the booted one's then.
    ref_has_new_commit: bool,
}

fn short(checksum: &str) -> &str {
    checksum.get(..7).unwrap_or(checksum)
}

fn label(version: Option<&str>, checksum: &str) -> String {
    version.unwrap_or(short(checksum)).to_string()
}

/// A name for each deployment that no other one has: installing a package makes a second
/// deployment of the same version. The running one keeps the plain version.
fn labels(deployments: &[Deployment], booted: usize) -> Vec<String> {
    let mut labels = vec![String::new(); deployments.len()];
    let others = (0..deployments.len()).filter(|i| *i != booted);
    for i in std::iter::once(booted).chain(others) {
        let d = &deployments[i];
        labels[i] = distinct(
            label(d.version.as_deref(), &d.checksum),
            &d.checksum,
            &labels,
        );
    }
    labels
}

fn distinct(label: String, checksum: &str, taken: &[String]) -> String {
    if taken.contains(&label) {
        format!("{label} ({})", short(checksum))
    } else {
        label
    }
}

/// The deployment that has `update` already. A check compares with the booted deployment
/// only, so it goes on naming an update that is staged.
fn deployed_as(update: &CachedUpdate, deployments: &[Deployment], booted: usize) -> Option<usize> {
    let find = |same: &dyn Fn(&Deployment) -> bool| {
        (0..deployments.len()).find(|i| *i != booted && same(&deployments[*i]))
    };
    if let Some(id) = &update.deployment
        && let Some(found) = find(&|d| d.id == *id)
    {
        return Some(found);
    }
    if update.ref_has_new_commit {
        return find(&|d| d.base() == update.checksum);
    }
    if update.version.is_none() || update.version == deployments[booted].version {
        // Nothing tells the update from what runs: it is what waits for a restart, if
        // something does.
        return (booted != 0).then_some(0);
    }
    find(&|d| d.version == update.version)
}

/// `None` when no deployment is booted.
fn resolve(listing: Listing, check: Check) -> Option<System> {
    let Listing {
        deployments,
        transaction,
        cached_update,
    } = listing;
    let booted = deployments.iter().position(|d| d.booted)?;
    let labels = labels(&deployments, booted);
    let deployed = cached_update
        .as_ref()
        .and_then(|u| deployed_as(u, &deployments, booted));

    let mut versions = Vec::with_capacity(deployments.len() + 1);
    let mut available = None;
    if let Some(update) = &cached_update {
        let name = match deployed {
            Some(i) => labels[i].clone(),
            None => {
                let name = label(update.version.as_deref(), &update.checksum);
                let name = if !update.ref_has_new_commit && name == labels[booted] {
                    crate::fl!("core-rpmostree-updated", version = name.as_str())
                } else {
                    distinct(name, &update.checksum, &labels)
                };
                versions.push(VersionInfo {
                    version: name.clone(),
                    newest: true,
                    available: true,
                    ..VersionInfo::default()
                });
                name
            }
        };
        // Deployed first in boot order, it only needs the restart.
        if deployed != Some(0) {
            available = Some(name);
        }
    }
    versions.extend(
        deployments
            .iter()
            .zip(&labels)
            .enumerate()
            .map(|(i, (d, name))| VersionInfo {
                version: name.clone(),
                newest: deployed == Some(i),
                available: deployed == Some(i),
                installed: true,
                protected: d.pinned,
                ..VersionInfo::default()
            }),
    );
    let state = match available {
        Some(version) => State::Available(version),
        None if booted != 0 => State::RestartNeeded(labels[0].clone()),
        None => State::UpToDate,
    };
    Some(System {
        booted: labels[booted].clone(),
        overview: Overview {
            status: Status {
                current: labels.first().cloned(),
                newest: versions.first().cloned(),
                state,
            },
            versions,
            // A running transaction makes the check fail, too.
            offline: check == Check::Failed && transaction.is_none(),
        },
        needs_auth: check == Check::NeedsAuth,
    })
}

// ---------------------------------------------------------------------------------------------
// Upgrade

/// Starts an `rpm-ostree` command with its output turned into events.
///
/// Its stdout is a terminal, as the progress of a download is not printed to anything else.
/// Its stdin is not, which keeps it from starting a polkit agent of its own.
pub(crate) fn start(mut command: Command) -> std::io::Result<(Child, Receiver<Event>)> {
    let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
    let terminal = openpt(flags)?;
    grantpt(&terminal)?;
    unlockpt(&terminal)?;
    let tty = ioctl_tiocgptpeer(&terminal, flags)?;
    // Wide enough that no progress line is cut.
    tcsetwinsize(
        &tty,
        Winsize {
            ws_row: 24,
            ws_col: 240,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(tty)
        .stderr(Stdio::piped())
        .spawn()?;
    let (tx, events) = channel();
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        thread::spawn(move || pump(stderr, tx));
    }
    thread::spawn(move || pump_terminal(std::fs::File::from(terminal), tx));
    Ok((child, events))
}

/// Forwards what the terminal shows until the command closes it (a read fails then).
///
/// A carriage return ends a line like a newline does: a download redraws one line all along.
fn pump_terminal(reader: impl Read, events: Sender<Event>) {
    let mut progress = Progress::default();
    let mut line = Vec::new();
    for byte in BufReader::new(reader).bytes().map_while(|b| b.ok()) {
        if !matches!(byte, b'\n' | b'\r') {
            line.push(byte);
            continue;
        }
        for event in progress.line(&String::from_utf8_lossy(&line)) {
            if events.send(event).is_err() {
                return;
            }
        }
        line.clear();
    }
}

/// What rpm-ostree does once everything is downloaded.
const INSTALLING: [&str; 9] = [
    "Checking out",
    "Running ",
    "Writing rpmdb",
    "Writing OSTree",
    "Generating initramfs",
    "Relabeling",
    "Building",
    "Applying",
    "Staging deployment",
];

/// Turns the lines of an upgrade into a download and an install step with percentages.
#[derive(Default)]
struct Progress {
    installing: Option<bool>,
    last: Option<(u8, Option<String>)>,
}

impl Progress {
    fn line(&mut self, raw: &str) -> Vec<Event> {
        let plain = strip_escapes(raw);
        let line = plain.trim();
        // A spinner in front: drawn again several times a second.
        let text = line.trim_start_matches(|c| matches!(c, '\u{2800}'..='\u{28ff}' | ' '));
        let mut events = Vec::new();
        if text.is_empty() {
            return events;
        }
        let installing =
            self.installing == Some(true) || INSTALLING.iter().any(|p| text.starts_with(p));
        if self.installing != Some(installing) {
            self.installing = Some(installing);
            self.last = None;
            let kind = if installing {
                JobKind::Install
            } else {
                JobKind::Acquire
            };
            events.push(Event::Step {
                index: 1 + u32::from(installing),
                total: 2,
                label: kind.label(),
            });
        }
        match parse_progress(text) {
            Some(progress) => {
                if self.last.as_ref() != Some(&progress) {
                    self.last = Some(progress.clone());
                    let (percent, speed) = progress;
                    events.push(Event::Progress { percent, speed });
                }
            }
            None if text.len() == line.len() => events.push(Event::Log(text.to_string())),
            None => {}
        }
        events
    }
}

/// The percentage and speed a line shows:
///
/// - `[12/49] Fetching layer 7c49… (12.5 MB)...`, the 12th of a container image's layers;
/// - `Receiving objects; 45% (123/456) 5.3 MB/s 120 MB`;
/// - `Receiving delta parts: 3/10 5.3 MB/s 12 MB/100 MB`;
/// - `Importing packages  45% [====>    ] (3s)`.
fn parse_progress(text: &str) -> Option<(u8, Option<String>)> {
    if let Some(rest) = text.strip_prefix('[') {
        let (current, total) = fraction(rest.split_once(']')?.0)?;
        return Some((percent(current.saturating_sub(1), total)?, None));
    }
    if let Some(rest) = text.strip_prefix("Receiving delta parts: ") {
        let (parts, rest) = rest.split_once(' ')?;
        let (current, total) = fraction(parts)?;
        return Some((percent(current, total)?, speed(rest)));
    }
    let (before, after) = text.split_once('%')?;
    let digits = before.bytes().rev().take_while(u8::is_ascii_digit).count();
    let shown: u64 = before[before.len() - digits..].parse().ok()?;
    let speed = after
        .strip_prefix(" (")
        .and_then(|rest| rest.split_once(") "))
        .and_then(|(_, rest)| speed(rest));
    Some((shown.min(100) as u8, speed))
}

fn fraction(text: &str) -> Option<(u64, u64)> {
    let (current, total) = text.split_once('/')?;
    Some((current.parse().ok()?, total.parse().ok()?))
}

fn percent(done: u64, total: u64) -> Option<u8> {
    (done * 100).checked_div(total).map(|p| p.min(100) as u8)
}

/// `5.3 MB/s` at the start of `text`; `-/s` is not known yet.
fn speed(text: &str) -> Option<String> {
    let (amount, _) = text.split_once("/s")?;
    // g_format_size puts a no-break space between number and unit.
    (amount != "-").then(|| format!("{}/s", amount.replace('\u{a0}', " ")))
}

/// `line` without its terminal control sequences (`ESC [ … letter`).
fn strip_escapes(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if chars.next() == Some('[') {
            chars.by_ref().find(|c| matches!(c, '@'..='~'));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fedora CoreOS 42 following an ostree branch, after `upgrade --check` found an update.
    /// Both deployments have the same version.
    const OSTREE: &str = include_str!("../tests/fixtures/rpm-ostree-status-ostree.json");
    /// Fedora CoreOS 45 following a container image, checked again after an upgrade staged
    /// the update: rpm-ostree still calls it available.
    const STAGED: &str = include_str!("../tests/fixtures/rpm-ostree-status-container-staged.json");

    fn listing(json: &str) -> Listing {
        serde_json::from_str(json).unwrap()
    }

    fn system(listing: Listing) -> System {
        resolve(listing, Check::Done).unwrap()
    }

    fn state(listing: Listing) -> State {
        system(listing).overview.status.state
    }

    #[test]
    fn an_ostree_branch_with_an_update() {
        let s = system(listing(OSTREE));
        assert_eq!(s.booted, "42.20250803.3.0");
        let status = &s.overview.status;
        assert_eq!(status.state, State::Available("42.20251012.3.0".into()));
        assert_eq!(status.current.as_deref(), Some("42.20250803.3.0"));
        let rows: Vec<_> = s
            .overview
            .versions
            .iter()
            .map(|v| (v.version.as_str(), v.available, v.installed))
            .collect();
        assert_eq!(
            rows,
            [
                ("42.20251012.3.0", true, false),
                ("42.20250803.3.0", false, true),
                // The same version again: only one of the two is running.
                ("42.20250803.3.0 (01ec219)", false, true),
            ]
        );
    }

    #[test]
    fn a_staged_update_needs_a_restart_and_is_not_offered_again() {
        let s = system(listing(STAGED));
        assert_eq!(s.booted, "45.20261030.3.1");
        let status = &s.overview.status;
        assert_eq!(status.state, State::RestartNeeded("45.20261201.3.2".into()));
        assert_eq!(status.current.as_deref(), Some("45.20261201.3.2"));
        assert_eq!(s.overview.versions.len(), 2);
        // As the upgrade itself leaves it: the deployment is named, the version is not.
        let mut after_upgrade = listing(STAGED);
        after_upgrade.cached_update = Some(CachedUpdate {
            deployment: Some(after_upgrade.deployments[0].id.clone()),
            checksum: after_upgrade.deployments[0].checksum.clone(),
            ref_has_new_commit: true,
            version: None,
        });
        assert_eq!(
            state(after_upgrade),
            State::RestartNeeded("45.20261201.3.2".into())
        );
    }

    #[test]
    fn something_newer_than_the_staged_version_is_offered() {
        let mut newer = listing(STAGED);
        newer.cached_update.as_mut().unwrap().version = Some("45.20261215.3.0".into());
        assert_eq!(state(newer), State::Available("45.20261215.3.0".into()));
    }

    #[test]
    fn nothing_found_is_up_to_date() {
        let mut l = listing(OSTREE);
        l.cached_update = None;
        assert_eq!(state(l), State::UpToDate);
        // Another default without an update: a rollback or a package waits for the restart.
        let mut l = listing(STAGED);
        l.cached_update = None;
        assert_eq!(state(l), State::RestartNeeded("45.20261201.3.2".into()));
    }

    #[test]
    fn newer_layered_packages_are_an_update_of_the_same_version() {
        let packages = |json| {
            let mut l = listing(json);
            let booted = l.deployments.iter().find(|d| d.booted).unwrap();
            l.cached_update = Some(CachedUpdate {
                version: booted.version.clone(),
                checksum: booted.checksum.clone(),
                ..CachedUpdate::default()
            });
            state(l)
        };
        let State::Available(version) = packages(OSTREE) else {
            panic!("the packages went unnoticed");
        };
        assert_ne!(version, "42.20250803.3.0");
        assert_eq!(
            packages(STAGED),
            State::RestartNeeded("45.20261201.3.2".into())
        );
    }

    #[test]
    fn after_going_back_the_newer_deployment_is_the_update() {
        let mut l = listing(OSTREE);
        l.deployments[1].version = Some("42.20251012.3.0".into());
        l.deployments[1].checksum = l.cached_update.as_ref().unwrap().checksum.clone();
        l.deployments[1].pinned = true;
        let s = system(l);
        assert_eq!(
            s.overview.status.state,
            State::Available("42.20251012.3.0".into())
        );
        let rows = &s.overview.versions;
        assert_eq!(rows.len(), 2);
        assert!(rows[1].available && rows[1].installed && rows[1].protected);
    }

    #[test]
    fn a_failed_check_is_offline_unless_the_daemon_was_busy() {
        let offline = |json: &str| {
            resolve(listing(json), Check::Failed)
                .unwrap()
                .overview
                .offline
        };
        assert!(offline(OSTREE));
        let busy = OSTREE.replace(
            r#""transaction": null"#,
            r#""transaction": ["Upgrade", ":1.31", "/org/projectatomic/rpmostree1/fedora_coreos"]"#,
        );
        assert!(!offline(&busy));
        let unasked = resolve(listing(OSTREE), Check::NeedsAuth).unwrap();
        assert!(unasked.needs_auth && !unasked.overview.offline);
    }

    #[test]
    fn a_system_that_is_not_booted_from_a_deployment_is_not_managed() {
        let mut l = listing(OSTREE);
        l.deployments.iter_mut().for_each(|d| d.booted = false);
        assert!(resolve(l, Check::Done).is_none());
    }

    fn events(output: &str) -> Vec<Event> {
        let (tx, rx) = channel();
        pump_terminal(output.as_bytes(), tx);
        rx.into_iter().collect()
    }

    fn progress(percent: u8, speed: Option<&str>) -> Event {
        Event::Progress {
            percent,
            speed: speed.map(String::from),
        }
    }

    fn step(kind: JobKind) -> Event {
        Event::Step {
            index: if kind == JobKind::Install { 2 } else { 1 },
            total: 2,
            label: kind.label(),
        }
    }

    /// Parts of a real upgrade to a new container image, on a terminal.
    #[test]
    fn a_container_image_upgrade_reports_its_layers() {
        let output = "custom layers needed: 49 (759.0\u{a0}MB)\r\n\
            \u{2801} [1/49] Fetching layer 7c495970258b620f502 (12.5\u{a0}MB)...    \r\x1b[2K\
            \u{2809} [1/49] Fetching layer 7c495970258b620f502 (12.5\u{a0}MB)...    \r\x1b[2K\
            [1/49] Fetching layer 7c495970258b620f502 (12.5\u{a0}MB)... done\r\n\
            \u{2801} [25/49] Fetching layer 8f75eb067d2447cc840 (16.9\u{a0}MB)...   \r\x1b[2K\
            [25/49] Fetching layer 8f75eb067d2447cc840 (16.9\u{a0}MB)... done\r\n\
            \u{2801} Staging deployment...    \r\x1b[2K\u{2809} Staging deployment...    \r\x1b[2K\
            Staging deployment... done\r\n\
            Upgraded:\r\n  zstd 1.5.7-6.fc45 -> 1.6.0-1.fc45\r\n";
        assert_eq!(
            events(output),
            [
                step(JobKind::Acquire),
                Event::Log("custom layers needed: 49 (759.0\u{a0}MB)".into()),
                progress(0, None),
                progress(48, None),
                step(JobKind::Install),
                Event::Log("Staging deployment... done".into()),
                Event::Log("Upgraded:".into()),
                Event::Log("zstd 1.5.7-6.fc45 -> 1.6.0-1.fc45".into()),
            ]
        );
    }

    #[test]
    fn an_ostree_download_reports_percent_and_speed() {
        assert_eq!(
            events(
                "\u{2801} Receiving metadata objects: 2/(estimating) -/s 0\u{a0}bytes...\r\x1b[2K\
                 \u{2809} Receiving objects; 45% (123/456) 5.3\u{a0}MB/s 120.0\u{a0}MB   \r\x1b[2K\
                 \u{2819} Receiving objects; 45% (123/456) 5.3\u{a0}MB/s 120.0\u{a0}MB   \r\x1b[2K\
                 \u{2801} Receiving delta parts: 3/10 -/s 12.0\u{a0}MB/100.0\u{a0}MB\r\x1b[2K\
                 \u{2801} Importing packages  70% [=======>  ] (3s)\r\x1b[2K"
            ),
            [
                step(JobKind::Acquire),
                progress(45, Some("5.3 MB/s")),
                progress(30, None),
                progress(70, None),
            ]
        );
    }

    #[test]
    fn progress_shows_while_its_line_is_still_being_redrawn() {
        let mut command = Command::new("sh");
        command.args([
            "-c",
            r"printf 'Receiving objects; 45%% (1/2) -/s 0 bytes\r'; exec sleep 60",
        ]);
        let (mut child, events) = start(command).unwrap();
        let wait = std::time::Duration::from_secs(10);
        let seen: Vec<_> = (0..2).map(|_| events.recv_timeout(wait)).collect();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(seen, [Ok(step(JobKind::Acquire)), Ok(progress(45, None))]);
    }

    #[test]
    fn a_command_sees_a_terminal_and_its_end_is_noticed() {
        let mut command = Command::new("sh");
        command.args([
            "-c",
            "[ -t 1 ] && [ ! -t 0 ] && echo terminal; echo 'error: x' >&2",
        ]);
        let (mut child, events) = start(command).unwrap();
        let mut logs: Vec<_> = events
            .into_iter()
            .filter(|e| matches!(e, Event::Log(_)))
            .map(|e| format!("{e:?}"))
            .collect();
        logs.sort();
        assert_eq!(logs, [r#"Log("error: x")"#, r#"Log("terminal")"#]);
        assert!(child.wait().unwrap().success());
    }
}
