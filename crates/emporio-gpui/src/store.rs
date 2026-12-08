//! Everything the UI shows that comes from emporio-core: installations, the catalog,
//! Flathub collections, images, and the transaction queue. All blocking work runs on the
//! background executor; the store only holds results and notifies observers.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use emporio_core::{
    App, Icon, Installation, InstalledRef, RefKind, Remote, Scope, Update,
    appstream::Catalog,
    config::{
        Distribution, Environment,
        curated::{self, Article, Location},
        markdown,
        watch::Watcher,
    },
    flathub::{Collection, Flathub, Hit},
    flatpakref::{self, Loaded, Source},
    images::ImageCache,
    install,
    transaction::{self, Canceller, Event, Op},
};
use futures::{StreamExt, channel::mpsc};
use gpui::{Context, Task};

use crate::daemon::Handle;

/// Finished jobs kept in the queue list.
const KEEP_FINISHED: usize = 30;
/// Hits fetched for each Explore section.
const SECTION_SIZE: u32 = 12;

#[derive(Clone)]
pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

pub struct Section {
    pub title: &'static str,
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

    /// Whether this job installs, updates or removes `id`.
    fn touches(&self, id: &str) -> bool {
        match &self.op {
            Op::Install { id: i, .. }
            | Op::InstallRef { id: i, .. }
            | Op::InstallRuntime { id: i, .. }
            | Op::Uninstall { id: i, .. } => i == id,
            Op::Update { ids, .. } => ids.iter().any(|i| i == id),
            Op::RemoteAdd { .. } | Op::RemoteDelete { .. } | Op::RemoteEnable { .. } => false,
        }
    }
}

pub struct Store {
    pub installations: Vec<Installation>,
    pub remotes: Vec<Remote>,
    pub catalog: Arc<Catalog>,
    pub catalog_loading: bool,
    /// Main categories with app counts, most populated first.
    pub categories: Vec<(String, usize)>,
    pub installed: Vec<InstalledRef>,
    /// Installed apps described by their exported `.desktop` file, for those the catalog lacks.
    local: HashMap<String, App>,
    pub updates: Vec<Update>,
    pub updates_checking: bool,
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
    /// Installations, installed refs and `flatpak` availability are known.
    pub ready: bool,
    pub sections: Vec<Section>,
    pub jobs: Vec<Job>,
    /// A transient message (a failed launch, ...), dismissed by the user.
    pub notice: Option<String>,
    /// Apps opened by id: from the catalog, else fetched from Flathub.
    pub apps: HashMap<String, Load<Arc<App>>>,
    flathub: Flathub,
    image_cache: ImageCache,
    images: HashMap<String, Image>,
    next_job: u64,
    /// Flatpakrefs opened so far, by app id: installing such an app uses the file.
    pub refs: HashMap<String, Arc<Loaded>>,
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
}

