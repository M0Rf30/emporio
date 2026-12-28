//! Everything the UI shows that comes from emporio-core: installations, the catalog,
//! Flathub collections, images, and the transaction queue. All blocking work runs on the
//! background executor; the store only holds results and notifies observers.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime},
};

use emporio_core::{
    App, Icon, Installation, InstalledRef, RefKey, RefKind, Remote, Scope, Update,
    appstream::{self, Catalog},
    bundle,
    config::{
        Distribution, Environment,
        curated::{self, Article, Location},
        markdown,
        watch::Watcher,
    },
    flathub::{Collection, Flathub, Hit, Picks},
    flatpakref::{self, Loaded, Source},
    images::ImageCache,
    install, refresh,
    transaction::{self, Canceller, Event, Op},
};
use futures::{StreamExt, channel::mpsc};
use gpui::{Context, Task};

use crate::{daemon::Handle, widgets::TagState};

mod extstate;
mod fwstate;
mod prestate;
mod sysapps;
mod sysstate;
pub use extstate::*;
pub use fwstate::*;
pub use prestate::*;
pub use sysapps::*;
pub use sysstate::*;

/// Finished jobs kept in the queue list.
const KEEP_FINISHED: usize = 30;
/// Finished jobs the Activity page remembers.
const KEEP_HISTORY: usize = 200;

fn remember(history: &mut Vec<Finished>, finished: Finished) {
    history.push(finished);
    let excess = history.len().saturating_sub(KEEP_HISTORY);
    history.drain(..excess);
}
/// Hits fetched for each Explore section: the shelf shows the first few, "See all" the rest.
const SECTION_SIZE: u32 = 30;
/// After this long without an answer Flathub counts as unreachable, so Explore can say so
/// instead of showing skeletons for the 30 s of the general timeout.
const EXPLORE_TIMEOUT: Duration = Duration::from_secs(12);
/// How long `.changed` stays untouched before an installation change is acted on: one flatpak
/// command touches it several times.
const INSTALLATION_QUIET: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

/// What [`Store::open_ref`] read from a file.
#[derive(Clone)]
enum Opened {
    Ref(Arc<Loaded>),
    Bundle(Arc<bundle::Loaded>),
}

pub struct Section {
    pub collection: Collection,
    pub hits: Load<Vec<Hit>>,
}

enum Image {
    Pending,
    Ready(PathBuf),
    Failed,
}

#[derive(Clone, Debug)]
pub enum JobState {
    Queued,
    Running {
        step: Option<String>,
        percent: Option<u8>,
        speed: Option<String>,
    },
    Done,
    Failed(String),
    Cancelled,
}

/// How a finished job ended.
#[derive(Clone, Debug)]
pub enum Outcome {
    Done,
    Failed(String),
    Cancelled,
}

/// A job that has ended, kept in memory for the session (Activity's history).
#[derive(Clone, Debug)]
pub struct Finished {
    pub title: String,
    pub op: Op,
    pub outcome: Outcome,
    /// Unix seconds.
    pub at: i64,
}

/// What the installed list shows besides the ref itself, computed in the background.
#[derive(Clone, Debug, Default)]
pub struct RefMeta {
    /// The version the deployed app names (apps only).
    pub version: Option<String>,
    /// Bytes on disk.
    pub size: u64,
}

pub struct Job {
    pub id: u64,
    pub title: String,
    pub op: Op,
    pub state: JobState,
    canceller: Option<Canceller>,
    cancel_requested: bool,
}

impl Job {
    pub fn active(&self) -> bool {
        matches!(self.state, JobState::Queued | JobState::Running { .. })
    }

    /// Whether Cancel still works: not for a firmware job that is writing to its device.
    pub fn cancellable(&self) -> bool {
        self.canceller.as_ref().is_none_or(Canceller::cancellable)
    }

    /// Whether this job installs, updates or removes a ref `key` names.
    pub fn touches(&self, key: &RefKey) -> bool {
        self.op.touches(key)
    }
}

/// Whether `op` is an "update all" of a scope (what [`Store::enqueue_update_all`] queues, with no
/// ids) and a ref `key` names has a pending update in that scope, so the job is about to update
/// it too.
fn updates_all_touches(op: &Op, key: &RefKey, updates: &[Update]) -> bool {
    match op {
        Op::Update { ids, scope } if ids.is_empty() => updates
            .iter()
            .any(|u| u.scope == *scope && key.matches(u.scope, &u.id, Some(&u.branch))),
        _ => false,
    }
}

/// The queued or running job that installs, updates or removes a ref `key` names.
fn active_job<'a>(jobs: &'a [Job], updates: &[Update], key: &RefKey) -> Option<&'a Job> {
    jobs.iter()
        .find(|j| j.active() && (j.touches(key) || updates_all_touches(&j.op, key, updates)))
}

/// The last job that touched a ref `key` names, when it failed.
fn failed_job<'a>(jobs: &'a [Job], key: &RefKey) -> Option<&'a Job> {
    jobs.iter()
        .rev()
        .find(|j| j.touches(key))
        .filter(|j| matches!(j.state, JobState::Failed(_)))
}

/// The tag of the ref `key` names, by precedence: the active job (running, else queued), a
/// failed last job, a pending update, installed, not installed. A key that names several refs
/// (`RefKey::any`) answers for the first that has something to show.
fn tag_for(jobs: &[Job], updates: &[Update], installed: &[InstalledRef], key: &RefKey) -> TagState {
    if let Some(job) = active_job(jobs, updates, key) {
        return match &job.state {
            JobState::Running { percent, .. } => match job.op {
                Op::Uninstall { .. } => TagState::Removing,
                Op::Update { .. } => TagState::Installing {
                    percent: percent.unwrap_or(0),
                    updating: true,
                },
                _ => TagState::Installing {
                    percent: percent.unwrap_or(0),
                    updating: false,
                },
            },
            _ => {
                let before = jobs
                    .iter()
                    .take_while(|j| j.id != job.id)
                    .filter(|j| matches!(j.state, JobState::Queued))
                    .count();
                TagState::Queued {
                    position: Some(before + 1),
                }
            }
        };
    }
    if failed_job(jobs, key).is_some() {
        return TagState::Failed;
    }
    if updates
        .iter()
        .any(|u| key.matches(u.scope, &u.id, Some(&u.branch)))
    {
        TagState::Update { solid: false }
    } else if installed.iter().any(|r| r.is(key)) {
        TagState::Open
    } else {
        TagState::Get { solid: false }
    }
}

/// The offering of an id that `key` and the installed copies point to: the source an installed
/// copy came from, else one in that copy's installation and branch (an app installed from a
/// file), else the first that `key` names, else the default. `sources` is
/// [`Catalog::sources`], default first.
fn pick_source<'a>(
    sources: &'a [App],
    installed: &[InstalledRef],
    key: &RefKey,
) -> Option<&'a App> {
    let copies = || {
        installed
            .iter()
            .filter(|r| r.kind == RefKind::App && r.is(key))
    };
    let from = |r: &InstalledRef, remote: bool| {
        sources.iter().find(|a| {
            a.scope == Some(r.scope) && a.branch() == r.branch && (!remote || a.remote == r.origin)
        })
    };
    copies()
        .find_map(|r| from(r, true))
        .or_else(|| copies().find_map(|r| from(r, false)))
        .or_else(|| {
            sources.iter().find(|a| {
                a.scope
                    .is_some_and(|s| key.matches(s, &a.id, Some(a.branch())))
            })
        })
        .or_else(|| sources.first())
}

/// Which catalog entry [`Store::page_memo`] holds.
type PageKey = (String, Option<Scope>, String, String, u64);

