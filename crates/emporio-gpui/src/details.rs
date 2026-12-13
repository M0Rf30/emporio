//! What the app page knows beyond appstream: permissions with their safety rating, sizes and
//! extension points. Installed apps are read from their deploy (metadata plus overrides);
//! other Flathub apps come from the summary API. Everything loads on first use in the
//! background and is kept until the installed commit changes.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use emporio_core::{
    App, InstalledRef, Scope,
    addons::ExtensionPoint,
    bundle,
    flathub::{AgeRating, Flathub},
    permissions,
    safety::{self, Safety},
    size,
};
use gpui::Context;

use crate::store::{Load, Store};

/// A failed fetch is tried again after this long, when the page is next drawn.
const RETRY_AFTER: Duration = Duration::from_secs(30);

pub struct AppInfo {
    pub safety: Safety,
    /// Where add-ons plug in; decides which of their branches fit.
    pub extensions: Vec<ExtensionPoint>,
    /// Flathub's figures, for apps that are not installed.
    pub download_size: Option<u64>,
    pub installed_size: Option<u64>,
}

/// What the strip of the app page shows beyond appstream and the summary: Flathub's own
/// figures. A figure Flathub does not have is `None`.
pub struct Extras {
    /// Installs counted by Flathub, all time.
    pub installs: Option<u64>,
    pub age: Option<AgeRating>,
}

type DeployKey = (Scope, String, String);

pub struct Details {
    flathub: Flathub,
    remote: HashMap<String, Load<Arc<AppInfo>>>,
    /// By scope, id and commit: an update makes a new entry.
    local: HashMap<DeployKey, Load<Arc<AppInfo>>>,
    disk: HashMap<DeployKey, Load<u64>>,
    extras: HashMap<String, Load<Arc<Extras>>>,
    failed_at: HashMap<String, Instant>,
    /// Apps of opened bundle files, read from the file's own metadata.
    bundle: HashMap<String, Arc<AppInfo>>,
    /// Sections the user expanded on the app page (`safety:<id>`, `addons:<id>`).
    open: HashSet<String>,
}

impl Default for Details {
    fn default() -> Details {
        Details {
            flathub: Flathub::new(),
            remote: HashMap::new(),
            local: HashMap::new(),
            disk: HashMap::new(),
            extras: HashMap::new(),
            failed_at: HashMap::new(),
            bundle: HashMap::new(),
            open: HashSet::new(),
        }
    }
}

/// What a bundle file's metadata declares: permissions and add-on points, no sizes.
pub fn bundle_info(bundle: &bundle::Bundle) -> AppInfo {
    let meta = permissions::from_metadata(&bundle.metadata);
    AppInfo {
        safety: safety::classify(&bundle.id, &meta.permissions),
        extensions: meta.extensions,
        download_size: None,
        installed_size: None,
    }
}

impl Details {
    pub fn set_bundle_info(&mut self, id: &str, info: Arc<AppInfo>) {
        self.bundle.insert(id.to_string(), info);
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.open.contains(key)
    }

    pub fn set_open(&mut self, key: &str, open: bool) {
        if open {
            self.open.insert(key.to_string());
        } else {
            self.open.remove(key);
        }
    }

    pub fn toggle(&mut self, key: &str) {
        if !self.open.remove(key) {
            self.open.insert(key.to_string());
        }
    }

    /// Drops the installed permissions of `id`, or of every app, after an override changed.
    pub fn forget_local(&mut self, id: Option<&str>) {
        self.local
            .retain(|(_, app, _), _| id.is_some_and(|id| id != app));
    }
}

fn deploy_key(r: &InstalledRef) -> DeployKey {
    (r.scope, r.id.clone(), r.commit.clone())
}

impl Store {
    /// Permissions, safety and sizes for the app page: from the deploy when the copy `app`
    /// stands for (its installation and branch) is installed, else from Flathub's summary.
    /// `None` when `app` comes from a remote with neither.
    pub fn app_info(&mut self, app: &App, cx: &mut Context<Self>) -> Option<Load<Arc<AppInfo>>> {
        if let Some(installed) = self.installed_app(&self.page_key(app)).cloned() {
            return Some(self.local_info(installed, cx));
        }
        if self.bundles.contains_key(&app.id)
            && let Some(info) = self.details.bundle.get(&app.id)
        {
            return Some(Load::Ready(info.clone()));
        }
        (app.remote == "flathub").then(|| self.remote_info(&app.id, cx))
    }

