//! The window chrome: sidebar (Expanded), icon rail (Medium), bottom tab bar (Compact), the
//! top bar with the search field, and the banner slot under it.

use emporio_core::{RefKind, login::Power, overrides};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::system::{OsMark, os_mark};
use crate::{
    app::{Emporio, Page},
    input,
    shortcuts::keys,
    theme::{Theme, WidthClass, clear, metric, space, text, weight},
    widgets::{self, Kind, Tone},
};

pub struct NavItem {
    icon: &'static str,
    label: String,
    page: Page,
    count: Option<usize>,
    /// Drawn instead of the icon: the OS mark.
    mark: Option<OsMark>,
    /// A dot for something that waits for the user, like a restart.
    dot: bool,
}

pub struct NavGroup {
    title: String,
    items: Vec<NavItem>,
}

/// Wordmark proportions: the SVG is 3944×1020; the i-dot is drawn on top in the accent.
const WORDMARK_H: f32 = 17.0;
const WORDMARK_W: f32 = WORDMARK_H * 3944.0 / 1020.0;
/// The mark's SVG is cropped to the tag, 62×101.
const MARK_H: f32 = 22.0;
const MARK_W: f32 = MARK_H * 62.0 / 101.0;
/// The nav items' icon column, which the mark is centred in.
const ICON_COL: f32 = 16.0;

/// The mark and, in the sidebar, the wordmark. The mark is centred in the nav items' icon
/// column and the wordmark starts where their labels do, so the brand lines up with the list
/// below it; the tag's foot rests on the wordmark's descender line.
fn brand(wordmark: bool, t: &Theme) -> impl IntoElement {
    let (w, h) = (WORDMARK_W, WORDMARK_H);
    let r = 74.5 / 3944.0 * w;
    let word = div()
        .relative()
        .flex_none()
        .w(px(w))
        .h(px(h))
        .child(
            gpui::svg()
                .path("icons/wordmark.svg")
                .w(px(w))
                .h(px(h))
                .text_color(t.fg),
        )
        .child(
            div()
                .absolute()
                .left(px((3190.5 + 20.0) / 3944.0 * w - r))
                .top(px((-662.0 + 770.0) / 1020.0 * h - r))
                .size(px(2.0 * r))
                .rounded_full()
                .bg(t.accent),
        );
    div()
        .flex()
        .items_end()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_none()
                .justify_center()
                .w(px(ICON_COL))
                .child(
                    gpui::svg()
                        .path("icons/mark.svg")
                        .w(px(MARK_W))
                        .h(px(MARK_H))
                        .flex_none()
                        .text_color(t.accent),
                ),
        )
        .children(wordmark.then_some(word))
}

/// The sidebar page `delta` entries from `current` among `len`, wrapping around. From a page
/// without an entry (the account), forward starts at the first and backward at the last.
fn cycle(current: Option<usize>, len: usize, delta: isize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let len = len as isize;
    let from = match current {
        Some(c) => c as isize,
        None if delta > 0 => -1,
        None => len,
    };
    Some((from + delta).rem_euclid(len) as usize)
}

