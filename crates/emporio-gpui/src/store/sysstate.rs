//! The operating system as systemd-sysupdate or rpm-ostree sees it: the host's versions,
//! features and update [`State`], sysupdate's other targets (system extensions, ...), and the
//! queue jobs that change them. Every read runs on the background executor.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use emporio_core::{
    Result,
    login::{self, Power},
    rpmostree,
    sysupdate::{
        self, Client, Feature, JobKind, OsRelease, Overview, RunningJob, State, Status, Target,
        TargetClass, Timer, VersionInfo,
    },
    transaction::Op,
};
use gpui::Context;

use super::{Job, JobState, Store, unix_now};
use crate::widgets::TagState;

/// Versions described on the System page, newest first.
const MAX_VERSIONS: usize = 24;

/// What updates the operating system.
#[derive(Clone, Debug)]
pub enum Host {
    /// systemd-sysupdate, as this target.
    Sysupdate(Target),
    RpmOstree,
}

/// The operating system and what is known about it.
#[derive(Clone, Debug)]
pub struct SystemState {
    pub os: OsRelease,
    pub host: Host,
    /// The version that is running, as `versions` names it.
    pub booted: Option<String>,
    pub status: Status,
    /// Newest first.
    pub versions: Vec<VersionInfo>,
    /// The list of versions comes from the disk: the server could not be asked.
    pub offline: bool,
    /// The server was not asked, as that needs an administrator: only the user's own check
    /// may prompt.
    pub needs_auth: bool,
    pub features: Vec<Feature>,
    pub timer: Option<Timer>,
    /// System extensions, configuration extensions, portable services, ... Filled in after
    /// the host, as each one asks the network.
    pub others: Vec<Component>,
    /// The icon file named by `LOGO=` in os-release, when the theme has it.
    pub logo: Option<PathBuf>,
    /// Downloads, installs and vacuums that sysupdated was running when this was read.
    pub running: Vec<RunningJob>,
}

/// A target other than the host.
#[derive(Clone, Debug)]
pub struct Component {
    pub target: Target,
    pub version: Option<String>,
    /// A newer version than `version`, once the network was asked.
    pub newer: Option<String>,
    /// `version` and `newer` are known.
    pub checked: bool,
}

/// What the tag of the operating system does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SystemAction {
    /// Download and install the newest version.
    Update(String),
    /// Install the downloaded version.
    Install(String),
    /// Reboot into the installed version.
    Restart(String),
    /// Download and install the current version again.
    Repair(String),
    /// Clear an interrupted download, then download and install the version again.
    Retry(String),
}

impl SystemAction {
    pub fn version(&self) -> &str {
        match self {
            SystemAction::Update(v)
            | SystemAction::Install(v)
            | SystemAction::Restart(v)
            | SystemAction::Repair(v)
            | SystemAction::Retry(v) => v,
        }
    }
}

/// Everything the store keeps about the operating system.
#[derive(Default)]
pub struct SystemSlot {
    pub state: Option<Arc<SystemState>>,
    /// Something updates the OS: the sidebar entry and the page exist.
    pub available: bool,
    pub loading: bool,
    pub error: Option<String>,
    /// A feature was changed; an update applies it.
    pub features_pending: bool,
    /// The restart banner was put away for this installed version.
    pub restart_later: Option<String>,
    generation: u64,
    started: Option<i64>,
    loaded: bool,
    /// A read has finished, whatever it found.
    read_once: bool,
    /// The last version a notification was sent for.
    notified: Option<String>,
    /// An update installed by us has not been announced as "restart to finish" yet.
    restart_notify: bool,
    /// The sysupdated job the last [`Op::SystemFollow`] was queued for.
    followed: Option<u64>,
    /// A job that could not be followed; it is not adopted again while it runs.
    unfollowable: Option<u64>,
}

impl SystemSlot {
    /// Known to have no OS updates (loaded, and nothing found); false while still loading.
    pub fn absent(&self) -> bool {
        self.read_once && !self.available
    }
}

