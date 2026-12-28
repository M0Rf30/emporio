//! Install, update and uninstall through the `flatpak` CLI.
//!
//! Runs `flatpak <verb> -y --<scope> ...` with a C.UTF-8 locale (untranslated messages, but
//! the `…` and bar glyphs stay representable) and piped stdout; when stdout is not a tty,
//! `flatpak` prints each new operation as `Installing 2/3…` and each progress tick as its own
//! line ending in `NN%` (optionally followed by a speed), which we parse into [`Event`]s.
//! Inside a Flatpak sandbox the command goes through `flatpak-spawn --host`.
//!
//! The operations on the OS itself ([`Op::SystemUpdate`], [`Op::SystemVacuum`],
//! [`Op::SystemFollow`], [`Op::SystemFeature`]) run through systemd-sysupdated instead (see [`crate::sysupdate`]) and
//! report the same [`Event`]s. [`Op::RpmOstreeUpgrade`] runs the `rpm-ostree` command (see
//! [`crate::rpmostree`]). So do the firmware operations ([`Op::FirmwareInstall`] and
//! friends), which run through fwupd (see [`crate::fwupd`]).

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use crate::fwupd::{self, FirmwareRelease};
use crate::images::cache_dir;
use crate::install::installations;
use crate::rpmostree;
use crate::sysupdate::{self, Client, Target};
use crate::{Error, RefKey, RefKind, Result, Scope, Update};

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Install {
        remote: String,
        id: String,
        branch: String,
        scope: Scope,
    },
    /// Empty `ids` updates everything in `scope`.
    Update { ids: Vec<String>, scope: Scope },
    Uninstall {
        id: String,
        branch: String,
        scope: Scope,
        /// Also deletes the app's data in `~/.var/app/<id>` (`--delete-data`).
        delete_data: bool,
    },
    /// `flatpak install --from <file>` for a `.flatpakref` (which adds the remotes it needs);
    /// `id` is the file's `Name`.
    InstallRef {
        file: PathBuf,
        id: String,
        scope: Scope,
    },
    /// `flatpak install --bundle <file>` for a `.flatpak` single-file bundle; `id` is the
    /// bundle's app id. The origin it records has no URL, so the app gets no updates.
    InstallBundle {
        file: PathBuf,
        id: String,
        scope: Scope,
    },
    /// `flatpak install --reinstall <remote> <id>//<branch>`: replaces an installed app (one
    /// from a bundle file, say) with the remote's build, keeping its data.
    Reinstall {
        remote: String,
        id: String,
        branch: String,
        scope: Scope,
    },
    /// An add-on: `flatpak install <remote> runtime/<id>/<arch>/<branch>`.
    InstallRuntime {
        remote: String,
        id: String,
        arch: String,
        branch: String,
        scope: Scope,
    },
    /// `flatpak preinstall -y --system`: installs what the distributor's preinstall list wants
    /// and the system installation lacks (see [`crate::preinstall`]), and removes what an
    /// earlier run installed and the list no longer names. `refs` holds `id//branch` of the
    /// apps expected to come, for display and per-app state; flatpak decides what it installs.
    Preinstall { refs: Vec<String> },
    /// `flatpak remote-add --if-not-exists <name> <source>`: `source` is a `.flatpakrepo`
    /// URL or path.
    RemoteAdd {
        name: String,
        source: String,
        scope: Scope,
    },
    /// `flatpak remote-delete`, after `flatpak uninstall` of `refs` when there are any: the
    /// full refs (`app/<id>/<arch>/<branch>`) installed from the remote. Never `--force`,
    /// which would drop the remote and leave them installed without updates. The remote stays
    /// when the uninstall fails or is cancelled.
    RemoteDelete {
        name: String,
        scope: Scope,
        refs: Vec<String>,
    },
    /// `flatpak remote-modify --enable|--disable`.
    RemoteEnable {
        name: String,
        scope: Scope,
        enable: bool,
    },
    /// Updates the OS image of `target` through systemd-sysupdated. `download` fetches the
    /// update (`Acquire`), `install` puts a downloaded one in place (`Install`): both for a
    /// fresh update, `install` alone for one that is already downloaded. `version` names a
    /// specific version (repairing an incomplete one, say), which needs administrator rights.
    /// `vacuum_first` deletes the old versions before anything else (`Vacuum`), which is how
    /// an interrupted download is cleared to be started again. A step with nothing to do (the
    /// version is downloaded or installed already) counts as done, and a job that sysupdated
    /// already runs for the target is followed instead of started. Cancellable until the
    /// install starts.
    SystemUpdate {
        target: Target,
        version: Option<String>,
        vacuum_first: bool,
        download: bool,
        install: bool,
    },
    /// Deletes the old installed versions of `target` (`Vacuum`).
    SystemVacuum { target: Target },
    /// Follows the downloads, installs and vacuums that sysupdated runs already, started by
    /// another program, until none is left. Starts nothing. An install that is followed
    /// cannot be cancelled.
    SystemFollow,
    /// Enables or disables an optional feature of `target`; `None` resets it to the
    /// distribution's default.
    SystemFeature {
        target: Target,
        feature: String,
        enabled: Option<bool>,
    },
    /// `rpm-ostree upgrade`: downloads the newest version of the OS and deploys it for the
    /// next boot. Done when there is nothing newer.
    RpmOstreeUpgrade,
    /// Installs firmware on a device through fwupd: downloads `release`'s payload (checked
    /// against its checksums) or takes the local `.cab` in `file` (which wins when both are
    /// given). `device_name` is for display. `allow_older` lets it downgrade, `allow_reinstall`
    /// write the version that is installed. Refused when the device needs AC power and the
    /// battery is low. Cancellable until the write starts ([`Canceller::cancellable`]).
    FirmwareInstall {
        device_id: String,
        device_name: String,
        release: Option<FirmwareRelease>,
        file: Option<PathBuf>,
        allow_older: bool,
        allow_reinstall: bool,
    },
    /// Checks the firmware of a device against the metadata (`Verify`); `store` records the
    /// checksum of what is installed instead (`VerifyUpdate`).
    FirmwareVerify { device_id: String, store: bool },
    /// Activates firmware that is installed but not running yet.
    FirmwareActivate { device_id: String },
    /// Unlocks a locked device so it can be updated.
    FirmwareUnlock { device_id: String },
    /// Enables or disables a firmware remote (`ModifyRemote`).
    FirmwareRemoteEnable { remote_id: String, enabled: bool },
    /// Refreshes the metadata of every enabled firmware remote; without `force` the ones
    /// younger than their refresh interval are skipped.
    FirmwareRefresh { force: bool },
    /// Forgets the outcome of the last update of a device.
    FirmwareClearResults { device_id: String },
}

impl Op {
    /// Updates one ref: `ids` holds `id//branch`, which `flatpak update` takes as a partial ref,
    /// so another branch of the same app in the installation stays as it is.
    pub fn update_ref(id: &str, branch: &str, scope: Scope) -> Op {
        Op::Update {
            ids: vec![format!("{id}//{branch}")],
            scope,
        }
    }

