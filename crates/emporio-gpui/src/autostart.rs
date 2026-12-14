//! The "Start at login" switch of an app's Permissions page (see [`emporio_core::autostart`]).
//! Reads and writes run on the background executor.

use std::collections::{HashMap, HashSet};

use emporio_core::{InstalledRef, autostart};
use gpui::{AnyElement, Context, IntoElement, SharedString, StatefulInteractiveElement};

use crate::{
    app::Emporio,
    perms::setting_row,
    store::{Load, Store},
    theme::Theme,
    widgets,
};

/// Whether each app starts at login, by app id.
#[derive(Default)]
pub struct State {
    apps: HashMap<String, Load<bool>>,
    /// Apps whose write is running: a second toggle would race it for the same files.
    writing: HashSet<String>,
}

impl Store {
    /// Whether `id` starts at login, read on first use.
    pub fn autostart(&mut self, id: &str, cx: &mut Context<Self>) -> Load<bool> {
        if let Some(state) = self.perms.autostart.apps.get(id) {
            return state.clone();
        }
        self.perms
            .autostart
            .apps
            .insert(id.to_string(), Load::Loading);
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let key = id.clone();
            let on = cx
                .background_executor()
                .spawn(async move { autostart::is_enabled(&id) })
                .await;
            this.update(cx, |s, cx| {
                s.perms.autostart.apps.insert(key, Load::Ready(on));
                cx.notify();
            })
            .ok();
        })
        .detach();
        Load::Loading
    }

    /// Turns "start at login" of the installed app `r` on or off.
    fn set_autostart(&mut self, r: InstalledRef, on: bool, cx: &mut Context<Self>) {
        let id = r.id.clone();
        if !self.perms.autostart.writing.insert(id.clone()) {
            return;
        }
        self.perms
            .autostart
            .apps
            .insert(id.clone(), Load::Ready(on));
        cx.spawn(async move |this, cx| {
            let written = cx
                .background_executor()
                .spawn(async move { autostart::set_enabled(&r, on) })
                .await;
            this.update(cx, |s, cx| {
                s.perms.autostart.writing.remove(&id);
                if let Err(e) = written {
                    s.notice = Some(emporio_core::fl!(
                        "autostart-failed",
                        name = id.as_str(),
                        error = e.to_string()
                    ));
                }
                // Read the truth back: a failed write leaves the old state, and a portal
                // entry the user already had is found again.
                s.perms.autostart.apps.remove(&id);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Emporio {
    /// The switch row for the installed app `id`; none until it is read or when the app is
    /// not installed.
    pub fn autostart_row(
        &mut self,
        id: &str,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (state, installed) = self.store.update(cx, |s, cx| {
            (s.autostart(id, cx), s.installed_copies(id).next().cloned())
        });
        let (Load::Ready(on), Some(installed)) = (state, installed) else {
            return None;
        };
        let toggle = widgets::switch(SharedString::from(format!("autostart-{id}")), on, t)
            .on_click(cx.listener(move |this, _, _, cx| {
                let installed = installed.clone();
                this.store
                    .update(cx, |s, cx| s.set_autostart(installed, !on, cx));
            }));
        Some(
            setting_row(
                emporio_core::fl!("autostart-title"),
                Some(emporio_core::fl!("autostart-hint")),
                false,
                false,
                toggle.into_any_element(),
                t,
            )
            .into_any_element(),
        )
    }
}
