//! The System page: the operating system as systemd-sysupdate or rpm-ostree manages it. A header band
//! with the OS mark and the tag of what to do next, a metadata strip, the versions on disk,
//! the optional features, and the extensions and components. The OS mark and the restart
//! dialog are shared with the sidebar, the Updates page and the banner.

use std::path::PathBuf;

use emporio_core::{
    login::Power,
    sysupdate::{State, TargetClass, VersionInfo},
    transaction::Op,
};
use gpui::{
    Anchor, AnyElement, ClipboardItem, Context, InteractiveElement, IntoElement, MouseButton,
    ObjectFit, ParentElement, StatefulInteractiveElement, Styled, StyledImage, Window, anchored,
    deferred, div, img, point, prelude::FluentBuilder, px, relative, rgb,
};

use crate::{
    app::{Emporio, Page},
    lists,
    page::{cell, menu_item, strip_value},
    store::{Component, Host, SystemState, os_name, unix_now},
    theme::{FiguresExt, Theme, WidthClass, metric, text, weight},
    widgets::{self, Kind, TagSize, TagState, Tone},
};

/// Page-local state: which menu is open, whether a restart waits for confirmation.
#[derive(Default)]
pub struct SystemUi {
    /// The ⋯ menu of the header.
    menu: bool,
    /// The row menu that is open, by version.
    row_menu: Option<String>,
    /// "Restart now?" is asking.
    pub restart_confirm: bool,
}

impl SystemUi {
    /// Closes the header and row menus; says whether one was open.
    pub fn close_menus(&mut self) -> bool {
        std::mem::take(&mut self.menu) | self.row_menu.take().is_some()
    }
}

/// What draws the OS where an app icon would go.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OsMark {
    /// The icon `LOGO=` names, when the icon theme has it.
    logo: Option<PathBuf>,
    /// `ANSI_COLOR=` as red, green, blue.
    color: Option<[u8; 3]>,
    letter: Option<char>,
}

impl OsMark {
    pub fn of(state: &SystemState) -> OsMark {
        let os = &state.os;
        let letter = [os.image_id.as_deref(), os.name.as_deref()]
            .into_iter()
            .flatten()
            .find_map(|s| s.chars().find(|c| c.is_alphanumeric()))
            .and_then(|c| c.to_uppercase().next());
        OsMark {
            logo: state.logo.clone(),
            color: os.ansi_color,
            letter,
        }
    }
}

/// The OS mark: its logo, else a rounded square in the brand colour with the first letter.
pub fn os_mark(mark: &OsMark, size: f32, t: &Theme) -> AnyElement {
    let tile = div()
        .size(px(size))
        .flex_none()
        .rounded(px(size * metric::RADIUS_ICON))
        .overflow_hidden();
    if let Some(logo) = &mark.logo {
        return tile
            .child(img(logo.clone()).size_full().object_fit(ObjectFit::Contain))
            .into_any_element();
    }
    let (fill, on) = match mark.color {
        Some([r, g, b]) => {
            let luma = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
            (
                rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)),
                if luma > 150. {
                    rgb(0x1a1a1a)
                } else {
                    rgb(0xffffff)
                },
            )
        }
        None => (t.art, t.art_fg),
    };
    tile.bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .text_color(on)
        .text_size(px(size * 0.55))
        .font_weight(weight::STRONG)
        .child(mark.letter.unwrap_or('S').to_string())
        .into_any_element()
}

/// `today at 16:13`, `tomorrow at …`, `yesterday at …`, else the day and the time.
pub(crate) fn when(unix: i64) -> String {
    let time = lists::clock(unix);
    match lists::days_ago(unix, unix_now()) {
        0 => emporio_core::fl!("os-when-today", time = time),
        -1 => emporio_core::fl!("os-when-tomorrow", time = time),
        1 => emporio_core::fl!("os-when-yesterday", time = time),
        _ => emporio_core::fl!("os-when-date", day = date(unix), time = time),
    }
}