    /// The one ref this op installs, updates or removes; `None` for an "update all", a
    /// remote or the OS. A file install does not say its branch.
    pub fn target(&self) -> Option<RefKey> {
        match self {
            Op::Install {
                id, branch, scope, ..
            }
            | Op::Reinstall {
                id, branch, scope, ..
            }
            | Op::InstallRuntime {
                id, branch, scope, ..
            }
            | Op::Uninstall {
                id, branch, scope, ..
            } => Some(RefKey::new(*scope, id, branch)),
            Op::InstallRef { id, scope, .. } | Op::InstallBundle { id, scope, .. } => {
                Some(RefKey {
                    scope: Some(*scope),
                    id: id.clone(),
                    branch: None,
                })
            }
            Op::Update { ids, scope } if ids.len() == 1 => {
                let (id, branch) = split_update_id(&ids[0]);
                Some(RefKey {
                    scope: Some(*scope),
                    id: id.to_string(),
                    branch: branch.map(str::to_string),
                })
            }
            _ => None,
        }
    }

    /// Whether this op installs, updates or removes a ref `key` names. An "update all" (no
    /// ids) is not decided here: it depends on what is pending.
    pub fn touches(&self, key: &RefKey) -> bool {
        match self {
            Op::Install {
                id, branch, scope, ..
            }
            | Op::Reinstall {
                id, branch, scope, ..
            }
            | Op::InstallRuntime {
                id, branch, scope, ..
            }
            | Op::Uninstall {
                id, branch, scope, ..
            } => key.matches(*scope, id, Some(branch)),
            // File installs record no branch up front.
            Op::InstallRef { id, scope, .. } | Op::InstallBundle { id, scope, .. } => {
                key.matches(*scope, id, None)
            }
            Op::Update { ids, scope } => ids.iter().any(|entry| {
                let (id, branch) = split_update_id(entry);
                key.matches(*scope, id, branch)
            }),
            Op::Preinstall { refs } => refs.iter().any(|entry| {
                let (id, branch) = split_update_id(entry);
                key.matches(Scope::System, id, branch)
            }),
            Op::RemoteAdd { .. }
            | Op::RemoteDelete { .. }
            | Op::RemoteEnable { .. }
            | Op::SystemUpdate { .. }
            | Op::SystemVacuum { .. }
            | Op::SystemFollow
            | Op::SystemFeature { .. }
            | Op::RpmOstreeUpgrade
            | Op::FirmwareInstall { .. }
            | Op::FirmwareVerify { .. }
            | Op::FirmwareActivate { .. }
            | Op::FirmwareUnlock { .. }
            | Op::FirmwareRemoteEnable { .. }
            | Op::FirmwareRefresh { .. }
            | Op::FirmwareClearResults { .. } => false,
        }
    }

    /// Runs through fwupd.
    pub fn is_firmware(&self) -> bool {
        matches!(
            self,
            Op::FirmwareInstall { .. }
                | Op::FirmwareVerify { .. }
                | Op::FirmwareActivate { .. }
                | Op::FirmwareUnlock { .. }
                | Op::FirmwareRemoteEnable { .. }
                | Op::FirmwareRefresh { .. }
                | Op::FirmwareClearResults { .. }
        )
    }
}

/// The id and the branch, when it names one, of an entry of [`Op::Update`]'s `ids`.
pub fn split_update_id(entry: &str) -> (&str, Option<&str>) {
    match entry.split_once("//") {
        Some((id, branch)) => (id, Some(branch).filter(|b| !b.is_empty())),
        None => (entry, None),
    }
}

/// Flathub's repository file, for "Add Flathub".
pub const FLATHUB_REPO: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";

/// A remote name flatpak accepts: letters, digits, `-`, `_` and `.`, not starting with `-`
/// or `.` (it ends up on the command line and in `repo/config`).
pub fn valid_remote_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The name a `.flatpakrepo` suggests by its file name: `…/m0rf30.flatpakrepo` → `m0rf30`.
pub fn remote_name_from_source(source: &str) -> Option<String> {
    let file = source.trim_end_matches('/').rsplit('/').next()?;
    let stem = file.strip_suffix(".flatpakrepo")?;
    valid_remote_name(stem).then(|| stem.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Operation `index` (1-based) of `total` started, e.g. `Installing 2/3…`.
    Step {
        index: u32,
        total: u32,
        label: String,
    },
    Progress {
        percent: u8,
        speed: Option<String>,
    },
    /// Any other output line.
    Log(String),
    /// fwupd asks the user to do something with a device during an update (unplug it, press a
    /// button, do not power off). `id` is the request's appstream id
    /// (`org.freedesktop.fwupd.request.do-not-power-off`), `message` its text and `image` an
    /// optional picture (a path or URL). `after` is something to do once the update is over.
    Request {
        id: String,
        message: String,
        image: Option<String>,
        after: bool,
    },
    /// Process exited; `Err` carries flatpak's `error:` line.
    Finished(std::result::Result<(), String>),
}

/// What runs the operation.
enum Backend {
    /// A process, stopped to cancel.
    Process(Mutex<Child>, Tool),
    /// A thread driving a sysupdated job; it sees `cancelled` and cancels the job.
    SystemJob,
    /// A thread driving fwupd. It cancels while nothing was written (before the download ends
    /// and until it commits), and not after: fwupd cannot stop a write.
    FirmwareJob,
}

/// The command a [`Backend::Process`] runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    /// Dies with its transaction.
    Flatpak,
    /// Only shows a transaction of its daemon, which runs on without it. An interrupt makes
    /// it cancel the transaction and wait for the end.
    RpmOstree,
}

/// Before a firmware job commits to the device: [`Shared::cancel`] still works.
const OPEN: u8 = 0;
/// Cancelled before it committed.
const ABORTED: u8 = 1;
/// The device is being written to; there is no cancelling.
const COMMITTED: u8 = 2;

struct Shared {
    backend: Backend,
    cancelled: AtomicBool,
    /// [`OPEN`], [`ABORTED`] or [`COMMITTED`]; only firmware jobs leave [`OPEN`] by committing.
    phase: AtomicU8,
}

impl Shared {
    fn new(backend: Backend) -> Shared {
        Shared {
            backend,
            cancelled: AtomicBool::new(false),
            phase: AtomicU8::new(OPEN),
        }
    }

    /// The job is about to change a device: from now on it cannot be cancelled. `false` when
    /// it was cancelled first, which the job must then honor.
    fn commit(&self) -> bool {
        match self
            .phase
            .compare_exchange(OPEN, COMMITTED, Ordering::SeqCst, Ordering::SeqCst)
        {
            Ok(_) | Err(COMMITTED) => true,
            Err(_) => false,
        }
    }

    fn cancel(&self) -> bool {
        match self
            .phase
            .compare_exchange(OPEN, ABORTED, Ordering::SeqCst, Ordering::SeqCst)
        {
            Ok(_) | Err(ABORTED) => {}
            Err(_) => return false,
        }
        // Once is enough, and the lock is taken while a cancelled process winds down.
        if self.cancelled.swap(true, Ordering::SeqCst) {
            return true;
        }
        if let Backend::Process(child, tool) = &self.backend {
            let mut child = child.lock().unwrap_or_else(|e| e.into_inner());
            // Already exited is fine: there is nothing left to stop.
            match tool {
                Tool::Flatpak => {
                    let _ = child.kill();
                }
                Tool::RpmOstree => {
                    if let Ok(None) = child.try_wait() {
                        let _ = kill_process(Pid::from_child(&child), Signal::INT);
                    }
                }
            }
        }
        true
    }
}

