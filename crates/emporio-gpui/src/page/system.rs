//! The app page of an app that ships with the operating system: the same description,
//! screenshots, releases and links as any app, with Open in place of Install, Update, Remove
//! and permissions, and a note that the OS updates it.

use std::sync::Arc;

use emporio_core::App;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window,
    div, px, relative,
};

use crate::{
    app::Emporio,
    theme::{Theme, WidthClass, metric, text, weight},
    widgets::{self, TagSize, TagState},
};

impl Emporio {
    pub(super) fn sysapp_body(
        &mut self,
        app: &Arc<App>,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let class = WidthClass::of(window);
        let header = self.sysapp_header(app, class, t, cx);
        let strip = self.strip(app, &None, class, t, cx);
        let shots = (!app.screenshots.is_empty()).then(|| self.carousel(app, window, class, t, cx));

        let mut left = div().flex().flex_col().gap(px(metric::PAGE_PAD)).min_w_0();
        if !app.description.is_empty() {
            left = left.child(self.about(app, t, cx));
        }
        if !app.releases.is_empty() {
            left = left.child(self.whats_new(app, t, cx));
        }
        let mut aside = div().flex().flex_col().gap_4().min_w_0();
        let details = self.details(app, t, cx);
        aside = aside.child(self.block(&emporio_core::fl!("page-details"), details, t));
        if !app.urls.is_empty() {
            aside = aside.child(self.links(app, t, cx));
        }
        let columns = if class == WidthClass::Expanded {
            div()
                .flex()
                .items_start()
                .gap(px(48.))
                .child(left.flex_1().max_w(px(metric::MEASURE)))
                .child(aside.flex_none().w(px(metric::W_ASIDE)))
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(metric::PAGE_PAD))
                .child(left)
                .child(aside)
        };
        self.page_column(
            class,
            div()
                .flex()
                .flex_col()
                .gap(px(metric::PAGE_PAD))
                .child(header)
                .children(strip)
                .children(shots)
                .child(columns),
        )
        .into_any_element()
    }

    /// Icon, name, developer, summary and the Open tag with the note that the OS updates it.
    fn sysapp_header(
        &mut self,
        app: &Arc<App>,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = class == WidthClass::Compact;
        let icon_size = if compact { 72. } else { metric::ICON_XL };
        let icon = self.store.update(cx, |s, cx| s.icon(app.icon.as_ref(), cx));

        let title = div()
            .min_w_0()
            .line_clamp(2)
            .text_size(if compact { text::XL } else { text::XXL })
            .line_height(relative(1.15))
            .font_weight(weight::STRONG)
            .text_color(t.fg)
            .child(app.name.clone());
        let mut meta = div()
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .text_size(text::BASE);
        if let Some(dev) = &app.developer {
            meta = meta.child(
                div()
                    .truncate()
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .child(dev.clone()),
            );
        }
        if let Some(category) = app.categories.first() {
            meta = meta.child(div().flex_none().text_color(t.muted).child(format!(
                "{}{category}",
                if app.developer.is_some() { "· " } else { "" }
            )));
        }

        let id = app.id.clone();
        let open = widgets::with_tooltip(
            widgets::tag("app-tag", TagState::Open, TagSize::Lg, t.panel, None, t),
            emporio_core::fl!("page-tip-open", name = app.name.as_str()),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.store.update(cx, |s, cx| s.launch_system(&id, cx))
        }));
        let actions = div().flex().items_center().gap_3().child(open).child(
            div()
                .min_w_0()
                .text_size(text::XS)
                .text_color(t.muted)
                .child(emporio_core::fl!("sysapps-updated-with-os")),
        );

        let mut text_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .child(title)
            .child(meta);
        if !app.summary.is_empty() {
            text_col = text_col.child(
                div()
                    .line_clamp(2)
                    .text_size(text::MD)
                    .text_color(t.fg_2)
                    .child(app.summary.clone()),
            );
        }
        text_col = text_col.child(div().pt_2().child(actions));
        div()
            .flex()
            .items_start()
            .gap(px(if compact { 16. } else { 24. }))
            .child(widgets::app_icon(icon, &app.name, icon_size, t))
            .child(text_col)
            .into_any_element()
    }
}