/// `Today`, `Tomorrow`, `Yesterday`, else the date.
pub(crate) fn day(unix: i64) -> String {
    match lists::days_ago(unix, unix_now()) {
        0 => emporio_core::fl!("os-day-today"),
        -1 => emporio_core::fl!("os-day-tomorrow"),
        1 => emporio_core::fl!("os-day-yesterday"),
        _ => date(unix),
    }
}

/// `12 Dec`, with the year when it isn't this one.
pub(crate) fn date(unix: i64) -> String {
    let local = lists::local(unix);
    crate::explore::short_date(local, lists::local(unix_now()))
        .unwrap_or_else(|| widgets::date(local))
}

fn class_label(class: &TargetClass) -> String {
    match class {
        TargetClass::Host => emporio_core::fl!("os-name-fallback"),
        TargetClass::Sysext => emporio_core::fl!("os-class-sysext"),
        TargetClass::Confext => emporio_core::fl!("os-class-confext"),
        TargetClass::Portable => emporio_core::fl!("os-class-portable"),
        TargetClass::Machine => emporio_core::fl!("os-class-machine"),
        TargetClass::Component => emporio_core::fl!("os-class-component"),
        TargetClass::Other(other) => other.clone(),
    }
}

/// The cells of the metadata strip laid out for the width class.
pub(crate) fn strip_row(cells: Vec<gpui::Div>, class: WidthClass, t: &Theme) -> AnyElement {
    let row = div().border_t_1().border_b_1().border_color(t.border);
    match class {
        WidthClass::Expanded => row
            .flex()
            .children(cells.into_iter().enumerate().map(|(i, c)| {
                let c = c
                    .flex_1()
                    .h(px(metric::H_META_CELL))
                    .pl(px(if i == 0 { 0. } else { 16. }))
                    .pr_2();
                if i == 0 {
                    c
                } else {
                    c.border_l_1().border_color(t.border_soft)
                }
            }))
            .into_any_element(),
        WidthClass::Medium => row
            .id("system-strip")
            .flex()
            .overflow_x_scroll()
            .children(cells.into_iter().enumerate().map(|(i, c)| {
                let c = c
                    .flex_none()
                    .w(px(172.))
                    .h(px(metric::H_META_CELL))
                    .pl(px(if i == 0 { 0. } else { 16. }))
                    .pr_2();
                if i == 0 {
                    c
                } else {
                    c.border_l_1().border_color(t.border_soft)
                }
            }))
            .into_any_element(),
        WidthClass::Compact => row
            .flex()
            .flex_wrap()
            .children(cells.into_iter().enumerate().map(|(i, c)| {
                let mut c = c.w(relative(0.5)).h(px(metric::H_META_CELL)).pr_2();
                if i % 2 == 1 {
                    c = c.pl_4().border_l_1().border_color(t.border_soft);
                }
                if i >= 2 {
                    c = c.border_t_1().border_color(t.border_soft);
                }
                c
            }))
            .into_any_element(),
    }
}

pub(crate) fn mono_value(value: impl Into<gpui::SharedString>, t: &Theme) -> gpui::Div {
    div()
        .truncate()
        .text_size(text::LG)
        .font_weight(weight::STRONG)
        .text_color(t.fg)
        .mono()
        .child(value.into())
}