pub enum Read {
    /// Neither systemd-sysupdate nor rpm-ostree updates this OS.
    Absent,
    Loaded(Box<SystemState>),
    Failed(String),
}

/// A job of sysupdated, whatever its target, or of rpm-ostree.
pub fn is_system_op(op: &Op) -> bool {
    matches!(
        op,
        Op::SystemUpdate { .. }
            | Op::SystemVacuum { .. }
            | Op::SystemFollow
            | Op::SystemFeature { .. }
            | Op::RpmOstreeUpgrade
    )
}

/// Whether `op` is known to change the host OS, not an extension or component. The jobs
/// sysupdated lists name no target, so a followed one is the host's only when the host is
/// the only target (`host_only`).
fn is_host_op(op: &Op, host_only: bool) -> bool {
    match op {
        Op::SystemUpdate { target, .. }
        | Op::SystemVacuum { target }
        | Op::SystemFeature { target, .. } => target.class == TargetClass::Host,
        Op::SystemFollow => host_only,
        Op::RpmOstreeUpgrade => true,
        _ => false,
    }
}

/// The last update of the host, if it failed and `action` still stands for it: not when it
/// installed another version than the one now on offer.
fn failed_update<'a>(jobs: &'a [Job], action: &SystemAction) -> Option<&'a Job> {
    let job = jobs.iter().rev().find(|j| {
        matches!(j.op, Op::SystemUpdate { .. } | Op::RpmOstreeUpgrade) && is_host_op(&j.op, false)
    })?;
    let other_version = matches!(
        &job.op,
        Op::SystemUpdate { version: Some(v), .. } if v != action.version()
    );
    (matches!(job.state, JobState::Failed(_)) && !other_version).then_some(job)
}

/// Whether the machine must not stop while `op` runs: it writes firmware or installs.
fn holds_power(op: &Op) -> bool {
    matches!(
        op,
        Op::FirmwareInstall { .. }
            | Op::FirmwareActivate { .. }
            | Op::FirmwareUnlock { .. }
            | Op::SystemUpdate { install: true, .. }
            | Op::SystemFollow
            | Op::RpmOstreeUpgrade
    )
}

/// The first running job of another program that did not fail to be followed.
fn adoptable(running: &[RunningJob], unfollowable: Option<u64>) -> Option<&RunningJob> {
    running.iter().find(|j| Some(j.id) != unfollowable)
}

/// The name of the OS to show: `NAME` without a trailing qualifier in parentheses
/// ("MorfeOS (Arch Linux Flavour)" is "MorfeOS"), else `PRETTY_NAME`, else "System".
pub fn os_name(os: &OsRelease) -> String {
    let name = os
        .name
        .as_deref()
        .or(os.pretty_name.as_deref())
        .unwrap_or("");
    let name = name.split(" (").next().unwrap_or(name).trim();
    if name.is_empty() {
        emporio_core::fl!("os-name-fallback")
    } else {
        name.to_string()
    }
}

/// What a backend says about the host.
struct HostRead {
    host: Host,
    booted: Option<String>,
    overview: Overview,
    needs_auth: bool,
    features: Vec<Feature>,
    timer: Option<Timer>,
}

fn is_host(target: &Target) -> bool {
    target.class == TargetClass::Host
}

/// A connection to systemd-sysupdated, when there is one.
fn sysupdate_client() -> Option<Client> {
    Client::system().unwrap_or_else(|e| {
        log::debug!("systemd-sysupdate: {e}");
        None
    })
}