pub struct Store {
    pub installations: Vec<Installation>,
    pub remotes: Vec<Remote>,
    pub catalog: Arc<Catalog>,
    pub catalog_loading: bool,
    /// Fresh appstream data is being fetched.
    pub appstream_busy: bool,
    /// Bumped by each [`Store::refresh_appstream`], so a slow older one is dropped.
    appstream_generation: u64,
    /// The appstream files `catalog` was parsed from; a refresh that leaves them as they were
    /// does not parse them again.
    catalog_stamp: Vec<FileStamp>,
    /// Main categories with app counts, most populated first.
    pub categories: Vec<(String, usize)>,
    pub installed: Vec<InstalledRef>,
    /// Bumped by each [`Store::reload_installed`], so a slow older read is dropped.
    installed_generation: u64,
    /// When the installations were last read, to tell whether `.changed` is news.
    installations_read: SystemTime,
    /// Bumped by each [`Store::set_catalog`], for what is derived from the catalog.
    catalog_rev: u64,
    /// The offering of each app the user picked on its page: installation, remote and branch.
    chosen: HashMap<String, (Scope, String, String)>,
    /// The offering the app page last showed, as an `Arc` to draw from: its id, installation,
    /// remote, branch and the catalog revision.
    page_memo: Option<(PageKey, Arc<App>)>,
    /// Installed apps the catalog lacks, described by what their deploy ships.
    local: HashMap<String, App>,
    /// Bumped by each [`Store::refresh_local`], so a slow older one is dropped.
    local_generation: u64,
    pub updates: Vec<Update>,
    pub updates_checking: bool,
    /// Unix seconds when the last update check started, for the periodic one.
    updates_started: Option<i64>,
    /// A reload was requested while one was running.
    updates_stale: bool,
    pub updates_error: Option<String>,
    /// Whether the `flatpak` binary is reachable; every action needs it.
    pub flatpak: bool,
    /// The distributor's configuration: blocklists, EOL overrides, curated page.
    pub dist: Arc<Distribution>,
    /// Curated articles by location, parsed.
    pub articles: HashMap<Location, Load<Arc<Vec<markdown::Block>>>>,
    /// Curated article feeds by location.
    pub feeds: HashMap<Location, Load<Arc<Vec<Article>>>>,
    watcher: Option<Watcher>,
    reload_tx: mpsc::UnboundedSender<()>,
    /// Watches the installations' `.changed` files (the paths are kept to tell when they differ).
    installations_watcher: Option<(Vec<PathBuf>, Watcher)>,
    installations_tx: mpsc::UnboundedSender<()>,
    /// Installations, installed refs and `flatpak` availability are known.
    pub ready: bool,
    pub sections: Vec<Section>,
    /// Flathub's picks for the Explore hero: the app of the day, then the apps of the week.
    pub picks: Load<Picks>,
    /// Bumped whenever Explore is fetched again, so slow older answers are dropped.
    explore_generation: u64,
    /// Unix seconds when Explore was last fetched.
    explore_loaded: Option<i64>,
    pub jobs: Vec<Job>,
    /// Jobs that ended during this session, oldest first.
    pub history: Vec<Finished>,
    /// Version and size of installed refs by commit; filled in the background.
    pub ref_meta: HashMap<String, RefMeta>,
    /// `ref_meta` is still being computed.
    pub ref_meta_busy: bool,
    ref_meta_generation: u64,
    /// Bumped whenever what the installed and updates lists derive from changes.
    pub lists_rev: u64,
    /// Unix seconds of the last finished update check.
    pub updates_checked: Option<i64>,
    /// A transient message (a failed launch, ...), dismissed by the user.
    pub notice: Option<String>,
    /// Apps opened by id: from the catalog, else fetched from Flathub.
    pub apps: HashMap<String, Load<Arc<App>>>,
    flathub: Flathub,
    image_cache: ImageCache,
    images: HashMap<String, Image>,
    next_job: u64,
    /// Every file opened this session, by app id, for history to return to.
    files: HashMap<String, Opened>,
    /// The flatpakref whose page is on screen (see [`Store::show_file`]): installing that
    /// app uses the file.
    pub refs: HashMap<String, Arc<Loaded>>,
    /// The `.flatpak` bundle whose page is on screen: installing that app uses the file.
    pub bundles: HashMap<String, Arc<bundle::Loaded>>,
    sections_requested: bool,
    /// The D-Bus side: search provider data and notifications. `None` without a session bus.
    daemon: Option<Handle>,
    /// Refs that had updates at the last check, once there was one.
    updates_seen: Option<HashSet<String>>,
    /// Permissions, sizes and expanded sections of the app page.
    pub details: crate::details::Details,
    /// The Flathub account: session, sign-in and bookmarks.
    pub accounts: crate::account::Accounts,
    /// Override editors, portal permissions and what updates would grant.
    pub perms: crate::perms::Perms,
    /// Ratings and reviews from ODRS.
    pub reviews: crate::reviews::Reviews,
    /// Default apps for file types, per installed app.
    pub mime: crate::mime_ui::Mime,
    /// The apps that ship with the operating system image.
    sysapps: SystemApps,
    /// The operating system, when systemd-sysupdate or rpm-ostree manages it.
    pub system: SystemSlot,
    /// System and configuration extensions, shown on the OS page.
    pub ext: ExtSlot,
    /// The firmware of the devices, when fwupd manages it.
    pub firmware: FirmwareSlot,
    /// The distributor's preinstall list.
    preinstall: PreinstallSlot,
}

impl Store {
    pub fn new(daemon: Option<Handle>, cx: &mut Context<Self>) -> Self {
        let sections = [
            Collection::Popular,
            Collection::Trending,
            Collection::RecentlyUpdated,
        ]
        .into_iter()
        .map(|collection| Section {
            collection,
            hits: Load::Loading,
        })
        .collect();
        let (reload_tx, mut reload_rx) = mpsc::unbounded();
        let (installations_tx, mut installations_rx) = mpsc::unbounded();
        let mut store = Store {
            installations: Vec::new(),
            catalog_rev: 0,
            chosen: HashMap::new(),
            page_memo: None,
            local: HashMap::new(),
            local_generation: 0,
            remotes: Vec::new(),
            catalog: Arc::new(Catalog::default()),
            catalog_loading: true,
            appstream_busy: false,
            appstream_generation: 0,
            categories: Vec::new(),
            installed: Vec::new(),
            installed_generation: 0,
            installations_read: SystemTime::now(),
            updates: Vec::new(),
            updates_checking: false,
            updates_started: None,
            updates_stale: false,
            updates_error: None,
            flatpak: false,
            dist: Arc::new(Distribution::load()),
            articles: HashMap::new(),
            feeds: HashMap::new(),
            watcher: None,
            reload_tx,
            installations_watcher: None,
            installations_tx,
            ready: false,
            sections,
            jobs: Vec::new(),
            history: Vec::new(),
            catalog_stamp: Vec::new(),
            ref_meta: HashMap::new(),
            ref_meta_busy: false,
            ref_meta_generation: 0,
            lists_rev: 0,
            updates_checked: None,
            notice: None,
            apps: HashMap::new(),
            flathub: Flathub::new(),
            image_cache: ImageCache::new(),
            images: HashMap::new(),
            next_job: 0,
            files: HashMap::new(),
            refs: HashMap::new(),
            bundles: HashMap::new(),
            picks: Load::Loading,
            explore_generation: 0,
            explore_loaded: None,
            sections_requested: false,
            daemon,
            updates_seen: None,
            details: Default::default(),
            accounts: Default::default(),
            perms: Default::default(),
            reviews: Default::default(),
            mime: Default::default(),
            sysapps: SystemApps::default(),
            system: SystemSlot::default(),
            ext: ExtSlot::default(),
            firmware: FirmwareSlot::default(),
            preinstall: PreinstallSlot::default(),
        };
        if let Some(daemon) = &store.daemon {
            daemon.shared.publish_distribution(store.dist.clone());
        }
        store.watch();
        store.watch_installations();
        cx.spawn(async move |this, cx| {
            while reload_rx.next().await.is_some() {
                if this.update(cx, |s, cx| s.reload_distribution(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // Installs, updates and removals made outside emporio. Our own jobs sync when they
        // finish, so changes during one are left to it.
        cx.spawn(async move |this, cx| {
            while installations_rx.next().await.is_some() {
                let synced = this.update(cx, |s, cx| {
                    let busy = s
                        .jobs
                        .iter()
                        .any(|j| matches!(j.state, JobState::Running { .. }));
                    // Our own jobs touch `.changed` too, before the read their end makes.
                    if s.ready
                        && !busy
                        && refresh::changed_since(&install::watch_paths(), s.installations_read)
                    {
                        s.sync_installations(false, cx);
                    }
                });
                if synced.is_err() {
                    break;
                }
            }
        })
        .detach();
        // Periodic update checks, every `update_check_interval` minutes after the last check
        // of any kind. The configuration is looked at every minute, so a new interval (or a
        // turned-off check) applies at once instead of after the old wait.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                let checked = this.update(cx, |s, cx| {
                    if s.ready
                        && refresh::update_check_due(
                            unix_now(),
                            s.updates_started,
                            s.dist.config.update_check_interval,
                        )
                    {
                        s.reload_updates(cx);
                    }
                    s.check_system_if_due(cx);
                    s.check_firmware_if_due(cx);
                });
                if checked.is_err() {
                    break;
                }
            }
        })
        .detach();
        store.load_local(cx);
        store.load_system_apps(cx);
        store.start_account(cx);
        store.reload_system(false, cx);
        store.reload_extensions(cx);
        store.reload_firmware(false, cx);
        store.reload_preinstall(cx);
        store
    }

