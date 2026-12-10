//! Install, update and uninstall through the `flatpak` CLI.
//!
//! Runs `flatpak <verb> -y --<scope> ...` with a C.UTF-8 locale (untranslated messages, but
//! the `…` and bar glyphs stay representable) and piped stdout; when stdout is not a tty,
//! `flatpak` prints each new operation as `Installing 2/3…` and each progress tick as its own
//! line ending in `NN%` (optionally followed by a speed), which we parse into [`Event`]s.
//! Inside a Flatpak sandbox the command goes through `flatpak-spawn --host`.
//!
//! The operations on the OS itself ([`Op::SystemUpdate`], [`Op::SystemVacuum`],
//! [`Op::SystemFeature`]) run through systemd-sysupdated instead (see [`crate::sysupdate`]) and
//! report the same [`Event`]s.

use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::install::installations;
use crate::sysupdate::{self, Client, Target};
use crate::{Error, RefKind, Result, Scope, Update};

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
    /// `flatpak remote-add --if-not-exists <name> <source>`: `source` is a `.flatpakrepo`
    /// URL or path.
    RemoteAdd {
        name: String,
        source: String,
        scope: Scope,
    },
    /// `flatpak remote-delete`; `force` also uninstalls what came from it.
    RemoteDelete {
        name: String,
        scope: Scope,
        force: bool,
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
    SystemUpdate {
        target: Target,
        version: Option<String>,
        download: bool,
        install: bool,
    },
    /// Deletes the old installed versions of `target` (`Vacuum`).
    SystemVacuum { target: Target },
    /// Enables or disables an optional feature of `target`; `None` resets it to the
    /// distribution's default.
    SystemFeature {
        target: Target,
        feature: String,
        enabled: Option<bool>,
    },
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
    /// Process exited; `Err` carries flatpak's `error:` line.
    Finished(std::result::Result<(), String>),
}

/// What runs the operation.
enum Backend {
    /// A `flatpak` process, killed to cancel.
    Process(Mutex<Child>),
    /// A thread driving a sysupdated job; it sees `cancelled` and cancels the job.
    SystemJob,
}

struct Shared {
    backend: Backend,
    cancelled: AtomicBool,
}

/// A running operation: a `flatpak` process or a systemd-sysupdate job. Iterating blocks for
/// the next event and ends after [`Event::Finished`].
pub struct Running {
    events: Receiver<Event>,
    shared: Arc<Shared>,
    last_error: Option<String>,
    finished: bool,
}

/// Cancels the operation from another thread: kills the process, or cancels the job.
#[derive(Clone)]
pub struct Canceller {
    shared: Arc<Shared>,
}

impl Canceller {
    pub fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::SeqCst);
        if let Backend::Process(child) = &self.shared.backend {
            // Already exited is fine: there is nothing left to kill.
            let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
    }
}

impl Running {
    pub fn canceller(&self) -> Canceller {
        Canceller {
            shared: self.shared.clone(),
        }
    }

