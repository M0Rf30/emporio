//! The confirmation of Uninstall, opened by the app page and by the Installed list for one
//! installed copy of an app.

use emporio_core::{RefKey, transaction::Op};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point,
    prelude::FluentBuilder, px,
};

use crate::{
    app::{Emporio, Page},
    theme::{Theme, metric, text, weight},
    widgets::{self, Kind},
};

/// An uninstall that waits for its confirmation.
pub struct Ask {
    /// The installed copy to remove.
    key: RefKey,
    name: String,
    /// Where it was asked: leaving that page withdraws the question.
    page: Page,
    /// Opted into on each opening, never remembered.
    delete_data: bool,
}

impl Emporio {
    /// Asks whether to uninstall the app `key` names.
    pub fn ask_uninstall(&mut self, key: RefKey, name: String, cx: &mut Context<Self>) {
        self.store
            .update(cx, |s, cx| s.check_user_data(&key.id, cx));
        self.uninstall = Some(Ask {
            key,
            name,
            page: self.page().clone(),
            delete_data: false,
        });
        cx.notify();
    }

    /// The confirmation, while it is asked: a dialog over a scrim.
    pub fn uninstall_dialog(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ask = self.uninstall.as_ref()?;
        let store = self.store.read(cx);
        let installed = store.installed_app(&ask.key).cloned();
        // Gone with its page, or uninstalled by someone else meanwhile.
        let Some(r) = installed.filter(|_| ask.page == *self.page()) else {
            self.uninstall = None;
            return None;
        };
        // Shown once the check of `~/.var/app/<id>` answers, which takes a moment at most.
        let has_data = store.details.user_data(&r.id)?;
        // `--delete-data` wipes `~/.var/app/<id>` and the portal permissions, which another
        // installed copy still uses: offered for the last one only, and off while hidden.
        let offer_data = has_data && store.installed_copies(&r.id).count() == 1;
        let delete_data = offer_data && ask.delete_data;
        let name = ask.name.clone();
        let cancel = widgets::button(
            "uninstall-cancel",
            &emporio_core::fl!("page-cancel"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.uninstall = None;
            cx.notify();
        }));
        let (id, branch, scope, title) = (
            r.id.clone(),
            r.branch.clone(),
            r.scope,
            emporio_core::fl!("page-job-removing", name = name.as_str()),
        );
        let (solid, solid_on) = (t.danger, t.panel);
        let confirm = widgets::focusable(
            div()
                .id("uninstall-confirm")
                .flex()
                .items_center()
                .justify_center()
                .h(px(metric::H_CONTROL))
                .px(px(14.))
                .rounded(px(metric::RADIUS_SM))
                .bg(solid)
                .text_color(solid_on)
                .text_size(text::SM)
                .font_weight(weight::STRONG)
                .cursor_pointer()
                .hover(move |s| s.opacity(0.9))
                .child(emporio_core::fl!("page-uninstall-confirm")),
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.uninstall = None;
            this.enqueue(
                Op::Uninstall {
                    id: id.clone(),
                    branch: branch.clone(),
                    scope,
                    delete_data,
                },
                title.clone(),
                cx,
            );
        }));
        let dialog = div()
            .id("uninstall-dialog")
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .max_w(px(480.))
            .p_5()
            .rounded(px(metric::RADIUS_LG))
            .bg(t.surface)
            .shadow(t.shadow_dialog.to_vec())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(text::LG)
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .child(emporio_core::fl!(
                        "page-uninstall-title",
                        name = name.as_str()
                    )),
            )
            .child(
                div()
                    .text_size(text::BASE)
                    .text_color(t.fg_2)
                    .child(if !has_data {
                        emporio_core::fl!("page-uninstall-body-no-data")
                    } else if delete_data {
                        emporio_core::fl!("page-uninstall-body-data", id = r.id.as_str())
                    } else {
                        emporio_core::fl!("page-uninstall-body", id = r.id.as_str())
                    }),
            )
            .when(offer_data, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(text::BASE)
                        .text_color(t.fg)
                        .child(widgets::switch("uninstall-data", delete_data, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if let Some(ask) = &mut this.uninstall {
                                    ask.delete_data = !delete_data;
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(emporio_core::fl!("page-uninstall-delete-data")),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(cancel)
                    .child(confirm),
            );
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    self.modal_scrim("uninstall-scrim", window, t)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.uninstall = None;
                                cx.notify();
                            }),
                        )
                        .child(dialog),
                ),
            )
            .priority(3)
            .into_any_element(),
        )
    }
}
