//! What the app page knows beyond appstream: permissions with their safety rating, sizes and
//! extension points. Installed apps are read from their deploy (metadata plus overrides);
//! stable apps of Flathub come from its summary API; any other source is asked through
//! `flatpak remote-info`, which also answers when Flathub's API cannot. Everything loads on
//! first use in the background and is kept until the installed commit changes.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use emporio_core::{
    AgeRating, App, InstalledRef, Scope,
    addons::ExtensionPoint,
    bundle,
    flathub::Flathub,
    install, permissions, remote_info,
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
    /// What the remote says, for apps that are not installed.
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

/// A source of an app: the installation of its remote (`None` when only Flathub's API knows
/// it), the remote, the id and the branch.
type SourceKey = (Option<Scope>, String, String, String);

pub struct Details {
    flathub: Flathub,
    /// Apps that are not installed, by the source asked.
    remote: HashMap<SourceKey, Load<Arc<AppInfo>>>,
    /// By scope, id and commit: an update makes a new entry.
    local: HashMap<DeployKey, Load<Arc<AppInfo>>>,
    disk: HashMap<DeployKey, Load<u64>>,
    extras: HashMap<String, Load<Arc<Extras>>>,
    /// Whether an app has data in `~/.var/app/<id>`, checked each time Uninstall is asked.
    user_data: HashMap<String, bool>,
    failed_at: HashMap<SourceKey, Instant>,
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
            user_data: HashMap::new(),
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

    pub fn forget_bundle_info(&mut self, id: &str) {
        self.bundle.remove(id);
    }

    /// Safety findings and errors are worded when they are loaded: drops them for a new
    /// language, to load again. An opened bundle is classified each time its page is shown.
    pub fn retranslate(&mut self) {
        self.local.clear();
        self.remote.clear();
        self.failed_at.clear();
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.open.contains(key)
    }

    /// Closes the app page's ⋯ menu and source picker; says whether one was open.
    pub fn close_popovers(&mut self) -> bool {
        let before = self.open.len();
        self.open
            .retain(|k| !k.starts_with("menu:") && !k.starts_with("sources:"));
        self.open.len() != before
    }

    pub fn set_open(&mut self, key: &str, open: bool) {
        if open {
            self.open.insert(key.to_string());
        } else {
            self.open.remove(key);
        }
    }