    fn local_info(
        &mut self,
        installed: InstalledRef,
        cx: &mut Context<Self>,
    ) -> Load<Arc<AppInfo>> {
        let key = deploy_key(&installed);
        if let Some(state) = self.details.local.get(&key) {
            return state.clone();
        }
        self.details.local.insert(key.clone(), Load::Loading);
        let installations = self.installations.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let meta = permissions::load_installed(&installations, &installed)?;
                    Ok::<_, emporio_core::Error>(AppInfo {
                        safety: safety::classify(&installed.id, &meta.permissions),
                        extensions: meta.extensions,
                        download_size: None,
                        installed_size: None,
                    })
                })
                .await;
            this.update(cx, |s, cx| {
                let state = match loaded {
                    Ok(info) => Load::Ready(Arc::new(info)),
                    Err(e) => Load::Failed(e.to_string()),
                };
                s.details.local.insert(key, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
        Load::Loading
    }

    fn remote_info(&mut self, id: &str, cx: &mut Context<Self>) -> Load<Arc<AppInfo>> {
        let retry = matches!(self.details.remote.get(id), Some(Load::Failed(_)))
            && self
                .details
                .failed_at
                .get(id)
                .is_some_and(|at| at.elapsed() > RETRY_AFTER);
        if let Some(state) = self.details.remote.get(id).filter(|_| !retry) {
            return state.clone();
        }
        self.details.remote.insert(id.to_string(), Load::Loading);
        let flathub = self.details.flathub.clone();
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let key = id.clone();
            let summary = cx
                .background_executor()
                .spawn(async move { flathub.summary(&id).map(|s| (id, s)) })
                .await;
            this.update(cx, |s, cx| {
                let state = match summary {
                    Ok((id, summary)) => Load::Ready(Arc::new(AppInfo {
                        safety: safety::classify(&id, &summary.permissions),
                        extensions: summary.extensions,
                        download_size: summary.download_size,
                        installed_size: summary.installed_size,
                    })),
                    Err(e) => {
                        s.details.failed_at.insert(key.clone(), Instant::now());
                        Load::Failed(e.to_string())
                    }
                };
                s.details.remote.insert(key, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
        Load::Loading
    }

    /// Flathub's install count and age rating of `id`, fetched on first use. They only
    /// decorate the page, so a failed fetch leaves them out rather than showing an error.
    pub fn extras(&mut self, id: &str, cx: &mut Context<Self>) -> Load<Arc<Extras>> {
        if let Some(state) = self.details.extras.get(id) {
            return state.clone();
        }
        self.details.extras.insert(id.to_string(), Load::Loading);
        let flathub = self.details.flathub.clone();
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let key = id.clone();
            let extras = cx
                .background_executor()
                .spawn(async move {
                    let installs = flathub
                        .installs_total(&id)
                        .inspect_err(|e| log::debug!("stats of {id}: {e}"))
                        .ok()
                        .flatten();
                    let age = flathub
                        .age_rating(&id)
                        .inspect_err(|e| log::debug!("content rating of {id}: {e}"))
                        .ok()
                        .flatten();
                    Extras { installs, age }
                })
                .await;
            this.update(cx, |s, cx| {
                s.details.extras.insert(key, Load::Ready(Arc::new(extras)));
                cx.notify();
            })
            .ok();
        })
        .detach();
        Load::Loading
    }

    /// Bytes on disk of an installed app's files, summed in the background on first use.
    pub fn disk_size(&mut self, installed: &InstalledRef, cx: &mut Context<Self>) -> Load<u64> {
        let key = deploy_key(installed);
        if let Some(state) = self.details.disk.get(&key) {
            return state.clone();
        }
        let Some(root) = self
            .installations
            .iter()
            .find(|i| i.scope == installed.scope)
        else {
            return Load::Failed(emporio_core::fl!("shell-installation-not-found"));
        };
        let files = root
            .path
            .join("app")
            .join(&installed.id)
            .join(&installed.arch)
            .join(&installed.branch)
            .join("active/files");
        self.details.disk.insert(key.clone(), Load::Loading);
        cx.spawn(async move |this, cx| {
            let bytes = cx
                .background_executor()
                .spawn(async move { size::dir_size(&files) })
                .await;
            this.update(cx, |s, cx| {
                s.details.disk.insert(key, Load::Ready(bytes));
                cx.notify();
            })
            .ok();
        })
        .detach();
        Load::Loading
    }
}
