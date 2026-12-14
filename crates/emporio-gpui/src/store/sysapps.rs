//! The apps that ship with the operating system image: read once in the background from the
//! system's appstream data and desktop files (`emporio_core::system_apps`), shown under
//! Installed, found by search and given an app page with an Open button. They have no Flatpak
//! ref, so nothing here installs, updates or removes them.
//!
//! An id that is also an installed Flatpak belongs to the Flatpak: its card and rows stay
//! as they are and the system copy is not listed apart.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use emporio_core::{App, RefKind, system_apps};
use gpui::Context;

use super::Store;

/// What [`system_apps::load`] found, by name.
#[derive(Default)]
pub struct SystemApps {
    apps: Vec<Arc<App>>,
    index: HashMap<String, usize>,
    /// Ids whose app page shows the system copy though a remote lists the id as well (the
    /// page was opened from the Installed list).
    chosen: HashSet<String>,
    /// Bumped by each [`Store::load_system_apps`], so a slow older read is dropped.
    generation: u64,
}

impl Store {
    /// Reads the system's apps in the background, again when asked (Refresh).
    pub(super) fn load_system_apps(&mut self, cx: &mut Context<Self>) {
        self.sysapps.generation += 1;
        let generation = self.sysapps.generation;
        cx.spawn(async move |this, cx| {
            let apps = cx
                .background_executor()
                .spawn(async { system_apps::load() })
                .await;
            this.update(cx, |s, cx| {
                if s.sysapps.generation != generation {
                    return;
                }
                s.sysapps.index = apps
                    .iter()
                    .enumerate()
                    .map(|(ix, app)| (app.id.clone(), ix))
                    .collect();
                s.sysapps.apps = apps.into_iter().map(Arc::new).collect();
                s.lists_rev += 1;
                s.resolve_failed_apps();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The system's app `id`, unless an installed Flatpak has that id.
    pub fn system_app(&self, id: &str) -> Option<&Arc<App>> {
        let app = self.sysapps.apps.get(*self.sysapps.index.get(id)?)?;
        let flatpak = self
            .installed
            .iter()
            .any(|r| r.kind == RefKind::App && r.id == id);
        (!flatpak).then_some(app)
    }

    /// The system's app `id` when no remote lists the id either: the only app that id stands
    /// for, so its cards and page are the system's.
    pub fn system_only(&self, id: &str) -> Option<&Arc<App>> {
        self.system_app(id)
            .filter(|_| self.catalog.get(id).is_none())
    }

    /// The system's apps with their position, by name, for the Installed list; the position
    /// is what [`Store::system_app_at`] takes.
    pub fn system_apps(&self) -> impl Iterator<Item = (usize, &Arc<App>)> {
        self.sysapps
            .apps
            .iter()
            .enumerate()
            .filter(|(_, app)| self.system_app(&app.id).is_some())
    }

    /// The system app at `ix` in [`Store::system_apps`]' numbering.
    pub fn system_app_at(&self, ix: usize) -> Option<&Arc<App>> {
        let app = self.sysapps.apps.get(ix)?;
        self.system_app(&app.id)
    }

    /// Makes the next app page of `id` show the system copy, whatever else lists the id.
    pub fn choose_system(&mut self, id: &str) {
        self.sysapps.chosen.insert(id.to_string());
    }

    pub(super) fn forget_system_choice(&mut self, id: &str) {
        self.sysapps.chosen.remove(id);
    }

    /// What the app page of `base` shows when that is a system app: the system copy when the
    /// user picked it, or when the page was opened on it. `None` leaves the page to the
    /// Flatpak sources.
    pub(super) fn system_page(&self, base: &App) -> Option<Arc<App>> {
        if self.sysapps.chosen.contains(&base.id) {
            return self.system_app(&base.id).cloned();
        }
        if base.system {
            return match self.system_app(&base.id) {
                Some(app) => Some(app.clone()),
                // A Flatpak of that id was installed since the page opened.
                None => self
                    .known_app(&base.id)
                    .filter(|app| !app.system)
                    .map(|app| Arc::new(app.clone())),
            };
        }
        None
    }

    /// Starts the system app `id`; a failure goes to the notice.
    pub fn launch_system(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(app) = self.system_app(id).cloned() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { system_apps::launch(&app) })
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
}