/// A running operation: a `flatpak` or `rpm-ostree` process, or a systemd-sysupdate job. Iterating blocks for
/// the next event and ends after [`Event::Finished`].
pub struct Running {
    events: Receiver<Event>,
    shared: Arc<Shared>,
    /// A second `flatpak` process to run once the first one succeeds.
    then: Option<Then>,
    last_error: Option<String>,
    finished: bool,
}

/// Builds the command of a second step when its turn comes; `None` when the first step left
/// nothing for it to do.
type Then = Box<dyn FnOnce() -> Option<Command> + Send>;

/// Cancels the operation from another thread: kills the process, or cancels the job.
#[derive(Clone)]
pub struct Canceller {
    shared: Arc<Shared>,
}

impl Canceller {
    /// Cancels the operation; `false` when it can no longer be (see [`Canceller::cancellable`]),
    /// in which case nothing happens and the operation runs on.
    pub fn cancel(&self) -> bool {
        self.shared.cancel()
    }

    /// Whether [`Canceller::cancel`] still works. A firmware job loses that when it starts
    /// writing to the device, a system update when it starts installing, and system vacuum and
    /// feature jobs never have it: ask again after each [`Event`], and hide Cancel when it
    /// says no.
    pub fn cancellable(&self) -> bool {
        self.shared.phase.load(Ordering::SeqCst) != COMMITTED
    }
}

impl Running {
    pub fn canceller(&self) -> Canceller {
        Canceller {
            shared: self.shared.clone(),
        }
    }

    /// See [`Canceller::cancellable`].
    pub fn cancellable(&self) -> bool {
        self.canceller().cancellable()
    }

    /// Starts the second step when the first process ended well; `false` when there is
    /// none to run.
    fn advance(&mut self) -> std::io::Result<bool> {
        let Backend::Process(child, _) = &self.shared.backend else {
            return Ok(false);
        };
        if self.then.is_none() {
            return Ok(false);
        }
        let mut child = child.lock().unwrap_or_else(|e| e.into_inner());
        if !child.wait()?.success() {
            return Ok(false);
        }
        // Under the lock: a cancel is either seen here or kills the new process.
        if self.shared.cancelled.load(Ordering::SeqCst) {
            return Ok(false);
        }
        let Some(command) = self.then.take().and_then(|then| then()) else {
            return Ok(false);
        };
        let (next, events) = start(command)?;
        *child = next;
        self.events = events;
        self.last_error = None;
        Ok(true)
    }

    fn finish(&mut self) -> Event {
        self.finished = true;
        if self.shared.cancelled.load(Ordering::SeqCst) {
            // `cancel` stopped the process; reap it so no zombie stays. `flatpak` is gone at
            // once, `rpm-ostree` when its transaction is.
            if let Backend::Process(child, _) = &self.shared.backend {
                let _ = child.lock().unwrap_or_else(|e| e.into_inner()).wait();
            }
            return Event::Finished(Err("Cancelled".to_string()));
        }
        let (child, tool) = match &self.shared.backend {
            Backend::Process(child, tool) => (child, *tool),
            // The thread sends its own `Finished`; getting here means it died without one.
            Backend::SystemJob => {
                return Event::Finished(Err(crate::fl!("core-sysupdate-lost")));
            }
            Backend::FirmwareJob => {
                return Event::Finished(Err(crate::fl!("core-firmware-lost")));
            }
        };
        let status = child.lock().unwrap_or_else(|e| e.into_inner()).wait();
        Event::Finished(match status {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(match (self.last_error.take(), tool) {
                (Some(message), Tool::Flatpak) => message,
                (Some(message), Tool::RpmOstree) => rpmostree::describe(message),
                (None, Tool::Flatpak) => exit_message(status),
                (None, Tool::RpmOstree) => crate::fl!(
                    "core-sysupdate-exit-status",
                    code = status.code().unwrap_or(-1)
                ),
            }),
            Err(e) => Err(e.to_string()),
        })
    }
}

fn exit_message(status: ExitStatus) -> String {
    match status.code() {
        Some(code) => crate::fl!("core-flatpak-exit-status", code = code),
        None => crate::fl!("core-flatpak-signal"),
    }
}

impl Iterator for Running {
    type Item = Event;

    fn next(&mut self) -> Option<Event> {
        if self.finished {
            return None;
        }
        // After a cancel the pipes may stay open through grandchildren; do not wait for them.
        if self.shared.cancelled.load(Ordering::SeqCst) {
            return Some(self.finish());
        }
        // Both pipe readers hang up when the process closes its output.
        match self.events.recv() {
            Ok(event) => {
                match &event {
                    Event::Log(line) => {
                        if let Some(message) = error_message(line) {
                            self.last_error = Some(message.to_string());
                        }
                    }
                    Event::Finished(_) => self.finished = true,
                    _ => {}
                }
                Some(event)
            }
            Err(_) => match self.advance() {
                Ok(true) => self.next(),
                Ok(false) => Some(self.finish()),
                Err(e) => {
                    self.finished = true;
                    Some(Event::Finished(Err(spawn_error(e).to_string())))
                }
            },
        }
    }
}

const LOCALE: &str = "C.UTF-8";

/// `flatpak <args>`, through `flatpak-spawn --host` inside a sandbox.
///
/// `tied` is for a call we wait on and parse: the host process dies with this one
/// (`--watch-bus`), as a cancel or a quit must stop a transaction, and runs untranslated.
/// An app we launch is not tied: it outlives us and keeps the user's locale.
pub(crate) fn flatpak_command(args: &[String], tied: bool) -> Command {
    command_for(crate::install::sandboxed(), args, tied)
}

/// `program <args>` on the host: through `flatpak-spawn --host` inside a sandbox, started
/// directly otherwise. Not tied to this process; the program keeps the user's locale.
pub(crate) fn host_command(program: &str, args: &[String]) -> Command {
    program_for(crate::install::sandboxed(), program, args, false)
}

/// `program <args>` on the host for output we wait on and parse, tied to this process as
/// [`flatpak_command`] describes.
pub(crate) fn host_tool(program: &str, args: &[&str]) -> Command {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    program_for(crate::install::sandboxed(), program, &args, true)
}

fn command_for(sandboxed: bool, args: &[String], tied: bool) -> Command {
    program_for(sandboxed, "flatpak", args, tied)
}

fn program_for(sandboxed: bool, program: &str, args: &[String], tied: bool) -> Command {
    let mut command = if sandboxed {
        let mut c = Command::new("flatpak-spawn");
        c.arg("--host");
        if tied {
            // The host's own LANGUAGE would translate the messages we parse; an empty one
            // is unset.
            c.args([
                "--watch-bus",
                &format!("--env=LC_ALL={LOCALE}"),
                "--env=LANGUAGE=",
            ]);
        }
        c.arg(program);
        c
    } else {
        Command::new(program)
    };
    command.args(args);
    if tied {
        command.env("LC_ALL", LOCALE).env_remove("LANGUAGE");
    }
    command
}

pub(crate) fn scope_flag(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "--user",
        Scope::System => "--system",
    }
}