    /// Fetches the Explore sections and the hero's picks once, when a window first needs them.
    /// A process kept running in the background shows the same window many times: data that
    /// failed, or is old, is fetched again then (what is shown stays until the answer).
    pub fn ensure_sections(&mut self, cx: &mut Context<Self>) {
        let failed = matches!(self.picks, Load::Failed(_))
            || self
                .sections
                .iter()
                .any(|s| matches!(s.hits, Load::Failed(_)));
        let current = self
            .explore_loaded
            .is_some_and(|at| !refresh::explore_stale(unix_now(), at));
        if std::mem::replace(&mut self.sections_requested, true) && current && !failed {
            return;
        }
        for section in &mut self.sections {
            if matches!(section.hits, Load::Failed(_)) {
                section.hits = Load::Loading;
            }
        }
        if matches!(self.picks, Load::Failed(_)) {
            self.picks = Load::Loading;
        }
        self.load_explore(cx);
        cx.notify();
    }

    /// Asks Flathub for Explore again, showing skeletons until it answers: the offline
    /// banner's Retry and the refresh button. Does nothing before Explore was first needed.
    /// Images that could not be downloaded (offline) are tried again too.
    pub fn reload_explore(&mut self, cx: &mut Context<Self>) {
        self.images
            .retain(|_, image| !matches!(image, Image::Failed));
        if !self.sections_requested {
            return;
        }
        for section in &mut self.sections {
            section.hits = Load::Loading;
        }
        self.picks = Load::Loading;
        self.load_explore(cx);
        cx.notify();
    }

    fn load_explore(&mut self, cx: &mut Context<Self>) {
        self.explore_generation += 1;
        self.explore_loaded = Some(unix_now());
        self.load_sections(cx);
        self.load_picks(cx);
    }

    // Distributor configuration

    /// Whether blocklists allow offering `id` (installed apps and updates ignore this).
    pub fn visible(&self, id: &str) -> bool {
        !self.dist.policy.is_blocked(id)
    }

    /// Watches the files the current configuration was read from.
    fn watch(&mut self) {
        let files = self.dist.watched_files();
        let tx = self.reload_tx.clone();
        self.watcher = if files.is_empty() {
            None
        } else {
            Watcher::new(&files, move || {
                tx.unbounded_send(()).ok();
            })
            .inspect_err(|e| log::warn!("not watching the configuration: {e}"))
            .ok()
        };
    }

    /// Watches every installation's `.changed` file, or its directory while it does not exist.
    /// Keeps the current watcher when nothing to watch changed.
    fn watch_installations(&mut self) {
        let files = install::watch_paths();
        if self
            .installations_watcher
            .as_ref()
            .is_some_and(|(watched, _)| *watched == files)
        {
            return;
        }
        let tx = self.installations_tx.clone();
        self.installations_watcher = Watcher::with_quiet(&files, INSTALLATION_QUIET, move || {
            tx.unbounded_send(()).ok();
        })
        .inspect_err(|e| log::warn!("not watching the installations: {e}"))
        .ok()
        .map(|watcher| (files, watcher));
    }