impl Emporio {
    pub fn render_system(
        &mut self,
        window: &mut Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let class = WidthClass::of(window);
        let (state, loading, error) = {
            let s = &self.store.read(cx).system;
            (s.state.clone(), s.loading, s.error.clone())
        };
        let mut banner = None;
        if let Some(e) = &error {
            let retry = widgets::button(
                "system-retry",
                &emporio_core::fl!("os-error-retry"),
                Kind::Default,
                None,
                t,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.store.update(cx, |s, cx| s.reload_system(true, cx))
            }));
            banner = Some(
                widgets::banner(
                    Tone::Danger,
                    &emporio_core::fl!("os-error-title"),
                    e,
                    vec![retry.into_any_element()],
                    class.page_pad(),
                    t,
                )
                .into_any_element(),
            );
        } else if state.as_ref().is_some_and(|s| s.offline) {
            banner = Some(
                widgets::banner(
                    Tone::Warn,
                    &emporio_core::fl!("os-offline-title"),
                    &emporio_core::fl!("os-offline-body"),
                    Vec::new(),
                    class.page_pad(),
                    t,
                )
                .into_any_element(),
            );
        }
        let content = match &state {
            Some(st) => self.system_body(st, class, t, cx),
            None if loading => self.system_skeleton(class, t),
            None => self
                .page_column(
                    class,
                    widgets::empty_state(
                        "info",
                        &emporio_core::fl!("os-empty-title"),
                        &emporio_core::fl!("os-empty-hint"),
                        None,
                        t,
                    ),
                )
                .into_any_element(),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(banner)
            .child(
                div()
                    .id("system-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .into_any_element()
    }

    fn system_skeleton(&self, class: WidthClass, t: &Theme) -> AnyElement {
        let header = div()
            .flex()
            .gap(px(24.))
            .child(widgets::skeleton(
                "sk-os-mark",
                px(metric::ICON_LG),
                metric::ICON_LG,
                metric::ICON_LG * metric::RADIUS_ICON,
                t,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(widgets::skeleton("sk-os-name", px(180.), 28., 4., t))
                    .child(widgets::skeleton("sk-os-line", px(320.), 12., 4., t))
                    .child(widgets::skeleton_tag("sk-os-tag", TagSize::Lg, t.panel, t)),
            );
        let rows = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .px_3()
            .children((0..4).map(|ix| widgets::skeleton_row(ix, t.surface, t)));
        self.page_column(
            class,
            div()
                .flex()
                .flex_col()
                .gap(px(metric::PAGE_PAD))
                .child(header)
                .child(rows),
        )
        .into_any_element()
    }

    fn system_body(
        &mut self,
        st: &SystemState,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(metric::PAGE_PAD))
            .child(self.system_header(st, class, t, cx))
            .child(strip(st, class, t))
            .child(self.versions_section(st, t, cx));
        if !st.features.is_empty() {
            body = body.child(self.features_section(st, t, cx));
        }
        if !st.others.is_empty() {
            body = body.child(self.components_section(st, t, cx));
        }
        if let Some(section) = self.extensions_section(st, t, cx) {
            body = body.child(section);
        }
        self.page_column(class, body).into_any_element()
    }

    /// The tag was pressed: a restart asks first, a running job opens Activity, anything
    /// else runs.
    pub fn press_os_tag(&mut self, cx: &mut Context<Self>) {
        let tag = self.store.read(cx).system_tag(false);
        match tag {
            Some(TagState::Restart { .. }) => {
                self.system_ui.restart_confirm = true;
                cx.notify();
            }
            Some(TagState::Installing { .. } | TagState::Queued { .. } | TagState::Removing) => {
                self.navigate(Page::Queue, cx)
            }
            _ => {
                self.store.update(cx, |s, cx| {
                    s.press_system(cx);
                });
            }
        }
    }

    fn system_header(
        &mut self,
        st: &SystemState,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = class == WidthClass::Compact;
        let mark = os_mark(
            &OsMark::of(st),
            if compact { 56. } else { metric::ICON_LG },
            t,
        );
        let mut parts = Vec::new();
        if let Some(v) = &st.booted {
            parts.push(emporio_core::fl!("os-running", version = v.as_str()));
        }
        if let Some(v) = &st.status.current {
            parts.push(emporio_core::fl!("os-installed", version = v.as_str()));
        }
        let loading = self.store.read(cx).system.loading;
        let primary = match self.store.read(cx).system_tag(true) {
            Some(state) => widgets::tag("os-tag", state, TagSize::Lg, t.panel, None, t)
                .on_click(cx.listener(|this, _, _, cx| this.press_os_tag(cx)))
                .into_any_element(),
            None => widgets::button(
                "os-check",
                &if loading {
                    emporio_core::fl!("lists-checking")
                } else {
                    emporio_core::fl!("lists-check-now")
                },
                Kind::Default,
                loading.then(|| emporio_core::fl!("lists-already-checking").into()),
                t,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.store.update(cx, |s, cx| s.reload_system(true, cx))
            }))
            .into_any_element(),
        };
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .child(primary)
            .child(self.system_menu(st, t, cx));
        let text_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .child(
                div()
                    .truncate()
                    .text_size(if compact { text::XL } else { text::XXL })
                    .line_height(relative(1.15))
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .child(os_name(&st.os)),
            )
            .child(
                div()
                    .truncate()
                    .text_size(text::BASE)
                    .text_color(t.fg_2)
                    .mono()
                    .child(parts.join(" · ")),
            )
            .child(div().pt_2().child(actions));
        div()
            .flex()
            .items_start()
            .gap(px(if compact { 16. } else { 24. }))
            .child(mark)
            .child(text_col)
            .into_any_element()
    }

    /// The ⋯ button of the header and its menu.
    fn system_menu(&mut self, st: &SystemState, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let button =
            widgets::icon_button("os-more", "dots", &emporio_core::fl!("page-more"), None, t);
        let button = Self::menu_trigger(button, self.system_ui.menu, cx, |this, show, _| {
            this.system_ui.menu = show;
        });
        let mut wrap = div().relative().child(button);
        if !self.system_ui.menu {
            return wrap.into_any_element();
        }
        let mut menu = div()
            .flex()
            .flex_col()
            .min_w(px(232.))
            .p_1()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface_2)
            .shadow(t.shadow_pop.to_vec())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.system_ui.menu = false;
                cx.notify();
            }));
        let links = [
            (
                "os-menu-home",
                "globe",
                emporio_core::fl!("os-menu-home"),
                &st.os.home_url,
            ),
            (
                "os-menu-support",
                "info",
                emporio_core::fl!("os-menu-support"),
                &st.os.support_url,
            ),
            (
                "os-menu-report",
                "warning",
                emporio_core::fl!("os-menu-report"),
                &st.os.bug_report_url,
            ),
        ];
        for (id, icon, label, url) in links {
            let Some(url) = url.clone() else { continue };
            menu = menu.child(menu_item(id, icon, &label, t.fg, t).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.system_ui.menu = false;
                    crate::markdown::open_external(&url, cx);
                    cx.notify();
                },
            )));
        }
        // rpm-ostree cleans up by itself, down to the version to go back to.
        if matches!(st.host, Host::Sysupdate(_)) {
            menu = menu.child(
                menu_item(
                    "os-menu-vacuum",
                    "close",
                    &emporio_core::fl!("os-menu-vacuum"),
                    t.fg,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.system_ui.menu = false;
                    this.store.update(cx, |s, cx| s.vacuum_system(cx));
                    cx.notify();
                })),
            );
        }
        let version = st.booted.clone().or_else(|| st.status.current.clone());
        if let Some(version) = version {
            menu = menu.child(
                menu_item(
                    "os-menu-copy",
                    "copy",
                    &emporio_core::fl!("os-menu-copy-version"),
                    t.fg,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.system_ui.menu = false;
                    cx.write_to_clipboard(ClipboardItem::new_string(version.clone()));
                    cx.notify();
                })),
            );
        }
        // Deferred, so the page below does not paint over it.
        wrap = wrap.child(
            div()
                .absolute()
                .right_0()
                .top(px(metric::H_CONTROL + 4.))
                .child(deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .snap_to_window()
                        .child(menu),
                )),
        );
        wrap.into_any_element()
    }

    fn versions_section(
        &mut self,
        st: &SystemState,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let booted = st.booted.as_deref();
        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .px_3();
        if st.versions.is_empty() {
            card = card.child(
                div()
                    .py_3()
                    .child(widgets::note(emporio_core::fl!("os-versions-empty"), t)),
            );
        }
        // rpm-ostree upgrades to the newest version only, which the header's tag does.
        let pick = matches!(st.host, Host::Sysupdate(_));
        let last = st.versions.len().saturating_sub(1);
        for (ix, v) in st.versions.iter().enumerate() {
            let row = self.version_row(ix, v, booted == Some(v.version.as_str()), pick, t, cx);
            card = card.child(if ix == last {
                row
            } else {
                row.border_b_1().border_color(t.border_soft)
            });
        }
        self.block(&emporio_core::fl!("os-versions"), card, t)
            .into_any_element()
    }

    fn version_row(
        &mut self,
        ix: usize,
        v: &VersionInfo,
        booted: bool,
        pick: bool,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut badges = div().flex().items_center().gap_1().flex_none();
        let mut badge = |icon, label: String, tone| {
            badges = std::mem::replace(&mut badges, div())
                .child(widgets::status_badge(icon, &label, tone, t));
        };
        if booted {
            badge(
                Some("check"),
                emporio_core::fl!("os-badge-running"),
                Tone::Success,
            );
        }
        // sysupdated calls a downloaded version and an interrupted download installed, too.
        let in_place = v.installed && !v.pending && !v.partial;
        if in_place && !booted {
            badge(None, emporio_core::fl!("os-badge-installed"), Tone::Neutral);
        }
        if v.partial {
            badge(
                Some("warning"),
                emporio_core::fl!("os-badge-interrupted"),
                Tone::Warn,
            );
        } else if v.pending {
            badge(None, emporio_core::fl!("os-badge-downloaded"), Tone::Info);
        }
        if v.available && !v.installed && !v.pending && !v.partial && !v.obsolete {
            badge(None, emporio_core::fl!("os-badge-available"), Tone::Info);
        }
        if v.protected {
            badge(
                Some("lock"),
                emporio_core::fl!("os-badge-protected"),
                Tone::Neutral,
            );
        }
        if v.obsolete {
            badge(
                Some("warning"),
                emporio_core::fl!("os-badge-obsolete"),
                Tone::Warn,
            );
        }
        if v.incomplete {
            badge(
                Some("shield-alert"),
                emporio_core::fl!("os-badge-incomplete"),
                Tone::Danger,
            );
        }

        let release_notes: gpui::AnyElement = match v.changelog_urls.first() {
            Some(url) => {
                let url = url.clone();
                widgets::icon_button(
                    ("os-notes", ix),
                    "book",
                    &emporio_core::fl!("os-release-notes"),
                    None,
                    t,
                )
                .on_click(cx.listener(move |_, _, _, cx| crate::markdown::open_external(&url, cx)))
                .into_any_element()
            }
            None => div()
                .w(px(metric::H_CONTROL))
                .flex_none()
                .into_any_element(),
        };

        let can_install = v.available && !v.installed && !v.obsolete && !v.incomplete;
        let more: AnyElement = if pick && (can_install || v.incomplete) {
            self.version_menu(ix, v, t, cx)
        } else {
            div()
                .w(px(metric::H_CONTROL))
                .flex_none()
                .into_any_element()
        };

        div()
            .flex()
            .items_center()
            .gap_3()
            .h(px(48.))
            .child(
                div()
                    .flex_none()
                    .min_w(px(132.))
                    .text_size(text::BASE)
                    .font_weight(if booted {
                        weight::STRONG
                    } else {
                        weight::MEDIUM
                    })
                    .text_color(t.fg)
                    .mono()
                    .child(v.version.clone()),
            )
            .child(badges)
            .child(div().flex_1())
            .child(release_notes)
            .child(more)
    }

    fn version_menu(
        &mut self,
        ix: usize,
        v: &VersionInfo,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let version = v.version.clone();
        let open = self.system_ui.row_menu.as_deref() == Some(version.as_str());
        let button = widgets::icon_button(
            ("os-row-more", ix),
            "dots",
            &emporio_core::fl!("lists-more"),
            None,
            t,
        );
        let button = Self::menu_trigger(button, open, cx, {
            let version = version.clone();
            move |this, show, _| this.system_ui.row_menu = show.then(|| version.clone())
        });
        let mut wrap = div().relative().flex_none().child(button);
        if open {
            let repair = v.incomplete;
            let (icon, label) = if repair {
                ("refresh", emporio_core::fl!("os-menu-repair"))
            } else {
                ("arrow-up", emporio_core::fl!("os-menu-install-version"))
            };
            let menu = div()
                .flex()
                .flex_col()
                .min_w(px(220.))
                .p_1()
                .rounded(px(metric::RADIUS_MD))
                .bg(t.surface_2)
                .border_1()
                .border_color(t.border)
                .shadow(t.shadow_pop.to_vec())
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.system_ui.row_menu = None;
                    cx.notify();
                }))
                .child(
                    menu_item(("os-row-install", ix), icon, &label, t.fg, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.system_ui.row_menu = None;
                            this.store
                                .update(cx, |s, cx| s.install_system_version(&version, repair, cx));
                        },
                    )),
                );
            wrap = wrap.child(
                div().absolute().right_0().top(px(34.)).child(deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .snap_to_window()
                        .child(menu),
                )),
            );
        }
        wrap.into_any_element()
    }

    fn features_section(
        &mut self,
        st: &SystemState,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (pending, switching) = {
            let s = self.store.read(cx);
            let switching: Vec<Option<bool>> =
                st.features.iter().map(|f| s.feature_job(&f.id)).collect();
            (s.system.features_pending, switching)
        };
        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .px_3();
        let last = st.features.len().saturating_sub(1);
        for (ix, (f, job)) in st.features.iter().zip(switching.iter()).enumerate() {
            let busy = job.is_some();
            let on = job.unwrap_or(f.enabled);
            let title = f.description.clone().unwrap_or_else(|| f.id.clone());
            let mut name = div().flex().items_center().gap_2().min_w_0().child(
                div()
                    .truncate()
                    .text_size(text::BASE)
                    .font_weight(weight::MEDIUM)
                    .text_color(t.fg)
                    .child(title),
            );
            if f.suggested == Some(true) {
                name = name.child(widgets::status_badge(
                    Some("check"),
                    &emporio_core::fl!("os-feature-suggested"),
                    Tone::Info,
                    t,
                ));
            }
            let mut info = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(name);
            if f.description.is_some() {
                info = info.child(
                    div()
                        .truncate()
                        .text_size(text::XS)
                        .text_color(t.muted)
                        .mono()
                        .child(f.id.clone()),
                );
            }
            let docs: Option<AnyElement> = f.documentation.first().map(|url| {
                let url = url.clone();
                widgets::icon_button(
                    ("os-feature-docs", ix),
                    "external",
                    &emporio_core::fl!("os-feature-docs"),
                    None,
                    t,
                )
                .on_click(cx.listener(move |_, _, _, cx| crate::markdown::open_external(&url, cx)))
                .into_any_element()
            });
            let id = f.id.clone();
            let switch = widgets::switch(("os-feature", ix), on, t).on_click(cx.listener(
                move |this, _, _, cx| {
                    if !busy {
                        this.store
                            .update(cx, |s, cx| s.set_system_feature(&id, !on, cx));
                    }
                },
            ));
            let row = div()
                .flex()
                .items_center()
                .gap_3()
                .min_h(px(56.))
                .py_2()
                .opacity(if busy { 0.6 } else { 1.0 })
                .child(info)
                .children(docs)
                .child(switch);
            card = card.child(if ix == last {
                row
            } else {
                row.border_b_1().border_color(t.border_soft)
            });
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(widgets::section_title(&emporio_core::fl!("os-features"), t))
            .child(card);
        if pending && switching.iter().all(Option::is_none) {
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .child(widgets::note(emporio_core::fl!("os-features-pending"), t)),
                    )
                    .child(
                        widgets::button(
                            "os-features-apply",
                            &emporio_core::fl!("os-features-apply"),
                            Kind::Default,
                            None,
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |s, cx| s.apply_system_features(cx))
                        })),
                    ),
            );
        }
        section.into_any_element()
    }

    fn components_section(
        &mut self,
        st: &SystemState,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .px_3();
        let last = st.others.len().saturating_sub(1);
        for (ix, c) in st.others.iter().enumerate() {
            let row = self.component_row(ix, c, t, cx);
            card = card.child(if ix == last {
                row
            } else {
                row.border_b_1().border_color(t.border_soft)
            });
        }
        self.block(&emporio_core::fl!("os-components"), card, t)
            .into_any_element()
    }

    fn component_row(
        &mut self,
        ix: usize,
        c: &Component,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let job = self
            .store
            .read(cx)
            .jobs
            .iter()
            .find(|j| {
                j.active()
                    && matches!(&j.op, Op::SystemUpdate { target, .. } if *target == c.target)
            })
            .map(|j| {
                matches!(j.state, crate::store::JobState::Running { .. }).then(|| j.state.clone())
            });
        let tag: AnyElement = if let Some(running) = job {
            let state = match running {
                Some(crate::store::JobState::Running { percent, .. }) => TagState::Installing {
                    percent: percent.unwrap_or(0),
                    updating: true,
                },
                _ => TagState::Queued { position: None },
            };
            widgets::tag(("os-comp-tag", ix), state, TagSize::Sm, t.surface, None, t)
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Queue, cx)))
                .into_any_element()
        } else if !c.checked {
            widgets::skeleton_tag(("os-comp-sk", ix), TagSize::Sm, t.surface, t).into_any_element()
        } else if let Some(newer) = &c.newer {
            let target = c.target.clone();
            let title = emporio_core::fl!(
                "os-job-component-updating",
                name = c.target.name.as_str(),
                version = newer.as_str()
            );
            widgets::tag(
                ("os-comp-tag", ix),
                TagState::Update { solid: false },
                TagSize::Sm,
                t.surface,
                None,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.enqueue(
                    Op::SystemUpdate {
                        target: target.clone(),
                        version: None,
                        vacuum_first: false,
                        download: true,
                        install: true,
                    },
                    title.clone(),
                    cx,
                )
            }))
            .into_any_element()
        } else {
            div().into_any_element()
        };
        let version = match (&c.version, c.checked) {
            (Some(v), _) => div().text_color(t.fg).child(v.clone()),
            (None, true) => div()
                .text_color(t.muted)
                .child(emporio_core::fl!("os-component-none")),
            (None, false) => div(),
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .min_h(px(56.))
            .py_2()
            .child(widgets::status_badge(
                None,
                &class_label(&c.target.class),
                Tone::Neutral,
                t,
            ))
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
                            .child(c.target.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::XS)
                            .text_color(t.muted)
                            .mono()
                            .child(c.target.location.clone()),
                    ),
            )
            .child(div().flex_none().text_size(text::SM).mono().child(version))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .min_w(px(64.))
                    .child(tag),
            )
    }

    /// "Restart now?", or "Shut down?" for firmware that needs it, over a scrim while it
    /// asks. It says why not while a job holds the machine.
    pub fn restart_dialog(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.system_ui.restart_confirm {
            return None;
        }
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.system_ui.restart_confirm = false;
            cx.notify();
        };
        let (action, blocked) = {
            let store = self.store.read(cx);
            (store.power_action(), store.power_blocked())
        };
        let (label, title, body) = match action {
            Power::Reboot => (
                emporio_core::fl!("os-restart-now"),
                emporio_core::fl!("os-restart-confirm-title"),
                emporio_core::fl!("os-restart-confirm-body"),
            ),
            Power::PowerOff => (
                emporio_core::fl!("os-shutdown-now"),
                emporio_core::fl!("os-shutdown-confirm-title"),
                emporio_core::fl!("os-shutdown-confirm-body"),
            ),
        };
        let reason = blocked.then(|| emporio_core::fl!("power-busy"));
        let cancel = widgets::button(
            "restart-cancel",
            &emporio_core::fl!("page-cancel"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| close(this, cx)));
        let confirm = widgets::button(
            "restart-confirm",
            &label,
            Kind::Primary,
            reason.clone().map(Into::into),
            t,
        )
        .when(!blocked, |b| {
            b.on_click(cx.listener(move |this, _, _, cx| {
                close(this, cx);
                this.store.update(cx, |s, cx| s.power(cx));
            }))
        });
        let dialog = div()
            .id("restart-dialog")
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
                    .child(title),
            )
            .child(
                div()
                    .text_size(text::BASE)
                    .text_color(t.fg_2)
                    .child(reason.unwrap_or(body)),
            )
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
                    self.modal_scrim("restart-scrim", window, t)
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