/// Reads the host's state; blocks on D-Bus, processes and the network. Only an `interactive`
/// read may ask the user to authenticate.
pub fn read(interactive: bool) -> Read {
    let client = sysupdate_client();
    let (targets, failure) = match client.as_ref().map(Client::targets) {
        Some(Ok(targets)) => (targets, None),
        Some(Err(e)) => (Vec::new(), Some(e)),
        None => (Vec::new(), None),
    };
    let os = sysupdate::os_release().unwrap_or_default();
    let found = match (&client, targets.iter().find(|t| is_host(t))) {
        (Some(client), Some(host)) => read_sysupdate(client, host, &os).map(Some),
        _ => read_rpm_ostree(interactive),
    };
    let found = match found {
        Ok(Some(found)) => found,
        Ok(None) => return failure.map_or(Read::Absent, |e| Read::Failed(e.to_string())),
        Err(e) => return Read::Failed(e.to_string()),
    };
    let running = client.as_ref().map_or_else(Vec::new, |client| {
        client.running_jobs().unwrap_or_else(|e| {
            log::debug!("running jobs: {e}");
            Vec::new()
        })
    });
    let others = targets
        .into_iter()
        .filter(|t| !is_host(t))
        .map(|target| Component {
            target,
            version: None,
            newer: None,
            checked: false,
        })
        .collect();
    let logo = os.logo.as_deref().and_then(find_logo);
    Read::Loaded(Box::new(SystemState {
        os,
        host: found.host,
        booted: found.booted,
        status: found.overview.status,
        versions: found.overview.versions,
        offline: found.overview.offline,
        needs_auth: found.needs_auth,
        features: found.features,
        timer: found.timer,
        others,
        logo,
        running,
    }))
}

fn read_sysupdate(client: &Client, host: &Target, os: &OsRelease) -> Result<HostRead> {
    let booted = os.image_version.clone();
    Ok(HostRead {
        overview: client.overview(host, booted.as_deref(), MAX_VERSIONS)?,
        host: Host::Sysupdate(host.clone()),
        booted,
        needs_auth: false,
        features: client.features(host).unwrap_or_else(|e| {
            log::debug!("features: {e}");
            Vec::new()
        }),
        timer: known_timer(client.update_timer()),
    })
}

fn read_rpm_ostree(interactive: bool) -> Result<Option<HostRead>> {
    Ok(rpmostree::read(interactive)?.map(|system| HostRead {
        host: Host::RpmOstree,
        booted: Some(system.booted),
        overview: system.overview,
        needs_auth: system.needs_auth,
        features: Vec::new(),
        timer: known_timer(rpmostree::update_timer()),
    }))
}

fn known_timer(timer: Result<Option<Timer>>) -> Option<Timer> {
    timer.unwrap_or_else(|e| {
        log::debug!("update timer: {e}");
        None
    })
}

/// Only where the host stands, for `emporio --status`; `None` when nothing updates it.
pub fn read_state(os: &OsRelease) -> Result<Option<State>> {
    if let Some(client) = sysupdate_client()
        && let Ok(targets) = client.targets()
        && let Some(host) = targets.iter().find(|t| is_host(t))
    {
        let status = client.status(host, os.image_version.as_deref())?;
        return Ok(Some(status.state));
    }
    Ok(rpmostree::read(false)?.map(|system| system.overview.status.state))
}

/// The installed version and the newest one of each target, asking the network.
fn read_components(targets: Vec<Target>) -> Vec<Component> {
    let client = Client::system().ok().flatten();
    targets
        .into_iter()
        .map(|target| {
            let version = client
                .as_ref()
                .and_then(|c| c.version(&target).ok())
                .flatten();
            let newest = client
                .as_ref()
                .and_then(|c| c.check_new(&target).ok())
                .flatten();
            let newer = newest.filter(|n| {
                version
                    .as_deref()
                    .is_none_or(|v| sysupdate::compare_versions(n, v).is_gt())
            });
            Component {
                target,
                version,
                newer,
                checked: true,
            }
        })
        .collect()
}