impl Emporio {
    /// Sidebar pages in order; `Ctrl+1..9` jump to them.
    pub fn nav_groups(&self, cx: &gpui::App) -> Vec<NavGroup> {
        let store = self.store.read(cx);
        let apps = store
            .installed
            .iter()
            .filter(|r| r.kind == RefKind::App)
            .count()
            // The OS apps the Installed page lists too, so the badge matches its header.
            + store.system_apps().count();
        let updates = store.updates.len();
        let active = store.jobs.iter().filter(|j| j.active()).count();
        let count = |n: usize| (n > 0).then_some(n);
        let mut discover = vec![NavItem {
            icon: "explore",
            label: emporio_core::fl!("shell-nav-explore"),
            page: Page::Explore,
            count: None,
            mark: None,
            dot: false,
        }];
        if store.dist.has_curated() {
            discover.push(NavItem {
                icon: "curated",
                label: emporio_core::fl!("shell-nav-curated"),
                page: Page::Curated,
                count: None,
                mark: None,
                dot: false,
            });
        }
        if store.accounts.user.is_some() {
            discover.push(NavItem {
                icon: "bookmark",
                label: emporio_core::fl!("shell-nav-bookmarks"),
                page: Page::Bookmarks,
                count: None,
                mark: None,
                dot: false,
            });
        }
        let mut computer = vec![
            NavItem {
                icon: "installed",
                label: emporio_core::fl!("shell-nav-installed"),
                page: Page::Installed,
                count: count(apps),
                mark: None,
                dot: false,
            },
            NavItem {
                icon: "updates",
                label: emporio_core::fl!("shell-nav-updates"),
                page: Page::Updates,
                count: count(updates + store.system_update_count() + store.firmware_update_count()),
                mark: None,
                dot: false,
            },
            NavItem {
                icon: "activity",
                label: emporio_core::fl!("shell-nav-activity"),
                page: Page::Queue,
                count: count(active),
                mark: None,
                dot: false,
            },
        ];
        if store.system.available {
            computer.push(NavItem {
                icon: "package",
                label: store.os_name(),
                page: Page::System,
                count: count(store.system_update_count()),
                mark: Some(store.os_mark()),
                dot: store.restart_pending().is_some(),
            });
        }
        if store.firmware.available {
            computer.push(NavItem {
                icon: "chip",
                label: emporio_core::fl!("shell-nav-firmware"),
                page: Page::Firmware,
                count: None,
                mark: None,
                dot: store.firmware_update_count() > 0
                    || !store.firmware_restart_pending().is_empty(),
            });
        }
        vec![
            NavGroup {
                title: emporio_core::fl!("shell-nav-group-discover"),
                items: discover,
            },
            NavGroup {
                title: emporio_core::fl!("shell-nav-group-computer"),
                items: computer,
            },
            NavGroup {
                title: emporio_core::fl!("shell-nav-group-manage"),
                items: vec![
                    NavItem {
                        icon: "lock",
                        label: emporio_core::fl!("shell-nav-permissions"),
                        page: Page::Permissions(overrides::Target::Global),
                        count: None,
                        mark: None,
                        dot: false,
                    },
                    NavItem {
                        icon: "package",
                        label: emporio_core::fl!("shell-nav-repositories"),
                        page: Page::Remotes,
                        count: None,
                        mark: None,
                        dot: false,
                    },
                    NavItem {
                        icon: "sliders",
                        label: emporio_core::fl!("shell-nav-settings"),
                        page: Page::Settings,
                        count: None,
                        mark: None,
                        dot: false,
                    },
                ],
            },
        ]
    }

    /// Goes to the `n`th sidebar page (0-based), if there is one.
    pub fn jump(&mut self, n: usize, cx: &mut Context<Self>) {
        let page = self
            .nav_groups(cx)
            .into_iter()
            .flat_map(|g| g.items)
            .nth(n)
            .map(|i| i.page);
        if let Some(page) = page {
            self.navigate(page, cx);
        }
    }

