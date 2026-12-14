//! System and configuration extensions of the OS page: what `systemd-sysext` and
//! `systemd-confext` list, and the privileged changes made to them. Every call runs on the
//! background executor; the page shows the last listing while a change or a new read is in
//! flight.

use std::sync::Arc;

use emporio_core::extensions::{self, Kind, Listing};
use gpui::Context;

use super::Store;

/// The change in flight; one at a time, as each one ends in a refresh of the merged state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtBusy {
    /// Refreshing the merge state.
    Refresh,
    /// Switching the extension stored as `file`.
    Switch { kind: Kind, file: String },
}

#[derive(Default)]
pub struct ExtSlot {
    /// `None` until the first read ends.
    pub listing: Option<Arc<Listing>>,
    pub busy: Option<ExtBusy>,
    /// Why the last change failed.
    pub error: Option<String>,
    generation: u64,
}

impl ExtSlot {
    /// The first failure, of a change or of the read.
    pub fn failure(&self) -> Option<&str> {
        self.error
            .as_deref()
            .or_else(|| self.listing.as_ref()?.error.as_deref())
    }
}

impl Store {
    /// Reads the extensions and the merge state again.
    pub fn reload_extensions(&mut self, cx: &mut Context<Self>) {
        self.ext.generation += 1;
        let generation = self.ext.generation;
        cx.spawn(async move |this, cx| {
            let listing = cx
                .background_executor()
                .spawn(async { extensions::list() })
                .await;
            this.update(cx, |s, cx| {
                // A newer read was started meanwhile; this one may be older than it.
                if s.ext.generation == generation {
                    s.ext.listing = Some(Arc::new(listing));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Moves a manually added extension out of, or back into, the directory systemd searches,
    /// and refreshes.
    pub fn set_extension_enabled(
        &mut self,
        kind: Kind,
        file: String,
        files: Vec<String>,
        enable: bool,
        cx: &mut Context<Self>,
    ) {
        let busy = ExtBusy::Switch {
            kind,
            file: file.clone(),
        };
        self.change_extensions(
            busy,
            move || extensions::set_enabled(kind, &files, enable),
            cx,
        );
    }

    /// Unmerges and merges the extensions again.
    pub fn refresh_extensions(&mut self, cx: &mut Context<Self>) {
        self.change_extensions(ExtBusy::Refresh, extensions::refresh, cx);
    }

    fn change_extensions(
        &mut self,
        busy: ExtBusy,
        change: impl FnOnce() -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.ext.busy.is_some() {
            return;
        }
        self.ext.busy = Some(busy);
        self.ext.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { change() })
                .await;
            this.update(cx, |s, cx| {
                s.ext.busy = None;
                s.ext.error = result.err();
                // Also after a failure: the move may have happened without the refresh.
                s.reload_extensions(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