/// The file of the icon `name` in the icon theme, or `name` itself when it is a path.
fn find_logo(name: &str) -> Option<PathBuf> {
    if name.starts_with('/') {
        return Path::new(name).is_file().then(|| name.into());
    }
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));
    let dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    let roots: Vec<PathBuf> = home
        .into_iter()
        .chain(dirs.split(':').map(PathBuf::from))
        .collect();
    // Bitmaps from the largest down, then the scalable one.
    let places = [
        ("pixmaps", "png"),
        ("icons/hicolor/512x512/apps", "png"),
        ("icons/hicolor/256x256/apps", "png"),
        ("icons/hicolor/128x128/apps", "png"),
        ("icons/hicolor/64x64/apps", "png"),
        ("icons/hicolor/48x48/apps", "png"),
        ("icons/hicolor/scalable/apps", "svg"),
        ("pixmaps", "svg"),
    ];
    places.iter().find_map(|(dir, ext)| {
        roots.iter().find_map(|root| {
            let file = root.join(dir).join(format!("{name}.{ext}"));
            file.is_file().then_some(file)
        })
    })
}

impl Store {
    /// The name of the OS: see [`os_name`].
    pub fn os_name(&self) -> String {
        self.system
            .state
            .as_ref()
            .map_or_else(|| emporio_core::fl!("os-name-fallback"), |s| os_name(&s.os))
    }

    /// What stands for the OS where an app icon would go.
    pub fn os_mark(&self) -> crate::system::OsMark {
        self.system
            .state
            .as_ref()
            .map(|s| crate::system::OsMark::of(s))
            .unwrap_or_default()
    }

    pub fn system_state(&self) -> Option<&State> {
        self.system.state.as_ref().map(|s| &s.status.state)
    }

    /// What the OS tag would do now.
    pub fn system_action(&self) -> Option<SystemAction> {
        Some(match self.system_state()? {
            State::UpToDate => return None,
            State::Available(v) => SystemAction::Update(v.clone()),
            State::Downloaded(v) => SystemAction::Install(v.clone()),
            State::RestartNeeded(v) => SystemAction::Restart(v.clone()),
            State::Incomplete(v) => SystemAction::Repair(v.clone()),
            State::Interrupted(v) => SystemAction::Retry(v.clone()),
        })
    }

    /// 1 while a newer version waits to be downloaded or installed, or its download to be
    /// started again.
    pub fn system_update_count(&self) -> usize {
        usize::from(matches!(
            self.system_state(),
            Some(State::Available(_) | State::Downloaded(_) | State::Interrupted(_))
        ))
    }

    /// The installed version that only a restart starts.
    pub fn restart_pending(&self) -> Option<&str> {
        match self.system_state() {
            Some(State::RestartNeeded(v)) => Some(v),
            _ => None,
        }
    }

    /// Whether a job of sysupdated can only be the host's.
    fn host_only(&self) -> bool {
        self.system
            .state
            .as_ref()
            .is_some_and(|s| matches!(s.host, Host::Sysupdate(_)) && s.others.is_empty())
    }

    /// The running job of the host OS, else the first queued one.
    pub fn system_job(&self) -> Option<&Job> {
        let host_only = self.host_only();
        self.jobs
            .iter()
            .filter(|j| j.active() && is_host_op(&j.op, host_only))
            .min_by_key(|j| matches!(j.state, JobState::Queued))
    }