    fn finish(&mut self) -> Event {
        self.finished = true;
        if self.shared.cancelled.load(Ordering::SeqCst) {
            return Event::Finished(Err("Cancelled".to_string()));
        }
        let child = match &self.shared.backend {
            Backend::Process(child) => child,
            // The thread sends its own `Finished`; getting here means it died without one.
            Backend::SystemJob => {
                return Event::Finished(Err(crate::fl!("core-sysupdate-lost")));
            }
        };
        let status = child.lock().unwrap_or_else(|e| e.into_inner()).wait();
        Event::Finished(match status {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(self
                .last_error
                .take()
                .unwrap_or_else(|| exit_message(status))),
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
            Err(_) => Some(self.finish()),
        }
    }
}

const LOCALE: &str = "C.UTF-8";

/// `flatpak <args>`, through `flatpak-spawn --host` inside a sandbox.
///
/// `tied` makes the host process die with this one (`--watch-bus`): right for transactions,
/// which a cancel or a quit must stop, wrong for an app we launch.
fn flatpak_command(args: &[String], tied: bool) -> Command {
    command_for(crate::install::sandboxed(), args, tied)
}

fn command_for(sandboxed: bool, args: &[String], tied: bool) -> Command {
    let mut command = if sandboxed {
        let mut c = Command::new("flatpak-spawn");
        c.arg("--host");
        if tied {
            c.arg("--watch-bus");
        }
        // The host's own LANGUAGE would translate the messages we parse; an empty one is unset.
        c.args([
            &format!("--env=LC_ALL={LOCALE}"),
            "--env=LANGUAGE=",
            "flatpak",
        ]);
        c
    } else {
        Command::new("flatpak")
    };
    command
        .args(args)
        .env("LC_ALL", LOCALE)
        .env_remove("LANGUAGE");
    command
}

fn scope_flag(scope: Scope) -> &'static str {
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
                remote.clone(),
                format!("runtime/{id}/{arch}/{branch}"),
            ]
        }
        Op::Update { ids, scope } => {
            let mut args = vec!["update".to_string(), "-y".into(), scope_flag(*scope).into()];
            args.extend(ids.iter().cloned());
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
                remote.clone(),
                format!("{id}//{branch}"),
            ]
        }
        Op::Uninstall { id, branch, scope } => {
            vec![
                "uninstall".into(),
                "-y".into(),
                scope_flag(*scope).into(),
                format!("{id}//{branch}"),
            ]
        }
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
        Op::RemoteDelete { name, scope, force } => {
            let mut args = vec!["remote-delete".to_string(), scope_flag(*scope).into()];
            if *force {
                args.push("--force".into());
            }
            args.extend(["--".into(), name.clone()]);
            args
        }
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
        Op::SystemUpdate { .. } | Op::SystemVacuum { .. } | Op::SystemFeature { .. } => {
            unreachable!("system operations do not run flatpak")
        }
    }
}

fn spawn_error(e: std::io::Error) -> Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        Error::Flatpak(crate::fl!("core-flatpak-not-found"))
    } else {
        Error::Io(e)
    }
}