    /// Whether `id` has data to delete, once [`Store::check_user_data`] has answered.
    pub fn user_data(&self, id: &str) -> Option<bool> {
        self.user_data.get(id).copied()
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

/// Asks Flathub's API (when `api`), then the CLI (when `cli` names a remote). A failing API
/// gives way to the CLI; the error of the last one asked is what the page shows.
fn fetch_info(
    flathub: &Flathub,
    api: bool,
    cli: Option<(Scope, String)>,
    id: &str,
    flatpak_ref: &str,
) -> emporio_core::Result<AppInfo> {
    if api {
        match flathub.summary(id) {
            Ok(summary) => {
                return Ok(AppInfo {
                    safety: safety::classify(id, &summary.permissions),
                    extensions: summary.extensions,
                    download_size: summary.download_size,
                    installed_size: summary.installed_size,
                });
            }
            Err(e) if cli.is_none() => return Err(e),
            Err(e) => log::debug!("Flathub's summary of {id}: {e}; asking the remote"),
        }
    }
    let (scope, remote) = cli.expect("a source with neither API nor remote has no info");
    let info = remote_info::fetch(scope, &remote, flatpak_ref)?;
    Ok(info_of(id, info))
}

/// What the remote told about `id`, as the page shows it.
fn info_of(id: &str, info: remote_info::RemoteInfo) -> AppInfo {
    AppInfo {
        safety: safety::classify(id, &info.metadata.permissions),
        extensions: info.metadata.extensions,
        download_size: info.download_size,
        installed_size: info.installed_size,
    }
}

impl Store {
    /// Permissions, safety and sizes for the app page: from the deploy when the copy `app`
    /// stands for (its installation and branch) is installed, else from the remote that
    /// offers it. `None` for an app no configured remote offers (a file, say).
    pub fn app_info(&mut self, app: &App, cx: &mut Context<Self>) -> Option<Load<Arc<AppInfo>>> {
        if let Some(installed) = self.installed_app(&self.page_key(app)).cloned() {
            return Some(self.local_info(installed, cx));
        }
        if self.bundles.contains_key(&app.id)
            && let Some(info) = self.details.bundle.get(&app.id)
        {
            return Some(Load::Ready(info.clone()));
        }
        // What the catalog or Flathub say is not about the repository the file names.
        if self.foreign_ref(&app.id) {
            return None;
        }
        self.remote_info(app, cx)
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

    /// What the source `app` stands for says about its permissions and sizes. Flathub's API
    /// answers for its stable apps (one request, and its figures stay the reference there);
    /// the `flatpak` CLI answers for every other source, and for Flathub when the API does
    /// not.
    fn remote_info(&mut self, app: &App, cx: &mut Context<Self>) -> Option<Load<Arc<AppInfo>>> {
        let cli = self
            .install_target(app)
            .map(|(scope, remote)| (scope, remote.to_string()));
        let api = app.remote == "flathub" && app.branch() == "stable";
        if !api && cli.is_none() {
            return None;
        }
        let key: SourceKey = (
            cli.as_ref().map(|(scope, _)| *scope),
            app.remote.clone(),
            app.id.clone(),
            app.branch().to_string(),
        );
        let retry = matches!(self.details.remote.get(&key), Some(Load::Failed(_)))
            && self
                .details
                .failed_at
                .get(&key)
                .is_some_and(|at| at.elapsed() > RETRY_AFTER);
        if let Some(state) = self.details.remote.get(&key).filter(|_| !retry) {
            return Some(state.clone());
        }
        self.details.remote.insert(key.clone(), Load::Loading);
        let flathub = self.details.flathub.clone();
        let flatpak_ref = app
            .bundle
            .clone()
            .filter(|b| b.starts_with("app/"))
            .unwrap_or_else(|| {
                format!(
                    "app/{}/{}/{}",
                    app.id,
                    install::default_arch(),
                    app.branch()
                )
            });
        let id = app.id.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { fetch_info(&flathub, api, cli, &id, &flatpak_ref) })
                .await;
            this.update(cx, |s, cx| {
                let state = match loaded {
                    Ok(info) => Load::Ready(Arc::new(info)),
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
        Some(Load::Loading)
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

    /// Looks again, in the background, whether `id` has data in `~/.var/app/<id>`: it comes
    /// and goes as the app runs or is cleaned up, so every Uninstall asks afresh.
    pub fn check_user_data(&mut self, id: &str, cx: &mut Context<Self>) {
        self.details.user_data.remove(id);
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let probe = id.clone();
            let has = cx
                .background_executor()
                .spawn(async move { install::has_user_data(&probe) })
                .await;
            this.update(cx, |s, cx| {
                s.details.user_data.insert(id, has);
                cx.notify();
            })
            .ok();
        })
        .detach();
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

#[cfg(test)]
mod tests {
    use emporio_core::{remote_info::RemoteInfo, safety::Rating};

    use super::*;

    const HEADER: &str = " Download Size: 25.3 MB\nInstalled Size: 56.5 MB\n";

    #[test]
    fn a_remotes_answer_gives_sizes_and_a_rating_from_its_permissions() {
        let metadata = "[Application]\nname=org.x.Tool\n\n[Context]\nsockets=wayland;fallback-x11;\nshared=ipc;\n";
        let info = info_of("org.x.Tool", RemoteInfo::parse(HEADER, metadata));
        assert_eq!(info.download_size, Some(25_300_000));
        assert_eq!(info.installed_size, Some(56_500_000));
        assert_eq!(info.safety.rating, Rating::Safe);

        let metadata = "[Context]\nsockets=wayland;\nfilesystems=home;\n";
        let info = info_of("org.x.Tool", RemoteInfo::parse(HEADER, metadata));
        assert_ne!(info.safety.rating, Rating::Safe);
    }
}