    /// The brand, which leads to the first page as `Alt+Home` does.
    fn home_link(
        &self,
        id: &'static str,
        wordmark: bool,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let el = div()
            .id(id)
            .flex()
            .items_center()
            .h(px(40.))
            .px_3()
            .rounded(px(metric::RADIUS_SM))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.jump(0, cx)))
            .child(brand(wordmark, t));
        widgets::with_shortcut(
            widgets::focusable(el, t),
            emporio_core::fl!("shell-home"),
            keys::HOME,
        )
    }

    /// Goes to the sidebar page `delta` entries from the current one, wrapping around.
    pub fn cycle_page(&mut self, delta: isize, cx: &mut Context<Self>) {
        let pages: Vec<Page> = self
            .nav_groups(cx)
            .into_iter()
            .flat_map(|g| g.items)
            .map(|i| i.page)
            .collect();
        let current = pages.iter().position(|p| self.is_active(p));
        if let Some(next) = cycle(current, pages.len(), delta) {
            self.navigate(pages[next].clone(), cx);
        }
    }

    fn is_active(&self, page: &Page) -> bool {
        match (&self.stack[0], page) {
            (Page::Permissions(_), Page::Permissions(_)) => true,
            (current, page) => current == page,
        }
    }

    fn nav_click(
        &self,
        page: Page,
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
        let this = cx.entity();
        move |_, _, cx| this.update(cx, |this, cx| this.navigate(page.clone(), cx))
    }

    /// The 232 px sidebar: brand, grouped pages with counts, account.
    pub fn sidebar(&mut self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = self.nav_groups(cx);
        let mut ix = 0;
        let mut col = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(metric::W_SIDEBAR))
            .h_full()
            .px_3()
            .bg(t.bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(metric::H_TOPBAR))
                    .child(self.home_link("brand", true, t, cx)),
            );
        for group in groups {
            col = col.child(
                div()
                    .px_3()
                    .pt(px(space::S3))
                    .pb(px(space::S1))
                    .text_size(text::MICRO)
                    .font_weight(weight::STRONG)
                    .text_color(t.meta)
                    .child(group.title),
            );
            for item in group.items {
                let active = self.is_active(&item.page);
                let hover = t.surface_2;
                let el = div()
                    .id(("nav", ix))
                    .relative()
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(metric::H_NAV_ITEM))
                    .px_3()
                    .rounded(px(metric::RADIUS_SM))
                    .cursor_pointer()
                    .bg(if active { t.surface_2 } else { clear() })
                    .text_color(if active { t.fg } else { t.fg_2 })
                    .text_size(text::BASE)
                    .font_weight(weight::MEDIUM)
                    .hover(move |s| s.bg(hover))
                    .on_click(self.nav_click(item.page.clone(), cx))
                    .children(active.then(|| nav_mark(t, metric::H_NAV_ITEM)))
                    .child(nav_icon(&item, active, t))
                    .child(div().flex_1().truncate().child(item.label.clone()))
                    .children(item.count.map(|n| widgets::badge(n, t)))
                    .children(item.dot.then(|| attention_dot(t, 0.)));
                let el = widgets::focusable(el, t);
                col = col.child(match keys::JUMP.get(ix) {
                    Some(caps) => widgets::with_shortcut(el, item.label.clone(), caps),
                    None => widgets::with_tooltip(el, item.label.clone()),
                });
                ix += 1;
            }
        }
        col.child(div().flex_1()).child(
            div()
                .flex_none()
                .py_3()
                .border_t_1()
                .border_color(t.border_soft)
                .child(self.account_entry(false, t, cx)),
        )
    }

    /// The 64 px rail: icons only, count dots, tooltips with label and shortcut.
    pub fn rail(&mut self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = self.nav_groups(cx);
        let mut ix = 0;
        let mut col = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .w(px(metric::W_RAIL))
            .h_full()
            .px_3()
            .bg(t.bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_none()
                    .h(px(metric::H_TOPBAR))
                    .child(self.home_link("brand-rail", false, t, cx)),
            );
        for (g, group) in groups.into_iter().enumerate() {
            if g > 0 {
                col = col.child(div().flex_none().w(px(24.)).h(px(1.)).my_2().bg(t.border));
            }
            for item in group.items {
                let active = self.is_active(&item.page);
                let hover = t.surface_2;
                let el = div()
                    .id(("rail", ix))
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(40.))
                    .mb(px(space::S1))
                    .rounded(px(metric::RADIUS_SM))
                    .cursor_pointer()
                    .bg(if active { t.surface_2 } else { clear() })
                    .hover(move |s| s.bg(hover))
                    .on_click(self.nav_click(item.page.clone(), cx))
                    .children(active.then(|| nav_mark(t, 40.)))
                    .child(nav_icon(&item, active, t))
                    .children(item.dot.then(|| attention_dot(t, 8.)))
                    .children(item.count.map(|_| {
                        div()
                            .absolute()
                            .top(px(8.))
                            .right(px(8.))
                            .size(px(6.))
                            .rounded_full()
                            .bg(t.fg_2)
                    }));
                let el = widgets::focusable(el, t);
                col = col.child(match keys::JUMP.get(ix) {
                    Some(caps) => widgets::with_shortcut(el, item.label.clone(), caps),
                    None => widgets::with_tooltip(el, item.label.clone()),
                });
                ix += 1;
            }
        }
        col.child(div().flex_1()).child(
            div()
                .flex_none()
                .py_3()
                .child(self.account_entry(true, t, cx)),
        )
    }

    /// The 56 px bottom tab bar, with the "More" sheet above it while open.
    pub fn tab_bar(&mut self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = self.nav_groups(cx);
        let find = |wanted: &Page| {
            groups
                .iter()
                .flat_map(|g| &g.items)
                .find(|i| i.page == *wanted)
                .map(|i| (i.icon, i.label.clone(), i.page.clone(), i.count))
        };
        let mut tabs: Vec<AnyElement> = Vec::new();
        for (ix, wanted) in [Page::Explore, Page::Installed, Page::Updates, Page::Queue]
            .iter()
            .enumerate()
        {
            let Some((icon, label, page, count)) = find(wanted) else {
                continue;
            };
            let active = !self.more_open && self.is_active(&page);
            let el = div()
                .id(("tab", ix))
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(2.))
                .h_full()
                .cursor_pointer()
                .text_color(if active { t.fg } else { t.muted })
                .text_size(text::MICRO)
                .font_weight(weight::MEDIUM)
                .on_click(self.nav_click(page, cx))
                .children(active.then(|| tab_mark(t)))
                .child(
                    div()
                        .relative()
                        .child(widgets::icon(
                            icon,
                            18.,
                            if active { t.fg } else { t.muted },
                        ))
                        .children(count.map(|_| {
                            div()
                                .absolute()
                                .top(px(-2.))
                                .right(px(-4.))
                                .size(px(6.))
                                .rounded_full()
                                .bg(t.fg_2)
                        })),
                )
                .child(label);
            tabs.push(widgets::focusable(el, t).into_any_element());
        }
        let more_active = self.more_open
            || matches!(
                self.stack[0],
                Page::Curated
                    | Page::Bookmarks
                    | Page::Account
                    | Page::Permissions(_)
                    | Page::Remotes
                    | Page::Settings
                    | Page::System
                    | Page::Firmware
                    | Page::FirmwareDevice(_)
            );
        let more = div()
            .id("tab-more")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(2.))
            .h_full()
            .cursor_pointer()
            .text_color(if more_active { t.fg } else { t.muted })
            .text_size(text::MICRO)
            .font_weight(weight::MEDIUM)
            .on_click(cx.listener(|this, _, _, cx| {
                this.more_open = !this.more_open;
                cx.notify();
            }))
            .children(more_active.then(|| tab_mark(t)))
            .child(widgets::icon(
                "dots",
                18.,
                if more_active { t.fg } else { t.muted },
            ))
            .child(emporio_core::fl!("shell-more"));
        tabs.push(widgets::focusable(more, t).into_any_element());
        div()
            .flex()
            .flex_none()
            .h(px(metric::H_TABBAR))
            .w_full()
            .bg(t.bg)
            .border_t_1()
            .border_color(t.border_soft)
            .children(tabs)
    }

    /// The sheet behind the "More" tab: the pages that have no tab, and the account.
    pub fn more_sheet(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let groups = self.nav_groups(cx);
        let mut sheet = div()
            .flex()
            .flex_col()
            .w_full()
            .p_2()
            .bg(t.surface)
            .rounded_t(px(metric::RADIUS_LG))
            .shadow(t.shadow_dialog.to_vec());
        let mut entries: Vec<(usize, &'static str, String, Page, Option<OsMark>)> = Vec::new();
        for item in groups.into_iter().flat_map(|g| g.items) {
            if !matches!(
                item.page,
                Page::Explore | Page::Installed | Page::Updates | Page::Queue
            ) {
                entries.push((entries.len(), item.icon, item.label, item.page, item.mark));
            }
        }
        entries.push((
            entries.len(),
            "user",
            emporio_core::fl!("shell-nav-account"),
            Page::Account,
            None,
        ));
        for (ix, icon, label, page, mark) in entries {
            let active = self.is_active(&page);
            let hover = t.surface_2;
            sheet = sheet.child(widgets::focusable(
                div()
                    .id(("more", ix))
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(metric::H_CONTROL_TOUCH))
                    .px_3()
                    .rounded(px(metric::RADIUS_SM))
                    .cursor_pointer()
                    .bg(if active { t.surface_2 } else { clear() })
                    .text_color(t.fg)
                    .text_size(text::BASE)
                    .font_weight(weight::MEDIUM)
                    .hover(move |s| s.bg(hover))
                    .on_click(self.nav_click(page, cx))
                    .child(match &mark {
                        Some(mark) => os_mark(mark, 16., t),
                        None => widgets::icon(icon, 16., t.muted).into_any_element(),
                    })
                    .child(label),
                t,
            ));
        }
        div()
            .id("more-scrim")
            .absolute()
            .inset_0()
            .bottom(px(metric::H_TABBAR))
            .flex()
            .flex_col()
            .justify_end()
            .bg(t.overlay)
            // Clicks stop here, not on the rows and tags of the page behind.
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.more_open = false;
                cx.notify();
            }))
            .child(sheet)
            .into_any_element()
    }

    /// The 56 px top bar: back, the search field, and the global actions.
    pub fn top_bar(
        &mut self,
        class: WidthClass,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = input::is_focused(&self.search, window, cx);
        let empty = self.search.read(cx).as_str().is_empty();
        let mut search = widgets::field_frame(focused, metric::H_SEARCH, t)
            .min_w_0()
            .child(widgets::icon("search", 16., t.muted))
            .child(div().flex_1().min_w_0().child(input::field(
                "search",
                &self.search,
                &emporio_core::fl!("shell-search-placeholder"),
                t,
            )));
        if !focused && empty && class != WidthClass::Compact {
            search = search.child(widgets::kbd(keys::SEARCH, t));
        }
        let search = if class == WidthClass::Compact {
            search.flex_1()
        } else {
            search.w(px(480.))
        };
        // Always there, dimmed with nowhere to go, so that the search field never moves.
        let (back_tip, forward_tip) = (
            emporio_core::fl!("shell-back"),
            emporio_core::fl!("shell-forward"),
        );
        let back = if self.stack.len() > 1 {
            widgets::icon_button("back", "back", &back_tip, Some(keys::BACK), t)
                .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
        } else {
            widgets::icon_button_disabled("back", "back", &back_tip, Some(keys::BACK), t)
        };
        let forward = if self.can_go_forward() {
            widgets::icon_button("forward", "forward", &forward_tip, Some(keys::FORWARD), t)
                .on_click(cx.listener(|this, _, _, cx| this.go_forward(cx)))
        } else {
            widgets::icon_button_disabled(
                "forward",
                "forward",
                &forward_tip,
                Some(keys::FORWARD),
                t,
            )
        };
        let install = widgets::icon_button(
            "install-file",
            "file-plus",
            &emporio_core::fl!("shell-install-file"),
            Some(keys::INSTALL_FILE),
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| this.choose_file_to_open(cx)));
        let refresh = widgets::icon_button(
            "refresh",
            "refresh",
            &emporio_core::fl!("shell-refresh"),
            Some(keys::REFRESH),
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        // Dimmed while the catalog or the updates are being fetched.
        let refresh = {
            let store = self.store.read(cx);
            let busy = store.appstream_busy || store.updates_checking;
            refresh.opacity(if busy { 0.5 } else { 1.0 })
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(metric::H_TOPBAR))
            .px(px(class.page_pad()))
            .bg(t.panel)
            .child(back)
            .child(forward)
            .child(search)
            .children((class != WidthClass::Compact).then(|| div().flex_1()))
            .child(install)
            .child(refresh)
    }

    /// The banner under the top bar: flatpak missing, else the transient notice. One at a time.
    pub fn status_banner(
        &self,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pad = class.page_pad();
        let store = self.store.read(cx);
        if store.ready && !store.flatpak {
            let check = widgets::button(
                "flatpak-check",
                &emporio_core::fl!("shell-flatpak-check"),
                Kind::Primary,
                None,
                t,
            )
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
            return Some(
                widgets::banner(
                    Tone::Warn,
                    &emporio_core::fl!("shell-flatpak-missing"),
                    &emporio_core::fl!("shell-flatpak-missing-body"),
                    vec![check.into_any_element()],
                    pad,
                    t,
                )
                .into_any_element(),
            );
        }
        let Some(message) = store.notice.clone() else {
            return self.restart_banner(pad, t, cx);
        };
        let dismiss = widgets::button(
            "notice-dismiss",
            &emporio_core::fl!("shell-dismiss"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.store.update(cx, |s, cx| {
                s.notice = None;
                cx.notify();
            });
        }));
        Some(
            widgets::banner(
                Tone::Danger,
                &message,
                "",
                vec![dismiss.into_any_element()],
                pad,
                t,
            )
            .into_any_element(),
        )
    }

    /// "The update is installed, restart to use it", until it is put off or done: the
    /// operating system first, else firmware that waits for a restart.
    fn restart_banner(&self, pad: f32, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        /// What "Later" puts away.
        #[derive(Clone)]
        enum Later {
            Os(String),
            Firmware(String),
        }
        let store = self.store.read(cx);
        let shutdown = store.power_action() == Power::PowerOff;
        let blocked = store.power_blocked();
        let os = store
            .system
            .state
            .as_ref()
            .and_then(|s| match &s.status.state {
                emporio_core::sysupdate::State::RestartNeeded(v) => Some(v.clone()),
                _ => None,
            })
            .filter(|v| store.system.restart_later.as_deref() != Some(v.as_str()));
        let (lead, body, later) = if let Some(version) = os {
            let os_name = store.os_name();
            (
                emporio_core::fl!(
                    "os-restart-lead",
                    name = os_name.as_str(),
                    version = version.as_str()
                ),
                if shutdown {
                    emporio_core::fl!("os-shutdown-body")
                } else {
                    emporio_core::fl!("os-restart-body")
                },
                Later::Os(version),
            )
        } else {
            let names = store.firmware_restart_pending();
            let key = names.join(", ");
            if names.is_empty() || store.firmware.restart_later.as_deref() == Some(key.as_str()) {
                return None;
            }
            (
                emporio_core::fl!("fw-restart-lead", names = key.as_str()),
                if shutdown {
                    emporio_core::fl!("fw-shutdown-body")
                } else {
                    emporio_core::fl!("fw-restart-body")
                },
                Later::Firmware(key),
            )
        };
        let reason = blocked.then(|| emporio_core::fl!("power-busy"));
        let body = reason.clone().unwrap_or(body);
        let later = widgets::button(
            "restart-later",
            &emporio_core::fl!("os-restart-later"),
            Kind::Ghost,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            let later = later.clone();
            this.store.update(cx, |s, cx| {
                match later {
                    Later::Os(v) => s.system.restart_later = Some(v),
                    Later::Firmware(k) => s.firmware.restart_later = Some(k),
                }
                cx.notify();
            });
        }));
        let now = widgets::button(
            "restart-now",
            &if shutdown {
                emporio_core::fl!("os-shutdown-now")
            } else {
                emporio_core::fl!("os-restart-now")
            },
            Kind::Default,
            reason.map(Into::into),
            t,
        )
        .when(!blocked, |b| {
            b.on_click(cx.listener(|this, _, _, cx| {
                this.system_ui.restart_confirm = true;
                cx.notify();
            }))
        });
        Some(
            widgets::banner(
                Tone::Info,
                &lead,
                &body,
                vec![later.into_any_element(), now.into_any_element()],
                pad,
                t,
            )
            .into_any_element(),
        )
    }

    /// Chrome plus page: what the window draws for `class`.
    pub fn shell(
        &mut self,
        class: WidthClass,
        page: AnyElement,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(t.panel)
            .child(self.top_bar(class, window, t, cx))
            .children(self.status_banner(class, t, cx))
            .child(page)
            .children(self.uninstall_dialog(window, t, cx))
            .children(self.restart_dialog(window, t, cx))
            .children(self.firmware_dialogs(window, t, cx))
            .children(self.shortcuts_dialog(window, t, cx));
        match class {
            WidthClass::Expanded => div()
                .flex()
                .size_full()
                .child(self.sidebar(t, cx))
                .child(content)
                .into_any_element(),
            WidthClass::Medium => div()
                .flex()
                .size_full()
                .child(self.rail(t, cx))
                .child(content)
                .into_any_element(),
            WidthClass::Compact => div()
                .relative()
                .flex()
                .flex_col()
                .size_full()
                .child(content)
                .child(self.tab_bar(t, cx))
                .children(self.more_open.then(|| self.more_sheet(t, cx)))
                .into_any_element(),
        }
    }
}

