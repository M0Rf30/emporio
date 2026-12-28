//! Firmware as fwupd manages it: the devices and the updates offered for them, the remotes,
//! the host security attributes and the update history, plus the queue jobs that change them.
//! Every D-Bus read runs on the background executor.

use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::Arc,
};

use emporio_core::{
    fwupd::{
        self, Client, Daemon, Device, HistoryEntry, HostSecurity, Release, SecurityAttr,
        UpdateState,
    },
    transaction::Op,
};
use futures::{StreamExt, channel::mpsc};
use gpui::Context;

use super::{Job, JobState, Store, unix_now};
use crate::widgets::TagState;

/// How many security events the History section lists.
const SECURITY_EVENTS: u32 = 10;

/// Quiet time after a daemon signal before the state is read again: a device that appears
/// or changes sends several in a row.
const SIGNAL_DEBOUNCE: std::time::Duration = std::time::Duration::from_secs(1);

/// What fwupd reports about this machine.
#[derive(Clone, Debug, Default)]
pub struct FirmwareState {
    pub daemon: Daemon,
    pub devices: Vec<Device>,
    /// The releases newer than the installed one, by device id, newest first; only for
    /// devices that can be updated.
    pub upgrades: HashMap<String, Vec<Release>>,
    pub remotes: Vec<fwupd::Remote>,
    pub security: HostSecurity,
    /// What changed in the host's security since the last boot, newest first.
    pub events: Vec<SecurityAttr>,
    /// Updates fwupd recorded, newest first.
    pub history: Vec<HistoryEntry>,
}

/// What the page of one device needs besides the device: its releases and the outcome of its
/// last update. Read when the page opens.
#[derive(Clone, Debug, Default)]
pub struct DeviceDetail {
    /// Every release the metadata has for the device, newest first.
    pub releases: Vec<Release>,
    /// The notes of each release, parsed once, in the order of `releases`.
    pub notes: Vec<Vec<emporio_core::Block>>,
    /// The device with the result of its last update (`GetResults`), when it has one.
    pub results: Option<Device>,
}

pub enum Detail {
    Loading,
    Ready(Arc<DeviceDetail>),
    Failed(String),
}

/// A request fwupd made during an update: do something with the device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwareRequest {
    /// The job that asked.
    pub job: u64,
    /// The job's title, to say what it is about.
    pub title: String,
    pub message: String,
    /// A path or URL.
    pub image: Option<String>,
}

/// A `.cab` the user picked, and the devices it is for.
#[derive(Clone, Debug)]
pub enum FileCheck {
    Ready {
        file: PathBuf,
        /// Each device the file matches, with the releases the file holds for it.
        entries: Vec<(Device, Vec<Release>)>,
    },
    Failed {
        file: PathBuf,
        error: String,
    },
}

/// What installing a release does to a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallKind {
    Update,
    Downgrade,
    Reinstall,
}

/// Which of the three installing `release` is on `device`.
pub fn install_kind(device: &Device, release: &Release) -> InstallKind {
    if release.flags.is_downgrade() {
        InstallKind::Downgrade
    } else if release.flags.is_upgrade() {
        InstallKind::Update
    } else if release.version == device.version {
        InstallKind::Reinstall
    } else {
        InstallKind::Update
    }
}

/// An install that needs no question: a plain update, with no message and nothing that
/// touches what encrypts the disk.
pub fn is_plain_install(device: &Device, release: &Release) -> bool {
    install_kind(device, release) == InstallKind::Update
        && release.update_message.is_empty()
        && device.update_message.is_empty()
        && release.update_image.is_empty()
        && !device.flags.affects_fde()
        && !release.flags.is_community()
}