    /// Reads the configuration again, on a file change.
    fn reload_distribution(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let dist = cx
                .background_executor()
                .spawn(async { Distribution::try_load() })
                .await;
            this.update(cx, |s, cx| {
                // A configuration that does not parse must not drop the blocklists in force.
                let dist = match dist {
                    Ok(dist) => dist,
                    Err(e) => {
                        log::warn!("distributor configuration not reloaded: {e}");
                        return;
                    }
                };
                s.dist = Arc::new(dist);
                if let Some(daemon) = &s.daemon {
                    daemon.shared.publish_distribution(s.dist.clone());
                }
                s.categories = s.visible_categories();
                // Apps that could not be fetched may be fetchable now.
                s.apps.retain(|_, app| !matches!(app, Load::Failed(_)));
                s.watch();
                s.refresh_documents(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn visible_categories(&self) -> Vec<(String, usize)> {
        self.catalog.categories_where(|app| self.visible(&app.id))
    }

    /// A curated app: from the catalog or Flathub, fetched on first use. `None` until the
    /// first request has been made; a failed fetch stays `Failed` until the next reload.
    pub fn curated_app(&mut self, id: &str, cx: &mut Context<Self>) -> Load<Arc<App>> {
        if !self.apps.contains_key(id) {
            self.open_app(id, cx);
        }
        self.apps.get(id).cloned().unwrap_or(Load::Loading)
    }

    /// The parsed markdown at `location`, fetched on first use.
    pub fn article(
        &mut self,
        location: &Location,
        cx: &mut Context<Self>,
    ) -> Load<Arc<Vec<markdown::Block>>> {
        if !self.articles.contains_key(location) {
            self.articles.insert(location.clone(), Load::Loading);
            self.fetch_article(location.clone(), cx);
        }
        self.articles[location].clone()
    }

    fn fetch_article(&self, location: Location, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let at = location.clone();
            let parsed = cx
                .background_executor()
                .spawn(async move { at.read_text().map(|text| markdown::parse(&text)) })
                .await;
            this.update(cx, |s, cx| {
                let state = match parsed {
                    Ok(blocks) => Load::Ready(Arc::new(blocks)),
                    // What is on screen stays, rather than turn into an error.
                    Err(_) if matches!(s.articles.get(&location), Some(Load::Ready(_))) => return,
                    Err(e) => Load::Failed(e.to_string()),
                };
                s.articles.insert(location, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The article list behind a curated `uri:`, fetched on first use.
    pub fn feed(&mut self, location: &Location, cx: &mut Context<Self>) -> Load<Arc<Vec<Article>>> {
        if !self.feeds.contains_key(location) {
            self.feeds.insert(location.clone(), Load::Loading);
            self.fetch_feed(location.clone(), cx);
        }
        self.feeds[location].clone()
    }

    fn fetch_feed(&self, location: Location, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let at = location.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let base = at
                        .local_path()
                        .and_then(|p| p.parent())
                        .unwrap_or(std::path::Path::new(""))
                        .to_path_buf();
                    curated::load_feed(&at, &base, &Environment::system())
                })
                .await;
            this.update(cx, |s, cx| {
                let state = match loaded {
                    Ok(list) => Load::Ready(Arc::new(list)),
                    Err(_) if matches!(s.feeds.get(&location), Some(Load::Ready(_))) => return,
                    Err(e) => Load::Failed(e.to_string()),
                };
                s.feeds.insert(location, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Re-reads every article and feed already shown, keeping the old content on screen
    /// until the new one is in.
    fn refresh_documents(&mut self, cx: &mut Context<Self>) {
        let articles: Vec<Location> = self.articles.keys().cloned().collect();
        let feeds: Vec<Location> = self.feeds.keys().cloned().collect();
        for location in articles {
            self.fetch_article(location, cx);
        }
        for location in feeds {
            self.fetch_feed(location, cx);
        }
    }

    /// The file for an image `location` once it is on disk (downloaded when remote).
    pub fn location_image(
        &mut self,
        location: &Location,
        cx: &mut Context<Self>,
    ) -> Option<PathBuf> {
        match location {
            Location::Path(path) => path.is_file().then(|| path.clone()),
            Location::Url(url) => self.image(url, cx),
        }
    }

    fn load_sections(&mut self, cx: &mut Context<Self>) {
        let generation = self.explore_generation;
        for ix in 0..self.sections.len() {
            let collection = self.sections[ix].collection;
            let flathub = Flathub::with_timeout(EXPLORE_TIMEOUT);
            cx.spawn(async move |this, cx| {
                let hits = cx
                    .background_executor()
                    .spawn(async move { flathub.collection(collection, 1, SECTION_SIZE) })
                    .await;
                this.update(cx, |s, cx| {
                    if s.explore_generation != generation {
                        return;
                    }
                    s.sections[ix].hits = match hits {
                        Ok(hits) => Load::Ready(hits),
                        // A shelf already showing stays, rather than turn into an error.
                        Err(_) if matches!(s.sections[ix].hits, Load::Ready(_)) => return,
                        Err(e) => Load::Failed(e.to_string()),
                    };
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// The app of the day and the apps of the week, for today's date (UTC, like Flathub's).
    fn load_picks(&mut self, cx: &mut Context<Self>) {
        let flathub = Flathub::with_timeout(EXPLORE_TIMEOUT);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let day = crate::widgets::date(now);
        let generation = self.explore_generation;
        cx.spawn(async move |this, cx| {
            let picks = cx
                .background_executor()
                .spawn(async move { flathub.picks(&day) })
                .await;
            this.update(cx, |s, cx| {
                if s.explore_generation != generation {
                    return;
                }
                s.picks = match picks {
                    Ok(picks) => Load::Ready(picks),
                    Err(_) if matches!(s.picks, Load::Ready(_)) => return,
                    Err(e) => Load::Failed(e.to_string()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Installations, remotes, then the catalog, installed refs and updates.
    fn load_local(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let bg = cx.background_executor().clone();
            let (installations, remotes) = bg.spawn(async { read_remotes() }).await;

            let sources = catalog_sources(&installations, &remotes);
            let catalog = bg.spawn(async move {
                let stamp = appstream_stamp(&sources, install::default_arch());
                (Catalog::load(&sources, install::default_arch()), stamp)
            });
            let for_installed = installations.clone();
            let installed = bg.spawn(async move { read_installed(&for_installed) });
            let flatpak = bg.spawn(async { transaction::available() });

            if this
                .update(cx, |s, cx| {
                    s.installations = installations;
                    s.remotes = remotes;
                    cx.notify();
                })
                .is_err()
            {
                return;
            }
            let installed = installed.await;
            let flatpak = flatpak.await;
            this.update(cx, |s, cx| {
                s.installed = installed;
                s.lists_rev += 1;
                s.load_ref_meta(cx);
                s.flatpak = flatpak;
                s.ready = true;
                // Jobs queued while `flatpak` was unknown.
                s.pump(cx);
                s.reload_updates(cx);
                cx.notify();
            })
            .ok();
            let (catalog, stamp) = catalog.await;
            this.update(cx, |s, cx| {
                s.catalog_stamp = stamp;
                s.set_catalog(catalog, cx);
                s.refresh_appstream(false, cx);
            })
            .ok();
        })
        .detach();
    }

    fn set_catalog(&mut self, catalog: Catalog, cx: &mut Context<Self>) {
        self.catalog = Arc::new(catalog);
        self.catalog_rev += 1;
        if let Some(daemon) = &self.daemon {
            daemon.shared.publish_catalog(self.catalog.clone());
        }
        self.categories = self.visible_categories();
        self.catalog_loading = false;
        self.lists_rev += 1;
        self.resolve_failed_apps();
        self.refresh_local(cx);
        cx.notify();
    }

    /// Describes the installed apps the catalog does not list from their own deploys, in the
    /// background. Waits for the catalog, which decides which those are.
    fn refresh_local(&mut self, cx: &mut Context<Self>) {
        if self.catalog_loading {
            return;
        }
        self.local_generation += 1;
        let generation = self.local_generation;
        let unlisted: Vec<(Installation, InstalledRef)> = self
            .installed
            .iter()
            .filter(|r| r.kind == RefKind::App && self.catalog.get(&r.id).is_none())
            .filter_map(|r| {
                let installation = self.installations.iter().find(|i| i.scope == r.scope)?;
                Some((installation.clone(), r.clone()))
            })
            .collect();
        cx.spawn(async move |this, cx| {
            let local = cx
                .background_executor()
                .spawn(async move {
                    let mut local = HashMap::new();
                    for (installation, r) in &unlisted {
                        if let Some(app) = install::local_app(installation, r) {
                            local.entry(r.id.clone()).or_insert(app);
                        }
                    }
                    local
                })
                .await;
            this.update(cx, |s, cx| {
                if s.local_generation == generation {
                    s.local = local;
                    s.lists_rev += 1;
                    s.resolve_failed_apps();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Fetches fresh appstream data through `flatpak`, then reloads the catalog from it:
    /// the cached data can be stale or, for a just-added remote, missing. A failure is shown
    /// when `report` (the user asked for it), else only logged.
    fn refresh_appstream(&mut self, report: bool, cx: &mut Context<Self>) {
        if !self.flatpak {
            return;
        }
        self.appstream_generation += 1;
        let generation = self.appstream_generation;
        self.appstream_busy = true;
        cx.notify();
        let sources = catalog_sources(&self.installations, &self.remotes);
        let known = self.catalog_stamp.clone();
        cx.spawn(async move |this, cx| {
            let (fetched, loaded) = cx
                .background_executor()
                .spawn(async move {
                    let fetched = transaction::refresh_appstream();
                    let arch = install::default_arch();
                    let stamp = appstream_stamp(&sources, arch);
                    // Nothing new on disk: the catalog on screen is already this one.
                    let loaded = (stamp != known).then(|| (Catalog::load(&sources, arch), stamp));
                    (fetched, loaded)
                })
                .await;
            this.update(cx, |s, cx| {
                // A newer refresh was started meanwhile and will have the last word.
                if s.appstream_generation != generation {
                    return;
                }
                s.appstream_busy = false;
                if let Err(e) = fetched {
                    log::warn!("appstream refresh: {e}");
                    if report {
                        s.notice = Some(emporio_core::fl!(
                            "shell-refresh-failed",
                            error = e.to_string()
                        ));
                    }
                }
                if let Some((catalog, stamp)) = loaded {
                    s.catalog_stamp = stamp;
                    s.set_catalog(catalog, cx);
                } else {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Checks `flatpak` again, then reloads the installations, the installed refs, the updates,
    /// the catalog (with fresh appstream data) and Explore: the refresh button, Ctrl+R and
    /// the banner's "Check again".
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load_system_apps(cx);
        self.reload_system(false, cx);
        self.reload_extensions(cx);
        self.reload_firmware(false, cx);
        if self.firmware.available {
            self.refresh_firmware_metadata(cx);
        }
        cx.spawn(async move |this, cx| {
            let flatpak = cx
                .background_executor()
                .spawn(async { transaction::available() })
                .await;
            this.update(cx, |s, cx| {
                s.flatpak = flatpak;
                s.pump(cx);
                s.sync_installations(true, cx);
                s.reload_explore(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads the installations again after something changed them (a job of ours, or another
    /// program): the remotes, then the installed refs and pending updates. The catalog is
    /// reloaded, with fresh appstream data, when the set of enabled remotes differs, or
    /// when `appstream` asks for it.
    fn sync_installations(&mut self, appstream: bool, cx: &mut Context<Self>) {
        // Taken before reading, so a change made while reading is not missed.
        self.installations_read = SystemTime::now();
        cx.spawn(async move |this, cx| {
            let (installations, remotes) = cx
                .background_executor()
                .spawn(async { read_remotes() })
                .await;
            this.update(cx, |s, cx| {
                let remotes_changed = catalog_sources(&installations, &remotes)
                    != catalog_sources(&s.installations, &s.remotes);
                s.installations = installations;
                s.remotes = remotes;
                if remotes_changed || appstream {
                    s.refresh_appstream(appstream, cx);
                }
                s.watch_installations();
                s.reload_installed(cx);
                s.reload_updates(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn reload_installed(&mut self, cx: &mut Context<Self>) {
        let installations = self.installations.clone();
        self.installed_generation += 1;
        let generation = self.installed_generation;
        cx.spawn(async move |this, cx| {
            let installed = cx
                .background_executor()
                .spawn(async move { read_installed(&installations) })
                .await;
            this.update(cx, |s, cx| {
                // A newer read was started meanwhile; this one may be older than it.
                if s.installed_generation != generation {
                    return;
                }
                s.installed = installed;
                s.lists_rev += 1;
                s.load_ref_meta(cx);
                s.refresh_local(cx);
                s.reload_preinstall(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn reload_updates(&mut self, cx: &mut Context<Self>) {
        if !self.flatpak {
            return;
        }
        if self.updates_checking {
            self.updates_stale = true;
            return;
        }
        self.updates_checking = true;
        self.updates_started = Some(unix_now());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let updates = cx
                .background_executor()
                .spawn(async { transaction::updates() })
                .await;
            this.update(cx, |s, cx| {
                s.updates_checking = false;
                if std::mem::take(&mut s.updates_stale) {
                    s.reload_updates(cx);
                    return;
                }
                match updates {
                    Ok(updates) => {
                        s.notify_updates(&updates);
                        s.updates = updates;
                        s.updates_error = None;
                        s.updates_checked = Some(unix_now());
                    }
                    Err(e) => s.updates_error = Some(e.to_string()),
                }
                s.lists_rev += 1;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Tells the desktop about refs that were not pending at the previous check. The very
    /// first check only counts when the process was started in the background.
    fn notify_updates(&mut self, updates: &[Update]) {
        let now: HashSet<String> = updates
            .iter()
            .map(|u| format!("{:?}:{}/{}/{}", u.scope, u.id, u.arch, u.branch))
            .collect();
        let first = self.updates_seen.is_none();
        let fresh = self
            .updates_seen
            .as_ref()
            .map_or(now.len(), |seen| now.difference(seen).count());
        self.updates_seen = Some(now);
        let Some(daemon) = &self.daemon else { return };
        if fresh == 0 || (first && !daemon.notify_initial) {
            return;
        }
        let notifier = daemon.notifier.clone();
        let total = updates.len();
        std::thread::spawn(move || {
            if let Err(e) = futures::executor::block_on(notifier.updates(fresh, total)) {
                log::warn!("update notification: {e}");
            }
        });
    }

    // Images

    /// The file for an icon or screenshot URL once it is on disk. The first call for a URL
    /// starts the download; later calls (while it runs, or after it failed) do not.
    pub fn image(&mut self, url: &str, cx: &mut Context<Self>) -> Option<PathBuf> {
        match self.images.get(url) {
            Some(Image::Ready(path)) => return Some(path.clone()),
            Some(Image::Pending | Image::Failed) => return None,
            None => {}
        }
        if let Some(path) = self.image_cache.cached(url) {
            self.images
                .insert(url.to_string(), Image::Ready(path.clone()));
            return Some(path);
        }
        self.images.insert(url.to_string(), Image::Pending);
        let cache = self.image_cache.clone();
        let url = url.to_string();
        cx.spawn(async move |this, cx| {
            let key = url.clone();
            let result = cx
                .background_executor()
                .spawn(async move { cache.fetch(&url) })
                .await;
            this.update(cx, |s, cx| {
                let state = match result {
                    Ok(path) => Image::Ready(path),
                    Err(e) => {
                        log::debug!("image {key}: {e}");
                        Image::Failed
                    }
                };
                s.images.insert(key, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
        None
    }

    pub fn icon(&mut self, icon: Option<&Icon>, cx: &mut Context<Self>) -> Option<PathBuf> {
        match icon? {
            Icon::Local(path) => Some(path.clone()),
            Icon::Remote(url) => self.image(url, cx),
        }
    }

    // Apps

    /// Makes `id` available in [`Store::apps`]: instantly from the catalog, else from Flathub.
    pub fn open_app(&mut self, id: &str, cx: &mut Context<Self>) {
        if matches!(self.apps.get(id), Some(Load::Ready(_) | Load::Loading)) {
            return;
        }
        if let Some(app) = self.known_app(id) {
            self.apps
                .insert(id.to_string(), Load::Ready(Arc::new(app.clone())));
            return;
        }
        self.apps.insert(id.to_string(), Load::Loading);
        let flathub = self.flathub.clone();
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let key = id.clone();
            let app = cx
                .background_executor()
                .spawn(async move {
                    flathub.app(&id).or_else(|e| {
                        // Old links name the component, `<id>.desktop`.
                        id.strip_suffix(".desktop")
                            .and_then(|id| flathub.app(id).ok())
                            .ok_or(e)
                    })
                })
                .await;
            this.update(cx, |s, cx| {
                // A bundle shown meanwhile describes itself.
                if s.bundles.contains_key(&key) {
                    return;
                }
                let state = match app {
                    Ok(app) => Load::Ready(Arc::new(app)),
                    // A flatpakref for a third-party app describes it well enough.
                    Err(_) if s.refs.contains_key(&key) => {
                        Load::Ready(Arc::new(s.refs[&key].info.to_app()))
                    }
                    // Another remote, an installed deploy or the OS lists it: the catalogs
                    // may have finished loading while Flathub answered.
                    Err(e) => match s.known_app(&key) {
                        Some(app) => Load::Ready(Arc::new(app.clone())),
                        None => Load::Failed(e.to_string()),
                    },
                };
                s.apps.insert(key, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Turns pages that failed to load, typically an id Flathub does not have opened before
    /// the catalogs of the other remotes, the installed deploys or the OS apps were read,
    /// into the app those now describe. Called whenever one of those finishes loading.
    pub(super) fn resolve_failed_apps(&mut self) {
        let failed: Vec<String> = self
            .apps
            .iter()
            .filter(|(_, load)| matches!(load, Load::Failed(_)))
            .map(|(id, _)| id.clone())
            .collect();
        for id in failed {
            if let Some(app) = self.known_app(&id) {
                let app = Arc::new(app.clone());
                self.apps.insert(id, Load::Ready(app));
            }
        }
    }

    /// Reads a flatpakref (downloading it when remote) or a `.flatpak` bundle file and makes
    /// its app available in [`Store::apps`]. Resolves to the app id.
    pub fn open_ref(
        &mut self,
        source: Source,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, String>> {
        cx.spawn(async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn(async move {
                    match &source {
                        Source::Path(path) if bundle::is_bundle(path) => {
                            bundle::load(path).map(|l| Opened::Bundle(Arc::new(l)))
                        }
                        _ => flatpakref::load(&source).map(|l| Opened::Ref(Arc::new(l))),
                    }
                })
                .await
                .map_err(|e: emporio_core::Error| e.to_string())?;
            let id = match &opened {
                Opened::Ref(loaded) => loaded.info.name.clone(),
                Opened::Bundle(loaded) => loaded.info.id.clone(),
            };
            this.update(cx, |s, cx| {
                // One file stands for an app at a time: the latest opened. Its page puts it
                // in effect.
                if s.shown_file() == Some(id.as_str()) {
                    s.show_file(None, cx);
                }
                s.files.insert(id.clone(), opened);
            })
            .map_err(|e| e.to_string())?;
            Ok(id)
        })
    }

    fn shown_file(&self) -> Option<&str> {
        self.refs
            .keys()
            .chain(self.bundles.keys())
            .next()
            .map(String::as_str)
    }

    /// Puts the file opened for `id` in effect, and any other out of it: a file decides what
    /// gets installed only while its own page is on screen. Jobs queued from it hold its
    /// path and run on.
    pub fn show_file(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        if self.shown_file() == id {
            return;
        }
        if let Some(old) = self.shown_file().map(str::to_string) {
            self.refs.clear();
            self.bundles.clear();
            // Described by the file: look it up again as for any other page.
            self.apps.remove(&old);
            self.details.forget_bundle_info(&old);
            self.open_app(&old, cx);
        }
        let Some((id, opened)) = id.and_then(|id| Some((id, self.files.get(id)?.clone()))) else {
            return;
        };
        match opened {
            Opened::Ref(loaded) => {
                self.refs.insert(id.to_string(), loaded);
                // A failed lookup from before may succeed now that there is a fallback.
                if matches!(self.apps.get(id), Some(Load::Failed(_))) {
                    self.apps.remove(id);
                }
            }
            Opened::Bundle(loaded) => {
                // The bundle's own description beats a cached page of the same id.
                self.apps.insert(
                    id.to_string(),
                    Load::Ready(Arc::new(loaded.info.app.clone())),
                );
                self.details
                    .set_bundle_info(id, Arc::new(crate::details::bundle_info(&loaded.info)));
                self.bundles.insert(id.to_string(), loaded);
            }
        }
        self.open_app(id, cx);
        cx.notify();
    }

    /// Whether the page of `id` shows a flatpakref that installs from somewhere other than
    /// Flathub, so nothing Flathub says about the id applies to it.
    pub fn foreign_ref(&self, id: &str) -> bool {
        self.refs.get(id).is_some_and(|loaded| {
            !loaded
                .info
                .url
                .as_deref()
                .is_some_and(|url| url.starts_with("https://dl.flathub.org/"))
        })
    }

    /// The installed app a key names (the first, user installation first, for a key that
    /// names several).
    pub fn installed_app(&self, key: &RefKey) -> Option<&InstalledRef> {
        self.installed
            .iter()
            .find(|r| r.kind == RefKind::App && r.is(key))
    }

    /// The ref the app page of `app` is about: its installation and branch, or any copy of a
    /// file's app, which does not say where it will go.
    pub fn page_key(&self, app: &App) -> RefKey {
        if self.bundles.contains_key(&app.id) || self.refs.contains_key(&app.id) {
            RefKey::any(&app.id)
        } else {
            app.ref_key()
        }
    }

    /// Every installed copy of the app `id`: its refs in each installation and on each branch.
    pub fn installed_copies<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a InstalledRef> {
        let key = RefKey::any(id);
        self.installed
            .iter()
            .filter(move |r| r.kind == RefKind::App && r.is(&key))
    }

    pub fn update_for(&self, key: &RefKey) -> Option<&Update> {
        self.updates
            .iter()
            .find(|u| key.matches(u.scope, &u.id, Some(&u.branch)))
    }

    /// The queued or running job that installs, updates or removes a ref `key` names.
    pub fn job_for(&self, key: &RefKey) -> Option<&Job> {
        active_job(&self.jobs, &self.updates, key)
    }

    /// The last job that touched a ref `key` names, when it failed: what a Retry tag runs again.
    pub fn failed_job_for(&self, key: &RefKey) -> Option<&Job> {
        failed_job(&self.jobs, key)
    }

    /// The tag of a ref `key` names on this machine, by precedence: the active job (running,
    /// else queued), a failed last job, a pending update, installed, not installed.
    /// [`RefKey::any`] gives the tag of an id as a whole, for the cards that stand for every
    /// source of an app.
    pub fn tag_state(&self, key: &RefKey) -> TagState {
        // An app of the operating system is always installed.
        if self.system_only(&key.id).is_some() {
            return TagState::Open;
        }
        tag_for(&self.jobs, &self.updates, &self.installed, key)
    }

    /// The remote and scope to install `app` from: the first (user first) enabled remote
    /// named like the app's origin, in the installation the entry was read from.
    pub fn install_target(&self, app: &App) -> Option<(Scope, &str)> {
        self.remotes
            .iter()
            .find(|r| r.enabled && r.name == app.remote && app.scope.is_none_or(|s| s == r.scope))
            .map(|r| (r.scope, r.name.as_str()))
    }

    /// The job that installs what `key` names from where the catalog lists it (the source of
    /// the installed copy, else the default one), else from Flathub; `None` when that remote
    /// is not configured here.
    pub fn install_op(&self, key: &RefKey) -> Option<Op> {
        let (app, remote, branch) = match self.source_for(key) {
            Some(app) => (Some(app), app.remote.as_str(), app.branch().to_string()),
            None => (None, "flathub", "stable".to_string()),
        };
        let remote = self.remotes.iter().find(|r| {
            r.enabled && r.name == remote && app.and_then(|a| a.scope).is_none_or(|s| s == r.scope)
        })?;
        Some(Op::Install {
            remote: remote.name.clone(),
            id: key.id.clone(),
            branch,
            scope: remote.scope,
        })
    }

    /// The offering of an app that a ref points to: the catalog entry of the source an
    /// installed copy came from, else the default. `None` when no remote lists the id.
    pub fn source_for(&self, key: &RefKey) -> Option<&App> {
        pick_source(self.catalog.sources(&key.id), &self.installed, key)
    }

    /// Every offering of `id`, the default one first.
    pub fn sources_of(&self, id: &str) -> &[App] {
        self.catalog.sources(id)
    }

    /// "2 sources" for the cards of an app that more than one remote, branch or installation
    /// offers.
    pub fn sources_hint(&self, id: &str) -> Option<String> {
        crate::widgets::sources_hint(self.catalog.sources(id).len())
    }

    /// The offering the app page of `id` shows: the one the user picked there, else the source
    /// of the installed copy, else the default.
    pub fn selected_source(&self, id: &str) -> Option<&App> {
        let sources = self.catalog.sources(id);
        self.chosen
            .get(id)
            .and_then(|(scope, remote, branch)| {
                sources.iter().find(|a| {
                    a.scope == Some(*scope) && a.remote == *remote && a.branch() == branch
                })
            })
            .or_else(|| self.source_for(&RefKey::any(id)))
    }

    /// Makes the app page of `id` show the offering of `remote` in the `scope` installation on
    /// `branch`.
    pub fn choose_source(&mut self, id: &str, scope: Scope, remote: &str, branch: &str) {
        self.set_choice(id, Some((scope, remote.to_string(), branch.to_string())));
    }

    /// Back to the default offering on the app page of `id`.
    pub fn reset_source(&mut self, id: &str) {
        self.set_choice(id, None);
    }

    /// Makes the app page of `key`'s id show the offering of the copy `key` names (the source
    /// it was installed from), for a page opened from a list row.
    pub fn choose_source_of(&mut self, key: &RefKey) {
        let choice = self
            .source_for(key)
            .and_then(|a| Some((a.scope?, a.remote.clone(), a.branch().to_string())));
        self.set_choice(&key.id, choice);
    }

    fn set_choice(&mut self, id: &str, choice: Option<(Scope, String, String)>) {
        self.forget_system_choice(id);
        match choice {
            Some(choice) => {
                self.chosen.insert(id.to_string(), choice);
            }
            None => {
                self.chosen.remove(id);
            }
        }
    }

    /// What the app page of `base`'s id shows: the selected offering of the catalog, else
    /// `base` itself (an app only Flathub, a file or an installed deploy knows). Files opened
    /// as an app keep their own description.
    pub fn page_app(&mut self, base: &Arc<App>) -> Arc<App> {
        if self.bundles.contains_key(&base.id) || self.refs.contains_key(&base.id) {
            return base.clone();
        }
        if let Some(app) = self.system_page(base) {
            return app;
        }
        let Some(source) = self.selected_source(&base.id) else {
            return base.clone();
        };
        let key = (
            source.id.clone(),
            source.scope,
            source.remote.clone(),
            source.branch().to_string(),
            self.catalog_rev,
        );
        if let Some((memo, app)) = &self.page_memo
            && *memo == key
        {
            return app.clone();
        }
        let app = Arc::new(source.clone());
        self.page_memo = Some((key, app.clone()));
        app
    }

    /// Runs what the tag of the ref `key` names offers: install, open, update, or the failed
    /// job again. `false` for a tag that is already running, which only shows the Activity
    /// page.
    pub fn press_tag(&mut self, key: &RefKey, cx: &mut Context<Self>) -> bool {
        let id = key.id.as_str();
        let name = self.name_of(id);
        match self.tag_state(key) {
            TagState::Get { .. } => {
                if let Some(op) = self.install_op(key) {
                    self.enqueue(
                        op,
                        emporio_core::fl!("shell-job-installing", name = name.to_string()),
                        cx,
                    );
                }
            }
            TagState::Open => {
                if self.system_only(id).is_some() {
                    self.launch_system(id, cx);
                } else if let Some(scope) = self.installed_app(key).map(|r| r.scope) {
                    self.launch(id, scope, cx);
                }
            }
            TagState::Update { .. } => {
                if let Some(u) = self.update_for(key) {
                    let op = Op::update_ref(id, &u.branch, u.scope);
                    self.enqueue(
                        op,
                        emporio_core::fl!("shell-job-updating", name = name.to_string()),
                        cx,
                    );
                }
            }
            TagState::Failed => {
                let failed = self.jobs.iter().rev().find(|j| j.touches(key));
                if let Some((op, title)) = failed.map(|j| (j.op.clone(), j.title.clone())) {
                    self.enqueue(op, title, cx);
                }
            }
            _ => return false,
        }
        true
    }

    /// Display name of an installed or updatable id: the catalog name, else the id.
    pub fn name_of(&self, id: &str) -> String {
        self.known_app(id)
            .map_or_else(|| id.to_string(), |a| a.name.clone())
    }

    /// The catalog entry of `id` (the source of its installed copy, else the default one),
    /// else what the installed app's own `.desktop` file says, else the operating system's.
    pub fn known_app(&self, id: &str) -> Option<&App> {
        self.known_app_of(&RefKey::any(id)).or_else(|| {
            // An `appstream:` link may carry the desktop file suffix the app's id lacks.
            self.known_app_of(&RefKey::any(id.strip_suffix(".desktop")?))
        })
    }

    /// [`Store::known_app`] for the copy a key names: the entry of the source it came from.
    pub fn known_app_of(&self, key: &RefKey) -> Option<&App> {
        self.source_for(key)
            .or_else(|| self.local.get(&key.id))
            .or_else(|| self.system_app(&key.id).map(|app| &**app))
    }

    /// Catalog apps matching `query` with their scores (see [`appstream::BEST_MATCH`]), best
    /// first, with the installed apps the catalog lacks (a bundle file's, say) that match
    /// mixed in by the same scoring.
    pub fn search(&self, query: &str, limit: usize) -> Vec<(u32, &App)> {
        let mut hits = self.catalog.search_scored(query, limit);
        let unlisted = self
            .local
            .values()
            .chain(self.system_apps().map(|(_, app)| &**app))
            .filter(|a| self.catalog.get(&a.id).is_none());
        hits.extend(appstream::search_among(unlisted, query));
        hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        hits.truncate(limit);
        hits
    }

    /// Where an installed app's updates come from.
    pub fn origin_of(&self, r: &InstalledRef) -> install::Origin {
        install::origin_of(&self.remotes, r)
    }

    /// Why `r` will never show up in the Updates page, when its origin cannot provide any.
    pub fn origin_notice(&self, r: &InstalledRef) -> Option<String> {
        match self.origin_of(r) {
            install::Origin::Remote => None,
            install::Origin::File => Some(emporio_core::fl!("shell-origin-file")),
            install::Origin::Disabled => Some(emporio_core::fl!(
                "shell-origin-disabled",
                remote = r.origin.to_string()
            )),
        }
    }

    /// The remote to offer replacing a file-installed app with: the one that lists the same
    /// branch of the app, when it is enabled in the installation the app is in.
    pub fn reinstall_target(&self, r: &InstalledRef) -> Option<&Remote> {
        let from = self
            .catalog
            .sources(&r.id)
            .iter()
            .find(|a| a.scope == Some(r.scope) && a.branch() == r.branch)?;
        self.remotes
            .iter()
            .find(|remote| remote.enabled && remote.scope == r.scope && remote.name == from.remote)
    }

    pub fn launch(&mut self, id: &str, scope: Scope, cx: &mut Context<Self>) {
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { transaction::launch(&id, scope) })
                .await;
            if let Err(e) = result {
                this.update(cx, |s, cx| {
                    s.notice = Some(e.to_string());
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    // Queue

    pub fn enqueue(&mut self, op: Op, title: String, cx: &mut Context<Self>) {
        if self.jobs.iter().any(|j| j.active() && j.op == op) {
            return;
        }
        self.next_job += 1;
        self.jobs.push(Job {
            id: self.next_job,
            title,
            op,
            state: JobState::Queued,
            canceller: None,
            cancel_requested: false,
        });
        // Drop the oldest finished jobs.
        let finished = self.jobs.iter().filter(|j| !j.active()).count();
        let mut excess = finished.saturating_sub(KEEP_FINISHED);
        self.jobs.retain(|j| {
            let drop = excess > 0 && !j.active();
            excess -= usize::from(drop);
            !drop
        });
        self.pump(cx);
        cx.notify();
    }

    /// Updates everything in each scope that has pending updates.
    pub fn enqueue_update_all(&mut self, cx: &mut Context<Self>) {
        let mut scopes: Vec<Scope> = Vec::new();
        for u in &self.updates {
            if !scopes.contains(&u.scope) {
                scopes.push(u.scope);
            }
        }
        for scope in scopes {
            self.enqueue(
                Op::Update {
                    ids: Vec::new(),
                    scope,
                },
                emporio_core::fl!("shell-job-updating-all"),
                cx,
            );
        }
        if self.system_update_count() > 0 {
            self.enqueue_system_action(cx);
        }
        self.install_all_firmware(cx);
    }

    /// Whether a job is running or will run: quitting would cut it short.
    pub fn has_active_jobs(&self) -> bool {
        self.jobs
            .iter()
            .any(|j| j.active() && (self.flatpak || is_system_op(&j.op) || j.op.is_firmware()))
    }

    pub fn cancel(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        match job.state {
            JobState::Queued => {
                job.state = JobState::Cancelled;
                remember(
                    &mut self.history,
                    Finished {
                        title: job.title.clone(),
                        op: job.op.clone(),
                        outcome: Outcome::Cancelled,
                        at: unix_now(),
                    },
                );
            }
            JobState::Running { .. } => {
                // A firmware job that started writing cannot be stopped: it runs on.
                job.cancel_requested |= job.canceller.as_ref().is_none_or(Canceller::cancel);
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn clear_finished(&mut self, cx: &mut Context<Self>) {
        self.jobs.retain(Job::active);
        self.history.clear();
        cx.notify();
    }

    /// Computes version and disk size of the installed refs that have none yet, apps first,
    /// a few at a time so the list fills in while it is on screen.
    fn load_ref_meta(&mut self, cx: &mut Context<Self>) {
        self.ref_meta_generation += 1;
        let generation = self.ref_meta_generation;
        let mut todo: Vec<(Installation, InstalledRef)> = self
            .installed
            .iter()
            .filter(|r| !self.ref_meta.contains_key(&r.commit))
            .filter_map(|r| {
                let installation = self.installations.iter().find(|i| i.scope == r.scope)?;
                Some((installation.clone(), r.clone()))
            })
            .collect();
        todo.sort_by_key(|(_, r)| r.kind == RefKind::Runtime);
        self.ref_meta_busy = !todo.is_empty();
        if todo.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            for chunk in todo.chunks(8) {
                let chunk = chunk.to_vec();
                let metas = cx
                    .background_executor()
                    .spawn(async move {
                        chunk
                            .iter()
                            .map(|(installation, r)| {
                                (
                                    r.commit.clone(),
                                    RefMeta {
                                        version: install::installed_version(installation, r),
                                        size: install::installed_disk_size(installation, r),
                                    },
                                )
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let alive = this.update(cx, |s, cx| {
                    if s.ref_meta_generation != generation {
                        return false;
                    }
                    s.ref_meta.extend(metas);
                    s.lists_rev += 1;
                    cx.notify();
                    true
                });
                if !alive.unwrap_or(false) {
                    return;
                }
            }
            this.update(cx, |s, cx| {
                if s.ref_meta_generation == generation {
                    s.ref_meta_busy = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Starts the next queued job unless one is running: one `flatpak` process at a time.
    fn pump(&mut self, cx: &mut Context<Self>) {
        if self
            .jobs
            .iter()
            .any(|j| matches!(j.state, JobState::Running { .. }))
        {
            return;
        }
        // The OS and the firmware do not need the `flatpak` command.
        let flatpak = self.flatpak;
        let Some(job) = self.jobs.iter_mut().find(|j| {
            matches!(j.state, JobState::Queued)
                && (flatpak || is_system_op(&j.op) || j.op.is_firmware())
        }) else {
            return;
        };
        job.state = JobState::Running {
            step: None,
            percent: None,
            speed: None,
        };
        let (id, op) = (job.id, job.op.clone());
        cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn(async move { transaction::spawn(&op) })
                .await;
            let running = match started {
                Ok(running) => running,
                Err(e) => {
                    this.update(cx, |s, cx| s.finish(id, Err(e.to_string()), cx))
                        .ok();
                    return;
                }
            };
            let canceller = running.canceller();
            let cancelled = this
                .update(cx, |s, _| {
                    let job = s.jobs.iter_mut().find(|j| j.id == id)?;
                    job.canceller = Some(canceller.clone());
                    Some(job.cancel_requested)
                })
                .ok()
                .flatten();
            if cancelled == Some(true) {
                canceller.cancel();
            }
            let (tx, mut rx) = mpsc::unbounded();
            std::thread::spawn(move || {
                for event in running {
                    if tx.unbounded_send(event).is_err() {
                        break;
                    }
                }
            });
            let mut finished = false;
            while let Some(event) = rx.next().await {
                finished |= matches!(event, Event::Finished(_));
                if this.update(cx, |s, cx| s.event(id, event, cx)).is_err() {
                    return;
                }
            }
            if !finished {
                this.update(cx, |s, cx| {
                    s.finish(id, Err("flatpak exited unexpectedly".into()), cx)
                })
                .ok();
            }
        })
        .detach();
    }

    fn event(&mut self, id: u64, event: Event, cx: &mut Context<Self>) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        let JobState::Running {
            step,
            percent,
            speed,
        } = &mut job.state
        else {
            return;
        };
        match event {
            Event::Step { label, .. } => {
                *step = Some(label);
                *percent = None;
                *speed = None;
            }
            Event::Progress {
                percent: p,
                speed: s,
            } => {
                *percent = Some(p);
                *speed = s;
            }
            Event::Log(line) => log::debug!("flatpak: {line}"),
            Event::Request {
                id: request,
                message,
                image,
                after,
            } => {
                log::debug!("fwupd request {request}: {message}");
                self.firmware_request(id, message, image, after);
            }
            Event::Finished(result) => return self.finish(id, result, cx),
        }
        cx.notify();
    }

    fn finish(&mut self, id: u64, result: Result<(), String>, cx: &mut Context<Self>) {
        let mut finished = None;
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.canceller = None;
            job.state = match result {
                Ok(()) => JobState::Done,
                Err(_) if job.cancel_requested => JobState::Cancelled,
                Err(e) => JobState::Failed(e),
            };
            remember(
                &mut self.history,
                Finished {
                    title: job.title.clone(),
                    op: job.op.clone(),
                    outcome: match &job.state {
                        JobState::Failed(e) => Outcome::Failed(e.clone()),
                        JobState::Cancelled => Outcome::Cancelled,
                        _ => Outcome::Done,
                    },
                    at: unix_now(),
                },
            );
            finished = Some((
                job.op.clone(),
                match &job.state {
                    JobState::Done => Ok(()),
                    JobState::Failed(e) => Err(e.clone()),
                    _ => Err(String::new()),
                },
            ));
        }
        if let Some((op, outcome)) = finished {
            self.system_job_finished(&op, outcome.is_ok(), cx);
            self.firmware_job_finished(
                id,
                &op,
                outcome.as_ref().map(|_| ()).map_err(String::as_str),
                cx,
            );
        }
        self.sync_installations(false, cx);
        self.pump(cx);
        cx.notify();
    }
}

/// The installations and every remote they configure.
fn read_remotes() -> (Vec<Installation>, Vec<Remote>) {
    let installations = install::installations();
    let remotes = installations
        .iter()
        .flat_map(|i| {
            install::remotes(i).unwrap_or_else(|e| {
                log::warn!("remotes of {}: {e}", i.path.display());
                Vec::new()
            })
        })
        .collect();
    (installations, remotes)
}

/// Every enabled remote paired with its installation.
fn catalog_sources(
    installations: &[Installation],
    remotes: &[Remote],
) -> Vec<(Installation, Remote)> {
    remotes
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| {
            Some((
                installations.iter().find(|i| i.scope == r.scope)?.clone(),
                r.clone(),
            ))
        })
        .collect()
}

/// What identifies an appstream file and the place it has in the catalog: where it really is,
/// when it changed, how big it is, and the installation, name and priority of its remote (a
/// `flatpak remote-modify --prio` reorders the catalog without touching any file).
type FileStamp = (
    PathBuf,
    Option<std::time::SystemTime>,
    u64,
    (Scope, String, i32),
);

/// The files [`Catalog::load`] reads for `sources`, as they are now.
fn appstream_stamp(sources: &[(Installation, Remote)], arch: &str) -> Vec<FileStamp> {
    sources
        .iter()
        .filter_map(|(installation, remote)| {
            let arch_dir = installation
                .path
                .join("appstream")
                .join(&remote.name)
                .join(arch);
            let file = [arch_dir.join("active"), arch_dir]
                .iter()
                .flat_map(|dir| ["appstream.xml.gz", "appstream.xml"].map(|name| dir.join(name)))
                .find(|path| path.is_file())?;
            let meta = std::fs::metadata(&file).ok()?;
            let real = std::fs::canonicalize(&file).unwrap_or(file);
            Some((
                real,
                meta.modified().ok(),
                meta.len(),
                (remote.scope, remote.name.clone(), remote.priority),
            ))
        })
        .collect()
}

fn read_installed(installations: &[Installation]) -> Vec<InstalledRef> {
    installations
        .iter()
        .flat_map(|installation| {
            install::installed(installation).unwrap_or_else(|e| {
                log::warn!("installed refs of {}: {e}", installation.path.display());
                Vec::new()
            })
        })
        .collect()
}

/// Seconds since the Unix epoch.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(id: &str, scope: Scope) -> Update {
        Update {
            scope,
            kind: RefKind::App,
            id: id.into(),
            arch: "x86_64".into(),
            branch: "stable".into(),
            remote: "flathub".into(),
            download_size: None,
        }
    }

    fn update_on(id: &str, scope: Scope, branch: &str) -> Update {
        Update {
            branch: branch.into(),
            ..update(id, scope)
        }
    }

    fn copy(id: &str, scope: Scope, branch: &str, origin: &str) -> InstalledRef {
        InstalledRef {
            scope,
            kind: RefKind::App,
            id: id.into(),
            arch: "x86_64".into(),
            branch: branch.into(),
            origin: origin.into(),
            commit: format!("{scope:?}{branch}"),
            runtime: None,
            installed_size: None,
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

    fn install(id: &str, scope: Scope, branch: &str) -> Op {
        Op::Install {
            remote: "flathub".into(),
            id: id.into(),
            branch: branch.into(),
            scope,
        }
    }

    const RUNNING: JobState = JobState::Running {
        step: None,
        percent: Some(40),
        speed: None,
    };

    #[test]
    fn update_all_touches_what_has_a_pending_update_in_its_scope() {
        let updates = [
            update("org.a.A", Scope::User),
            update("org.b.B", Scope::System),
        ];
        let all = Op::Update {
            ids: Vec::new(),
            scope: Scope::User,
        };
        let any = RefKey::any;
        assert!(updates_all_touches(&all, &any("org.a.A"), &updates));
        assert!(!updates_all_touches(&all, &any("org.b.B"), &updates));
        assert!(!updates_all_touches(&all, &any("org.c.C"), &updates));
        // It updates the copy that is pending, not the other branch of the same app.
        let beta = RefKey::new(Scope::User, "org.a.A", "beta");
        assert!(!updates_all_touches(&all, &beta, &updates));
        let one = Op::Update {
            ids: vec!["org.b.B".into()],
            scope: Scope::User,
        };
        assert!(!updates_all_touches(&one, &any("org.a.A"), &updates));
    }

    #[test]
    fn a_job_of_one_copy_does_not_mark_the_other_copies() {
        let id = "org.x.App";
        let installed = [
            copy(id, Scope::User, "stable", "flathub"),
            copy(id, Scope::System, "stable", "flathub"),
        ];
        let user = RefKey::new(Scope::User, id, "stable");
        let system = RefKey::new(Scope::System, id, "stable");
        let jobs = [job(1, install(id, Scope::User, "stable"), RUNNING)];

        assert_eq!(
            tag_for(&jobs, &[], &installed, &user),
            TagState::Installing {
                percent: 40,
                updating: false
            }
        );
        assert_eq!(tag_for(&jobs, &[], &installed, &system), TagState::Open);
        assert!(active_job(&jobs, &[], &system).is_none());
        // The id as a whole is busy, as the card of an app shows it.
        assert_eq!(
            tag_for(&jobs, &[], &installed, &RefKey::any(id)),
            TagState::Installing {
                percent: 40,
                updating: false
            }
        );
        // So is a failure: only the copy it was about offers a Retry.
        let failed = [job(
            1,
            install(id, Scope::User, "stable"),
            JobState::Failed("x".into()),
        )];
        assert_eq!(tag_for(&failed, &[], &installed, &user), TagState::Failed);
        assert_eq!(tag_for(&failed, &[], &installed, &system), TagState::Open);
        assert!(failed_job(&failed, &system).is_none());
    }

    #[test]
    fn queued_jobs_count_per_copy_and_an_update_names_its_own_installation() {
        let id = "org.x.App";
        let installed = [
            copy(id, Scope::User, "stable", "flathub"),
            copy(id, Scope::System, "stable", "flathub"),
            copy(id, Scope::System, "beta", "flathub-beta"),
        ];
        let updates = [
            update_on(id, Scope::System, "stable"),
            update_on(id, Scope::System, "beta"),
        ];
        let user = RefKey::new(Scope::User, id, "stable");
        let system = RefKey::new(Scope::System, id, "stable");
        let system_beta = RefKey::new(Scope::System, id, "beta");

        // Only the system copies have something pending.
        assert_eq!(tag_for(&[], &updates, &installed, &user), TagState::Open);
        assert_eq!(
            tag_for(&[], &updates, &installed, &system),
            TagState::Update { solid: false }
        );

        // Updating one branch leaves the other waiting for its own.
        let jobs = [
            job(1, install("org.other.App", Scope::User, "stable"), RUNNING),
            job(
                2,
                Op::update_ref(id, "beta", Scope::System),
                JobState::Queued,
            ),
        ];
        assert_eq!(
            tag_for(&jobs, &updates, &installed, &system_beta),
            TagState::Queued { position: Some(1) }
        );
        assert_eq!(
            tag_for(&jobs, &updates, &installed, &system),
            TagState::Update { solid: false }
        );
        assert_eq!(tag_for(&jobs, &updates, &installed, &user), TagState::Open);

        // "Update all" of the system installation is about both pending refs, not the user's.
        let all = [job(
            3,
            Op::Update {
                ids: Vec::new(),
                scope: Scope::System,
            },
            JobState::Queued,
        )];
        assert!(active_job(&all, &updates, &system).is_some());
        assert!(active_job(&all, &updates, &system_beta).is_some());
        assert!(active_job(&all, &updates, &user).is_none());
    }

    #[test]
    fn a_ref_with_nothing_installed_is_to_get() {
        let installed = [copy("org.x.App", Scope::User, "stable", "flathub")];
        let beta = RefKey::new(Scope::User, "org.x.App", "beta");
        assert_eq!(
            tag_for(&[], &[], &installed, &beta),
            TagState::Get { solid: false }
        );
        let system = RefKey::new(Scope::System, "org.x.App", "stable");
        assert_eq!(
            tag_for(&[], &[], &installed, &system),
            TagState::Get { solid: false }
        );
    }

    fn offered(scope: Scope, remote: &str, branch: &str) -> App {
        App {
            id: "org.x.App".into(),
            remote: remote.into(),
            scope: Some(scope),
            bundle: Some(format!("app/org.x.App/x86_64/{branch}")),
            ..App::default()
        }
    }

    #[test]
    fn the_installed_source_is_the_default_one() {
        use Scope::{System, User};
        let sources = [
            offered(User, "flathub", "stable"),
            offered(User, "flathub-beta", "beta"),
            offered(System, "flathub", "stable"),
        ];
        let any = RefKey::any("org.x.App");
        let pick = |installed: &[InstalledRef], key: &RefKey| {
            pick_source(&sources, installed, key).map(|a| (a.scope.unwrap(), a.remote.as_str()))
        };
        // Nothing installed: the catalog's default.
        assert_eq!(pick(&[], &any), Some((User, "flathub")));
        // The beta is what is installed: it is the source, whatever the priorities say.
        let beta = [copy("org.x.App", User, "beta", "flathub-beta")];
        assert_eq!(pick(&beta, &any), Some((User, "flathub-beta")));
        // A system copy wins over nothing, and the user's copy wins over the system's.
        let both = [
            copy("org.x.App", System, "stable", "flathub"),
            copy("org.x.App", User, "beta", "flathub-beta"),
        ];
        assert_eq!(pick(&both, &any), Some((System, "flathub")));
        assert_eq!(
            pick(&both, &RefKey::new(User, "org.x.App", "beta")),
            Some((User, "flathub-beta"))
        );
        // An app installed from a file has no origin among the sources: the one in its
        // installation and branch stands for it.
        let file = [copy("org.x.App", System, "stable", "org.x.App-origin")];
        assert_eq!(pick(&file, &any), Some((System, "flathub")));
        // A key that nothing offers still gets the default.
        assert_eq!(
            pick(&[], &RefKey::new(System, "org.x.App", "beta")),
            Some((User, "flathub"))
        );
        assert_eq!(pick_source(&[], &[], &any), None);
    }
}