/// The 3×16 accent mark at the window's left edge (the chrome pads 12 px).
fn nav_mark(t: &Theme, item_h: f32) -> impl IntoElement {
    div()
        .absolute()
        .left(px(-space::S3))
        .top(px((item_h - metric::NAV_MARK_H) / 2.))
        .w(px(metric::NAV_MARK_W))
        .h(px(metric::NAV_MARK_H))
        .rounded_full()
        .bg(t.accent)
}

/// The 3 px accent bar above the active tab's icon.
fn tab_mark(t: &Theme) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .w(px(24.))
                .h(px(metric::NAV_MARK_W))
                .rounded_b_sm()
                .bg(t.accent),
        )
}

/// The icon of a sidebar entry: the OS mark, or its icon.
fn nav_icon(item: &NavItem, active: bool, t: &Theme) -> AnyElement {
    match &item.mark {
        Some(mark) => os_mark(mark, 16., t),
        None => {
            widgets::icon(item.icon, 16., if active { t.fg } else { t.muted }).into_any_element()
        }
    }
}

/// The dot of something that waits for the user; `inset` places it on the rail.
fn attention_dot(t: &Theme, inset: f32) -> gpui::Div {
    let dot = div().size(px(6.)).flex_none().rounded_full().bg(t.accent);
    if inset > 0. {
        dot.absolute().top(px(inset)).left(px(inset))
    } else {
        dot
    }
}

#[cfg(test)]
mod tests {
    use super::cycle;

    #[test]
    fn page_cycling_wraps_both_ways() {
        assert_eq!(cycle(Some(0), 5, 1), Some(1));
        assert_eq!(cycle(Some(4), 5, 1), Some(0));
        assert_eq!(cycle(Some(0), 5, -1), Some(4));
    }

    #[test]
    fn page_cycling_from_a_page_without_an_entry_starts_at_an_end() {
        assert_eq!(cycle(None, 5, 1), Some(0));
        assert_eq!(cycle(None, 5, -1), Some(4));
        assert_eq!(cycle(None, 0, 1), None);
    }
}