/// The metadata strip: running, installed, available, automatic checks, versions on disk.
fn strip(st: &SystemState, class: WidthClass, t: &Theme) -> AnyElement {
    let dash = || mono_value("—", t).text_color(t.meta);
    let mut cells = Vec::new();

    cells.push(cell(
        &emporio_core::fl!("os-strip-running"),
        match &st.booted {
            Some(v) => mono_value(v.clone(), t),
            None => dash(),
        }
        .into_any_element(),
        None,
        t,
    ));

    let restart = matches!(st.status.state, State::RestartNeeded(_));
    cells.push(cell(
        &emporio_core::fl!("os-strip-installed"),
        match &st.status.current {
            Some(v) => mono_value(v.clone(), t),
            None => dash(),
        }
        .into_any_element(),
        restart.then(|| emporio_core::fl!("os-strip-installed-restart")),
        t,
    ));

    let (available, sub) = match &st.status.state {
        State::Available(v) => (mono_value(v.clone(), t), None),
        State::Downloaded(v) => (
            mono_value(v.clone(), t),
            Some(emporio_core::fl!("os-strip-downloaded")),
        ),
        State::Interrupted(v) => (
            mono_value(v.clone(), t),
            Some(emporio_core::fl!("os-strip-interrupted")),
        ),
        _ if st.needs_auth => (
            strip_value(emporio_core::fl!("os-strip-unchecked"), t.muted),
            Some(emporio_core::fl!("os-strip-unchecked-sub")),
        ),
        _ => (
            strip_value(emporio_core::fl!("os-strip-up-to-date"), t.fg),
            st.offline.then(|| emporio_core::fl!("os-strip-offline")),
        ),
    };
    cells.push(cell(
        &emporio_core::fl!("os-strip-available"),
        available.into_any_element(),
        sub,
        t,
    ));

    // The value is the day of the next check (a whole date-and-time doesn't fit the cell);
    // the sub line has its time and when the last one ran.
    let next = st.timer.as_ref().and_then(|t| t.next);
    let last = st.timer.as_ref().and_then(|t| t.last);
    let sub = match (next, last) {
        (Some(at), Some(prev)) => Some(emporio_core::fl!(
            "os-strip-next",
            time = lists::clock(at),
            last = when(prev)
        )),
        (Some(at), None) => Some(emporio_core::fl!(
            "os-strip-next-only",
            time = lists::clock(at)
        )),
        (None, Some(prev)) => Some(emporio_core::fl!("os-strip-last", when = when(prev))),
        (None, None) => None,
    };
    cells.push(cell(
        &emporio_core::fl!("os-strip-checks"),
        match next {
            Some(at) => strip_value(day(at), t.fg),
            None => strip_value(emporio_core::fl!("os-strip-off"), t.muted),
        }
        .into_any_element(),
        sub,
        t,
    ));

    let installed = st
        .versions
        .iter()
        .filter(|v| v.installed && !v.pending && !v.partial)
        .count();
    let protected = st.versions.iter().filter(|v| v.protected).count();
    cells.push(cell(
        &emporio_core::fl!("os-strip-versions"),
        strip_value(installed.to_string(), t.fg).into_any_element(),
        (protected > 0).then(|| emporio_core::fl!("os-strip-protected", count = protected)),
        t,
    ));
    strip_row(cells, class, t)
}