    /// The tag of the OS: the job running or queued, the last update that failed, else what
    /// the state asks for. `None` when there is nothing to do.
    pub fn system_tag(&self, solid: bool) -> Option<TagState> {
        if let Some(job) = self.system_job() {
            return Some(match &job.state {
                JobState::Running { percent, .. } => match job.op {
                    Op::SystemVacuum { .. } => TagState::Removing,
                    _ => TagState::Installing {
                        percent: percent.unwrap_or(0),
                        updating: matches!(
                            job.op,
                            Op::SystemUpdate { download: true, .. }
                                | Op::SystemFollow
                                | Op::SystemFeature { .. }
                                | Op::RpmOstreeUpgrade
                        ),
                    },
                },
                _ => {
                    let before = self
                        .jobs
                        .iter()
                        .take_while(|j| j.id != job.id)
                        .filter(|j| matches!(j.state, JobState::Queued))
                        .count();
                    TagState::Queued {
                        position: Some(before + 1),
                    }
                }
            });
        }
        let action = self.system_action()?;
        if failed_update(&self.jobs, &action).is_some() {
            return Some(TagState::Failed);
        }
        Some(match action {
            SystemAction::Update(_) => TagState::Update { solid },
            SystemAction::Install(_) => TagState::Install { solid },
            SystemAction::Restart(_) => TagState::Restart { solid },
            SystemAction::Repair(_) => TagState::Repair,
            SystemAction::Retry(_) => TagState::Retry,
        })
    }

    /// Whether a feature switch is being applied: the state it is going to, if so.
    pub fn feature_job(&self, id: &str) -> Option<bool> {
        self.jobs.iter().find_map(|j| match &j.op {
            Op::SystemFeature {
                feature, enabled, ..
            } if j.active() && feature == id => Some(*enabled == Some(true)),
            _ => None,
        })
    }

    /// Runs what the tag offers, except a restart (which the window confirms first): the
    /// failed update again, or the action's job. `false` when it is running already.
    pub fn press_system(&mut self, cx: &mut Context<Self>) -> bool {
        match self.system_tag(false) {
            // A download that was interrupted fails again unless it is cleared first.
            Some(TagState::Failed)
                if matches!(self.system_action(), Some(SystemAction::Retry(_))) =>
            {
                self.enqueue_system_action(cx)
            }
            Some(TagState::Failed) => {
                let failed = self
                    .system_action()
                    .and_then(|action| failed_update(&self.jobs, &action))
                    .map(|j| (j.op.clone(), j.title.clone()));
                if let Some((op, title)) = failed {
                    self.enqueue(op, title, cx);
                }
                true
            }
            Some(
                TagState::Update { .. }
                | TagState::Install { .. }
                | TagState::Repair
                | TagState::Retry,
            ) => self.enqueue_system_action(cx),
            _ => false,
        }
    }

    /// Queues the job of the current action (not a restart).
    pub fn enqueue_system_action(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(state) = &self.system.state else {
            return false;
        };
        let name = os_name(&state.os);
        let host = match &state.host {
            Host::Sysupdate(target) => target.clone(),
            Host::RpmOstree => {
                let Some(SystemAction::Update(v)) = self.system_action() else {
                    return false;
                };
                let title = emporio_core::fl!("os-job-updating", name = name, version = v);
                self.enqueue(Op::RpmOstreeUpgrade, title, cx);
                return true;
            }
        };
        let (version, vacuum_first, download, install, title) = match self.system_action() {
            Some(SystemAction::Update(v)) => (
                None,
                false,
                true,
                true,
                emporio_core::fl!("os-job-updating", name = name, version = v),
            ),
            Some(SystemAction::Install(v)) => (
                None,
                false,
                false,
                true,
                emporio_core::fl!("os-job-installing", name = name, version = v),
            ),
            Some(SystemAction::Repair(v)) => (
                Some(v.clone()),
                false,
                true,
                true,
                emporio_core::fl!("os-job-repairing", name = name, version = v),
            ),
            Some(SystemAction::Retry(v)) => (
                None,
                true,
                true,
                true,
                emporio_core::fl!("os-job-retrying", name = name, version = v),
            ),
            _ => return false,
        };
        self.enqueue(
            Op::SystemUpdate {
                target: host,
                version,
                vacuum_first,
                download,
                install,
            },
            title,
            cx,
        );
        true
    }

    /// The name of the OS and its target, when systemd-sysupdate manages it.
    fn sysupdate_host(&self) -> Option<(String, Target)> {
        let state = self.system.state.as_ref()?;
        match &state.host {
            Host::Sysupdate(target) => Some((os_name(&state.os), target.clone())),
            Host::RpmOstree => None,
        }
    }

