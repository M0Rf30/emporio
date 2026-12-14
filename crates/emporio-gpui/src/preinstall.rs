//! "Recommended by your system": the card on the Installed page that lists the apps the
//! distributor's preinstall list names and the system installation lacks, with "Install all".
//! It is there only while something is missing.

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};

use crate::{
    app::{Emporio, PAGE_PAD},
    store::JobState,
    theme::{FiguresExt, Theme, metric, text, weight},
    widgets::{self, Kind},
};

/// Icons and names the card shows; the rest is counted.
const SHOWN: usize = 3;

impl Emporio {
    pub fn preinstall_card(&mut self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (apps, total, job) = {
            let s = self.store.read(cx);
            let apps = s.preinstall_apps();
            if apps.is_empty() {
                return None;
            }
            let total = apps.len();
            let job = s.preinstall_job().map(|j| j.state.clone());
            (
                apps.into_iter().take(SHOWN).cloned().collect::<Vec<_>>(),
                total,
                job,
            )
        };
        let icons: Vec<AnyElement> = apps
            .iter()
            .map(|app| {
                let path = self.store.update(cx, |s, cx| s.icon(app.icon.as_ref(), cx));
                widgets::app_icon(path, &app.name, metric::ICON_XS, t)
            })
            .collect();
        let names = apps
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let detail = match total - apps.len() {
            0 => names,
            more => emporio_core::fl!("preinstall-and-more", names = names, count = more),
        };
        let action: AnyElement = match job {
            None => widgets::button(
                "preinstall-all",
                &emporio_core::fl!("preinstall-install-all"),
                Kind::Default,
                None,
                t,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.store.update(cx, |s, cx| s.install_preinstalled(cx))
            }))
            .into_any_element(),
            Some(state) => div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(text::SM)
                .text_color(t.muted)
                .num()
                .child(match state {
                    JobState::Running {
                        percent: Some(percent),
                        ..
                    } => emporio_core::fl!("preinstall-progress", percent = percent),
                    JobState::Running { .. } => emporio_core::fl!("preinstall-installing"),
                    _ => emporio_core::fl!("preinstall-queued"),
                })
                .into_any_element(),
        };
        let card = div()
            .id("preinstall-card")
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_3()
            .rounded(px(metric::RADIUS_LG))
            .border_1()
            .border_color(t.border_soft)
            .bg(t.surface)
            .child(div().flex().flex_none().gap_1().children(icons))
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
                            .font_weight(weight::STRONG)
                            .text_color(t.fg)
                            .child(emporio_core::fl!("preinstall-title", count = total)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::SM)
                            .text_color(t.muted)
                            .child(detail),
                    ),
            )
            .child(action);
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w_full()
                .px(px(PAGE_PAD))
                .pb_3()
                .child(card)
                .into_any_element(),
        )
    }
}
