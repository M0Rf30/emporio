//! The keyboard shortcuts dialog (`Ctrl+?`, `F1`) and the key labels the chrome shows in
//! tooltips. The bindings themselves are in [`crate::app::bind_keys`].

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point, px,
};

use crate::{
    app::Emporio,
    theme::{Theme, metric, text, weight},
    widgets::{self, Kind},
};

/// Key caps as shown to the user, one per binding.
pub mod keys {
    pub const BACK: &str = "Alt ←";
    pub const FORWARD: &str = "Alt →";
    pub const HOME: &str = "Alt Home";
    pub const SEARCH: &str = "Ctrl F";
    pub const INSTALL_FILE: &str = "Ctrl O";
    pub const REFRESH: &str = "Ctrl R";
    pub const SHORTCUTS: &str = "Ctrl ?";
    pub const SETTINGS: &str = "Ctrl ,";
    /// `Ctrl+1` .. `Ctrl+9`: the first nine sidebar pages.
    pub const JUMP: [&str; 9] = [
        "Ctrl 1", "Ctrl 2", "Ctrl 3", "Ctrl 4", "Ctrl 5", "Ctrl 6", "Ctrl 7", "Ctrl 8", "Ctrl 9",
    ];
}

/// What a key does, and its caps (alternatives).
type Row = (String, &'static [&'static str]);

/// The dialog's groups: a title, then its rows.
fn groups() -> Vec<(String, Vec<Row>)> {
    use emporio_core::fl;
    vec![
        (
            fl!("shell-keys-group-navigation"),
            vec![
                (fl!("shell-keys-back"), &[keys::BACK, "Esc"][..]),
                (fl!("shell-keys-forward"), &[keys::FORWARD]),
                (fl!("shell-keys-home"), &[keys::HOME]),
                (fl!("shell-keys-prev-page"), &["Alt ↑", "Ctrl PgUp"]),
                (fl!("shell-keys-next-page"), &["Alt ↓", "Ctrl PgDn"]),
                (fl!("shell-keys-jump"), &["Ctrl 1…9"]),
                (fl!("shell-keys-focus"), &["Tab", "Shift Tab"]),
                (fl!("shell-keys-activate"), &["Enter", "Space"]),
                (fl!("shell-keys-close-dialog"), &["Esc"]),
            ],
        ),
        (
            fl!("shell-keys-group-search"),
            vec![
                (fl!("shell-keys-search"), &[keys::SEARCH, "/"]),
                (fl!("shell-keys-search-open"), &["Enter"]),
            ],
        ),
        (
            fl!("shell-keys-group-lists"),
            vec![
                (fl!("shell-keys-list-move"), &["↑", "↓"]),
                (
                    fl!("shell-keys-list-jump"),
                    &["PgUp", "PgDn", "Home", "End"],
                ),
                (fl!("shell-keys-list-open"), &["Enter"]),
                (fl!("shell-keys-list-tag"), &["Ctrl Enter"]),
            ],
        ),
        (
            fl!("shell-keys-group-app"),
            vec![(fl!("shell-keys-shots"), &["←", "→"])],
        ),
        (
            fl!("shell-keys-group-general"),
            vec![
                (fl!("shell-keys-install-file"), &[keys::INSTALL_FILE]),
                (fl!("shell-keys-refresh"), &[keys::REFRESH, "F5"]),
                (fl!("shell-keys-settings"), &[keys::SETTINGS]),
                (fl!("shell-keys-text-bigger"), &["Ctrl +"]),
                (fl!("shell-keys-text-smaller"), &["Ctrl −"]),
                (fl!("shell-keys-text-reset"), &["Ctrl 0"]),
                (fl!("shell-keys-shortcuts"), &[keys::SHORTCUTS, "F1"]),
                (fl!("shell-keys-close-window"), &["Ctrl W"]),
                (fl!("shell-keys-quit"), &["Ctrl Q"]),
            ],
        ),
    ]
}

impl Emporio {
    /// The keyboard shortcuts dialog, while it is open.
    pub fn shortcuts_dialog(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.shortcuts_open {
            return None;
        }
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.shortcuts_open = false;
            cx.notify();
        };
        let done = widgets::button(
            "shortcuts-close",
            &emporio_core::fl!("shell-keys-close"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| close(this, cx)));
        let mut list = div()
            .id("shortcuts-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_4()
            .overflow_y_scroll();
        for (title, rows) in groups() {
            let mut group = div().flex().flex_col().child(
                div()
                    .pb(px(4.))
                    .text_size(text::MICRO)
                    .font_weight(weight::STRONG)
                    .text_color(t.meta)
                    .child(title),
            );
            for (i, (label, caps)) in rows.into_iter().enumerate() {
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_h(px(34.))
                    .py_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(text::SM)
                            .text_color(t.fg)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .flex_wrap()
                            .justify_end()
                            .gap_1()
                            .children(caps.iter().map(|k| widgets::kbd(*k, t))),
                    );
                if i > 0 {
                    row = row.border_t_1().border_color(t.border_soft);
                }
                group = group.child(row);
            }
            list = list.child(group);
        }
        let dialog = div()
            .id("shortcuts")
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .max_w(px(560.))
            .max_h(px(640.))
            .p_5()
            .rounded(px(metric::RADIUS_LG))
            .bg(t.surface)
            .shadow(t.shadow_dialog.to_vec())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(text::LG)
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .child(widgets::icon("keyboard", 18., t.muted))
                    .child(emporio_core::fl!("shell-keys-title")),
            )
            .child(list)
            .child(div().flex().justify_end().pt_2().child(done));
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    widgets::dialog_scrim("shortcuts-scrim", window, t)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| close(this, cx)),
                        )
                        .child(dialog),
                ),
            )
            .priority(3)
            .into_any_element(),
        )
    }
}