    /// Downloads and installs a given version (administrator rights).
    pub fn install_system_version(&mut self, version: &str, repair: bool, cx: &mut Context<Self>) {
        let Some((name, host)) = self.sysupdate_host() else {
            return;
        };
        let title = if repair {
            emporio_core::fl!("os-job-repairing", name = name, version = version)
        } else {
            emporio_core::fl!("os-job-installing", name = name, version = version)
        };
        self.enqueue(
            Op::SystemUpdate {
                target: host,
                version: Some(version.to_string()),
                vacuum_first: false,
                download: true,
                install: true,
            },
            title,
            cx,
        );
    }

    /// Downloads and installs the current version again, which brings the features that
    /// were switched on or off since into effect.
    pub fn apply_system_features(&mut self, cx: &mut Context<Self>) {
        let Some((name, host)) = self.sysupdate_host() else {
            return;
        };
        let version = self
            .system
            .state
            .as_ref()
            .and_then(|s| s.status.current.clone());
        self.enqueue(
            Op::SystemUpdate {
                target: host,
                version,
                vacuum_first: false,
                download: true,
                install: true,
            },
            emporio_core::fl!("os-job-apply", name = name),
            cx,
        );
    }

    pub fn vacuum_system(&mut self, cx: &mut Context<Self>) {
        let Some((name, host)) = self.sysupdate_host() else {
            return;
        };
        self.enqueue(
            Op::SystemVacuum { target: host },
            emporio_core::fl!("os-job-vacuum", name = name),
            cx,
        );
    }

    pub fn set_system_feature(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) {
        let Some((_, host)) = self.sysupdate_host() else {
            return;
        };
        let title = if enabled {
            emporio_core::fl!("os-job-feature-on", feature = id)
        } else {
            emporio_core::fl!("os-job-feature-off", feature = id)
        };
        self.enqueue(
            Op::SystemFeature {
                target: host,
                feature: id.to_string(),
                enabled: Some(enabled),
            },
            title,
            cx,
        );
    }

    /// How to finish what waits: firmware that is applied by a cold start needs the
    /// computer off, which covers whatever only needs a restart.
    pub fn power_action(&self) -> Power {
        if self.firmware.needs_shutdown() {
            Power::PowerOff
        } else {
            Power::Reboot
        }
    }

    /// A job runs that stopping the machine would interrupt half way.
    pub fn power_blocked(&self) -> bool {
        self.jobs
            .iter()
            .any(|j| matches!(j.state, JobState::Running { .. }) && holds_power(&j.op))
    }

    /// Restarts or shuts down, as [`Store::power_action`] says, unless a job started since
    /// the user was asked.
    pub fn power(&mut self, cx: &mut Context<Self>) {
        if self.power_blocked() {
            self.notice = Some(emporio_core::fl!("power-busy"));
            cx.notify();
            return;
        }
        let action = self.power_action();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { login::power(action) })
                .await;
            if let Err(message) = result {
                this.update(cx, |s, cx| {
                    s.notice = Some(message);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Reads the OS state again, and its other targets once the host is in. `interactive`
    /// when the user asked for this check, which may then ask for a password.
    pub fn reload_system(&mut self, interactive: bool, cx: &mut Context<Self>) {
        self.system.generation += 1;
        let generation = self.system.generation;
        self.system.loading = true;
        self.system.started = Some(unix_now());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move { read(interactive) })
                .await;
            this.update(cx, |s, cx| s.apply_system(generation, read, cx))
                .ok();
        })
        .detach();
    }

    /// The periodic check: as often as the app updates are looked for.
    pub(super) fn check_system_if_due(&mut self, cx: &mut Context<Self>) {
        if !self.system.loading
            && emporio_core::refresh::update_check_due(
                unix_now(),
                self.system.started,
                self.dist.config.update_check_interval,
            )
        {
            self.reload_system(false, cx);
        }
    }