/// Everything the store keeps about firmware.
#[derive(Default)]
pub struct FirmwareSlot {
    pub state: Option<Arc<FirmwareState>>,
    /// Every device that has an update, with the release to install, by name. Derived from
    /// `state` when it is set, so drawing never rebuilds it.
    updates: Vec<(Device, Release)>,
    /// Updates waiting for one confirmation: they carry a message, a warning, or go back.
    pub confirm_all: Vec<(Device, Release)>,
    /// fwupd is there: the sidebar entry and the page exist.
    pub available: bool,
    pub loading: bool,
    pub error: Option<String>,
    /// Why the last metadata refresh failed; cleared by one that worked.
    pub refresh_error: Option<String>,
    /// The pages of devices that were opened.
    pub details: HashMap<String, Detail>,
    /// What fwupd asks the user to do right now; gone when its job ends.
    request: Option<FirmwareRequest>,
    /// What it asked to be done after an update: stays until dismissed.
    after: Vec<FirmwareRequest>,
    /// A `.cab` waiting for the user's confirmation.
    pub file: Option<FileCheck>,
    /// The restart banner was put away for these devices.
    pub restart_later: Option<String>,
    /// Devices we installed firmware on that needs a restart to take effect.
    installed_restart: BTreeSet<String>,
    /// One of them is only applied by shutting down.
    installed_shutdown: bool,
    generation: u64,
    /// When the metadata was last looked at for staleness (or the app started).
    checked: Option<i64>,
    loaded: bool,
    read_once: bool,
    watching: bool,
    /// `(device, version)` pairs a notification was sent for.
    notified: BTreeSet<(String, String)>,
}

impl FirmwareSlot {
    /// Known to have no fwupd (loaded, and nothing found); false while still loading.
    pub fn absent(&self) -> bool {
        self.read_once && !self.available
    }

    /// The request to show: the one of the running update, else the oldest left for after.
    pub fn shown_request(&self) -> Option<&FirmwareRequest> {
        self.request.as_ref().or_else(|| self.after.first())
    }

    /// The user closed the shown request.
    pub fn dismiss_request(&mut self) {
        if self.request.take().is_none() && !self.after.is_empty() {
            self.after.remove(0);
        }
    }

    fn ask(&mut self, request: FirmwareRequest, after: bool) {
        if !after {
            self.request = Some(request);
            return;
        }
        // The write is over: it replaces what the job asked while writing.
        self.end_request(request.job);
        self.after.push(request);
    }

    fn end_request(&mut self, job: u64) {
        if self.request.as_ref().is_some_and(|r| r.job == job) {
            self.request = None;
        }
    }

    /// An install on `device` succeeded: remember what finishing it takes.
    fn installed(&mut self, device: &Device) {
        if device.flags.needs_reboot() || device.flags.needs_shutdown() {
            self.installed_restart.insert(device.name.clone());
            self.installed_shutdown |= device.flags.needs_shutdown();
            self.restart_later = None;
        }
    }

    /// An update waiting for the machine to stop needs it off, not restarted.
    pub fn needs_shutdown(&self) -> bool {
        self.installed_shutdown
            || self.state.as_ref().is_some_and(|s| {
                s.devices.iter().any(|d| {
                    d.flags.needs_shutdown()
                        && matches!(
                            d.update_state,
                            UpdateState::Pending | UpdateState::NeedsReboot
                        )
                })
            })
    }
}

pub enum FirmwareRead {
    /// No fwupd on this system.
    Absent,
    Loaded {
        state: Box<FirmwareState>,
        /// `Some` when the metadata was refreshed: how it went.
        refreshed: Option<Result<u32, String>>,
    },
    Failed(String),
}

/// Reads what fwupd knows; blocks on D-Bus (and the network when `refresh`).
pub fn read_firmware(refresh: bool) -> FirmwareRead {
    let client = match Client::system() {
        Ok(Some(client)) => client,
        Ok(None) => return FirmwareRead::Absent,
        Err(e) => {
            log::debug!("fwupd: {e}");
            return FirmwareRead::Absent;
        }
    };
    let refreshed = refresh.then(|| client.refresh_all(false).map_err(|e| e.to_string()));
    let daemon = match client.daemon() {
        Ok(d) => d,
        Err(e) => return FirmwareRead::Failed(e.to_string()),
    };
    let devices = match client.devices() {
        Ok(d) => d,
        Err(e) => return FirmwareRead::Failed(e.to_string()),
    };
    let mut upgrades = HashMap::new();
    for device in devices.iter().filter(|d| d.flags.updatable()) {
        match client.upgrades(&device.id) {
            Ok(list) if !list.is_empty() => {
                upgrades.insert(device.id.clone(), list);
            }
            Ok(_) => {}
            Err(e) => log::debug!("upgrades of {}: {e}", device.name),
        }
    }
    fn or_default<T: Default>(what: &str, result: emporio_core::Result<T>) -> T {
        result.unwrap_or_else(|e| {
            log::warn!("fwupd {what}: {e}");
            T::default()
        })
    }
    FirmwareRead::Loaded {
        state: Box::new(FirmwareState {
            daemon,
            devices,
            upgrades,
            remotes: or_default("remotes", client.remotes()),
            security: or_default("host security", client.host_security()),
            events: or_default("security events", client.security_events(SECURITY_EVENTS)),
            history: or_default("history", client.history()),
        }),
        refreshed,
    }
}

