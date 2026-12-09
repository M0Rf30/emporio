//! Installed, Updates and Queue pages.

use emporio_core::{RefKind, Scope, overrides::Target, transaction::Op};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};

use crate::{
    app::{Emporio, PAGE_PAD},
    store::{Job, JobState},
    theme::Theme,
    widgets::{self, Kind},
};

fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "user",
        Scope::System => "system",
    }
}

/// A list row: icon, title and subtitle on the left, `right` on the right.
fn row(
    id: impl Into<gpui::ElementId>,
    icon: AnyElement,
    title: &str,
    subtitle: String,
    right: Vec<AnyElement>,
    t: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .p_3()
        .rounded_lg()
        .bg(t.surface)
        .border_1()
        .border_color(t.border)
        .child(icon)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.fg)
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(t.muted)
                        .child(subtitle),
                ),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .children(right),
        )
}

fn empty(title: &str, hint: impl Into<SharedString>, t: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .pt(px(80.0))
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.fg_2)
                .child(title.to_string()),
        )
        .child(widgets::note(hint, t))
}

fn page(header: impl IntoElement, body: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(header)
        .child(
            div()
                .id("list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
        .into_any_element()
}

fn list() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .px(px(PAGE_PAD))
        .pb(px(PAGE_PAD))
}

fn status(job: &Job) -> String {
    match &job.state {
        JobState::Queued => "Waiting for the current operation".into(),
        JobState::Running {
            step,
            percent,
            speed,
        } => {
            let mut s = step.clone().unwrap_or_else(|| "Starting…".into());
            if let Some(p) = percent {
                s.push_str(&format!(" · {p}%"));
            }
            if let Some(speed) = speed {
                s.push_str(&format!(" · {speed}"));
            }
            s
        }
        JobState::Done => "Done".into(),
        JobState::Failed(e) => e.clone(),
        JobState::Cancelled => "Cancelled".into(),
    }
}

impl Emporio {
    fn ref_icon(&mut self, id: &str, name: &str, cx: &mut Context<Self>, t: &Theme) -> AnyElement {
        let path = self.store.update(cx, |s, cx| {
            let icon = s.known_app(id).and_then(|a| a.icon.clone());
            s.icon(icon.as_ref(), cx)
        });
        widgets::app_icon(path, name, 44.0, t)
    }

    pub fn render_installed(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let blocked = self.blocked(cx);
        let show_runtimes = self.show_runtimes;
        let store = self.store.read(cx);
        let mut refs: Vec<_> = store
            .installed
            .iter()
            .filter(|r| show_runtimes || r.kind == RefKind::App)
            .cloned()
            .collect();
        refs.sort_by_key(|r| {
            (
                r.kind == RefKind::Runtime,
                store.name_of(&r.id).to_lowercase(),
            )
        });
        let ready = store.ready;
        let in_catalog: Vec<bool> = refs
            .iter()
            .map(|r| store.known_app(&r.id).is_some())
            .collect();
        let states: Vec<_> = refs
            .iter()
            .map(|r| {
                (
                    store.job_for(&r.id).map(status_of),
                    store.update_for(&r.id).is_some(),
                )
            })
            .collect();
        let names: Vec<String> = refs.iter().map(|r| store.name_of(&r.id)).collect();
        let origin_notes: Vec<Option<String>> =
            refs.iter().map(|r| store.origin_notice(r)).collect();

        let toggle = widgets::chip("runtimes", "Show runtimes", None, show_runtimes, t).on_click(
            cx.listener(|this, _, _, cx| {
                this.show_runtimes = !this.show_runtimes;
                cx.notify();
            }),
        );
        let from_file = widgets::button(
            "install-file",
            "Install from file…",
            Kind::Secondary,
            blocked.clone(),
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| this.choose_file_to_open(cx)));
        let header = self.header(
            "Installed",
            vec![from_file.into_any_element(), toggle.into_any_element()],
            t,
            cx,
        );

        let mut body = list();
        if refs.is_empty() {
            let (title, hint) = if ready {
                (
                    "Nothing installed yet",
                    "Apps you install from Explore show up here.",
                )
            } else {
                ("Loading…", "")
            };
            return page(header, body.child(empty(title, hint, t)));
        }
        for (ix, r) in refs.into_iter().enumerate() {
            let name = &names[ix];
            let (job, has_update) = &states[ix];
            let icon = self.ref_icon(&r.id, name, cx, t);
            let subtitle = format!(
                "{} · {} · {} · {}",
                r.id,
                r.branch,
                scope_label(r.scope),
                origin_notes[ix].as_deref().unwrap_or(&r.origin)
            );
            let mut right: Vec<AnyElement> = Vec::new();
            if let Some(job) = job {
                right.push(widgets::note(job.clone(), t).into_any_element());
            } else {
                if *has_update {
                    let (id, scope, title) = (r.id.clone(), r.scope, format!("Updating {name}"));
                    right.push(
                        widgets::button(
                            ("update", ix),
                            "Update",
                            Kind::Primary,
                            blocked.clone(),
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.enqueue(
                                Op::Update {
                                    ids: vec![id.clone()],
                                    scope,
                                },
                                title.clone(),
                                cx,
                            );
                        }))
                        .into_any_element(),
                    );
                }
                if r.kind == RefKind::App {
                    let (id, scope) = (r.id.clone(), r.scope);
                    right.push(
                        widgets::button(("open", ix), "Open", Kind::Secondary, blocked.clone(), t)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.store.update(cx, |s, cx| s.launch(&id, scope, cx))
                            }))
                            .into_any_element(),
                    );
                    let id = r.id.clone();
                    right.push(
                        widgets::button(
                            ("permissions", ix),
                            "Permissions",
                            Kind::Secondary,
                            None,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_permissions(Target::App(id.clone()), cx)
                        }))
                        .into_any_element(),
                    );
                }
                let (id, branch, scope, title) = (
                    r.id.clone(),
                    r.branch.clone(),
                    r.scope,
                    format!("Removing {name}"),
                );
                right.push(
                    widgets::button(("remove", ix), "Remove", Kind::Danger, blocked.clone(), t)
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
                        .into_any_element(),
                );
            }
            let mut item = row(("installed", ix), icon, name, subtitle, right, t);
            if in_catalog[ix] && r.kind == RefKind::App {
                let id = r.id.clone();
                let hover = t.surface_2;
                item = item
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_app(&id, cx)));
            }
            body = body.child(item);
        }
        page(header, body)
    }

    pub fn render_updates(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let blocked = self.blocked(cx);
        let store = self.store.read(cx);
        let updates = store.updates.clone();
        let (checking, error, flatpak, ready) = (
            store.updates_checking,
            store.updates_error.clone(),
            store.flatpak,
            store.ready,
        );
        let names: Vec<String> = updates.iter().map(|u| store.name_of(&u.id)).collect();
        let busy: Vec<bool> = updates
            .iter()
            .map(|u| store.job_for(&u.id).is_some())
            .collect();

        let mut actions = vec![
            widgets::button(
                "recheck",
                if checking {
                    "Checking…"
                } else {
                    "Check again"
                },
                Kind::Secondary,
                blocked
                    .clone()
                    .or(checking.then(|| "Already checking".into())),
                t,
            )
            .on_click(
                cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.reload_updates(cx))),
            )
            .into_any_element(),
        ];
        if !updates.is_empty() {
            actions.push(
                widgets::button(
                    "update-all",
                    "Update all",
                    Kind::Primary,
                    blocked.clone(),
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.store.update(cx, |s, cx| s.enqueue_update_all(cx))
                }))
                .into_any_element(),
            );
        }
        let header = self.header("Updates", actions, t, cx);

        let mut body = list();
        if updates.is_empty() {
            let (title, hint) = match (&error, ready && !flatpak, checking) {
                (_, true, _) => ("Cannot check for updates", widgets::NO_FLATPAK.to_string()),
                (Some(e), _, _) => ("Could not check for updates", e.clone()),
                (None, _, true) => ("Checking for updates…", String::new()),
                _ => ("Everything is up to date", String::new()),
            };
            return page(header, body.child(empty(title, hint, t)));
        }
        for (ix, u) in updates.into_iter().enumerate() {
            let icon = self.ref_icon(&u.id, &names[ix], cx, t);
            let mut subtitle = format!(
                "{} · {} · {} · {}",
                u.id,
                u.branch,
                scope_label(u.scope),
                u.remote
            );
            if let Some(size) = u.download_size {
                subtitle.push_str(&format!(" · {}", widgets::bytes(size)));
            }
            let (id, scope, title) = (u.id.clone(), u.scope, format!("Updating {}", names[ix]));
            let button = widgets::button(
                ("update", ix),
                "Update",
                Kind::Secondary,
                blocked
                    .clone()
                    .or(busy[ix].then(|| "Already queued".into())),
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.enqueue(
                    Op::Update {
                        ids: vec![id.clone()],
                        scope,
                    },
                    title.clone(),
                    cx,
                );
            }));
            let grants = if busy[ix] {
                None
            } else {
                self.update_grants_note(ix, &u, blocked.clone(), t, cx)
            };
            let item = row(
                ("update-row", ix),
                icon,
                &names[ix],
                subtitle,
                vec![button.into_any_element()],
                t,
            );
            body = body.child(match grants {
                Some(note) => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(item)
                    .child(note)
                    .into_any_element(),
                None => item.into_any_element(),
            });
        }
        page(header, body)
    }

    pub fn render_queue(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        // Active jobs first in queue order, then finished ones, newest first.
        let mut jobs: Vec<&Job> = store.jobs.iter().filter(|j| j.active()).collect();
        jobs.extend(store.jobs.iter().rev().filter(|j| !j.active()));
        let rows: Vec<(u64, String, JobState, String)> = jobs
            .iter()
            .map(|j| (j.id, j.title.clone(), j.state.clone(), status(j)))
            .collect();
        let any_finished = store.jobs.iter().any(|j| !j.active());

        let mut actions = Vec::new();
        if any_finished {
            actions.push(
                widgets::button("clear", "Clear finished", Kind::Secondary, None, t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.store.update(cx, |s, cx| s.clear_finished(cx))
                    }))
                    .into_any_element(),
            );
        }
        let header = self.header("Queue", actions, t, cx);

        let mut body = list();
        if rows.is_empty() {
            return page(
                header,
                body.child(empty(
                    "Nothing in the queue",
                    "Installs, updates and removals appear here.",
                    t,
                )),
            );
        }
        for (ix, (id, title, state, text)) in rows.into_iter().enumerate() {
            let mut info = div().flex().flex_col().flex_1().min_w_0().gap_2().child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.fg)
                    .child(title),
            );
            let color = match state {
                JobState::Failed(_) => t.error,
                JobState::Done => t.success,
                _ => t.muted,
            };
            info = info.child(div().text_xs().text_color(color).child(text));
            if let JobState::Running { percent, .. } = &state {
                info = info.child(widgets::progress(*percent, t));
            }
            let mut item = div()
                .id(("job", ix))
                .flex()
                .items_center()
                .gap_3()
                .p_3()
                .rounded_lg()
                .bg(t.surface)
                .border_1()
                .border_color(t.border)
                .child(info);
            if matches!(state, JobState::Queued | JobState::Running { .. }) {
                item = item.child(
                    widgets::button(("cancel", ix), "Cancel", Kind::Secondary, None, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |s, cx| s.cancel(id, cx))
                        }),
                    ),
                );
            }
            body = body.child(item);
        }
        page(header, body)
    }
}

fn status_of(job: &Job) -> String {
    match &job.state {
        JobState::Running {
            percent: Some(p), ..
        } => format!("{} · {p}%", job.title),
        JobState::Queued => format!("{} (queued)", job.title),
        _ => job.title.clone(),
    }
}