fn argv(op: &Op) -> Vec<String> {
    match op {
        Op::Install {
            remote,
            id,
            branch,
            scope,
        } => {
            vec![
                "install".into(),
                "-y".into(),
                scope_flag(*scope).into(),
                "--".into(),
                remote.clone(),
                format!("{id}//{branch}"),
            ]
        }
        Op::InstallRuntime {
            remote,
            id,
            arch,
            branch,
            scope,
        } => {
            vec![
                "install".into(),
                "-y".into(),
                scope_flag(*scope).into(),
                "--".into(),
                remote.clone(),
                format!("runtime/{id}/{arch}/{branch}"),
            ]
        }
        Op::Update { ids, scope } => {
            let mut args = vec!["update".to_string(), "-y".into(), scope_flag(*scope).into()];
            if !ids.is_empty() {
                args.push("--".into());
                args.extend(ids.iter().cloned());
            }
            args
        }
        Op::InstallRef { file, scope, .. } => {
            vec![
                "install".into(),
                "-y".into(),
                scope_flag(*scope).into(),
                "--from".into(),
                file.to_string_lossy().into_owned(),
            ]
        }
        Op::InstallBundle { file, scope, .. } => {
            vec![
                "install".into(),
                "-y".into(),
                scope_flag(*scope).into(),
                "--bundle".into(),
                file.to_string_lossy().into_owned(),
            ]
        }
        Op::Reinstall {
            remote,
            id,
            branch,
            scope,
        } => {
            vec![
                "install".into(),
                "-y".into(),
                "--reinstall".into(),
                scope_flag(*scope).into(),
                "--".into(),
                remote.clone(),
                format!("{id}//{branch}"),
            ]
        }
        Op::Uninstall {
            id,
            branch,
            scope,
            delete_data,
        } => {
            let mut args = vec![
                "uninstall".to_string(),
                "-y".into(),
                scope_flag(*scope).into(),
            ];
            if *delete_data {
                args.push("--delete-data".into());
            }
            args.extend(["--".into(), format!("{id}//{branch}")]);
            args
        }
        // Not `--noninteractive`: that one prints nothing, and the progress is parsed from the
        // lines `-y` leaves.
        Op::Preinstall { .. } => vec!["preinstall".into(), "-y".into(), "--system".into()],
        Op::RemoteAdd {
            name,
            source,
            scope,
        } => vec![
            "remote-add".into(),
            "--if-not-exists".into(),
            scope_flag(*scope).into(),
            "--".into(),
            name.clone(),
            source.clone(),
        ],
        // The first step of a removal with installed refs; [`delete_remote`] is the second.
        Op::RemoteDelete { scope, refs, .. } if !refs.is_empty() => {
            let mut args = vec![
                "uninstall".to_string(),
                "-y".into(),
                scope_flag(*scope).into(),
                "--".into(),
            ];
            args.extend(refs.iter().cloned());
            args
        }
        Op::RemoteDelete { name, scope, .. } => delete_remote(name, *scope),
        Op::RemoteEnable {
            name,
            scope,
            enable,
        } => vec![
            "remote-modify".into(),
            scope_flag(*scope).into(),
            if *enable { "--enable" } else { "--disable" }.into(),
            "--".into(),
            name.clone(),
        ],
        Op::SystemUpdate { .. }
        | Op::SystemVacuum { .. }
        | Op::SystemFollow
        | Op::SystemFeature { .. }
        | Op::RpmOstreeUpgrade => {
            unreachable!("system operations do not run flatpak")
        }
        Op::FirmwareInstall { .. }
        | Op::FirmwareVerify { .. }
        | Op::FirmwareActivate { .. }
        | Op::FirmwareUnlock { .. }
        | Op::FirmwareRemoteEnable { .. }
        | Op::FirmwareRefresh { .. }
        | Op::FirmwareClearResults { .. } => unreachable!("firmware operations do not run flatpak"),
    }
}

fn delete_remote(name: &str, scope: Scope) -> Vec<String> {
    vec![
        "remote-delete".into(),
        scope_flag(scope).into(),
        "--".into(),
        name.into(),
    ]
}

/// Whether the `scope` installation still has the remote `name`. An installation that cannot
/// be read counts as having it, so `flatpak` has the last word.
fn has_remote(scope: Scope, name: &str) -> bool {
    installations()
        .iter()
        .find(|i| i.scope == scope)
        .and_then(|i| crate::install::remotes(i).ok())
        .is_none_or(|remotes| remotes.iter().any(|r| r.name == name))
}

pub(crate) fn spawn_error(e: std::io::Error) -> Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        Error::Flatpak(crate::fl!("core-flatpak-not-found"))
    } else {
        Error::Io(e)
    }
}

/// Forwards each output line of `reader` as an [`Event`] until EOF.
pub(crate) fn pump(reader: impl Read, events: Sender<Event>) {
    for line in BufReader::new(reader).split(b'\n').map_while(|l| l.ok()) {
        let line = String::from_utf8_lossy(&line);
        if line.trim().is_empty() {
            continue;
        }
        if events.send(parse_line(&line)).is_err() {
            break;
        }
    }
}

/// Starts `op`: a `flatpak` or `rpm-ostree` process, or for the other system operations a
/// thread talking to systemd-sysupdated.
pub fn spawn(op: &Op) -> Result<Running> {
    match op {
        Op::SystemUpdate { .. }
        | Op::SystemVacuum { .. }
        | Op::SystemFollow
        | Op::SystemFeature { .. } => {
            let client = Client::system()?
                .ok_or_else(|| Error::SysUpdate(crate::fl!("core-sysupdate-unavailable")))?;
            Ok(spawn_system(client, op))
        }
        Op::RpmOstreeUpgrade => {
            // The daemon turns an upgrade away while it checks for one.
            let _checks = rpmostree::hold_checks();
            let (child, events) = rpmostree::start(host_tool("rpm-ostree", &["upgrade"]))?;
            Ok(process(child, events, Tool::RpmOstree, None))
        }
        _ if op.is_firmware() => {
            let client = fwupd::Client::system()?
                .ok_or_else(|| Error::Firmware(crate::fl!("core-firmware-unavailable")))?;
            Ok(spawn_firmware(client, op))
        }
        _ => spawn_flatpak(op),
    }
}

/// Runs a firmware operation on its own thread; its events arrive through the [`Running`].
pub(crate) fn spawn_firmware(client: fwupd::Client, op: &Op) -> Running {
    let (tx, events) = channel();
    let shared = Arc::new(Shared::new(Backend::FirmwareJob));
    let op = op.clone();
    let worker = shared.clone();
    thread::spawn(move || {
        let result = fwupd::run(&client, &op, &tx, &worker.cancelled, &|| worker.commit());
        let _ = tx.send(Event::Finished(result));
    });
    Running {
        events,
        shared,
        then: None,
        last_error: None,
        finished: false,
    }
}

/// Runs a system operation on its own thread; its events arrive through the [`Running`].
pub(crate) fn spawn_system(client: Client, op: &Op) -> Running {
    let (tx, events) = channel();
    let shared = Arc::new(Shared::new(Backend::SystemJob));
    // Vacuum and feature changes are single D-Bus calls with no cancel path; an update has
    // one up to its install.
    if !matches!(op, Op::SystemUpdate { .. } | Op::SystemFollow) {
        shared.phase.store(COMMITTED, Ordering::SeqCst);
    }
    let op = op.clone();
    let worker = shared.clone();
    thread::spawn(move || {
        let result = sysupdate::run(&client, &op, &tx, &worker.cancelled, &|| worker.commit());
        let _ = tx.send(Event::Finished(result));
    });
    Running {
        events,
        shared,
        then: None,
        last_error: None,
        finished: false,
    }
}