/// The device an operation is about.
pub fn firmware_op_device(op: &Op) -> Option<&str> {
    match op {
        Op::FirmwareInstall { device_id, .. }
        | Op::FirmwareVerify { device_id, .. }
        | Op::FirmwareActivate { device_id }
        | Op::FirmwareUnlock { device_id }
        | Op::FirmwareClearResults { device_id } => Some(device_id),
        _ => None,
    }
}

/// One line of the device list: the device and how deep it sits under its parents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeRow<'a> {
    pub device: &'a Device,
    pub depth: usize,
}

/// The devices as a tree: parents before their children, roots that have updates first, then
/// by name. A device whose parent is not in the list is a root. `internal` picks the roots of
/// the computer itself (true) or the peripherals (false).
pub fn device_tree<'a>(
    devices: &'a [Device],
    has_update: impl Fn(&Device) -> bool,
    internal: bool,
) -> Vec<TreeRow<'a>> {
    let known: std::collections::HashSet<&str> = devices.iter().map(|d| d.id.as_str()).collect();
    let mut roots: Vec<&Device> = devices
        .iter()
        .filter(|d| !known.contains(d.parent_id.as_str()) || d.parent_id == d.id)
        .filter(|d| d.flags.internal() == internal)
        .collect();
    let order = |a: &&Device, b: &&Device| {
        has_update(b)
            .cmp(&has_update(a))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    };
    roots.sort_by(order);
    let mut rows = Vec::new();
    fn walk<'a>(
        all: &'a [Device],
        parent: &'a Device,
        depth: usize,
        order: &impl Fn(&&Device, &&Device) -> std::cmp::Ordering,
        rows: &mut Vec<TreeRow<'a>>,
    ) {
        // A cycle in the parents ends at the depth a real tree never reaches.
        if depth > 8 {
            return;
        }
        let mut children: Vec<&Device> = all
            .iter()
            .filter(|d| d.parent_id == parent.id && d.id != parent.id)
            .collect();
        children.sort_by(order);
        for child in children {
            rows.push(TreeRow {
                device: child,
                depth,
            });
            walk(all, child, depth + 1, order, rows);
        }
    }
    for root in roots {
        rows.push(TreeRow {
            device: root,
            depth: 0,
        });
        walk(devices, root, 1, &order, &mut rows);
    }
    rows
}

/// The release to offer for `device`: the newest one that is not blocked.
fn offered<'a>(state: &'a FirmwareState, device: &Device) -> Option<&'a Release> {
    if !device.flags.updatable() || device.flags.end_of_life() {
        return None;
    }
    state
        .upgrades
        .get(&device.id)?
        .iter()
        .find(|r| !r.flags.blocked())
}

impl Store {
    /// The release to offer for `device`: the newest one that is not blocked.
    pub fn firmware_offer(&self, device_id: &str) -> Option<&Release> {
        let state = self.firmware.state.as_ref()?;
        let device = state.devices.iter().find(|d| d.id == device_id)?;
        offered(state, device)
    }

    /// Every device that has an update, with the release to install, by name.
    pub fn firmware_updates(&self) -> &[(Device, Release)] {
        &self.firmware.updates
    }

    pub fn firmware_update_count(&self) -> usize {
        self.firmware.updates.len()
    }

    /// Rebuilds the list of updates from the state that was just read.
    fn collect_firmware_updates(state: &FirmwareState) -> Vec<(Device, Release)> {
        let mut list: Vec<(Device, Release)> = state
            .devices
            .iter()
            .filter_map(|d| Some((d.clone(), offered(state, d)?.clone())))
            .collect();
        list.sort_by_key(|(d, _)| d.name.to_lowercase());
        list
    }

    /// The names of the devices that need a restart to finish updating.
    pub fn firmware_restart_pending(&self) -> Vec<String> {
        let mut names: BTreeSet<String> = self.firmware.installed_restart.clone();
        if let Some(state) = &self.firmware.state {
            names.extend(
                state
                    .devices
                    .iter()
                    .filter(|d| {
                        matches!(
                            d.update_state,
                            UpdateState::Pending | UpdateState::NeedsReboot
                        )
                    })
                    .map(|d| d.name.clone()),
            );
        }
        names.into_iter().collect()
    }

