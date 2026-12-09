//! The app page: header with the primary action, screenshots, description, releases, details.

use std::sync::Arc;

use emporio_core::{App, Block, Scope, UrlKind, transaction::Op};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div, img, px,
};

use crate::{
    app::{Emporio, PAGE_PAD},
    details::AppInfo,
    store::{JobState, Load},
    theme::{Theme, WidthClass},
    widgets::{self, Kind},
};

fn url_label(kind: UrlKind) -> &'static str {
    match kind {
        UrlKind::Homepage => "Homepage",
        UrlKind::BugTracker => "Report an issue",
        UrlKind::Donation => "Donate",
        UrlKind::Help => "Help",
        UrlKind::Translate => "Translate",
        UrlKind::VcsBrowser => "Source code",
        UrlKind::Contact => "Contact",
        UrlKind::Other => "Website",
    }
}

fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "user",
        Scope::System => "system",
    }
}

fn blocks(blocks: &[Block], t: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .children(blocks.iter().map(|b| {
            match b {
                Block::Paragraph(text) => div()
                    .text_sm()
                    .text_color(t.fg_2)
                    .child(text.clone())
                    .into_any_element(),
                Block::List { ordered, items } => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pl_2()
                    .children(items.iter().enumerate().map(|(i, item)| {
                        let marker = if *ordered {
                            format!("{}.", i + 1)
                        } else {
                            "•".to_string()
                        };
                        div()
                            .flex()
                            .gap_2()
                            .text_sm()
                            .text_color(t.fg_2)
                            .child(div().flex_none().text_color(t.muted).child(marker))
                            .child(div().flex_1().child(item.clone()))
                    }))
                    .into_any_element(),
            }
        }))
}

fn detail(label: &str, value: impl IntoElement, t: &Theme) -> impl IntoElement {
    div()
        .flex()
        .gap_4()
        .text_sm()
        .child(
            div()
                .flex_none()
                .w(px(110.0))
                .text_color(t.muted)
                .child(label.to_string()),
        )
        .child(div().flex_1().min_w_0().text_color(t.fg_2).child(value))
}

