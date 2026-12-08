//! The app page's Safety section: the rating and its findings, expandable to the full list
//! of permissions.

use std::sync::Arc;

use emporio_core::{
    App,
    overrides::Target,
    safety::{Finding, Rating, Safety, Severity},
};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Rgba,
    StatefulInteractiveElement, Styled, div, px,
};

use crate::{
    app::Emporio,
    details::AppInfo,
    store::Load,
    theme::Theme,
    widgets::{self, Kind},
};

fn severity_style(severity: Severity, t: &Theme) -> (&'static str, Rgba) {
    match severity {
        Severity::Low => ("info", t.muted),
        Severity::Medium => ("warning", t.warning),
        Severity::High => ("warning", t.error),
    }
}

pub(crate) fn rating_style(rating: Rating, t: &Theme) -> (&'static str, Rgba) {
    match rating {
        Rating::Safe => ("shield-check", t.success),
        Rating::PotentiallyUnsafe => ("warning", t.warning),
        Rating::Unsafe => ("shield-alert", t.error),
    }
}

impl Emporio {
    /// `info` is [`crate::store::Store::app_info`]: `None` when no source has permissions.
    pub fn safety_section(
        &mut self,
        app: &Arc<App>,
        info: &Option<Load<Arc<AppInfo>>>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = match info {
            None => widgets::note("Permissions are listed once the app is installed.", t)
                .into_any_element(),
            Some(Load::Loading) => widgets::note("Loading permissions…", t).into_any_element(),
            Some(Load::Failed(e)) => {
                widgets::note(format!("Permissions could not be loaded: {e}"), t).into_any_element()
            }
            Some(Load::Ready(info)) => self.safety_card(&app.id, &info.safety, t, cx),
        };
        let installed = self.store.read(cx).installed_app(&app.id).is_some();
        let edit =
            installed.then(|| {
                let id = app.id.clone();
                widgets::button(
                    "edit-permissions",
                    "Edit permissions",
                    Kind::Secondary,
                    None,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_permissions(Target::App(id.clone()), cx)
                }))
            });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(widgets::section_title("Safety", t))
                    .children(edit),
            )
            .child(body)
            .into_any_element()
    }

    fn safety_card(
        &mut self,
        id: &str,
        safety: &Safety,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("safety:{id}");
        let open = self.store.read(cx).details.is_open(&key);
        let (icon, color) = rating_style(safety.rating, t);
        let hover = t.surface_2;
        let header = div()
            .id("safety-toggle")
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(widgets::icon(icon, 28.0, color))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(safety.rating.label()),
                    )
                    .child(div().text_sm().text_color(t.muted).child(safety.summary())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_sm()
                    .text_color(t.muted)
                    .child(if open { "Hide details" } else { "Details" })
                    .child(widgets::icon(
                        if open { "chevron-up" } else { "chevron-down" },
                        16.0,
                        t.muted,
                    )),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.store.update(cx, |s, cx| {
                    s.details.toggle(&key);
                    cx.notify();
                });
            }));

        let mut card = div()
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(t.surface)
            .border_1()
            .border_color(t.border)
            .overflow_hidden()
            .child(header);
        if !safety.findings.is_empty() {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(t.border)
                    .children(safety.findings.iter().map(|f| finding_row(f, open, t))),
            );
        }
        if open {
            card = card.child(full_list(safety, t));
        }
        card.into_any_element()
    }
}

fn finding_row(finding: &Finding, open: bool, t: &Theme) -> impl IntoElement {
    let (icon, color) = severity_style(finding.severity, t);
    let mut text = div().flex().flex_col().flex_1().min_w_0().gap_1().child(
        div()
            .text_sm()
            .text_color(t.fg)
            .child(finding.title.clone()),
    );
    if open {
        text = text.child(
            div()
                .text_xs()
                .text_color(t.muted)
                .child(finding.description.clone()),
        );
        for item in &finding.items {
            text = text.child(
                div()
                    .flex()
                    .gap_2()
                    .text_xs()
                    .text_color(t.fg_2)
                    .child(div().text_color(t.muted).child("•"))
                    .child(item.clone()),
            );
        }
    }
    div()
        .flex()
        .items_start()
        .gap_3()
        .child(div().pt(px(1.0)).child(widgets::icon(icon, 18.0, color)))
        .child(text)
}

/// Every permission, grouped, with a note when the user's overrides shaped it.
fn full_list(safety: &Safety, t: &Theme) -> impl IntoElement {
    let mut list = div()
        .flex()
        .flex_col()
        .gap_3()
        .px_4()
        .py_3()
        .border_t_1()
        .border_color(t.border);
    list = list.child(
        div()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.fg)
            .child("All permissions"),
    );
    if safety.overridden {
        list = list.child(
            div()
                .text_xs()
                .text_color(t.warning)
                .child("Includes changes from Flatpak overrides."),
        );
    }
    if safety.groups.is_empty() {
        return list.child(widgets::note("No access beyond the sandbox is granted.", t));
    }
    for group in &safety.groups {
        list = list.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.muted)
                        .child(group.title.to_uppercase()),
                )
                .children(group.entries.iter().map(|e| {
                    let mut row = div()
                        .flex()
                        .gap_3()
                        .text_sm()
                        .text_color(t.fg_2)
                        .child(div().flex_1().min_w_0().child(e.label.clone()));
                    if let Some(note) = &e.note {
                        row = row.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(t.muted)
                                .child(note.clone()),
                        );
                    }
                    row
                })),
        );
    }
    list
}