fn spawn_flatpak(op: &Op) -> Result<Running> {
    let then: Option<Then> = match op {
        Op::RemoteDelete { name, scope, refs } if !refs.is_empty() => {
            let (name, scope) = (name.clone(), *scope);
            // flatpak itself deletes a `*-origin` remote along with its last ref.
            Some(Box::new(move || {
                has_remote(scope, &name)
                    .then(|| flatpak_command(&delete_remote(&name, scope), true))
            }))
        }
        _ => None,
    };
    run(flatpak_command(&argv(op), true), then).map_err(spawn_error)
}

/// Starts `command` with its output turned into events.
fn start(mut command: Command) -> std::io::Result<(Child, Receiver<Event>)> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (tx, events) = channel();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        thread::spawn(move || pump(stdout, tx));
    }
    if let Some(stderr) = child.stderr.take() {
        thread::spawn(move || pump(stderr, tx));
    }
    Ok((child, events))
}

fn run(command: Command, then: Option<Then>) -> std::io::Result<Running> {
    let (child, events) = start(command)?;
    Ok(process(child, events, Tool::Flatpak, then))
}

fn process(child: Child, events: Receiver<Event>, tool: Tool, then: Option<Then>) -> Running {
    Running {
        events,
        shared: Arc::new(Shared::new(Backend::Process(Mutex::new(child), tool))),
        then,
        last_error: None,
        finished: false,
    }
}

const VERBS: [&str; 3] = ["Installing", "Updating", "Uninstalling"];

/// Classifies one line of non-tty `flatpak` output (see `app/flatpak-cli-transaction.c`):
/// `Installing 2/3…`, `Installing 2/3… ████▌     45%  1.2 MB/s`, or anything else.
fn parse_line(line: &str) -> Event {
    let line = line.trim_end();
    let Some(verb) = VERBS.iter().find(|v| line.starts_with(**v)) else {
        return Event::Log(line.to_string());
    };
    let Some((label, rest)) = line
        .split_once('…')
        .map(|(head, rest)| (&line[..head.len() + '…'.len_utf8()], rest))
    else {
        return Event::Log(line.to_string());
    };
    let counts = &label[verb.len()..label.len() - '…'.len_utf8()];
    let (index, total) = match counts.trim().split_once('/') {
        Some((i, t)) => match (i.parse(), t.parse()) {
            (Ok(i), Ok(t)) => (i, t),
            _ => return Event::Log(line.to_string()),
        },
        None if counts.is_empty() => (1, 1),
        None => return Event::Log(line.to_string()),
    };
    if rest.is_empty() {
        return Event::Step {
            index,
            total,
            label: label.to_string(),
        };
    }
    parse_progress(rest).unwrap_or_else(|| Event::Log(line.to_string()))
}

/// `" ████▌     45%  1.2 MB/s"`: a bar of block glyphs and spaces, `%3d%%`, optional speed.
fn parse_progress(rest: &str) -> Option<Event> {
    const BAR: &str = " █▏▎▍▌▋▊▉";
    let (before, after) = rest.split_once('%')?;
    let digits = before.bytes().rev().take_while(u8::is_ascii_digit).count();
    let (bar, percent) = before.split_at(before.len() - digits);
    if digits == 0 || !bar.starts_with(' ') || !bar.chars().all(|c| BAR.contains(c)) {
        return None;
    }
    let speed = after
        .strip_prefix("  ")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if !after.is_empty() && speed.is_none() {
        return None;
    }
    // g_format_size puts a no-break space between number and unit.
    Some(Event::Progress {
        percent: percent.parse::<u32>().ok()?.min(100) as u8,
        speed: speed.map(|s| s.replace('\u{a0}', " ")),
    })
}

/// The message of an `error: ...` / `Error: ...` line.
fn error_message(line: &str) -> Option<&str> {
    line.strip_prefix("error: ")
        .or_else(|| line.strip_prefix("Error: "))
}

/// The error of a failed `flatpak` call: its last `error:` line, else all of stderr.
pub(crate) fn failure(stderr: &[u8]) -> Error {
    Error::Flatpak(failure_message(stderr))
}

/// The last `error:` line of a failed command, else all of its stderr.
pub(crate) fn failure_message(stderr: &[u8]) -> String {
    let stderr = String::from_utf8_lossy(stderr);
    let message = stderr
        .lines()
        .rev()
        .find_map(error_message)
        .unwrap_or_else(|| stderr.trim());
    message.to_string()
}

/// Refs with pending updates across both scopes
/// (`flatpak remote-ls --updates --<scope> --columns=...`).
///
/// For a ref from an OCI remote, `remote-ls` compares the remote's image digest with the
/// checksum of the commit flatpak built from that image, which never match: the ref would
/// stay "updatable" forever, while `flatpak update` finds nothing to do. Such a row is
/// dropped when the deployed commit's `xa.alt-id` is that same digest.
///
/// An installation that fails (a broken remote, say) does not hide the other's updates:
/// the error is returned only when no installation could be checked.
pub fn updates() -> Result<Vec<Update>> {
    let mut all = Vec::new();
    let mut first_error = None;
    let mut checked = false;
    for installation in installations() {
        match installation_updates(&installation) {
            Ok(updates) => {
                checked = true;
                all.extend(updates);
            }
            Err(e) => {
                log::warn!(
                    "checking the {:?} installation for updates: {e}",
                    installation.scope
                );
                first_error.get_or_insert(e);
            }
        }
    }
    match first_error {
        Some(e) if !checked => Err(e),
        _ => Ok(all),
    }
}