impl Emporio {
    pub fn render_app_page(
        &mut self,
        id: &str,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.store.read(cx).apps.get(id).cloned();
        let body = match state {
            None | Some(Load::Loading) => div()
                .px(px(PAGE_PAD))
                .child(widgets::note("Loading…", t))
                .into_any_element(),
            Some(Load::Failed(e)) => div()
                .px(px(PAGE_PAD))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_color(t.fg)
                        .child(format!("{id} could not be loaded.")),
                )
                .child(widgets::note(e, t))
                .into_any_element(),
            Some(Load::Ready(app)) => self.app_body(&app, window, t, cx),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.header("", Vec::new(), t, cx))
            .child(
                div()
                    .id("app-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    fn app_body(
        &mut self,
        app: &Arc<App>,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let icon = self.store.update(cx, |s, cx| s.icon(app.icon.as_ref(), cx));
        let mut title = div().flex().items_center().gap_2().child(
            div()
                .text_size(px(26.0))
                .font_weight(FontWeight::BOLD)
                .text_color(t.fg)
                .child(app.name.clone()),
        );
        if app.verified {
            title = title.child(widgets::icon("verified", 20.0, t.accent));
        }
        let mut heading = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(title);
        if let Some(dev) = &app.developer {
            heading = heading.child(div().text_sm().text_color(t.muted).child(dev.clone()));
        }
        heading = heading.child(div().pt_1().text_color(t.fg_2).child(app.summary.clone()));

        let bookmark = self.bookmark_button(app, t, cx);
        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .px(px(PAGE_PAD))
            .pb(px(40.0))
            .max_w(px(960.0))
            .child(
                div()
                    .flex()
                    .gap_5()
                    .child(widgets::app_icon(icon, &app.name, 96.0, t))
                    .child(heading)
                    .children(bookmark),
            );
        let eol = app
            .eol
            .as_ref()
            .filter(|_| !self.store.read(cx).dist.policy.eol_overridden(&app.id));
        if let Some(reason) = eol {
            page = page.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.warn)
                    .text_sm()
                    .text_color(t.warn)
                    .child(format!("End of life: {reason}")),
            );
        }
        let info = self.store.update(cx, |s, cx| s.app_info(app, cx));
        page = page.child(self.actions(app, t, cx));
        if !app.screenshots.is_empty() {
            page = page.child(self.screenshots(app, window, t, cx));
        }
        if !app.description.is_empty() {
            page = page.child(self.block("About", blocks(&app.description, t), t));
        }
        page = page.child(self.safety_section(app, &info, t, cx));
        if let Some(addons) = self.addons_section(app, &info, t, cx) {
            page = page.child(addons);
        }
        if !app.releases.is_empty() {
            let releases =
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .children(app.releases.iter().take(3).map(|r| {
                        let heading = match r.timestamp {
                            Some(ts) => format!("Version {} · {}", r.version, widgets::date(ts)),
                            None => format!("Version {}", r.version),
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.fg)
                                    .child(heading),
                            )
                            .child(blocks(&r.description, t))
                    }));
            page = page.child(self.block("What’s new", releases, t));
        }
        page.child(self.block("Details", self.details(app, &info, t, cx), t))
            .into_any_element()
    }

    pub(crate) fn block(&self, title: &str, body: impl IntoElement, t: &Theme) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(widgets::section_title(title, t))
            .child(body)
    }

    /// Install / Open / Update / Remove, or the progress of the queued job.
    fn actions(&mut self, app: &Arc<App>, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let blocked = self.blocked(cx);
        let store = self.store.read(cx);
        if let Some(job) = store.job_for(&app.id) {
            let (job_id, label, percent, speed) = match &job.state {
                JobState::Running {
                    step,
                    percent,
                    speed,
                } => (
                    job.id,
                    step.clone().unwrap_or_else(|| job.title.clone()),
                    *percent,
                    speed.clone(),
                ),
                _ => (job.id, format!("{} (queued)", job.title), None, None),
            };
            let status = match (percent, speed) {
                (Some(p), Some(s)) => format!("{label} · {p}% · {s}"),
                (Some(p), None) => format!("{label} · {p}%"),
                _ => label,
            };
            return div()
                .flex()
                .items_center()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap_2()
                        .child(div().text_sm().text_color(t.fg_2).child(status))
                        .child(widgets::progress(percent, t)),
                )
                .child(
                    widgets::button("cancel", "Cancel", Kind::Default, None, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |s, cx| s.cancel(job_id, cx))
                        }),
                    ),
                )
                .into_any_element();
        }

        let installed = store.installed_app(&app.id).cloned();
        let has_update = store.update_for(&app.id).is_some();
        let target = store
            .install_target(app)
            .map(|(scope, remote)| (scope, remote.to_string()));
        // Opened from a file: a bundle, else a flatpakref.
        let from_file = store
            .bundles
            .get(&app.id)
            .map(|loaded| Op::InstallBundle {
                file: loaded.file.clone(),
                id: app.id.clone(),
                scope: Scope::User,
            })
            .or_else(|| {
                store.refs.get(&app.id).map(|loaded| Op::InstallRef {
                    file: loaded.file.clone(),
                    id: app.id.clone(),
                    scope: Scope::User,
                })
            });
        let origin_note = installed.as_ref().and_then(|r| store.origin_notice(r));
        // A file-installed app can be replaced by the remote's build, which then updates.
        let reinstall = installed
            .as_ref()
            .filter(|_| origin_note.is_some())
            .and_then(|r| {
                let remote = store.reinstall_target(r)?;
                let title = remote.title.clone().unwrap_or_else(|| remote.name.clone());
                Some((remote.name.clone(), title, r.clone()))
            });
        let mut row = div().flex().items_center().gap_3();
        match (installed, from_file) {
            // Install from the file, which brings its own remotes.
            (None, Some(op)) => {
                let title = format!("Installing {}", app.name);
                row = row.child(
                    widgets::button("install", "Install", Kind::Primary, blocked.clone(), t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.enqueue(op.clone(), title.clone(), cx);
                        })),
                );
            }
            (None, None) => {
                let disabled = blocked.clone().or_else(|| {
                    target.is_none().then(|| {
                        SharedString::from(format!("The remote “{}” is not configured", app.remote))
                    })
                });
                let button = widgets::button("install", "Install", Kind::Primary, disabled, t);
                row = row.child(match target {
                    Some((scope, remote)) => {
                        let (id, branch, title) = (
                            app.id.clone(),
                            app.branch().to_string(),
                            format!("Installing {}", app.name),
                        );
                        button.on_click(cx.listener(move |this, _, _, cx| {
                            let op = Op::Install {
                                remote: remote.clone(),
                                id: id.clone(),
                                branch: branch.clone(),
                                scope,
                            };
                            this.enqueue(op, title.clone(), cx);
                        }))
                    }
                    None => button,
                });
            }
            (Some(r), _) => {
                if has_update {
                    let (id, scope, title) =
                        (app.id.clone(), r.scope, format!("Updating {}", app.name));
                    row = row.child(
                        widgets::button("update", "Update", Kind::Primary, blocked.clone(), t)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.enqueue(
                                    Op::Update {
                                        ids: vec![id.clone()],
                                        scope,
                                    },
                                    title.clone(),
                                    cx,
                                );
                            })),
                    );
                }
                let (id, scope) = (app.id.clone(), r.scope);
                let open_kind = if has_update {
                    Kind::Default
                } else {
                    Kind::Primary
                };
                row = row.child(
                    widgets::button("open", "Open", open_kind, blocked.clone(), t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |s, cx| s.launch(&id, scope, cx))
                        }),
                    ),
                );
                let (id, branch, scope, title) = (
                    app.id.clone(),
                    r.branch.clone(),
                    r.scope,
                    format!("Removing {}", app.name),
                );
                row = row.child(
                    widgets::button("remove", "Remove", Kind::Danger, blocked.clone(), t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.enqueue(
                                Op::Uninstall {
                                    id: id.clone(),
                                    branch: branch.clone(),
                                    scope,
                                },
                                title.clone(),
                                cx,
                            );
                        }),
                    ),
                );
            }
        }
        let Some(note) = origin_note else {
            return row.into_any_element();
        };
        let mut notice = div()
            .flex()
            .items_center()
            .gap_3()
            .child(div().text_sm().text_color(t.warn).child(note));
        if let Some((remote, title, r)) = reinstall {
            let job_title = format!("Reinstalling {}", app.name);
            notice = notice.child(
                widgets::button(
                    "reinstall",
                    &format!("Get updates from {title}"),
                    Kind::Default,
                    blocked,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let op = Op::Reinstall {
                        remote: remote.clone(),
                        id: r.id.clone(),
                        branch: r.branch.clone(),
                        scope: r.scope,
                    };
                    this.enqueue(op, job_title.clone(), cx);
                })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(row)
            .child(notice)
            .into_any_element()
    }

    fn screenshots(
        &mut self,
        app: &Arc<App>,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shot = self.shot.min(app.screenshots.len() - 1);
        let selected = &app.screenshots[shot];
        let big_path = self.store.update(cx, |s, cx| s.image(&selected.full, cx));
        let width = f32::from(window.viewport_size().width)
            - WidthClass::of(window).sidebar()
            - 2.0 * PAGE_PAD;
        let stage = div()
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .h(px((width.min(960.0) * 0.5625).clamp(240.0, 540.0)))
            .rounded_lg()
            .bg(t.surface)
            .border_1()
            .border_color(t.border)
            .overflow_hidden()
            .child(match big_path {
                Some(path) => img(path)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                None => widgets::note("Loading screenshot…", t).into_any_element(),
            });
        let mut section = div().flex().flex_col().gap_3().child(stage);
        if let Some(caption) = &selected.caption {
            section = section.child(widgets::note(caption.clone(), t));
        }
        if app.screenshots.len() > 1 {
            let mut strip = div().flex().flex_wrap().gap_2();
            for (ix, s) in app.screenshots.iter().enumerate() {
                let path = self.store.update(cx, |st, cx| {
                    st.image(s.thumbnail.as_deref().unwrap_or(&s.full), cx)
                });
                let hover = t.surface_2;
                strip = strip.child(
                    div()
                        .id(("shot", ix))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(160.0))
                        .h(px(90.0))
                        .rounded_md()
                        .bg(t.surface)
                        .border_2()
                        .border_color(if ix == shot { t.accent } else { t.border })
                        .overflow_hidden()
                        .cursor_pointer()
                        .hover(move |st| st.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.shot = ix;
                            cx.notify();
                        }))
                        .children(path.map(|p| img(p).size_full().object_fit(ObjectFit::Cover))),
                );
            }
            section = section.child(strip);
        }
        section.into_any_element()
    }

    fn details(
        &self,
        app: &Arc<App>,
        info: &Option<Load<Arc<AppInfo>>>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut rows = div().flex().flex_col().gap_2();
        if let Some(license) = &app.license {
            rows = rows.child(detail("License", license.clone(), t));
        }
        rows = rows.child(detail("Remote", app.remote.clone(), t));
        if let Some(bundle) = &app.bundle {
            rows = rows.child(detail("Ref", bundle.clone(), t));
        }
        if let Some(runtime) = &app.runtime {
            rows = rows.child(detail("Runtime", runtime.clone(), t));
        }
        let installed = self.store.read(cx).installed_app(&app.id).cloned();
        if let Some(r) = &installed {
            rows = rows.child(detail(
                "Installed",
                format!("{} ({}, from {})", r.branch, scope_label(r.scope), r.origin),
                t,
            ));
            let size = match self.store.update(cx, |s, cx| s.disk_size(r, cx)) {
                Load::Ready(bytes) => Some(widgets::bytes(bytes)),
                Load::Loading => Some("Calculating…".to_string()),
                Load::Failed(_) => None,
            };
            if let Some(size) = size {
                rows = rows.child(detail("Size on disk", size, t));
            }
        } else if let Some(Load::Ready(info)) = info {
            if let Some(bytes) = info.download_size {
                rows = rows.child(detail("Download size", widgets::bytes(bytes), t));
            }
            if let Some(bytes) = info.installed_size {
                rows = rows.child(detail("Installed size", widgets::bytes(bytes), t));
            }
        }
        for (ix, (kind, url)) in app.urls.iter().enumerate() {
            let target = url.clone();
            let hover = t.accent;
            rows = rows.child(detail(
                url_label(*kind),
                div()
                    .id(("url", ix))
                    .truncate()
                    .text_color(t.accent)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(hover).underline())
                    .child(url.clone())
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&target))),
                t,
            ));
        }
        rows
    }
}
