//! The "Included with the system" section of Installed: the apps that ship with the
//! operating system image, listed after the Flatpak apps. They have no size, no menu and no
//! Update or Remove: the OS updates them.

use emporio_core::App;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};

use super::{
    Entry, GAP, Lists, ROW_H, ROW_IN, W_MORE, W_SIZE, W_SOURCE, W_TAG, W_VERSION, WhenBg, fixed,
    subtitle,
};
use crate::{
    app::{Emporio, PAGE_PAD, Page},
    store::Store,
    theme::{FiguresExt, Theme, metric, text, weight},
    widgets::{self, TagSize, TagState},
};

/// Whether `query` (lowercase, trimmed) is in the name, id, summary or developer of `app`.
fn matches(app: &App, query: &str) -> bool {
    query.is_empty()
        || app.name.to_lowercase().contains(query)
        || app.id.to_lowercase().contains(query)
        || app.summary.to_lowercase().contains(query)
        || app
            .developer
            .as_deref()
            .is_some_and(|d| d.to_lowercase().contains(query))
}

impl Lists {
    /// Appends the section's header and rows (the apps matching `query`) to `entries`, and
    /// counts the system apps there are: none under Runtimes.
    pub(super) fn push_system(
        &mut self,
        s: &Store,
        query: &str,
        runtimes: bool,
        entries: &mut Vec<Entry>,
    ) {
        self.system_count = 0;
        if runtimes {
            return;
        }
        let mut shown = Vec::new();
        for (ix, app) in s.system_apps() {
            self.system_count += 1;
            if matches(app, query) {
                shown.push(Entry::System(ix));
            }
        }
        if !shown.is_empty() {
            entries.push(Entry::SystemGroup);
            entries.extend(shown);
        }
    }
}

impl Emporio {
    /// Opens the page of the system app `id`, on the system's own copy.
    pub(super) fn open_system_app(&mut self, id: &str, cx: &mut Context<Self>) {
        let known = self.store.update(cx, |s, cx| {
            if s.system_app(id).is_none() {
                return false;
            }
            s.choose_system(id);
            s.open_app(id, cx);
            true
        });
        if known {
            self.reset_shots();
            self.push(Page::App(id.to_string()), cx);
        }
    }

    /// The section's header line.
    pub(super) fn system_group(&self, t: &Theme) -> AnyElement {
        div()
            .flex()
            .items_end()
            .h(px(32.))
            .pb(px(4.))
            .px(px(PAGE_PAD + ROW_IN))
            .text_size(text::XS)
            .font_weight(weight::STRONG)
            .text_color(t.muted)
            .child(emporio_core::fl!("sysapps-title"))
            .into_any_element()
    }

    /// A system app: icon, name, developer and summary, version, "Operating system", Open.
    pub(super) fn system_row(
        &mut self,
        ix: usize,
        pos: usize,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(app) = self.store.read(cx).system_app_at(ix).cloned() else {
            return div().h(px(ROW_H)).into_any_element();
        };
        let cols = self.lists.cols;
        let selected = self.lists.selected_system.as_deref() == Some(app.id.as_str());
        let icon = self.store.update(cx, |s, cx| s.icon(app.icon.as_ref(), cx));
        let icon = widgets::app_icon(icon, &app.name, metric::ICON_SM, t);
        let version = app
            .releases
            .iter()
            .map(|r| r.version.as_str())
            .find(|v| !v.is_empty())
            .unwrap_or_default()
            .to_string();

        let behind = if selected { t.accent_tint } else { t.panel };
        let launch = app.id.clone();
        let tag = widgets::tag(
            ("systag", pos),
            TagState::Open,
            TagSize::Sm,
            behind,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.store.update(cx, |s, cx| s.launch_system(&launch, cx));
        }));

        let mut inner = div()
            .id(("sysrow", pos))
            .relative()
            .flex()
            .items_center()
            .gap(px(GAP))
            .h_full()
            .px(px(ROW_IN))
            .rounded(px(metric::RADIUS_TAG))
            .border_1()
            .border_color(if selected {
                t.accent
            } else {
                crate::theme::clear()
            })
            .when_bg(selected, t.accent_tint)
            .child(icon)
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
                            .child(app.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::SM)
                            .text_color(t.muted)
                            .child(subtitle(Some(&*app))),
                    ),
            );
        if cols.version {
            inner = inner.child(
                fixed(W_VERSION)
                    .truncate()
                    .text_size(text::XS)
                    .mono()
                    .text_color(t.fg_2)
                    .child(version),
            );
        }
        if cols.size {
            inner = inner.child(fixed(W_SIZE));
        }
        if cols.source {
            inner = inner.child(
                fixed(W_SOURCE).flex().items_center().child(
                    div()
                        .truncate()
                        .text_size(text::SM)
                        .text_color(t.muted)
                        .child(emporio_core::fl!("sysapps-source")),
                ),
            );
        }
        inner = inner
            .child(fixed(W_TAG).flex().justify_end().child(tag))
            .child(fixed(W_MORE));
        if !selected {
            inner = inner.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(ROW_IN))
                    .right(px(ROW_IN))
                    .h(px(1.))
                    .bg(t.border_soft),
            );
            let hover = t.surface_2;
            inner = inner.hover(move |s| s.bg(hover));
        }
        let id = app.id.clone();
        let inner = inner
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.lists.selected = None;
                this.lists.selected_system = Some(id.clone());
                this.lists.menu = None;
                this.open_system_app(&id, cx);
            }));
        div()
            .h(px(ROW_H))
            .px(px(PAGE_PAD))
            .child(inner)
            .into_any_element()
    }
}
