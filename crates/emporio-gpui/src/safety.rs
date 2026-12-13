//! The app page's Safety section: the rating and its findings, expandable to the full list
//! of permissions.

use std::sync::Arc;

use emporio_core::{
    App,
    overrides::Target,
    safety::{Finding, Rating, Safety, Severity},
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Rgba,
    StatefulInteractiveElement, Styled, div, px,
};

use crate::{
    app::Emporio,
    details::AppInfo,
    store::Load,
    theme::{Theme, metric, text, weight},
    widgets::{self, Kind, Tone},
};

fn severity_style(severity: Severity, t: &Theme) -> (&'static str, Rgba) {
    match severity {
        Severity::Low => ("info", t.info),
        Severity::Medium => ("warning", t.warn),
        Severity::High => ("warning", t.danger),
    }
}

/// The tone of a rating: Safe is success, Potentially unsafe warns, Unsafe is danger.
pub(crate) fn rating_tone(rating: Rating) -> Tone {
    match rating {
        Rating::Safe => Tone::Success,
        Rating::PotentiallyUnsafe => Tone::Warn,
        Rating::Unsafe => Tone::Danger,
    }
}

pub(crate) fn rating_style(rating: Rating, t: &Theme) -> (&'static str, Rgba) {
    let icon = match rating {
        Rating::Safe => "shield-check",
        Rating::PotentiallyUnsafe => "warning",
        Rating::Unsafe => "shield-alert",
    };
    (icon, rating_tone(rating).color(t))
}

impl Emporio {
    /// `info` is [`crate::store::Store::app_info`]: `None` when no source has permissions.
    /// The card is always there: no information never reads as safe.
    pub fn safety_section(
        &mut self,
        app: &Arc<App>,
        info: &Option<Load<Arc<AppInfo>>>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = match info {
            None => self
                .quiet_card("info", &emporio_core::fl!("page-safety-not-installed"), t)
                .into_any_element(),
            Some(Load::Loading) => widgets::skeleton("safety-skeleton", px(640.), 132., 10., t)
                .max_w_full()
                .into_any_element(),
            Some(Load::Failed(e)) => self
                .quiet_card(
                    "warning",
                    &emporio_core::fl!("page-safety-load-failed", error = e.as_str()),
                    t,
                )
                .into_any_element(),
            Some(Load::Ready(info)) => self.safety_card(&app.id, &info.safety, t, cx),
        };
        let installed = {
            let s = self.store.read(cx);
            s.installed_app(&s.page_key(app)).is_some()
        };
        let edit = installed.then(|| {
            let (id, copy) = (app.id.clone(), self.store.read(cx).page_key(app));
            widgets::button(
                "edit-permissions",
                &emporio_core::fl!("page-safety-edit"),
                Kind::Default,
                None,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_permissions(Target::App(id.clone()), Some(copy.clone()), cx)
            }))
            .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(widgets::section_header(
                &emporio_core::fl!("page-safety"),
                edit,
                t,
            ))
            .child(body)
            .into_any_element()
    }

    fn quiet_card(&self, icon: &'static str, message: &str, t: &Theme) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .text_size(text::BASE)
            .text_color(t.muted)
            .child(widgets::icon(icon, 20., t.meta))
            .child(div().flex_1().min_w_0().child(message.to_string()))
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
        let tone = rating_tone(safety.rating);
        let (icon, color) = rating_style(safety.rating, t);
        let hover = tone.tint(t);
        let header = widgets::focusable(
            div()
                .id("safety-toggle")
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .bg(tone.tint(t))
                .cursor_pointer()
                .hover(move |s| s.bg(widgets::alpha(hover, 0.22)))
                .child(widgets::icon(icon, 24., color))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(text::MD)
                                .font_weight(weight::STRONG)
                                .text_color(color)
                                .child(safety.rating.label()),
                        )
                        .child(
                            div()
                                .text_size(text::SM)
                                .text_color(t.fg_2)
                                .child(safety.summary()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .text_size(text::SM)
                        .font_weight(weight::MEDIUM)
                        .text_color(t.fg_2)
                        .child(if open {
                            emporio_core::fl!("page-safety-hide-details")
                        } else {
                            emporio_core::fl!("page-safety-show-details")
                        })
                        .child(widgets::icon(
                            if open { "chevron-up" } else { "chevron-down" },
                            14.,
                            t.muted,
                        )),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.update(cx, |s, cx| {
                        s.details.toggle(&key);
                        cx.notify();
                    });
                })),
            t,
        );

        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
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
    let mut body = div().flex().flex_col().flex_1().min_w_0().gap_1().child(
        div()
            .text_size(text::BASE)
            .text_color(t.fg)
            .child(finding.title.clone()),
    );
    if open {
        body = body.child(
            div()
                .text_size(text::SM)
                .text_color(t.muted)
                .child(finding.description.clone()),
        );
        for item in &finding.items {
            body = body.child(
                div()
                    .flex()
                    .gap_2()
                    .text_size(text::SM)
                    .text_color(t.fg_2)
                    .child(div().text_color(t.meta).child("•"))
                    .child(div().flex_1().min_w_0().child(item.clone())),
            );
        }
    }
    div()
        .flex()
        .items_start()
        .gap_3()
        .child(div().pt(px(2.)).child(widgets::icon(icon, 16., color)))
        .child(body)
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
        .border_color(t.border_soft);
    list = list.child(
        div()
            .text_size(text::BASE)
            .font_weight(weight::STRONG)
            .text_color(t.fg)
            .child(emporio_core::fl!("page-safety-all")),
    );
    if safety.overridden {
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(text::XS)
                .text_color(t.warn)
                .child(widgets::icon("info", 12., t.warn))
                .child(emporio_core::fl!("page-safety-overridden")),
        );
    }
    if safety.groups.is_empty() {
        return list.child(widgets::note(emporio_core::fl!("page-safety-none"), t));
    }
    for group in &safety.groups {
        list = list.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(text::MICRO)
                        .font_weight(weight::STRONG)
                        .text_color(t.muted)
                        .child(group.title.clone()),
                )
                .children(group.entries.iter().map(|e| {
                    let mut row = div()
                        .flex()
                        .gap_3()
                        .text_size(text::SM)
                        .text_color(t.fg_2)
                        .child(div().flex_1().min_w_0().child(e.label.clone()));
                    if let Some(note) = &e.note {
                        row = row.child(
                            div()
                                .flex_none()
                                .text_size(text::XS)
                                .text_color(t.meta)
                                .child(note.clone()),
                        );
                    }
                    row
                })),
        );
    }
    list
}