/// Forwards each output line of `reader` as an [`Event`] until EOF.
fn pump(reader: impl Read, events: Sender<Event>) {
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

/// Starts `op`: a `flatpak` process, or for the system operations a thread talking to
/// systemd-sysupdated.
pub fn spawn(op: &Op) -> Result<Running> {
    match op {
        Op::SystemUpdate { .. } | Op::SystemVacuum { .. } | Op::SystemFeature { .. } => {
            let client = Client::system()?
                .ok_or_else(|| Error::SysUpdate(crate::fl!("core-sysupdate-unavailable")))?;
            Ok(spawn_system(client, op))
        }
        _ => spawn_flatpak(op),
    }
}

/// Runs a system operation on its own thread; its events arrive through the [`Running`].
pub(crate) fn spawn_system(client: Client, op: &Op) -> Running {
    let (tx, events) = channel();
    let shared = Arc::new(Shared {
        backend: Backend::SystemJob,
        cancelled: AtomicBool::new(false),
    });
    let op = op.clone();
    let worker = shared.clone();
    thread::spawn(move || {
        let result = sysupdate::run(&client, &op, &tx, &worker.cancelled);
        let _ = tx.send(Event::Finished(result));
    });
    Running {
        events,
        shared,
        last_error: None,
        finished: false,
    }
}

fn spawn_flatpak(op: &Op) -> Result<Running> {
    let mut child = flatpak_command(&argv(op), true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(spawn_error)?;
    let (tx, events) = channel();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        thread::spawn(move || pump(stdout, tx));
    }
    if let Some(stderr) = child.stderr.take() {
        thread::spawn(move || pump(stderr, tx));
    }
    Ok(Running {
        events,
        shared: Arc::new(Shared {
            backend: Backend::Process(Mutex::new(child)),
            cancelled: AtomicBool::new(false),
        }),
        last_error: None,
        finished: false,
    })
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
fn failure(stderr: &[u8]) -> Error {
    let stderr = String::from_utf8_lossy(stderr);
    let message = stderr
        .lines()
        .rev()
        .find_map(error_message)
        .unwrap_or_else(|| stderr.trim());
    Error::Flatpak(message.to_string())
}

/// Refs with pending updates across both scopes
/// (`flatpak remote-ls --updates --<scope> --columns=...`).
pub fn updates() -> Result<Vec<Update>> {
    let mut all = Vec::new();
    for installation in installations() {
        let args: Vec<String> = [
            "remote-ls",
            "--updates",
            scope_flag(installation.scope),
            "--columns=ref,origin,download-size",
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
        all.extend(
            stdout
                .lines()
                .filter_map(|line| parse_update(line, installation.scope)),
        );
    }
    Ok(all)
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

/// One tab-separated `ref  origin  download-size` row of `remote-ls`.
fn parse_update(line: &str, scope: Scope) -> Option<Update> {
    let mut columns = line.split('\t');
    let mut parts = columns.next()?.trim().split('/');
    let kind = match parts.next()? {
        "app" => RefKind::App,
        "runtime" => RefKind::Runtime,
        _ => return None,
    };
    let (id, arch, branch) = (parts.next()?, parts.next()?, parts.next()?);
    let remote = columns.next()?.trim();
    Some(Update {
        scope,
        kind,
        id: id.to_string(),
        arch: arch.to_string(),
        branch: branch.to_string(),
        remote: remote.to_string(),
        download_size: columns.next().and_then(parse_size),
    })
}

/// Parses `g_format_size` output (`1.2 MB`, `512 bytes`, `< 1 kB`) into bytes.
fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim().trim_start_matches('<').trim();
    let (number, unit) = text.split_once(char::is_whitespace)?;
    let unit = unit.trim();
    let scale: f64 = match unit {
        "byte" | "bytes" => 1.0,
        "kB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((number.parse::<f64>().ok()? * scale).round() as u64)
}

/// Starts an installed app detached (`flatpak run <id>`).
pub fn launch(id: &str, scope: Scope) -> Result<()> {
    let args = [
        "run".to_string(),
        scope_flag(scope).to_string(),
        id.to_string(),
    ];
    let mut child = flatpak_command(&args, false)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(spawn_error)?;
    // Reap it when the app exits.
    thread::spawn(move || child.wait());
    Ok(())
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
        let u = parse_update(
            "app/io.github.fragglet.sdl_sopwith/x86_64/stable\tflathub\t145.9\u{a0}kB",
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
            id: "io.github.m0rf30.Orf".into(),
            scope: Scope::System,
        };
        assert_eq!(
            argv(&bundle),
            ["install", "-y", "--system", "--bundle", "/tmp/orf.flatpak"]
        );
        let reinstall = Op::Reinstall {
            remote: "flathub".into(),
            id: "io.github.m0rf30.Orf".into(),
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
                "flathub",
                "io.github.m0rf30.Orf//stable"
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
            ["update", "-y", "--user", "a", "b"]
        );
        let uninstall = Op::Uninstall {
            id: "org.x.App".into(),
            branch: "beta".into(),
            scope: Scope::System,
        };
        assert_eq!(
            argv(&uninstall),
            ["uninstall", "-y", "--system", "org.x.App//beta"]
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
        let delete = Op::RemoteDelete {
            name: "m0rf30".into(),
            scope: Scope::System,
            force: true,
        };
        assert_eq!(
            argv(&delete),
            ["remote-delete", "--system", "--force", "--", "m0rf30"]
        );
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
        // A launched app must outlive us.
        let launched = command_for(true, &args, false);
        assert!(!words(&launched).contains(&"--watch-bus".to_string()));
        assert_eq!(
            words(&command_for(false, &args, true)),
            ["flatpak", "install", "-y"]
        );
    }

    #[test]
    fn parses_update_rows() {
        let u = parse_update(
            "app/org.gimp.GIMP/x86_64/stable\tflathub\t12.3\u{a0}MB",
            Scope::User,
        )
        .unwrap();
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
        assert_eq!(
            (r.kind, r.scope, r.download_size),
            (RefKind::Runtime, Scope::System, Some(512))
        );
        assert!(parse_update("garbage", Scope::User).is_none());
    }
}
