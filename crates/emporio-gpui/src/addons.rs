//! The app page's Add-ons section: plugins, manuals and the like that extend the app,
//! installed and removed as runtimes through the queue.

use std::sync::Arc;

use emporio_core::{
    App, RefKey, RefKind, Scope,
    addons::{self, Addon},
    install,
    transaction::Op,
};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div, px,
};

use crate::{
    app::Emporio,
    details::AppInfo,
    store::{Load, Store},
    theme::{Theme, metric, text, weight},
    widgets::{self, Kind, TagSize, TagState},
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
        let installed_app = store.installed_app(&store.page_key(app));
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
            // The add-on of this app's installation and branch, not of another copy's.
            let addon_key = RefKey {
                scope,
                id: addon.id.clone(),
                branch: Some(addon.branch().to_string()),
            };
            let state = if store.job_for(&addon_key).is_some() {
                Some(store.tag_state(&addon_key))
            } else if store.failed_job_for(&addon_key).is_some() {
                Some(TagState::Failed)
            } else {
                None
            };
            let retry = store
                .failed_job_for(&addon_key)
                .map(|j| (j.op.clone(), j.title.clone()));
            let dest = target(store, addon, scope);
            rows.push((ix, addon.clone(), installed, state, retry, dest));
        }
        let hidden = chosen.len() - shown;

        let mut list = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .overflow_hidden();
        for (ix, addon, installed, state, retry, dest) in rows {
            let action: AnyElement = match (state, installed) {
                (Some(TagState::Failed), _) => {
                    let tag = widgets::tag(
                        ("addon-retry", ix),
                        TagState::Failed,
                        TagSize::Sm,
                        t.surface,
                        blocked.clone(),
                        t,
                    );
                    match retry {
                        Some((op, title)) => tag
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.enqueue(op.clone(), title.clone(), cx);
                            }))
                            .into_any_element(),
                        None => tag.into_any_element(),
                    }
                }
                (Some(state), _) => {
                    widgets::tag(("addon-job", ix), state, TagSize::Sm, t.surface, None, t)
                        .into_any_element()
                }
                (None, Some(r)) => {
                    let (id, branch, scope, title) = (
                        addon.id.clone(),
                        r.branch.clone(),
                        r.scope,
                        emporio_core::fl!("page-job-removing", name = addon.name.as_str()),
                    );
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(text::SM)
                                .font_weight(weight::MEDIUM)
                                .text_color(t.success)
                                .child(widgets::icon("check", 14., t.success))
                                .child(emporio_core::fl!("page-addons-installed")),
                        )
                        .child(
                            widgets::button(
                                ("addon-remove", ix),
                                &emporio_core::fl!("page-addons-remove"),
                                Kind::Ghost,
                                blocked.clone(),
                                t,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.enqueue(
                                        Op::Uninstall {
                                            id: id.clone(),
                                            branch: branch.clone(),
                                            scope,
                                            delete_data: false,
                                        },
                                        title.clone(),
                                        cx,
                                    );
                                },
                            )),
                        )
                        .into_any_element()
                }
                (None, None) => {
                    let disabled = blocked.clone().or_else(|| {
                        dest.is_none().then(|| {
                            SharedString::from(emporio_core::fl!(
                                "page-remote-missing",
                                remote = addon.remote.as_str()
                            ))
                        })
                    });
                    let tag = widgets::tag(
                        ("addon-install", ix),
                        TagState::Get { solid: false },
                        TagSize::Sm,
                        t.surface,
                        disabled,
                        t,
                    );
                    match dest {
                        Some((scope, remote)) => {
                            let (id, branch, title) = (
                                addon.id.clone(),
                                addon.branch().to_string(),
                                emporio_core::fl!(
                                    "page-job-installing",
                                    name = addon.name.as_str()
                                ),
                            );
                            let arch = addon.arch().unwrap_or(arch).to_string();
                            widgets::with_tooltip(
                                tag,
                                emporio_core::fl!(
                                    "page-addons-install",
                                    name = addon.name.as_str()
                                ),
                            )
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
                        None => tag.into_any_element(),
                    }
                }
            };
            let mut text_col = div().flex().flex_col().flex_1().min_w_0().child(
                div()
                    .truncate()
                    .text_size(text::BASE)
                    .font_weight(weight::MEDIUM)
                    .text_color(t.fg)
                    .child(addon.name.clone()),
            );
            if !addon.summary.is_empty() {
                text_col = text_col.child(
                    div()
                        .truncate()
                        .text_size(text::SM)
                        .text_color(t.muted)
                        .child(addon.summary.clone()),
                );
            }
            let mut row = div()
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .h(px(metric::H_ROW_APP))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(metric::ICON_XS))
                        .rounded(px(metric::ICON_XS * metric::RADIUS_ICON))
                        .bg(t.art)
                        .child(widgets::icon("package", 16., t.art_fg)),
                )
                .child(text_col)
                .child(div().flex_none().child(action));
            if ix > 0 {
                row = row.border_t_1().border_color(t.border_soft);
            }
            list = list.child(row);
        }

        let mut section = div().flex().flex_col().gap_2().child(list);
        if hidden > 0 || all {
            let label = if all {
                emporio_core::fl!("page-addons-show-fewer")
            } else {
                emporio_core::fl!("page-addons-show-all", count = (chosen.len() as u64))
            };
            section = section.child(div().flex().child(
                widgets::button("addons-toggle", &label, Kind::Ghost, None, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.store.update(cx, |s, cx| {
                            s.details.toggle(&key);
                            cx.notify();
                        });
                    }),
                ),
            ));
        }
        Some(
            self.block(&emporio_core::fl!("page-addons"), section, t)
                .into_any_element(),
        )
    }
}
