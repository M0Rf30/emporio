//! The Extensions section of the OS page: the system and configuration extension images
//! systemd finds, whether each one is merged, who added it, a switch for the ones added by
//! hand and a Refresh button. The extensions systemd-sysupdate updates are listed again among
//! the components above and only marked here.

use emporio_core::{
    extensions::{Extension, Kind as ExtKind, Source},
    sysupdate::Target,
};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement, Styled, div, px,
};

use crate::{
    app::Emporio,
    store::{ExtBusy, SystemState},
    theme::{Theme, metric, text, weight},
    widgets::{self, Kind, Tone},
};

impl Emporio {
    /// `None` when the host has neither `systemd-sysext` nor `systemd-confext`, or before the
    /// first read ends.
    pub(crate) fn extensions_section(
        &mut self,
        st: &SystemState,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (listing, busy, failure) = {
            let s = &self.store.read(cx).ext;
            (
                s.listing.clone()?,
                s.busy.clone(),
                s.failure().map(str::to_owned),
            )
        };
        if listing.missing {
            return None;
        }
        let refreshing = busy == Some(ExtBusy::Refresh);
        let refresh = widgets::button(
            "ext-refresh",
            &if refreshing {
                emporio_core::fl!("ext-refreshing")
            } else {
                emporio_core::fl!("ext-refresh")
            },
            Kind::Default,
            busy.is_some()
                .then(|| emporio_core::fl!("ext-busy-tip").into()),
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.store.update(cx, |s, cx| s.refresh_extensions(cx));
        }));

        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .px_3();
        if listing.extensions.is_empty() {
            card = card.child(
                div()
                    .py_3()
                    .child(widgets::note(emporio_core::fl!("ext-empty"), t)),
            );
        }
        let targets: Vec<Target> = st.others.iter().map(|c| c.target.clone()).collect();
        let last = listing.extensions.len().saturating_sub(1);
        for (ix, e) in listing.extensions.iter().enumerate() {
            let row = self.extension_row(ix, e, &targets, busy.as_ref(), t, cx);
            card = card.child(if ix == last {
                row
            } else {
                row.border_b_1().border_color(t.border_soft)
            });
        }

        let mut section = div().flex().flex_col().gap_3().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(widgets::section_title(&emporio_core::fl!("ext-title"), t)),
                )
                .child(refresh),
        );
        if let Some(failure) = failure {
            section = section.child(
                widgets::banner(
                    Tone::Danger,
                    &emporio_core::fl!("ext-error-title"),
                    &failure,
                    Vec::new(),
                    12.,
                    t,
                )
                .rounded(px(metric::RADIUS_MD))
                .overflow_hidden(),
            );
        }
        Some(section.child(card).into_any_element())
    }

    fn extension_row(
        &mut self,
        ix: usize,
        e: &Extension,
        targets: &[Target],
        busy: Option<&ExtBusy>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let source = e.source(targets);
        let mut detail = Vec::new();
        if let Some(v) = &e.version {
            detail.push(emporio_core::fl!("ext-version", version = v.as_str()));
        }
        detail.push(match source {
            Source::Sysupdate => emporio_core::fl!("ext-source-sysupdate"),
            Source::Manual => emporio_core::fl!("ext-source-manual"),
            Source::System => emporio_core::fl!("ext-source-system"),
        });
        let kind = match e.kind {
            ExtKind::Sysext => emporio_core::fl!("os-class-sysext"),
            ExtKind::Confext => emporio_core::fl!("os-class-confext"),
        };
        let state = if e.merged {
            widgets::status_badge(
                Some("check"),
                &emporio_core::fl!("ext-merged"),
                Tone::Success,
                t,
            )
            .into_any_element()
        } else {
            let label = if e.enabled {
                emporio_core::fl!("ext-not-merged")
            } else {
                emporio_core::fl!("ext-disabled")
            };
            widgets::status_badge(None, &label, Tone::Neutral, t).into_any_element()
        };
        let mut row = div()
            .flex()
            .items_center()
            .gap_3()
            .min_h(px(56.))
            .py_2()
            .child(widgets::status_badge(None, &kind, Tone::Neutral, t))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(text::BASE)
                            .font_weight(weight::MEDIUM)
                            .text_color(t.fg)
                            .child(e.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::XS)
                            .text_color(t.muted)
                            .child(detail.join(" · ")),
                    ),
            )
            .child(state);
        if let (Source::Manual, Some(file)) = (source, &e.file) {
            let switching = matches!(
                busy,
                Some(ExtBusy::Switch { kind, file: f }) if *kind == e.kind && f == file
            );
            let locked = busy.is_some();
            let on = e.enabled != switching;
            let (kind, file, files, enable) = (e.kind, file.clone(), e.files.clone(), !e.enabled);
            row = row.opacity(if switching { 0.6 } else { 1.0 }).child(
                widgets::switch(("ext-switch", ix), on, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if !locked {
                            this.store.update(cx, |s, cx| {
                                s.set_extension_enabled(
                                    kind,
                                    file.clone(),
                                    files.clone(),
                                    enable,
                                    cx,
                                )
                            });
                        }
                    },
                )),
            );
        }
        row
    }
}
