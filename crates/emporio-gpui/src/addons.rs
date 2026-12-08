//! The app page's Add-ons section: plugins, manuals and the like that extend the app,
//! installed and removed as runtimes through the queue.

use std::sync::Arc;

use emporio_core::{
    App, RefKind, Scope,
    addons::{self, Addon},
    install,
    transaction::Op,
};
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div,
};

use crate::{
    app::Emporio,
    details::AppInfo,
    store::{JobState, Load, Store},
    theme::Theme,
    widgets::{self, Kind},
};

/// Add-ons listed before "Show all".
const SHOWN: usize = 5;

/// Where to install `addon`: the remote it comes from, in the installation of the app when
/// that has it, else in any installation that does.
fn target(store: &Store, addon: &Addon, scope: Option<Scope>) -> Option<(Scope, String)> {
    let named = |s: Option<Scope>| {
        store
            .remotes
            .iter()
            .find(|r| r.enabled && r.name == addon.remote && s.is_none_or(|s| r.scope == s))
    };
    named(scope)
        .or_else(|| named(None))
        .map(|r| (r.scope, r.name.clone()))
}

impl Emporio {
    /// `None` when the catalog knows no add-on for the app.
    pub fn addons_section(
        &mut self,
        app: &Arc<App>,
        info: &Option<Load<Arc<AppInfo>>>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let blocked = self.blocked(cx);
        let store = self.store.read(cx);
        let installed_app = store.installed_app(&app.id);
        let app_branch =
            installed_app.map_or_else(|| app.branch().to_string(), |r| r.branch.clone());
        let runtime = installed_app
            .and_then(|r| r.runtime.as_deref())
            .or(app.runtime.as_deref());
        let runtime_branch = runtime.and_then(|r| r.split('/').nth(2));
        let points = match info {
            Some(Load::Ready(info)) => info.extensions.as_slice(),
            _ => &[],
        };
        let chosen: Vec<Addon> = addons::select(
            store.catalog.addons_for(&app.id),
            points,
            &app_branch,
            runtime_branch,
        )
        .into_iter()
        .cloned()
        .collect();
        if chosen.is_empty() {
            return None;
        }
        let scope = installed_app.map(|r| r.scope);
        let arch = install::default_arch();

        let key = format!("addons:{}", app.id);
        let all = store.details.is_open(&key);
        let shown = if all {
            chosen.len()
        } else {
            SHOWN.min(chosen.len())
        };
        let mut rows = Vec::with_capacity(shown);
        for (ix, addon) in chosen.iter().take(shown).enumerate() {
            let installed = store
                .installed
                .iter()
                .find(|r| {
                    r.kind == RefKind::Runtime && r.id == addon.id && r.branch == addon.branch()
                })
                .cloned();
            let job = store.job_for(&addon.id).map(|j| match &j.state {
                JobState::Running { step, percent, .. } => match (step, percent) {
                    (Some(step), Some(p)) => format!("{step} {p}%"),
                    (Some(step), None) => step.clone(),
                    (None, Some(p)) => format!("{} {p}%", j.title),
                    (None, None) => j.title.clone(),
                },
                _ => format!("{} (queued)", j.title),
            });
            let dest = target(store, addon, scope);
            rows.push((ix, addon.clone(), installed, job, dest));
        }
        let hidden = chosen.len() - shown;

        let mut list = div()
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(t.surface)
            .border_1()
            .border_color(t.border)
            .overflow_hidden();
        for (ix, addon, installed, job, dest) in rows {
            let action: AnyElement = match (job, installed) {
                (Some(status), _) => div()
                    .text_sm()
                    .text_color(t.muted)
                    .child(status)
                    .into_any_element(),
                (None, Some(r)) => {
                    let (id, branch, scope, title) = (
                        addon.id.clone(),
                        r.branch.clone(),
                        r.scope,
                        format!("Removing {}", addon.name),
                    );
                    widgets::button(
                        ("addon-remove", ix),
                        "Remove",
                        Kind::Danger,
                        blocked.clone(),
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.enqueue(
                            Op::Uninstall {
                                id: id.clone(),
                                branch: branch.clone(),
                                scope,
                            },
                            title.clone(),
                            cx,
                        );
                    }))
                    .into_any_element()
                }
                (None, None) => {
                    let disabled = blocked.clone().or_else(|| {
                        dest.is_none().then(|| {
                            SharedString::from(format!(
                                "The remote “{}” is not configured",
                                addon.remote
                            ))
                        })
                    });
                    let button = widgets::button(
                        ("addon-install", ix),
                        "Install",
                        Kind::Secondary,
                        disabled,
                        t,
                    );
                    match dest {
                        Some((scope, remote)) => {
                            let (id, branch, title) = (
                                addon.id.clone(),
                                addon.branch().to_string(),
                                format!("Installing {}", addon.name),
                            );
                            let arch = addon.arch().unwrap_or(arch).to_string();
                            button
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let op = Op::InstallRuntime {
                                        remote: remote.clone(),
                                        id: id.clone(),
                                        arch: arch.clone(),
                                        branch: branch.clone(),
                                        scope,
                                    };
                                    this.enqueue(op, title.clone(), cx);
                                }))
                                .into_any_element()
                        }
                        None => button.into_any_element(),
                    }
                }
            };
            let mut text = div().flex().flex_col().flex_1().min_w_0().child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.fg)
                    .child(addon.name.clone()),
            );
            if !addon.summary.is_empty() {
                text = text.child(
                    div()
                        .text_xs()
                        .text_color(t.muted)
                        .child(addon.summary.clone()),
                );
            }
            let mut row = div()
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .child(widgets::icon("package", 22.0, t.muted))
                .child(text)
                .child(div().flex_none().child(action));
            if ix > 0 {
                row = row.border_t_1().border_color(t.border);
            }
            list = list.child(row);
        }

        let mut section = div().flex().flex_col().gap_2().child(list);
        if hidden > 0 || all {
            let label = if all {
                "Show fewer".to_string()
            } else {
                format!("Show all {} add-ons", chosen.len())
            };
            section = section.child(div().flex().child(
                widgets::chip("addons-toggle", &label, None, false, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.store.update(cx, |s, cx| {
                            s.details.toggle(&key);
                            cx.notify();
                        });
                    },
                )),
            ));
        }
        Some(self.block("Add-ons", section, t).into_any_element())
    }
}