    fn apply_system(&mut self, generation: u64, read: Read, cx: &mut Context<Self>) {
        // A newer read was started meanwhile; this one may be older than it.
        if self.system.generation != generation {
            return;
        }
        self.system.loading = false;
        self.system.read_once = true;
        match read {
            Read::Absent => {
                self.system.state = None;
                self.system.available = false;
                self.system.error = None;
            }
            Read::Failed(e) => {
                self.system.available = true;
                self.system.error = Some(e);
            }
            Read::Loaded(state) => {
                self.system.available = true;
                self.system.error = None;
                self.notify_system(&state);
                let targets: Vec<Target> = state.others.iter().map(|c| c.target.clone()).collect();
                self.system.state = Some(Arc::from(state));
                self.adopt_running_jobs(cx);
                if !targets.is_empty() {
                    cx.spawn(async move |this, cx| {
                        let others = cx
                            .background_executor()
                            .spawn(async move { read_components(targets) })
                            .await;
                        this.update(cx, |s, cx| {
                            if s.system.generation == generation
                                && let Some(state) = &mut s.system.state
                            {
                                Arc::make_mut(state).others = others;
                                cx.notify();
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
            }
        }
        cx.notify();
    }

    /// A download, install or vacuum that another program started is put in the queue as a job
    /// of its own, so that it shows and the state is read again when it ends. Nothing when the
    /// queue has a job of the OS already: sysupdated runs one at a time, so that is the one
    /// the list shows, or the one that waits for it.
    fn adopt_running_jobs(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &self.system.state else {
            return;
        };
        // Its id is free again once it is gone.
        self.system.unfollowable = self
            .system
            .unfollowable
            .filter(|id| state.running.iter().any(|j| j.id == *id));
        // Following that failed would fail again and again, a read after each.
        let Some(job) = adoptable(&state.running, self.system.unfollowable) else {
            return;
        };
        if self.jobs.iter().any(|j| j.active() && is_system_op(&j.op)) {
            return;
        }
        // The job may be an extension's: the title does not name the OS.
        let title = match job.kind {
            JobKind::Acquire => emporio_core::fl!("os-job-adopted-download"),
            JobKind::Install => emporio_core::fl!("os-job-adopted-install"),
            JobKind::Vacuum => emporio_core::fl!("os-job-adopted-vacuum"),
        };
        self.system.followed = Some(job.id);
        self.enqueue(Op::SystemFollow, title, cx);
    }

    /// Tells the desktop about a new version once, and about a restart needed after an update
    /// we installed. The first check after startup only counts in a `--no-window` start.
    fn notify_system(&mut self, state: &SystemState) {
        let first = !std::mem::replace(&mut self.system.loaded, true);
        let restart = std::mem::take(&mut self.system.restart_notify);
        let name = os_name(&state.os);
        let message = match &state.status.state {
            State::Available(v) | State::Downloaded(v) => {
                let seen = self.system.notified.replace(v.clone());
                let skip = seen.as_deref() == Some(v) || (first && !self.notify_initial());
                (!skip).then(|| {
                    (
                        emporio_core::fl!(
                            "os-notify-available",
                            name = name.as_str(),
                            version = v.as_str()
                        ),
                        emporio_core::fl!("os-notify-available-body"),
                    )
                })
            }
            State::RestartNeeded(_) if restart => Some((
                emporio_core::fl!("os-notify-restart", name = name.as_str()),
                emporio_core::fl!("os-notify-restart-body"),
            )),
            _ => None,
        };
        let (Some((summary, body)), Some(daemon)) = (message, &self.daemon) else {
            return;
        };
        let notifier = daemon.notifier.clone();
        std::thread::spawn(move || {
            if let Err(e) = futures::executor::block_on(notifier.send(
                crate::daemon::Kind::System,
                summary,
                body,
            )) {
                log::warn!("system update notification: {e}");
            }
        });
    }

    fn notify_initial(&self) -> bool {
        self.daemon.as_ref().is_some_and(|d| d.notify_initial)
    }

    /// A job ended: the OS changed, or a change we asked for was made.
    pub(super) fn system_job_finished(&mut self, op: &Op, ok: bool, cx: &mut Context<Self>) {
        if !is_system_op(op) {
            return;
        }
        match op {
            Op::SystemUpdate { install: true, .. } if ok && is_host_op(op, false) => {
                self.system.restart_notify = true;
                self.system.features_pending = false;
            }
            Op::RpmOstreeUpgrade if ok => self.system.restart_notify = true,
            Op::SystemFeature { .. } if ok && is_host_op(op, false) => {
                self.system.features_pending = true;
            }
            // Whatever it was, a restart the host did not need before is news.
            Op::SystemFollow if ok => {
                self.system.restart_notify |= self.restart_pending().is_none();
            }
            Op::SystemFollow => self.system.unfollowable = self.system.followed,
            _ => {}
        }
        self.reload_system(false, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(class: TargetClass) -> Target {
        Target {
            class,
            name: "t".into(),
            path: "/t".into(),
            location: "t".into(),
        }
    }

    fn update(class: TargetClass, version: Option<&str>) -> Op {
        Op::SystemUpdate {
            target: target(class),
            version: version.map(String::from),
            vacuum_first: false,
            download: true,
            install: true,
        }
    }

    fn job(id: u64, op: Op, state: JobState) -> Job {
        Job {
            id,
            title: String::new(),
            op,
            state,
            canceller: None,
            cancel_requested: false,
        }
    }

    #[test]
    fn only_jobs_of_the_host_are_the_os() {
        assert!(is_host_op(&update(TargetClass::Host, None), false));
        assert!(!is_host_op(&update(TargetClass::Sysext, None), true));
        // A followed job names no target.
        assert!(is_system_op(&Op::SystemFollow));
        assert!(is_host_op(&Op::SystemFollow, true));
        assert!(!is_host_op(&Op::SystemFollow, false));
    }

    #[test]
    fn a_failed_update_is_retried_only_while_it_is_what_is_offered() {
        let failed = || JobState::Failed("no space".into());
        let offered = SystemAction::Update("3".into());
        let host = |version| job(1, update(TargetClass::Host, version), failed());
        let found = |jobs: &[Job]| failed_update(jobs, &offered).map(|j| j.id);
        assert_eq!(found(&[host(None)]), Some(1));
        assert_eq!(found(&[host(Some("3"))]), Some(1));
        // An older version that failed to install is not the newer update.
        assert_eq!(found(&[host(Some("1"))]), None);
        // A component's failure says nothing about the OS, nor hides the OS's own.
        let component = job(2, update(TargetClass::Component, None), failed());
        assert_eq!(found(&[component]), None);
        let component = job(2, update(TargetClass::Component, None), JobState::Done);
        assert_eq!(found(&[host(None), component]), Some(1));
        // rpm-ostree only knows the newest version.
        assert_eq!(found(&[job(3, Op::RpmOstreeUpgrade, failed())]), Some(3));
        assert_eq!(
            found(&[job(3, Op::RpmOstreeUpgrade, failed()), host(Some("1"))]),
            None
        );
    }

    #[test]
    fn a_job_that_could_not_be_followed_does_not_stop_later_ones() {
        let running = |id| RunningJob {
            id,
            kind: JobKind::Acquire,
            progress: 0,
            path: format!("/job/{id}"),
        };
        let jobs = [running(4), running(5)];
        assert_eq!(adoptable(&jobs, None).map(|j| j.id), Some(4));
        assert_eq!(adoptable(&jobs, Some(4)).map(|j| j.id), Some(5));
        assert!(adoptable(&jobs[..1], Some(4)).is_none());
    }
}