/// The pending updates of one installation.
fn installation_updates(installation: &crate::Installation) -> Result<Vec<Update>> {
    let args: Vec<String> = [
        "remote-ls",
        "--updates",
        scope_flag(installation.scope),
        "--columns=ref,origin,download-size,commit",
    ]
    .map(String::from)
    .into();
    let output = flatpak_command(&args, true)
        .stdin(Stdio::null())
        .output()
        .map_err(spawn_error)?;
    if !output.status.success() {
        return Err(failure(&output.stderr));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(stdout
        .lines()
        .filter_map(|line| parse_update(line, installation.scope))
        .filter(|(u, commit)| !deployed_digest(installation, u, commit))
        .map(|(u, _)| u)
        .collect())
}

/// Whether the deployed commit of `u` was built from the OCI image `commit` names
/// (`remote-ls` prints a prefix of the digest).
fn deployed_digest(installation: &crate::Installation, u: &Update, commit: &str) -> bool {
    !commit.is_empty()
        && crate::install::deployed_alt_id(installation, u.kind, &u.id, &u.arch, &u.branch)
            .is_some_and(|alt| alt.starts_with(commit))
}

/// Downloads fresh appstream data for every remote of every installation
/// (`flatpak update --appstream --<scope>`), so new remotes and new apps reach the
/// catalog. Returns the first failure after trying all installations.
pub fn refresh_appstream() -> Result<()> {
    let mut first_error = None;
    for installation in installations() {
        let args: Vec<String> = ["update", "--appstream", scope_flag(installation.scope)]
            .map(String::from)
            .into();
        let output = flatpak_command(&args, true)
            .stdin(Stdio::null())
            .output()
            .map_err(spawn_error)?;
        if !output.status.success() && first_error.is_none() {
            first_error = Some(failure(&output.stderr));
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// The `metadata` of the newest commit of `flatpak_ref` (`app/<id>/<arch>/<branch>`) in
/// `remote`: what an update would install (`flatpak remote-info --show-metadata`).
pub fn remote_metadata(scope: Scope, remote: &str, flatpak_ref: &str) -> Result<String> {
    let args: Vec<String> = [
        "remote-info",
        "--show-metadata",
        scope_flag(scope),
        remote,
        flatpak_ref,
    ]
    .map(String::from)
    .into();
    let output = flatpak_command(&args, true)
        .stdin(Stdio::null())
        .output()
        .map_err(spawn_error)?;
    if !output.status.success() {
        return Err(failure(&output.stderr));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// One tab-separated `ref  origin  download-size  commit` row of `remote-ls`, with the
/// (abbreviated) remote commit.
fn parse_update(line: &str, scope: Scope) -> Option<(Update, &str)> {
    let mut columns = line.split('\t');
    let mut parts = columns.next()?.trim().split('/');
    let kind = match parts.next()? {
        "app" => RefKind::App,
        "runtime" => RefKind::Runtime,
        _ => return None,
    };
    let (id, arch, branch) = (parts.next()?, parts.next()?, parts.next()?);
    let remote = columns.next()?.trim();
    let download_size = columns.next().and_then(crate::size::parse_display);
    let commit = columns.next().unwrap_or_default().trim();
    let update = Update {
        scope,
        kind,
        id: id.to_string(),
        arch: arch.to_string(),
        branch: branch.to_string(),
        remote: remote.to_string(),
        download_size,
    };
    Some((update, commit))
}

/// How long a launched app is watched for an early failure (missing runtime, broken app).
const LAUNCH_GRACE: Duration = Duration::from_secs(2);

/// Starts an installed app detached (`flatpak run <id>`). Blocks for up to [`LAUNCH_GRACE`]:
/// a `flatpak run` that fails within it is reported with its error.
pub fn launch(id: &str, scope: Scope) -> Result<()> {
    let args = [
        "run".to_string(),
        scope_flag(scope).to_string(),
        "--".to_string(),
        id.to_string(),
    ];
    start_detached(flatpak_command(&args, false)).map_err(|e| match e {
        Detached::Spawn(e) => spawn_error(e),
        Detached::Exited(stderr) => failure(&stderr),
    })
}

/// Why [`start_detached`] gave up.
pub(crate) enum Detached {
    /// The program could not be started.
    Spawn(std::io::Error),
    /// It exited with an error within the grace period; what it wrote to stderr.
    Exited(Vec<u8>),
}

/// Starts `command` detached from our stdio, waiting up to [`LAUNCH_GRACE`] for an early
/// failure.
pub(crate) fn start_detached(mut command: Command) -> Result<(), Detached> {
    // A file rather than a pipe: the program outlives us, and writing to a pipe nobody reads
    // any more raises SIGPIPE. Without one its stderr is dropped, which beats not starting it.
    let mut log = unlinked_file().ok();
    let stderr = log
        .as_ref()
        .and_then(|file| file.try_clone().ok())
        .map_or_else(Stdio::null, Stdio::from);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .map_err(Detached::Spawn)?;
    let deadline = Instant::now() + LAUNCH_GRACE;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().map_err(Detached::Spawn)? {
            if status.success() {
                return Ok(());
            }
            let mut stderr = Vec::new();
            if let Some(file) = &mut log
                && file.seek(SeekFrom::Start(0)).is_ok()
            {
                file.read_to_end(&mut stderr).ok();
            }
            return Err(Detached::Exited(stderr));
        }
        thread::sleep(Duration::from_millis(100));
    }
    // Still running: reap it when it exits.
    thread::spawn(move || child.wait());
    Ok(())
}

/// An empty file with no name left, gone once every handle on it is closed. In the cache
/// directory, on disk, as a program may write to it for as long as it runs.
fn unlinked_file() -> std::io::Result<File> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = cache_dir();
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!(
        "stderr-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    // Left behind by an earlier process of the same pid that died before unlinking it.
    fs::remove_file(&path).ok();
    let file = File::options()
        .read(true)
        .append(true)
        .create_new(true)
        .open(&path)?;
    fs::remove_file(&path)?;
    Ok(file)
}

/// Whether the `flatpak` binary is reachable (on the host when sandboxed).
pub fn available() -> bool {
    flatpak_command(&["--version".to_string()], true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(index: u32, total: u32, label: &str) -> Event {
        Event::Step {
            index,
            total,
            label: label.to_string(),
        }
    }

    #[test]
    fn parses_steps() {
        assert_eq!(parse_line("Installing…"), step(1, 1, "Installing…"));
        assert_eq!(parse_line("Installing 2/3…"), step(2, 3, "Installing 2/3…"));
        assert_eq!(parse_line("Updating 1/12…"), step(1, 12, "Updating 1/12…"));
        assert_eq!(parse_line("Uninstalling…"), step(1, 1, "Uninstalling…"));
    }

    #[test]
    fn parses_progress() {
        assert_eq!(
            parse_line("Installing 2/3… ████████▌           42%"),
            Event::Progress {
                percent: 42,
                speed: None
            }
        );
        assert_eq!(
            parse_line("Installing… ████████████████████ 100%  1.2 MB/s"),
            Event::Progress {
                percent: 100,
                speed: Some("1.2 MB/s".into())
            }
        );
        assert_eq!(
            parse_line("Updating 1/2… ▏                    5%  356.4 kB/s  12 seconds"),
            Event::Progress {
                percent: 5,
                speed: Some("356.4 kB/s  12 seconds".into())
            }
        );
        assert_eq!(
            parse_line("Uninstalling… ▉                     0%"),
            Event::Progress {
                percent: 0,
                speed: None
            }
        );
    }

    /// `LC_ALL=C.UTF-8 flatpak install -y --user flathub io.github.fragglet.sdl_sopwith | cat`
    /// (flatpak 1.18.6), captured verbatim.
    #[test]
    fn real_install_output() {
        let text = include_str!("../tests/fixtures/install-user-flathub.txt");
        let events: Vec<Event> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(parse_line)
            .collect();
        let steps: Vec<_> = events
            .iter()
            .filter(|e| matches!(e, Event::Step { .. }))
            .collect();
        assert_eq!(steps, [&step(1, 1, "Installing…")]);
        let percents: Vec<u8> = events
            .iter()
            .filter_map(|e| match e {
                Event::Progress { percent, .. } => Some(*percent),
                _ => None,
            })
            .collect();
        assert_eq!(percents, [0, 0, 11, 21, 74, 100]);
        // The speed has no non-breaking space left in it.
        assert!(events.contains(&Event::Progress {
            percent: 100,
            speed: Some("125.0 kB/s".into())
        }));
        // Nothing but the preamble and the footer is left as a log line.
        let logs: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                Event::Log(l) => Some(l.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(logs.last(), Some(&"Installation complete."));
        assert!(
            logs.iter()
                .all(|l| !l.contains('%') || !l.contains('…') || l.starts_with("Looking"))
        );
    }

    /// Two refs in one command: `Installing 1/2…`, then `Installing 2/2…`, each with its bar.
    #[test]
    fn real_install_output_with_two_refs() {
        let text = include_str!("../tests/fixtures/install-user-two-refs.txt");
        let events: Vec<Event> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(parse_line)
            .collect();
        let steps: Vec<&Event> = events
            .iter()
            .filter(|e| matches!(e, Event::Step { .. }))
            .collect();
        assert_eq!(
            steps,
            [
                &step(1, 2, "Installing 1/2…"),
                &step(2, 2, "Installing 2/2…")
            ]
        );
        let progress = events
            .iter()
            .filter(|e| matches!(e, Event::Progress { .. }))
            .count();
        assert_eq!(progress, 7);
        assert!(events.contains(&Event::Progress {
            percent: 29,
            speed: None
        }));
    }

    /// `flatpak install -y --user --bundle --no-deps <file>` (flatpak 1.18.6): a bundle is
    /// local, so one `Installing…` step and no bars.
    #[test]
    fn real_bundle_install_output() {
        let text = include_str!("../tests/fixtures/install-user-bundle.txt");
        let events: Vec<Event> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(parse_line)
            .collect();
        let steps: Vec<_> = events
            .iter()
            .filter(|e| matches!(e, Event::Step { .. }))
            .collect();
        assert_eq!(steps, [&step(1, 1, "Installing…")]);
        assert!(!events.iter().any(|e| matches!(e, Event::Progress { .. })));
        assert_eq!(
            events.last(),
            Some(&Event::Log("Installation complete.".into()))
        );
    }

    /// `flatpak update -y --user <id>`: `Updating…`, bars, then `Updates complete.`.
    #[test]
    fn real_update_output() {
        let text = include_str!("../tests/fixtures/update-user.txt");
        let events: Vec<Event> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(parse_line)
            .collect();
        assert!(events.contains(&step(1, 1, "Updating…")));
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::Progress { percent: 100, .. }))
                .count(),
            2
        );
        assert_eq!(events.last(), Some(&Event::Log("Updates complete.".into())));
        // The `remote-ls --updates` row of the same ref, in the user installation.
        let (u, _) = parse_update(
            "app/io.github.fragglet.sdl_sopwith/x86_64/stable\tflathub\t145.9\u{a0}kB\t1a2b3c4d5e6f",
            Scope::User,
        )
        .unwrap();
        assert_eq!(
            (u.id.as_str(), u.branch.as_str(), u.download_size),
            ("io.github.fragglet.sdl_sopwith", "stable", Some(145_900))
        );
    }

    #[test]
    fn other_lines_are_logs() {
        for line in [
            "Looking for matches…",
            "Installing the thing at 50% off",
            "Installing org.x.App… 50%",
            "Warning: org.x.App already installed",
            "error: Failed to install org.x.App: boom",
        ] {
            assert_eq!(parse_line(line), Event::Log(line.to_string()), "{line}");
        }
    }

    #[test]
    fn error_lines() {
        assert_eq!(
            error_message("error: Failed to install org.x.App: boom"),
            Some("Failed to install org.x.App: boom")
        );
        assert_eq!(
            error_message("Error: Not enough disk space"),
            Some("Not enough disk space")
        );
        assert_eq!(error_message("Installing…"), None);
    }

    #[test]
    fn builds_argv() {
        let install = Op::Install {
            remote: "flathub".into(),
            id: "org.gimp.GIMP".into(),
            branch: "stable".into(),
            scope: Scope::User,
        };
        assert_eq!(
            argv(&install),
            [
                "install",
                "-y",
                "--user",
                "--",
                "flathub",
                "org.gimp.GIMP//stable"
            ]
        );
        let from = Op::InstallRef {
            file: "/tmp/gimp.flatpakref".into(),
            id: "org.gimp.GIMP".into(),
            scope: Scope::User,
        };
        assert_eq!(
            argv(&from),
            ["install", "-y", "--user", "--from", "/tmp/gimp.flatpakref"]
        );
        let bundle = Op::InstallBundle {
            file: "/tmp/orf.flatpak".into(),
            id: "io.github.m0rf30.orf".into(),
            scope: Scope::System,
        };
        assert_eq!(
            argv(&bundle),
            ["install", "-y", "--system", "--bundle", "/tmp/orf.flatpak"]
        );
        let reinstall = Op::Reinstall {
            remote: "flathub".into(),
            id: "io.github.m0rf30.orf".into(),
            branch: "stable".into(),
            scope: Scope::System,
        };
        assert_eq!(
            argv(&reinstall),
            [
                "install",
                "-y",
                "--reinstall",
                "--system",
                "--",
                "flathub",
                "io.github.m0rf30.orf//stable"
            ]
        );
        let addon = Op::InstallRuntime {
            remote: "flathub".into(),
            id: "org.gimp.GIMP.Plugin.X".into(),
            arch: "x86_64".into(),
            branch: "3".into(),
            scope: Scope::System,
        };
        assert_eq!(
            argv(&addon),
            [
                "install",
                "-y",
                "--system",
                "--",
                "flathub",
                "runtime/org.gimp.GIMP.Plugin.X/x86_64/3"
            ]
        );
        assert_eq!(
            argv(&Op::Update {
                ids: vec![],
                scope: Scope::System
            }),
            ["update", "-y", "--system"]
        );
        assert_eq!(
            argv(&Op::Update {
                ids: vec!["a".into(), "b".into()],
                scope: Scope::User
            }),
            ["update", "-y", "--user", "--", "a", "b"]
        );
        let preinstall = Op::Preinstall {
            refs: vec!["org.x.App//stable".into()],
        };
        assert_eq!(argv(&preinstall), ["preinstall", "-y", "--system"]);
        assert!(preinstall.touches(&RefKey::new(Scope::System, "org.x.App", "stable")));
        assert!(!preinstall.touches(&RefKey::new(Scope::System, "org.x.App", "beta")));
        assert!(!preinstall.touches(&RefKey::new(Scope::User, "org.x.App", "stable")));
        let mut uninstall = Op::Uninstall {
            id: "org.x.App".into(),
            branch: "beta".into(),
            scope: Scope::System,
            delete_data: false,
        };
        assert_eq!(
            argv(&uninstall),
            ["uninstall", "-y", "--system", "--", "org.x.App//beta"]
        );
        if let Op::Uninstall { delete_data, .. } = &mut uninstall {
            *delete_data = true;
        }
        assert_eq!(
            argv(&uninstall),
            [
                "uninstall",
                "-y",
                "--system",
                "--delete-data",
                "--",
                "org.x.App//beta"
            ]
        );
    }

    #[test]
    fn remote_argv_and_names() {
        let add = Op::RemoteAdd {
            name: "flathub".into(),
            source: FLATHUB_REPO.into(),
            scope: Scope::User,
        };
        assert_eq!(
            argv(&add),
            [
                "remote-add",
                "--if-not-exists",
                "--user",
                "--",
                "flathub",
                FLATHUB_REPO
            ]
        );
        let delete = |refs: &[&str]| Op::RemoteDelete {
            name: "m0rf30".into(),
            scope: Scope::System,
            refs: refs.iter().map(|r| r.to_string()).collect(),
        };
        let remote_delete = ["remote-delete", "--system", "--", "m0rf30"];
        assert_eq!(argv(&delete(&[])), remote_delete);
        // With something installed from it, that goes first, then the same remote-delete.
        assert_eq!(
            argv(&delete(&[
                "app/org.x.App/x86_64/stable",
                "runtime/org.x.Platform/x86_64/1"
            ])),
            [
                "uninstall",
                "-y",
                "--system",
                "--",
                "app/org.x.App/x86_64/stable",
                "runtime/org.x.Platform/x86_64/1"
            ]
        );
        assert_eq!(delete_remote("m0rf30", Scope::System), remote_delete);
        let disable = Op::RemoteEnable {
            name: "m0rf30".into(),
            scope: Scope::User,
            enable: false,
        };
        assert_eq!(
            argv(&disable),
            ["remote-modify", "--user", "--disable", "--", "m0rf30"]
        );

        assert_eq!(
            remote_name_from_source("https://m0rf30.github.io/flatpak/m0rf30.flatpakrepo"),
            Some("m0rf30".to_string())
        );
        assert_eq!(remote_name_from_source("/tmp/x.flatpakref"), None);
        assert!(valid_remote_name("gnome-nightly"));
        assert!(!valid_remote_name("-x"));
        assert!(!valid_remote_name("a b"));
        assert!(!valid_remote_name(""));
    }

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_second_step_runs_only_after_the_first_succeeds() {
        let events = |first: &str| {
            let then: Then = Box::new(|| Some(sh("echo second")));
            run(sh(first), Some(then)).unwrap().collect::<Vec<_>>()
        };
        assert_eq!(
            events("echo first"),
            [
                Event::Log("first".into()),
                Event::Log("second".into()),
                Event::Finished(Ok(()))
            ]
        );
        assert_eq!(
            events("echo 'error: boom' >&2; exit 1"),
            [
                Event::Log("error: boom".into()),
                Event::Finished(Err("boom".into()))
            ]
        );
    }

    /// Killing `rpm-ostree` would leave its transaction running in the daemon.
    #[test]
    fn cancelling_rpm_ostree_interrupts_it_and_waits_for_its_end() {
        let marker = std::env::temp_dir().join(format!("emporio-int-{}", std::process::id()));
        fs::remove_file(&marker).ok();
        let script = format!(
            "trap 'sleep 0.3; echo end > {}; exit 1' INT; echo ready; while :; do sleep 0.05; done",
            marker.display()
        );
        let (child, events) = rpmostree::start(sh(&script)).unwrap();
        let mut running = process(child, events, Tool::RpmOstree, None);
        let ready = Event::Log("ready".into());
        assert!(running.by_ref().any(|e| e == ready));
        let canceller = running.canceller();
        assert!(canceller.cancel() && canceller.cancel());
        assert_eq!(
            running.last(),
            Some(Event::Finished(Err("Cancelled".into())))
        );
        assert_eq!(fs::read_to_string(&marker).unwrap(), "end\n");
        fs::remove_file(&marker).ok();
    }

    #[test]
    fn a_refused_upgrade_says_so() {
        let refused =
            "echo 'error: rpmostreed OS operation Upgrade not allowed for user' >&2; exit 1";
        let (child, events) = rpmostree::start(sh(refused)).unwrap();
        assert_eq!(
            process(child, events, Tool::RpmOstree, None).last(),
            Some(Event::Finished(Err(crate::fl!(
                "core-sysupdate-not-authorized"
            ))))
        );
    }

    #[test]
    fn a_launch_that_fails_early_reports_its_stderr() {
        let Err(Detached::Exited(stderr)) = start_detached(sh("echo 'error: boom' >&2; exit 1"))
        else {
            panic!("the failure went unnoticed");
        };
        assert_eq!(stderr, b"error: boom\n");
    }

    #[test]
    fn sandbox_runs_flatpak_on_the_host() {
        let args = ["install".to_string(), "-y".to_string()];
        let words = |c: &Command| {
            std::iter::once(c.get_program())
                .chain(c.get_args())
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let tied = command_for(true, &args, true);
        assert_eq!(
            words(&tied),
            [
                "flatpak-spawn",
                "--host",
                "--watch-bus",
                "--env=LC_ALL=C.UTF-8",
                "--env=LANGUAGE=",
                "flatpak",
                "install",
                "-y"
            ]
        );
        // A launched app must outlive us, in the user's own language.
        let launched = command_for(true, &args, false);
        assert_eq!(
            words(&launched),
            ["flatpak-spawn", "--host", "flatpak", "install", "-y"]
        );
        assert_eq!(command_for(false, &args, false).get_envs().count(), 0);
        assert_eq!(
            words(&command_for(false, &args, true)),
            ["flatpak", "install", "-y"]
        );
    }

    #[test]
    fn a_job_touches_its_ref_and_not_every_copy_of_the_id() {
        let id = "org.x.App";
        let install = |scope, branch: &str| Op::Install {
            remote: "flathub".into(),
            id: id.into(),
            branch: branch.into(),
            scope,
        };
        let user_stable = RefKey::new(Scope::User, id, "stable");
        let system_stable = RefKey::new(Scope::System, id, "stable");
        let user_beta = RefKey::new(Scope::User, id, "beta");
        let job = install(Scope::User, "stable");
        assert!(job.touches(&user_stable));
        assert!(!job.touches(&system_stable));
        assert!(!job.touches(&user_beta));
        assert!(job.touches(&RefKey::any(id)));
        assert!(!job.touches(&RefKey::any("org.y.Other")));

        // An update names the branch, or none (then it is every branch in its installation).
        let update = Op::update_ref(id, "beta", Scope::System);
        assert!(update.touches(&RefKey::new(Scope::System, id, "beta")));
        assert!(!update.touches(&system_stable));
        assert!(!update.touches(&user_beta));
        let by_id = Op::Update {
            ids: vec![id.into()],
            scope: Scope::System,
        };
        assert!(by_id.touches(&system_stable));
        assert!(!by_id.touches(&user_stable));
        // Update all decides by what is pending, not here.
        let all = Op::Update {
            ids: Vec::new(),
            scope: Scope::User,
        };
        assert!(!all.touches(&user_stable));

        // A file install does not say its branch.
        let file = Op::InstallBundle {
            file: "x.flatpak".into(),
            id: id.into(),
            scope: Scope::User,
        };
        assert!(file.touches(&user_beta));
        assert!(!file.touches(&system_stable));
        assert_eq!(
            argv(&update),
            ["update", "-y", "--system", "--", "org.x.App//beta"]
        );
        assert_eq!(split_update_id("org.x.App//beta"), (id, Some("beta")));
        assert_eq!(split_update_id(id), (id, None));
    }

    #[test]
    fn parses_update_rows() {
        let u = parse_update(
            "app/org.gimp.GIMP/x86_64/stable\tflathub\t12.3\u{a0}MB\tb685c91988f3",
            Scope::User,
        )
        .unwrap();
        assert_eq!(u.1, "b685c91988f3");
        let u = u.0;
        assert_eq!(
            (u.kind, u.id.as_str(), u.arch.as_str(), u.branch.as_str()),
            (RefKind::App, "org.gimp.GIMP", "x86_64", "stable")
        );
        assert_eq!(u.remote, "flathub");
        assert_eq!(u.download_size, Some(12_300_000));
        let r = parse_update(
            "runtime/org.gnome.Platform/x86_64/47\tflathub\t512 bytes",
            Scope::System,
        )
        .unwrap();
        assert_eq!(r.1, "");
        let r = r.0;
        assert_eq!(
            (r.kind, r.scope, r.download_size),
            (RefKind::Runtime, Scope::System, Some(512))
        );
        assert!(parse_update("garbage", Scope::User).is_none());
    }
}
