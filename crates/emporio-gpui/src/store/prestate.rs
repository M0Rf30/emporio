//! The distributor's preinstall list: the apps the system recommends and the installation
//! lacks, resolved against the catalog, and the queue job that installs them. The files are
//! read on the background executor.

use emporio_core::{
    App, Scope, install,
    preinstall::{self, Entry},
    transaction::Op,
};
use gpui::Context;

use super::{Job, Store};

/// What the preinstall files say and what flatpak recorded as preinstalled.
#[derive(Default)]
pub struct PreinstallSlot {
    entries: Vec<Entry>,
    /// Refs flatpak preinstalled into the system installation; one the user removed since is
    /// theirs to leave out.
    marked: Vec<String>,
    generation: u64,
}

impl Store {
    /// Reads the preinstall files and the system installation's record again. Cheap and
    /// quiet: with no files nothing is read from the installation.
    pub fn reload_preinstall(&mut self, cx: &mut Context<Self>) {
        self.preinstall.generation += 1;
        let generation = self.preinstall.generation;
        cx.spawn(async move |this, cx| {
            let (entries, marked) = cx
                .background_executor()
                .spawn(async {
                    let entries = preinstall::load(&preinstall::dirs());
                    let marked = if entries.is_empty() {
                        Vec::new()
                    } else {
                        install::installations()
                            .iter()
                            .find(|i| i.scope == Scope::System)
                            .map(preinstall::marked)
                            .unwrap_or_default()
                    };
                    (entries, marked)
                })
                .await;
            this.update(cx, |s, cx| {
                let slot = &mut s.preinstall;
                if slot.generation != generation
                    || (slot.entries == entries && slot.marked == marked)
                {
                    return;
                }
                slot.entries = entries;
                slot.marked = marked;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The apps the system recommends that the system installation lacks and a system remote
    /// offers (what "Install all" installs and the card lists), by id. Empty until the
    /// installed apps and the catalog are known. Runtimes are left out: nobody picks those.
    pub fn preinstall_apps(&self) -> Vec<&App> {
        if !self.flatpak
            || !self.ready
            || self.catalog_loading
            || self.preinstall.entries.is_empty()
        {
            return Vec::new();
        }
        preinstall::missing(
            &self.preinstall.entries,
            install::default_arch(),
            &self.installed,
            &self.preinstall.marked,
        )
        .into_iter()
        .filter(|e| !e.runtime && self.visible(&e.id))
        .filter_map(|e| {
            self.catalog
                .sources(&e.id)
                .iter()
                .find(|a| a.scope == Some(Scope::System) && a.branch() == e.branch)
        })
        .collect()
    }

    /// The queued or running "install the recommended apps" job.
    pub fn preinstall_job(&self) -> Option<&Job> {
        self.jobs
            .iter()
            .find(|j| j.active() && matches!(j.op, Op::Preinstall { .. }))
    }

    /// Queues `flatpak preinstall` for the apps [`Store::preinstall_apps`] lists.
    pub fn install_preinstalled(&mut self, cx: &mut Context<Self>) {
        let refs: Vec<String> = self
            .preinstall_apps()
            .iter()
            .map(|a| format!("{}//{}", a.id, a.branch()))
            .collect();
        if refs.is_empty() {
            return;
        }
        self.enqueue(
            Op::Preinstall { refs },
            emporio_core::fl!("preinstall-job"),
            cx,
        );
    }
}