    /// The active job on `device_id`: the running one, else the first queued.
    pub fn firmware_job(&self, device_id: &str) -> Option<&Job> {
        self.jobs
            .iter()
            .filter(|j| j.active() && firmware_op_device(&j.op) == Some(device_id))
            .min_by_key(|j| matches!(j.state, JobState::Queued))
    }

    /// Why the last install on `device_id` failed; `None` once another one is queued.
    pub fn firmware_failure(&self, device_id: &str) -> Option<&str> {
        let last = self.jobs.iter().rev().find(|j| {
            matches!(j.op, Op::FirmwareInstall { .. })
                && firmware_op_device(&j.op) == Some(device_id)
        })?;
        match &last.state {
            JobState::Failed(why) => Some(why),
            _ => None,
        }
    }

    /// Whether any firmware job runs or waits.
    pub fn firmware_busy(&self) -> bool {
        self.jobs.iter().any(|j| j.active() && j.op.is_firmware())
    }

    /// The tag of a device: its job, an update that failed, a restart that is due, else the
    /// update on offer. `None` when there is nothing to do.
    pub fn firmware_tag(&self, device_id: &str, solid: bool) -> Option<TagState> {
        if let Some(job) = self.firmware_job(device_id) {
            return Some(match &job.state {
                JobState::Running { percent, .. } => TagState::Installing {
                    percent: percent.unwrap_or(0),
                    updating: matches!(job.op, Op::FirmwareInstall { .. }),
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
        let offer = self.firmware_offer(device_id).is_some();
        if offer && self.firmware_failure(device_id).is_some() {
            return Some(TagState::Failed);
        }
        let state = self.firmware.state.as_ref()?;
        let device = state.devices.iter().find(|d| d.id == device_id)?;
        if matches!(
            device.update_state,
            UpdateState::Pending | UpdateState::NeedsReboot
        ) {
            return Some(TagState::Restart { solid });
        }
        offer.then_some(TagState::Update { solid })
    }

    // Queue

    /// Queues installing `release` on `device`.
    pub fn install_firmware(&mut self, device: &Device, release: &Release, cx: &mut Context<Self>) {
        let kind = install_kind(device, release);
        let title = emporio_core::fl!(
            "fw-job-install",
            name = device.name.as_str(),
            version = release.version.as_str()
        );
        self.enqueue(
            Op::FirmwareInstall {
                device_id: device.id.clone(),
                device_name: device.name.clone(),
                release: Some(release.to_firmware_release()),
                file: None,
                allow_older: kind == InstallKind::Downgrade,
                allow_reinstall: kind == InstallKind::Reinstall,
            },
            title,
            cx,
        );
    }

    /// Queues every update that can be installed now: devices with a problem (a closed lid,
    /// too little power) are left out, they would refuse. Plain updates are queued at once;
    /// those that a single install would ask about (a downgrade, a message, a community
    /// release, a disk-encryption warning) wait in `firmware.confirm_all` for one
    /// confirmation that lists them.
    pub fn install_all_firmware(&mut self, cx: &mut Context<Self>) {
        let mut ask = Vec::new();
        for (device, release) in self.firmware.updates.clone() {
            if device.problems.bits() != 0 {
                continue;
            }
            if is_plain_install(&device, &release) {
                self.install_firmware(&device, &release, cx);
            } else {
                ask.push((device, release));
            }
        }
        if !ask.is_empty() {
            self.firmware.confirm_all = ask;
            cx.notify();
        }
    }

    /// Queues what the user confirmed in `firmware.confirm_all`.
    pub fn confirm_install_all_firmware(&mut self, cx: &mut Context<Self>) {
        for (device, release) in std::mem::take(&mut self.firmware.confirm_all) {
            self.install_firmware(&device, &release, cx);
        }
    }

    /// Queues installing the firmware in a `.cab` on each of `devices` (the ones the user
    /// confirmed). The user chose the file, so older and equal versions are allowed.
    pub fn install_firmware_file(
        &mut self,
        file: PathBuf,
        devices: &[(Device, Vec<Release>)],
        cx: &mut Context<Self>,
    ) {
        for (device, releases) in devices {
            let version = releases.first().map(|r| r.version.as_str()).unwrap_or("");
            let title = emporio_core::fl!(
                "fw-job-install",
                name = device.name.as_str(),
                version = version
            );
            self.enqueue(
                Op::FirmwareInstall {
                    device_id: device.id.clone(),
                    device_name: device.name.clone(),
                    release: None,
                    file: Some(file.clone()),
                    allow_older: true,
                    allow_reinstall: true,
                },
                title,
                cx,
            );
        }
        self.firmware.file = None;
        cx.notify();
    }

    /// Verifies the firmware of a device against the metadata, or records its checksums.
    pub fn verify_firmware(&mut self, device: &Device, store: bool, cx: &mut Context<Self>) {
        let title = if store {
            emporio_core::fl!("fw-job-store-checksums", name = device.name.as_str())
        } else {
            emporio_core::fl!("fw-job-verify", name = device.name.as_str())
        };
        self.enqueue(
            Op::FirmwareVerify {
                device_id: device.id.clone(),
                store,
            },
            title,
            cx,
        );
    }

    pub fn activate_firmware(&mut self, device: &Device, cx: &mut Context<Self>) {
        self.enqueue(
            Op::FirmwareActivate {
                device_id: device.id.clone(),
            },
            emporio_core::fl!("fw-job-activate", name = device.name.as_str()),
            cx,
        );
    }

    pub fn unlock_firmware(&mut self, device: &Device, cx: &mut Context<Self>) {
        self.enqueue(
            Op::FirmwareUnlock {
                device_id: device.id.clone(),
            },
            emporio_core::fl!("fw-job-unlock", name = device.name.as_str()),
            cx,
        );
    }

    pub fn clear_firmware_results(&mut self, device: &Device, cx: &mut Context<Self>) {
        self.enqueue(
            Op::FirmwareClearResults {
                device_id: device.id.clone(),
            },
            emporio_core::fl!("fw-job-clear", name = device.name.as_str()),
            cx,
        );
    }

    pub fn set_firmware_remote(
        &mut self,
        remote: &fwupd::Remote,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let title = if enabled {
            emporio_core::fl!("fw-job-remote-on", name = remote.title.as_str())
        } else {
            emporio_core::fl!("fw-job-remote-off", name = remote.title.as_str())
        };
        self.enqueue(
            Op::FirmwareRemoteEnable {
                remote_id: remote.id.clone(),
                enabled,
            },
            title,
            cx,
        );
    }

    /// Downloads the metadata of every enabled remote now, whatever its age.
    pub fn refresh_firmware_metadata(&mut self, cx: &mut Context<Self>) {
        self.enqueue(
            Op::FirmwareRefresh { force: true },
            emporio_core::fl!("fw-job-refresh"),
            cx,
        );
    }

    /// Whether the remotes' metadata was ever downloaded: an enabled download remote that
    /// never was is why there are no releases.
    pub fn firmware_metadata_missing(&self) -> bool {
        self.firmware.state.as_ref().is_some_and(|s| {
            let mut downloaded = s.remotes.iter().filter(|r| r.enabled && r.is_download());
            downloaded.clone().next().is_some() && downloaded.all(|r| r.mtime.is_none())
        })
    }

    // Reading

    /// Reads fwupd again; `refresh` first downloads stale metadata (the periodic check).
    pub fn reload_firmware(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.firmware.generation += 1;
        let generation = self.firmware.generation;
        self.firmware.loading = true;
        if refresh || self.firmware.checked.is_none() {
            self.firmware.checked = Some(unix_now());
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move { read_firmware(refresh) })
                .await;
            this.update(cx, |s, cx| s.apply_firmware(generation, read, cx))
                .ok();
        })
        .detach();
    }

    /// The periodic check: stale metadata is downloaded as often as the app updates are
    /// looked for.
    pub(super) fn check_firmware_if_due(&mut self, cx: &mut Context<Self>) {
        if self.firmware.available
            && !self.firmware.loading
            && !self.firmware_busy()
            && emporio_core::refresh::update_check_due(
                unix_now(),
                self.firmware.checked,
                self.dist.config.update_check_interval,
            )
        {
            self.reload_firmware(true, cx);
        }
    }

    fn apply_firmware(&mut self, generation: u64, read: FirmwareRead, cx: &mut Context<Self>) {
        // A newer read was started meanwhile; this one may be older than it.
        if self.firmware.generation != generation {
            return;
        }
        self.firmware.loading = false;
        self.firmware.read_once = true;
        match read {
            FirmwareRead::Absent => {
                self.firmware.state = None;
                self.firmware.updates.clear();
                self.firmware.available = false;
                self.firmware.error = None;
            }
            FirmwareRead::Failed(e) => {
                self.firmware.available = true;
                self.firmware.error = Some(e);
                self.watch_firmware(cx);
            }
            FirmwareRead::Loaded { state, refreshed } => {
                self.firmware.available = true;
                self.firmware.error = None;
                match refreshed {
                    Some(Ok(_)) => self.firmware.refresh_error = None,
                    Some(Err(e)) => self.firmware.refresh_error = Some(e),
                    None => {}
                }
                self.notify_firmware(&state);
                self.firmware.updates = Self::collect_firmware_updates(&state);
                self.firmware.state = Some(Arc::from(state));
                self.watch_firmware(cx);
                let open: Vec<String> = self.firmware.details.keys().cloned().collect();
                for id in open {
                    self.load_firmware_detail(&id, cx);
                }
            }
        }
        cx.notify();
    }

    /// Reads again when fwupd says something changed (a device was plugged in, an update
    /// finished, new metadata arrived), a second after the last signal. Starts once.
    fn watch_firmware(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.firmware.watching, true) {
            return;
        }
        let (tx, mut rx) = mpsc::unbounded::<()>();
        std::thread::spawn(move || {
            loop {
                if let Ok(Some(client)) = Client::system()
                    && let Ok(mut watch) = client.watch()
                {
                    while watch.changed() {
                        if tx.unbounded_send(()).is_err() {
                            return;
                        }
                    }
                }
                if tx.is_closed() {
                    return;
                }
                // The bus went away: try again later.
                std::thread::sleep(std::time::Duration::from_secs(30));
            }
        });
        cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                // Let the burst end, then read once.
                loop {
                    cx.background_executor().timer(SIGNAL_DEBOUNCE).await;
                    let mut more = false;
                    while rx.try_recv().is_ok() {
                        more = true;
                    }
                    if !more {
                        break;
                    }
                }
                let alive =
                    this.update(cx, |s, cx| {
                        // A running job reads again when it ends; its own signals are not news.
                        // A queued one may wait long, or be cancelled.
                        if !s.jobs.iter().any(|j| {
                            j.op.is_firmware() && matches!(j.state, JobState::Running { .. })
                        }) {
                            s.reload_firmware(false, cx);
                        }
                    });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Reads the releases and the last result of a device; the page shows `Loading` until
    /// they are in. A page that is already loaded keeps showing what it has meanwhile.
    pub fn load_firmware_detail(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.firmware.details.contains_key(id) {
            self.firmware
                .details
                .insert(id.to_string(), Detail::Loading);
        }
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let key = id.clone();
            let read = cx
                .background_executor()
                .spawn(async move {
                    let client = Client::system()
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| emporio_core::fl!("core-firmware-unavailable"))?;
                    let releases = client.releases(&id).map_err(|e| e.to_string())?;
                    let results = client.results(&id).unwrap_or_else(|e| {
                        log::debug!("results of {id}: {e}");
                        None
                    });
                    let notes = releases
                        .iter()
                        .map(|r| emporio_core::appstream::description_blocks(&r.description))
                        .collect();
                    Ok::<_, String>(DeviceDetail {
                        releases,
                        notes,
                        results,
                    })
                })
                .await;
            this.update(cx, |s, cx| {
                s.firmware.details.insert(
                    key,
                    match read {
                        Ok(detail) => Detail::Ready(Arc::new(detail)),
                        Err(e) => Detail::Failed(e),
                    },
                );
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads what a `.cab` is for, and asks the user to confirm installing it.
    pub fn inspect_firmware_file(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let path = file.clone();
            let read = cx
                .background_executor()
                .spawn(async move {
                    let client = Client::system()
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| emporio_core::fl!("core-firmware-unavailable"))?;
                    client.details(&path).map_err(|e| e.to_string())
                })
                .await;
            this.update(cx, |s, cx| {
                s.firmware.file = Some(match read {
                    Ok(entries) if !entries.is_empty() => FileCheck::Ready { file, entries },
                    Ok(_) => FileCheck::Failed {
                        file,
                        error: emporio_core::fl!("fw-file-no-devices"),
                    },
                    Err(error) => FileCheck::Failed { file, error },
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Tells the desktop about new firmware once per device and version. The first check
    /// after startup only counts in a `--no-window` start.
    fn notify_firmware(&mut self, state: &FirmwareState) {
        let first = !std::mem::replace(&mut self.firmware.loaded, true);
        let mut fresh = Vec::new();
        for device in state.devices.iter().filter(|d| d.flags.updatable()) {
            let Some(release) = state
                .upgrades
                .get(&device.id)
                .and_then(|l| l.iter().find(|r| !r.flags.blocked()))
            else {
                continue;
            };
            if self
                .firmware
                .notified
                .insert((device.id.clone(), release.version.clone()))
            {
                fresh.push(device.name.clone());
            }
        }
        let initial = self.daemon.as_ref().is_some_and(|d| d.notify_initial);
        if fresh.is_empty() || (first && !initial) {
            return;
        }
        let Some(daemon) = &self.daemon else { return };
        let summary = emporio_core::fl!("fw-notify-available", count = fresh.len());
        let body = fresh.join(", ");
        let notifier = daemon.notifier.clone();
        std::thread::spawn(move || {
            if let Err(e) = futures::executor::block_on(notifier.send(
                crate::daemon::Kind::Firmware,
                summary,
                body,
            )) {
                log::warn!("firmware update notification: {e}");
            }
        });
    }

    /// A job ended: a device or a remote changed, or the metadata did.
    pub(super) fn firmware_job_finished(
        &mut self,
        id: u64,
        op: &Op,
        outcome: Result<(), &str>,
        cx: &mut Context<Self>,
    ) {
        if !op.is_firmware() {
            return;
        }
        self.firmware.end_request(id);
        match op {
            // An empty message is a cancelled job: it says nothing about the metadata.
            Op::FirmwareRefresh { .. } => match outcome {
                Ok(()) => self.firmware.refresh_error = None,
                Err(e) if !e.is_empty() => self.firmware.refresh_error = Some(e.to_string()),
                Err(_) => {}
            },
            Op::FirmwareInstall { device_id, .. } if outcome.is_ok() => {
                if let Some(state) = self.firmware.state.clone()
                    && let Some(device) = state.devices.iter().find(|d| &d.id == device_id)
                {
                    self.firmware.installed(device);
                }
            }
            _ => {}
        }
        self.reload_firmware(false, cx);
    }

    /// fwupd asks the user to do something during job `id`, or `after` it.
    pub(super) fn firmware_request(
        &mut self,
        id: u64,
        message: String,
        image: Option<String>,
        after: bool,
    ) {
        let Some(job) = self.jobs.iter().find(|j| j.id == id) else {
            return;
        };
        let request = FirmwareRequest {
            job: id,
            title: job.title.clone(),
            message,
            image,
        };
        self.firmware.ask(request, after);
    }
}

#[cfg(test)]
mod tests {
    use emporio_core::fwupd::{DeviceFlags, ReleaseFlags};

    use super::*;

    fn device(id: &str, parent: &str, name: &str, flags: DeviceFlags) -> Device {
        Device {
            id: id.into(),
            parent_id: parent.into(),
            name: name.into(),
            flags,
            ..Device::default()
        }
    }

    #[test]
    fn tree_puts_children_under_parents_and_orphans_at_the_root() {
        let devices = [
            device("child", "dock", "Port", DeviceFlags::NONE),
            device("dock", "", "Dock", DeviceFlags::NONE),
            device("orphan", "gone", "Camera", DeviceFlags::NONE),
            device("bios", "", "BIOS", DeviceFlags::INTERNAL),
            device("loop", "loop", "Self", DeviceFlags::NONE),
        ];
        let names = |internal, update: &str| -> Vec<(String, usize)> {
            device_tree(&devices, |d| d.id == update, internal)
                .iter()
                .map(|r| (r.device.name.clone(), r.depth))
                .collect()
        };
        assert_eq!(names(true, ""), [("BIOS".to_string(), 0)]);
        // The root with an update comes first; a device that is its own parent is a root.
        assert_eq!(
            names(false, "orphan"),
            [
                ("Camera".to_string(), 0),
                ("Dock".to_string(), 0),
                ("Port".to_string(), 1),
                ("Self".to_string(), 0)
            ]
        );
    }

    #[test]
    fn only_a_plain_update_installs_without_asking() {
        let dev = device("d", "", "D", DeviceFlags::NONE);
        let up = |flags| Release {
            version: "2".into(),
            flags,
            ..Release::default()
        };
        assert!(is_plain_install(&dev, &up(ReleaseFlags::IS_UPGRADE)));
        assert!(!is_plain_install(
            &dev,
            &up(ReleaseFlags::IS_UPGRADE | ReleaseFlags::IS_COMMUNITY)
        ));
        let fde = device("d", "", "D", DeviceFlags::AFFECTS_FDE);
        assert!(!is_plain_install(&fde, &up(ReleaseFlags::IS_UPGRADE)));
        let mut message = up(ReleaseFlags::IS_UPGRADE);
        message.update_message = "Unplug the dock".into();
        assert!(!is_plain_install(&dev, &message));
        let downgrade = up(ReleaseFlags::IS_DOWNGRADE);
        assert!(!is_plain_install(&dev, &downgrade));
    }

    #[test]
    fn updates_list_skips_blocked_and_end_of_life_and_sorts_by_name() {
        let updatable = DeviceFlags::UPDATABLE;
        let state = FirmwareState {
            devices: vec![
                device("z", "", "zeta", updatable),
                device("a", "", "Alpha", updatable),
                device("e", "", "Old", updatable | DeviceFlags::END_OF_LIFE),
                device("n", "", "Fixed", DeviceFlags::NONE),
            ],
            upgrades: ["z", "a", "e", "n"]
                .into_iter()
                .map(|id| {
                    (
                        id.to_string(),
                        vec![
                            Release {
                                version: "blocked".into(),
                                flags: ReleaseFlags::BLOCKED_VERSION,
                                ..Release::default()
                            },
                            Release {
                                version: "2".into(),
                                ..Release::default()
                            },
                        ],
                    )
                })
                .collect(),
            ..FirmwareState::default()
        };
        let list = Store::collect_firmware_updates(&state);
        let names: Vec<_> = list
            .iter()
            .map(|(d, r)| (d.name.as_str(), r.version.as_str()))
            .collect();
        assert_eq!(names, [("Alpha", "2"), ("zeta", "2")]);
    }

    #[test]
    fn a_request_for_after_the_update_outlives_its_job() {
        let request = |job, message: &str| FirmwareRequest {
            job,
            title: String::new(),
            message: message.into(),
            image: None,
        };
        let shown = |slot: &FirmwareSlot| slot.shown_request().map(|r| r.message.clone());
        let mut slot = FirmwareSlot::default();
        slot.ask(request(1, "do not power off"), false);
        slot.ask(request(1, "replug"), true);
        slot.end_request(1);
        assert_eq!(shown(&slot).as_deref(), Some("replug"));
        // The next job's own request covers it only while that job runs.
        slot.ask(request(2, "keep plugged"), false);
        assert_eq!(shown(&slot).as_deref(), Some("keep plugged"));
        slot.end_request(2);
        assert_eq!(shown(&slot).as_deref(), Some("replug"));
        slot.dismiss_request();
        assert_eq!(shown(&slot), None);
    }

    #[test]
    fn a_shutdown_only_device_asks_for_a_shutdown() {
        let mut slot = FirmwareSlot::default();
        slot.installed(&device("a", "", "A", DeviceFlags::NEEDS_REBOOT));
        assert!(!slot.needs_shutdown());
        slot.installed(&device("b", "", "B", DeviceFlags::NEEDS_SHUTDOWN));
        assert!(slot.needs_shutdown());
    }

    #[test]
    fn installing_the_same_version_is_a_reinstall() {
        let mut dev = device("d", "", "D", DeviceFlags::NONE);
        dev.version = "1.2".into();
        let release = |version: &str, flags| Release {
            version: version.into(),
            flags,
            ..Release::default()
        };
        assert_eq!(
            install_kind(&dev, &release("1.2", ReleaseFlags::NONE)),
            InstallKind::Reinstall
        );
        assert_eq!(
            install_kind(&dev, &release("1.3", ReleaseFlags::IS_UPGRADE)),
            InstallKind::Update
        );
        assert_eq!(
            install_kind(&dev, &release("1.1", ReleaseFlags::IS_DOWNGRADE)),
            InstallKind::Downgrade
        );
    }
}