impl Store {
    pub fn new(daemon: Option<Handle>, cx: &mut Context<Self>) -> Self {
        let sections = [
            ("Popular", Collection::Popular),
            ("Trending", Collection::Trending),
            ("New", Collection::RecentlyAdded),
            ("Updated", Collection::RecentlyUpdated),
        ]
        .into_iter()
        .map(|(title, collection)| Section {
            title,
            collection,
            hits: Load::Loading,
        })
        .collect();
        let (reload_tx, mut reload_rx) = mpsc::unbounded();
        let mut store = Store {
            installations: Vec::new(),
            local: HashMap::new(),
            remotes: Vec::new(),
            catalog: Arc::new(Catalog::default()),
            catalog_loading: true,
            categories: Vec::new(),
            installed: Vec::new(),
            updates: Vec::new(),
            updates_checking: false,
            updates_stale: false,
            updates_error: None,
            flatpak: false,
            dist: Arc::new(Distribution::load()),
            articles: HashMap::new(),
            feeds: HashMap::new(),
            watcher: None,
            reload_tx,
            ready: false,
            sections,
            jobs: Vec::new(),
            notice: None,
            apps: HashMap::new(),
            flathub: Flathub::new(),
            image_cache: ImageCache::new(),
            images: HashMap::new(),
            next_job: 0,
            refs: HashMap::new(),
            sections_requested: false,
            daemon,
            updates_seen: None,
            details: Default::default(),
            accounts: Default::default(),
            perms: Default::default(),
        };
        if let Some(daemon) = &store.daemon {
            daemon.shared.publish_distribution(store.dist.clone());
        }
        store.watch();
        cx.spawn(async move |this, cx| {
            while reload_rx.next().await.is_some() {
                if this.update(cx, |s, cx| s.reload_distribution(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // Periodic update checks, at the interval the configuration has at the time.
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(minutes) = this.read_with(cx, |s, _| s.dist.config.update_check_interval)
                else {
                    break;
                };
                // A disabled check looks at the configuration again every minute.
                let wait = Duration::from_secs(60 * u64::from(minutes.max(1)));
                cx.background_executor().timer(wait).await;
                let checked = this.update(cx, |s, cx| {
                    if s.dist.config.update_check_interval > 0 && s.ready {
                        s.reload_updates(cx);
                    }
                });
                if checked.is_err() {
                    break;
                }
            }
        })
        .detach();
        store.load_local(cx);
        store.start_account(cx);
        store
    }

    /// Fetches the Explore sections once, when a window first needs them.
    pub fn ensure_sections(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.sections_requested, true) {
            self.load_sections(cx);
        }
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

    /// Reads the configuration again, on a file change.
    fn reload_distribution(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let dist = cx
                .background_executor()
                .spawn(async { Distribution::load() })
                .await;
            this.update(cx, |s, cx| {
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
        for ix in 0..self.sections.len() {
            let collection = self.sections[ix].collection;
            let flathub = self.flathub.clone();
            cx.spawn(async move |this, cx| {
                let hits = cx
                    .background_executor()
                    .spawn(async move { flathub.collection(collection, 1, SECTION_SIZE) })
                    .await;
                this.update(cx, |s, cx| {
                    s.sections[ix].hits = match hits {
                        Ok(hits) => Load::Ready(hits),
                        Err(e) => Load::Failed(e.to_string()),
                    };
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Installations, remotes, then the catalog, installed refs and updates.
    fn load_local(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let bg = cx.background_executor().clone();
            let (installations, remotes) = bg.spawn(async { read_remotes() }).await;

            let sources = catalog_sources(&installations, &remotes);
            let catalog = bg.spawn(async move { Catalog::load(&sources, install::default_arch()) });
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
                (s.installed, s.local) = installed;
                s.flatpak = flatpak;
                s.ready = true;
                s.reload_updates(cx);
                cx.notify();
            })
            .ok();
            let catalog = catalog.await;
            this.update(cx, |s, cx| {
                s.set_catalog(catalog, cx);
                s.refresh_appstream(cx);
            })
            .ok();
        })
        .detach();
    }

    fn set_catalog(&mut self, catalog: Catalog, cx: &mut Context<Self>) {
        self.catalog = Arc::new(catalog);
        if let Some(daemon) = &self.daemon {
            daemon.shared.publish_catalog(self.catalog.clone());
        }
        self.categories = self.visible_categories();
        self.catalog_loading = false;
        cx.notify();
    }

    /// Fetches fresh appstream data through `flatpak`, then reloads the catalog from it:
    /// the cached data can be stale or, for a just-added remote, missing.
    fn refresh_appstream(&mut self, cx: &mut Context<Self>) {
        if !self.flatpak {
            return;
        }
        let sources = catalog_sources(&self.installations, &self.remotes);
        cx.spawn(async move |this, cx| {
            let catalog = cx
                .background_executor()
                .spawn(async move {
                    if let Err(e) = transaction::refresh_appstream() {
                        log::warn!("appstream refresh: {e}");
                    }
                    Catalog::load(&sources, install::default_arch())
                })
                .await;
            this.update(cx, |s, cx| s.set_catalog(catalog, cx)).ok();
        })
        .detach();
    }

    /// Reads the remotes again (one was added, removed or switched), then the catalog with
    /// fresh appstream data for them.
    pub fn reload_remotes(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let (installations, remotes) = cx
                .background_executor()
                .spawn(async { read_remotes() })
                .await;
            this.update(cx, |s, cx| {
                s.installations = installations;
                s.remotes = remotes;
                s.refresh_appstream(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn reload_installed(&mut self, cx: &mut Context<Self>) {
        let installations = self.installations.clone();
        cx.spawn(async move |this, cx| {
            let installed = cx
                .background_executor()
                .spawn(async move { read_installed(&installations) })
                .await;
            this.update(cx, |s, cx| {
                (s.installed, s.local) = installed;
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
                    }
                    Err(e) => s.updates_error = Some(e.to_string()),
                }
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
                .spawn(async move { flathub.app(&id) })
                .await;
            this.update(cx, |s, cx| {
                let state = match app {
                    Ok(app) => Load::Ready(Arc::new(app)),
                    // A flatpakref for a third-party app describes it well enough.
                    Err(_) if s.refs.contains_key(&key) => {
                        Load::Ready(Arc::new(s.refs[&key].info.to_app()))
                    }
                    Err(e) => Load::Failed(e.to_string()),
                };
                s.apps.insert(key, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads a flatpakref (downloading it when remote) and makes its app available in
    /// [`Store::apps`]. Resolves to the app id.
    pub fn open_ref(
        &mut self,
        source: Source,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, String>> {
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { flatpakref::load(&source) })
                .await
                .map_err(|e| e.to_string())?;
            let id = loaded.info.name.clone();
            this.update(cx, |s, cx| {
                s.refs.insert(id.clone(), Arc::new(loaded));
                // A failed lookup from before may succeed now that there is a fallback.
                if matches!(s.apps.get(&id), Some(Load::Failed(_))) {
                    s.apps.remove(&id);
                }
                s.open_app(&id, cx);
            })
            .map_err(|e| e.to_string())?;
            Ok(id)
        })
    }

    pub fn installed_app(&self, id: &str) -> Option<&InstalledRef> {
        self.installed
            .iter()
            .find(|r| r.kind == RefKind::App && r.id == id)
    }

    pub fn update_for(&self, id: &str) -> Option<&Update> {
        self.updates.iter().find(|u| u.id == id)
    }

    /// The queued or running job that installs, updates or removes `id`.
    pub fn job_for(&self, id: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.active() && j.touches(id))
    }

    /// The remote and scope to install `app` from: the first (user first) enabled remote
    /// named like the app's origin.
    pub fn install_target(&self, app: &App) -> Option<(Scope, &str)> {
        self.remotes
            .iter()
            .find(|r| r.enabled && r.name == app.remote)
            .map(|r| (r.scope, r.name.as_str()))
    }

    /// Display name of an installed or updatable id: the catalog name, else the id.
    pub fn name_of(&self, id: &str) -> String {
        self.known_app(id)
            .map_or_else(|| id.to_string(), |a| a.name.clone())
    }

    /// The catalog entry of `id`, else what the installed app's own `.desktop` file says.
    pub fn known_app(&self, id: &str) -> Option<&App> {
        self.catalog.get(id).or_else(|| self.local.get(id))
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
                "Updating all applications".into(),
                cx,
            );
        }
    }

    pub fn cancel(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        match job.state {
            JobState::Queued => job.state = JobState::Cancelled,
            JobState::Running { .. } => {
                job.cancel_requested = true;
                if let Some(canceller) = &job.canceller {
                    canceller.cancel();
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn clear_finished(&mut self, cx: &mut Context<Self>) {
        self.jobs.retain(Job::active);
        cx.notify();
    }

    /// Starts the next queued job unless one is running: one `flatpak` process at a time.
    fn pump(&mut self, cx: &mut Context<Self>) {
        if !self.flatpak
            || self
                .jobs
                .iter()
                .any(|j| matches!(j.state, JobState::Running { .. }))
        {
            return;
        }
        let Some(job) = self
            .jobs
            .iter_mut()
            .find(|j| matches!(j.state, JobState::Queued))
        else {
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
            Event::Finished(result) => return self.finish(id, result, cx),
        }
        cx.notify();
    }

    fn finish(&mut self, id: u64, result: Result<(), String>, cx: &mut Context<Self>) {
        let changed_remotes = self.jobs.iter().find(|j| j.id == id).is_some_and(|j| {
            matches!(
                j.op,
                Op::RemoteAdd { .. } | Op::RemoteDelete { .. } | Op::RemoteEnable { .. }
            )
        });
        if changed_remotes {
            self.reload_remotes(cx);
        }
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.canceller = None;
            job.state = match result {
                Ok(()) => JobState::Done,
                Err(_) if job.cancel_requested => JobState::Cancelled,
                Err(e) => JobState::Failed(e),
            };
        }
        self.reload_installed(cx);
        self.reload_updates(cx);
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

fn read_installed(installations: &[Installation]) -> (Vec<InstalledRef>, HashMap<String, App>) {
    let mut refs = Vec::new();
    let mut local = HashMap::new();
    for installation in installations {
        let found = install::installed(installation).unwrap_or_else(|e| {
            log::warn!("installed refs of {}: {e}", installation.path.display());
            Vec::new()
        });
        for r in &found {
            if let Some(app) = install::desktop_app(installation, r) {
                local.entry(r.id.clone()).or_insert(app);
            }
        }
        refs.extend(found);
    }
    (refs, local)
}
