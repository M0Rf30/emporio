//! The app page: header band with the primary tag, metadata strip, screenshot carousel, and
//! two columns (About, What's new, Safety, Add-ons, Reviews | Details, Links). The same page is the
//! confirmation for apps opened from a `.flatpakref` or `.flatpak` file.

use std::{sync::Arc, time::Duration};

use emporio_core::{
    App, Block, Scope, UrlKind, install::Origin, overrides::Target, transaction::Op,
};
use gpui::{
    Anchor, AnyElement, ClipboardItem, Context, ElementId, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ObjectFit, ParentElement, Rgba, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement, Styled, StyledImage, Window, anchored, deferred, div,
    img, point, prelude::FluentBuilder, px, relative,
};

mod system;

use crate::{
    app::{Emporio, Page},
    details::{AppInfo, Extras},
    store::{JobState, Load},
    theme::{FiguresExt, Theme, WidthClass, metric, text, weight},
    widgets::{self, Kind, TagSize, TagState, Tone},
};

/// Paragraphs of the description shown before "Show more".
const ABOUT_SHOWN: usize = 3;
/// How long a copy action says "Copied".
const COPIED_FOR: Duration = Duration::from_millis(1500);
/// The size of the screenshot viewer's round buttons.
const VIEWER_ARROW: f32 = 40.;

/// A round button over a picture, as the screenshot arrows.
fn media_button(
    id: &'static str,
    icon: &'static str,
    label: String,
    size: f32,
    t: &Theme,
) -> Stateful<gpui::Div> {
    widgets::with_tooltip(
        widgets::focusable(
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(size))
                .rounded_full()
                .bg(t.media_ctrl)
                .cursor_pointer()
                .hover(|s| s.opacity(0.85))
                .child(widgets::icon(icon, size / 2., t.media_ctrl_fg)),
            t,
        ),
        label,
    )
}

/// The left edge of what the screenshot strip shows, in the frame of its slides' bounds.
fn strip_left(strip: &ScrollHandle) -> f32 {
    f32::from(strip.bounds().left()) - f32::from(strip.offset().x)
}

/// The first of the `n` slides of the screenshot strip at least half in view, as last laid out.
fn lead_shot(strip: &ScrollHandle, n: usize) -> usize {
    let left = strip_left(strip);
    (0..n)
        .find(|&ix| {
            strip
                .bounds_for_item(ix)
                .is_some_and(|b| f32::from(b.right()) - f32::from(b.size.width) / 2. > left)
        })
        .unwrap_or(0)
}

/// Whether the screenshot strip has more to its left and to its right. Before the first
/// layout it only knows whether there are several.
fn strip_ends(strip: &ScrollHandle, n: usize) -> (bool, bool) {
    if strip.bounds_for_item(0).is_none() {
        return (false, n > 1);
    }
    let x = f32::from(strip.offset().x);
    let max = f32::from(strip.max_offset().x);
    (x < -0.5, x > -max + 0.5)
}

/// Scrolls the screenshot strip so that the slide `delta` from the leading one leads;
/// says whether it moved.
fn strip_step(strip: &ScrollHandle, n: usize, delta: isize) -> bool {
    let lead = lead_shot(strip, n);
    let left = strip_left(strip);
    let target = match strip.bounds_for_item(lead) {
        // A leading slide cut at its left comes into view whole first.
        Some(b) if delta < 0 && f32::from(b.left()) < left - 0.5 => lead,
        _ => match lead.checked_add_signed(delta) {
            Some(ix) if ix < n => ix,
            _ => return false,
        },
    };
    let Some(b) = strip.bounds_for_item(target) else {
        return false;
    };
    let max = f32::from(strip.max_offset().x);
    let x = (f32::from(strip.bounds().left()) - f32::from(b.left())).clamp(-max, 0.);
    let offset = strip.offset();
    if (x - f32::from(offset.x)).abs() < 0.5 {
        return false;
    }
    strip.set_offset(point(px(x), offset.y));
    true
}

fn url_label(kind: UrlKind) -> String {
    match kind {
        UrlKind::Homepage => emporio_core::fl!("page-url-homepage"),
        UrlKind::BugTracker => emporio_core::fl!("page-url-bug-tracker"),
        UrlKind::Donation => emporio_core::fl!("page-url-donation"),
        UrlKind::Help => emporio_core::fl!("page-url-help"),
        UrlKind::Translate => emporio_core::fl!("page-url-translate"),
        UrlKind::VcsBrowser => emporio_core::fl!("page-url-source"),
        UrlKind::Contact => emporio_core::fl!("page-url-contact"),
        UrlKind::Other => emporio_core::fl!("page-url-other"),
    }
}

fn scope_label(scope: Scope) -> String {
    match scope {
        Scope::User => emporio_core::fl!("page-scope-user"),
        Scope::System => emporio_core::fl!("page-scope-system"),
    }
}

/// The `page-install-line` selector for a scope.
fn scope_key(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "user",
        Scope::System => "system",
    }
}

/// `2.8M`, `12K`, `640`.
fn short_count(n: u64) -> String {
    let (value, unit) = if n >= 1_000_000_000 {
        (n as f64 / 1e9, "B")
    } else if n >= 1_000_000 {
        (n as f64 / 1e6, "M")
    } else if n >= 1_000 {
        (n as f64 / 1e3, "K")
    } else {
        return n.to_string();
    };
    if value < 10.0 {
        format!("{}{unit}", format!("{value:.1}").trim_end_matches(".0"))
    } else {
        format!("{value:.0}{unit}")
    }
}

/// Unix seconds as `2 Nov 2026`.
fn date_long(unix: i64) -> String {
    let iso = widgets::date(unix);
    let mut parts = iso.split('-').map(|p| p.parse::<usize>().unwrap_or(0));
    match (parts.next(), parts.next(), parts.next()) {
        (Some(y), Some(m @ 1..=12), Some(d)) => emporio_core::fl!(
            "page-date",
            day = d,
            month = emporio_core::fl!("page-month", month = m),
            year = y
        ),
        _ => iso,
    }
}

/// `GPL-3.0+ AND LGPL-3.0+` as the headline `GPL-3.0+` and the remainder `and LGPL-3.0+`.
/// A bare list without operators (`GPL-2.0-only MIT BSD-3-Clause`, as Kodi ships it) is
/// read the same way, its remainder joined by commas.
fn license_parts(license: &str) -> (String, Option<String>) {
    let license = license.trim();
    if license.starts_with("LicenseRef-proprietary") {
        return (emporio_core::fl!("page-license-proprietary"), None);
    }
    for sep in [" AND ", " and "] {
        if let Some((first, rest)) = license.split_once(sep) {
            return (
                first.trim().to_string(),
                Some(emporio_core::fl!("page-license-and", rest = rest.trim())),
            );
        }
    }
    let mut words = license.split_whitespace();
    let is_bare_list = !words.clone().any(|w| {
        matches!(w.to_ascii_uppercase().as_str(), "OR" | "WITH") || w.contains(['(', ')'])
    });
    if is_bare_list && let Some(first) = words.next() {
        let rest = words.collect::<Vec<_>>().join(", ");
        if !rest.is_empty() {
            return (
                first.to_string(),
                Some(emporio_core::fl!("page-license-and", rest = rest)),
            );
        }
    }
    (license.to_string(), None)
}

/// Description paragraphs and lists: 14/1.6 on the reading measure.
pub(crate) fn blocks(blocks: &[Block], t: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .max_w(px(metric::MEASURE))
        .text_size(text::BASE)
        .line_height(relative(1.6))
        .text_color(t.fg_2)
        .children(blocks.iter().map(|b| {
            match b {
                Block::Paragraph(text) => div().child(text.clone()).into_any_element(),
                Block::List { ordered, items } => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pl_2()
                    .children(items.iter().enumerate().map(|(i, item)| {
                        let marker = if *ordered {
                            format!("{}.", i + 1)
                        } else {
                            "•".to_string()
                        };
                        div()
                            .flex()
                            .gap_2()
                            .child(div().flex_none().text_color(t.meta).child(marker))
                            .child(div().flex_1().min_w_0().child(item.clone()))
                    }))
                    .into_any_element(),
            }
        }))
}

/// A row of the Details card: label left, value right.
fn kv(label: String, value: impl IntoElement, first: bool, t: &Theme) -> impl IntoElement {
    let mut row = div()
        .flex()
        .items_center()
        .gap_4()
        .min_h(px(36.))
        .py(px(6.))
        .text_size(text::SM)
        .child(div().flex_none().text_color(t.muted).child(label))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .justify_end()
                .items_center()
                .gap_2()
                .text_right()
                .text_color(t.fg)
                .child(value),
        );
    if !first {
        row = row.border_t_1().border_color(t.border_soft);
    }
    row
}

/// A cell of the metadata strip: label, headline value, one line under it.
pub(crate) fn cell(label: &str, value: AnyElement, sub: Option<String>, t: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        // Top-aligned so the labels share a baseline whether or not a cell has a third line.
        .pt(px(16.))
        .gap(px(2.))
        .min_w_0()
        .child(
            div()
                .truncate()
                .text_size(text::MICRO)
                .font_weight(weight::STRONG)
                .text_color(t.muted)
                .child(label.to_string()),
        )
        .child(value)
        .children(sub.map(|s| {
            // Zero width, stretched to the cell: the sub-line never widens its cell, so a
            // long one ("and GPL-2.0-or-later, LGPL-2.1-or-later, …") cannot starve the rest.
            div()
                .w(px(0.))
                .min_w_full()
                .truncate()
                .text_size(text::XS)
                .text_color(t.muted)
                .child(s)
        }))
}

pub(crate) fn strip_value(value: impl Into<SharedString>, color: Rgba) -> gpui::Div {
    strip_text(value, color).num()
}

/// A strip value that is words, not figures: tabular spacing would space out its letters.
fn strip_text(value: impl Into<SharedString>, color: Rgba) -> gpui::Div {
    div()
        .truncate()
        .text_size(text::LG)
        .font_weight(weight::STRONG)
        .text_color(color)
        .child(value.into())
}

pub(crate) fn menu_item(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: &str,
    color: Rgba,
    t: &Theme,
) -> Stateful<gpui::Div> {
    let (hover, pressed) = (t.surface_3, t.bg);
    widgets::focusable(
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_3()
            .h(px(metric::H_CONTROL))
            .px_3()
            .rounded(px(metric::RADIUS_SM))
            .text_size(text::SM)
            .font_weight(weight::MEDIUM)
            .text_color(color)
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
            .child(widgets::icon(icon, 16., color))
            .child(label.to_string()),
        t,
    )
}

impl Emporio {
    pub fn render_app_page(
        &mut self,
        id: &str,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let class = WidthClass::of(window);
        let state = self.store.read(cx).apps.get(id).cloned();
        let (content, dialog) = match state {
            None | Some(Load::Loading) => (self.app_skeleton(class, window, t), None),
            Some(Load::Failed(e)) => (self.app_failed(id, &e, class, t, cx), None),
            Some(Load::Ready(base)) => {
                // The offering the page shows: the one picked in the source selector.
                let app = self.store.update(cx, |s, _| s.page_app(&base));
                if app.system {
                    (
                        self.sysapp_body(&app, window, t, cx),
                        self.shot_viewer(&app, window, t, cx),
                    )
                } else {
                    (
                        self.app_body(&app, window, t, cx),
                        self.shot_viewer(&app, window, t, cx)
                            .or_else(|| self.uninstall_dialog(&app, window, t, cx))
                            .or_else(|| self.review_dialog(&app, window, t, cx)),
                    )
                }
            }
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("app-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .children(dialog)
            .into_any_element()
    }

    /// The page's column: centred, at most `CONTENT_MAX` wide, with the page padding.
    pub(crate) fn page_column(&self, class: WidthClass, body: impl IntoElement) -> gpui::Div {
        div().w_full().flex().justify_center().child(
            div()
                .flex()
                .flex_col()
                .gap(px(metric::PAGE_PAD))
                .w_full()
                .max_w(px(metric::CONTENT_MAX))
                .px(px(class.page_pad()))
                .pt_5()
                .pb(px(48.))
                .child(body),
        )
    }

    /// The details fetch failed: a banner with the cause and the way out.
    fn app_failed(
        &mut self,
        id: &str,
        error: &str,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let retry_id = id.to_string();
        let retry = widgets::button(
            "app-retry",
            &emporio_core::fl!("page-retry"),
            Kind::Primary,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.store.update(cx, |s, cx| {
                s.apps.remove(&retry_id);
                s.open_app(&retry_id, cx);
                cx.notify();
            });
        }));
        let repos = widgets::button(
            "app-repos",
            &emporio_core::fl!("page-open-repositories"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Remotes, cx)));
        div()
            .flex()
            .flex_col()
            .child(widgets::banner(
                Tone::Danger,
                &emporio_core::fl!("page-load-failed", id = id),
                error,
                vec![repos.into_any_element(), retry.into_any_element()],
                class.page_pad(),
                t,
            ))
            .child(widgets::empty_state(
                "package",
                &emporio_core::fl!("page-unavailable-title"),
                &emporio_core::fl!("page-unavailable-body"),
                None,
                t,
            ))
            .into_any_element()
    }

    /// The page while the app loads: the final geometry in skeleton blocks.
    fn app_skeleton(&self, class: WidthClass, window: &Window, t: &Theme) -> AnyElement {
        let compact = class == WidthClass::Compact;
        let icon = if compact { 72. } else { metric::ICON_XL };
        let sk = |id: &'static str, w: f32, h: f32, r: f32| widgets::skeleton(id, px(w), h, r, t);
        let header = div()
            .flex()
            .gap_5()
            .child(sk("sk-icon", icon, icon, icon * metric::RADIUS_ICON))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(sk("sk-name", 280., 32., 6.))
                    .child(sk("sk-dev", 160., 14., 4.))
                    .child(sk("sk-summary", 380., 16., 4.))
                    .child(div().pt_1().child(widgets::skeleton_tag(
                        "sk-tag",
                        TagSize::Lg,
                        t.panel,
                        t,
                    ))),
            );
        let cells = div()
            .flex()
            .flex_wrap()
            .gap_6()
            .py_4()
            .border_t_1()
            .border_b_1()
            .border_color(t.border)
            .children((0..4usize).map(|i| {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .w(px(120.))
                    .child(widgets::skeleton(("sk-label", i), px(50.), 11., 3., t))
                    .child(widgets::skeleton(("sk-value", i), px(96.), 20., 4., t))
                    .child(widgets::skeleton(("sk-sub", i), px(70.), 12., 3., t))
            }));
        let width = self.content_width(window, class);
        let shot = widgets::skeleton(
            "sk-shot",
            px(width.min(metric::MEASURE)),
            if compact { 220. } else { metric::H_SHOT },
            metric::RADIUS_LG,
            t,
        );
        let lines = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(sk("sk-about", 120., 20., 4.))
            .child(widgets::skeleton(
                "sk-l1",
                px(width.min(metric::MEASURE)),
                14.,
                4.,
                t,
            ))
            .child(widgets::skeleton(
                "sk-l2",
                px(width.min(metric::MEASURE) * 0.9),
                14.,
                4.,
                t,
            ))
            .child(widgets::skeleton(
                "sk-l3",
                px(width.min(metric::MEASURE) * 0.6),
                14.,
                4.,
                t,
            ));
        self.page_column(
            class,
            div()
                .flex()
                .flex_col()
                .gap(px(metric::PAGE_PAD))
                .child(header)
                .child(cells)
                .child(shot)
                .child(lines),
        )
        .into_any_element()
    }

    /// Width the page content gets: the content column minus the page padding, capped.
    fn content_width(&self, window: &Window, class: WidthClass) -> f32 {
        (f32::from(window.viewport_size().width) - class.sidebar()).min(metric::CONTENT_MAX)
            - 2. * class.page_pad()
    }

    fn app_body(
        &mut self,
        app: &Arc<App>,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let class = WidthClass::of(window);
        let info = self.store.update(cx, |s, cx| s.app_info(app, cx));
        let banner = self.page_banner(app, class, t, cx);
        let header = self.header_band(app, &info, class, t, cx);
        let strip = self.strip(app, &info, class, t, cx);
        let shots = (!app.screenshots.is_empty()).then(|| self.carousel(app, window, class, t, cx));

        let mut left = div().flex().flex_col().gap(px(metric::PAGE_PAD)).min_w_0();
        if !app.description.is_empty() {
            left = left.child(self.about(app, t, cx));
        }
        if !app.releases.is_empty() {
            left = left.child(self.whats_new(app, t, cx));
        }
        left = left.child(self.safety_section(app, &info, t, cx));
        if let Some(addons) = self.addons_section(app, &info, t, cx) {
            left = left.child(addons);
        }
        if let Some(mime) = self.mime_section(app, t, cx) {
            left = left.child(mime);
        }
        if let Some(reviews) = self.reviews_section(app, t, cx) {
            left = left.child(reviews);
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
        let column = self.page_column(
            class,
            div()
                .flex()
                .flex_col()
                .gap(px(metric::PAGE_PAD))
                .child(header)
                .children(strip)
                .children(shots)
                .child(columns),
        );
        div()
            .flex()
            .flex_col()
            .children(banner)
            .child(column)
            .into_any_element()
    }

    /// One banner at the top of the page, most severe first: end of life, where updates
    /// come from, or that the app is only a file so far.
    fn page_banner(
        &mut self,
        app: &Arc<App>,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pad = class.page_pad();
        let blocked = self.blocked(cx);
        let store = self.store.read(cx);
        let installed = store.installed_app(&store.page_key(app)).cloned();
        if let Some(reason) = app
            .eol
            .as_ref()
            .filter(|_| !store.dist.policy.eol_overridden(&app.id))
        {
            return Some(
                widgets::banner(
                    Tone::Warn,
                    &emporio_core::fl!("page-eol"),
                    reason,
                    Vec::new(),
                    pad,
                    t,
                )
                .into_any_element(),
            );
        }
        let Some(r) = installed else {
            let note = if let Some(loaded) = store.bundles.get(&app.id) {
                Some(match &loaded.info.origin {
                    Some(origin) => {
                        emporio_core::fl!("page-file-exported", origin = origin.as_str())
                    }
                    None => emporio_core::fl!("page-file-check"),
                })
            } else {
                store
                    .refs
                    .get(&app.id)
                    .map(|loaded| match &loaded.info.url {
                        Some(url) => {
                            emporio_core::fl!("page-file-url", url = url.as_str())
                        }
                        None => emporio_core::fl!("page-file-check"),
                    })
            };
            return note.map(|body| {
                widgets::banner(
                    Tone::Info,
                    &emporio_core::fl!("page-file-banner-title"),
                    &body,
                    Vec::new(),
                    pad,
                    t,
                )
                .into_any_element()
            });
        };
        let notice = store.origin_notice(&r)?;
        let reinstall = (store.origin_of(&r) == Origin::File)
            .then(|| store.reinstall_target(&r))
            .flatten()
            .map(|remote| {
                (
                    remote.name.clone(),
                    remote.title.clone().unwrap_or_else(|| remote.name.clone()),
                )
            });
        let tone = if store.origin_of(&r) == Origin::File {
            Tone::Info
        } else {
            Tone::Warn
        };
        let mut actions = Vec::new();
        if let Some((remote, title)) = reinstall {
            let job_title = emporio_core::fl!("page-reinstall-title", name = app.name.as_str());
            actions.push(
                widgets::button(
                    "reinstall",
                    &emporio_core::fl!("page-reinstall-button", title = title.as_str()),
                    Kind::Default,
                    blocked,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let op = Op::Reinstall {
                        remote: remote.clone(),
                        id: r.id.clone(),
                        branch: r.branch.clone(),
                        scope: r.scope,
                    };
                    this.enqueue(op, job_title.clone(), cx);
                }))
                .into_any_element(),
            );
        }
        Some(widgets::banner(tone, &notice, "", actions, pad, t).into_any_element())
    }

    pub fn uninstall_dialog_open(&self, id: &str, cx: &gpui::App) -> bool {
        self.store
            .read(cx)
            .details
            .is_open(&format!("uninstall:{id}"))
    }

    pub fn close_uninstall_dialog(&mut self, id: &str, cx: &mut Context<Self>) {
        self.set_flag(&format!("uninstall:{id}"), false, cx);
    }

    /// Back to the start of the screenshot strip, with the viewer closed: for another app or
    /// source.
    pub fn reset_shots(&mut self) {
        self.shots = ScrollHandle::new();
        self.zoom = None;
    }

    /// Left and Right show the previous and next screenshot of the app page (in the viewer
    /// when it is open), unless a field is focused, where they move the caret.
    pub fn shot_key(&mut self, ev: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) {
        let Page::App(id) = self.page().clone() else {
            return;
        };
        let k = &ev.keystroke;
        let delta: isize = match k.key.as_str() {
            "left" => -1,
            "right" => 1,
            _ => return,
        };
        if k.modifiers.modified()
            || window
                .context_stack()
                .iter()
                .any(|c| c.contains("InputState"))
        {
            return;
        }
        let Some(Load::Ready(base)) = self.store.read(cx).apps.get(&id).cloned() else {
            return;
        };
        let n = self
            .store
            .update(cx, |s, _| s.page_app(&base))
            .screenshots
            .len();
        if n == 0 {
            return;
        }
        match self.zoom {
            Some(cur) => {
                let cur = cur.min(n - 1);
                let next = cur.saturating_add_signed(delta).min(n - 1);
                if next != cur {
                    self.zoom = Some(next);
                    cx.notify();
                }
            }
            None => {
                if strip_step(&self.shots, n, delta) {
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }

    fn set_flag(&mut self, key: &str, on: bool, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            s.details.set_open(key, on);
            cx.notify();
        });
    }

    /// Shows `key` for a moment, for "Copied" feedback.
    fn flash(&mut self, key: String, cx: &mut Context<Self>) {
        self.set_flag(&key, true, cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| this.set_flag(&key, false, cx))
                .ok();
        })
        .detach();
    }

    // Header band

    fn header_band(
        &mut self,
        app: &Arc<App>,
        info: &Option<Load<Arc<AppInfo>>>,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = class == WidthClass::Compact;
        let icon_size = if compact { 72. } else { metric::ICON_XL };
        let icon = self.store.update(cx, |s, cx| s.icon(app.icon.as_ref(), cx));

        let mut title = div().flex().items_center().gap_2().child(
            div()
                .min_w_0()
                .line_clamp(2)
                .text_size(if compact { text::XL } else { text::XXL })
                .line_height(relative(1.15))
                .font_weight(weight::STRONG)
                .text_color(t.fg)
                .child(app.name.clone()),
        );
        if app.verified {
            title = title.child(widgets::with_tooltip(
                div()
                    .id("verified")
                    .flex_none()
                    .child(widgets::icon("verified", 20., t.muted)),
                emporio_core::fl!("page-verified"),
            ));
        }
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
        let download = match info {
            Some(Load::Ready(info)) => info.download_size,
            _ => None,
        };
        let primary = self.primary_action(app, download, compact, t, cx);
        let mut actions = div().flex().items_center().gap_2().child(primary);
        if let Some(bookmark) = self.bookmark_button(app, t, cx) {
            actions = actions.child(bookmark);
        }
        actions = actions.child(self.more_menu(app, t, cx));
        let location = self.install_line(app, cx);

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
        if let Some(picker) = self.source_picker(app, t, cx) {
            text_col = text_col.child(div().pt_2().child(picker));
        }
        text_col = text_col.child(div().pt_2().child(actions));
        if let Some(also) = self.also_installed(app, cx) {
            text_col = text_col.child(div().text_size(text::XS).text_color(t.meta).child(also));
        }
        let location_line = |l: String| div().text_size(text::XS).text_color(t.meta).child(l);
        let side = if compact {
            text_col = text_col.children(location.map(location_line));
            None
        } else {
            location
        };
        let mut row = div()
            .flex()
            .items_start()
            .gap(px(if compact { 16. } else { 24. }))
            .child(widgets::app_icon(icon, &app.name, icon_size, t))
            .child(text_col);
        row = row.children(side.map(|l| {
            div()
                .flex_none()
                .max_w(px(280.))
                .pt_2()
                .text_right()
                .text_size(text::XS)
                .text_color(t.meta)
                .child(l)
        }));
        row.into_any_element()
    }

    /// The remote's title, else its name.
    fn remote_title(&self, name: &str, cx: &Context<Self>) -> String {
        self.store
            .read(cx)
            .remotes
            .iter()
            .find(|r| r.name == name)
            .and_then(|r| r.title.clone())
            .unwrap_or_else(|| name.to_string())
    }

    /// "Also installed: system · flathub-beta (beta)": the other copies of the app, the ones
    /// the tag does not act on. `None` when the page's own source is the only copy.
    fn also_installed(&self, app: &App, cx: &Context<Self>) -> Option<String> {
        let store = self.store.read(cx);
        let page = store.page_key(app);
        let copies: Vec<String> = store
            .installed_copies(&app.id)
            .filter(|r| !r.is(&page))
            .map(|r| {
                format!(
                    "{} · {} ({})",
                    scope_key(r.scope),
                    self.remote_title(&r.origin, cx),
                    r.branch
                )
            })
            .collect();
        (!copies.is_empty())
            .then(|| emporio_core::fl!("page-also-installed", copies = copies.join(", ")))
    }

    /// The control that picks which source of an app the page is about: a button naming the
    /// shown one and a menu with every remote, branch and installation that offers the app.
    /// `None` for an app with one source.
    fn source_picker(
        &mut self,
        app: &App,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let sources = store.sources_of(&app.id);
        if sources.len() < 2
            || store.bundles.contains_key(&app.id)
            || store.refs.contains_key(&app.id)
        {
            return None;
        }
        let current = (app.scope, app.remote.as_str(), app.branch());
        let copies: Vec<_> = store.installed_copies(&app.id).cloned().collect();
        struct Option_ {
            scope: Scope,
            remote: String,
            branch: String,
            title: String,
            detail: String,
            current: bool,
        }
        let options: Vec<Option_> = sources
            .iter()
            .filter_map(|src| {
                let scope = src.scope?;
                let held = copies
                    .iter()
                    .find(|r| r.scope == scope && r.branch == src.branch());
                let mut detail = vec![scope_label(scope)];
                if let Some(v) = src
                    .releases
                    .first()
                    .map(|r| r.version.as_str())
                    .filter(|v| !v.is_empty())
                {
                    detail.push(v.to_string());
                }
                match held {
                    Some(r) if r.origin == src.remote => {
                        detail.push(emporio_core::fl!("page-source-installed"))
                    }
                    Some(r) => detail.push(emporio_core::fl!(
                        "page-source-installed-from",
                        remote = self.remote_title(&r.origin, cx)
                    )),
                    None => {}
                }
                Some(Option_ {
                    scope,
                    remote: src.remote.clone(),
                    branch: src.branch().to_string(),
                    title: format!("{} · {}", self.remote_title(&src.remote, cx), src.branch()),
                    detail: detail.join(" · "),
                    current: (src.scope, src.remote.as_str(), src.branch()) == current,
                })
            })
            .collect();
        let shown = options.iter().find(|o| o.current).map_or_else(
            || self.remote_title(&app.remote, cx),
            |o| format!("{} · {}", o.title, scope_label(o.scope)),
        );
        let count = options.len();

        let key = format!("sources:{}", app.id);
        let open = self.store.read(cx).details.is_open(&key);
        let toggle = key.clone();
        let hover = t.surface_3;
        let button = widgets::with_tooltip(
            widgets::focusable(
                div()
                    .id("source-picker")
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(metric::H_CONTROL))
                    .px_3()
                    .rounded(px(metric::RADIUS_SM))
                    .border_1()
                    .border_color(t.border)
                    .text_size(text::SM)
                    .font_weight(weight::MEDIUM)
                    .text_color(t.fg)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(widgets::icon("package", 16., t.muted))
                    .child(div().min_w_0().truncate().child(shown))
                    .child(
                        div()
                            .flex_none()
                            .text_color(t.muted)
                            .child(emporio_core::fl!("sources-count", count = count)),
                    )
                    .child(widgets::icon(
                        if open { "chevron-up" } else { "chevron-down" },
                        14.,
                        t.muted,
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let open = this.store.read(cx).details.is_open(&toggle);
                        this.set_flag(&toggle, !open, cx);
                    })),
                t,
            ),
            emporio_core::fl!("page-sources-tip"),
        );
        let mut wrap = div().relative().flex().child(button);
        if !open {
            return Some(wrap.into_any_element());
        }
        let mut menu = div()
            .absolute()
            .top(px(metric::H_CONTROL + 4.))
            .left_0()
            .flex()
            .flex_col()
            .min_w(px(280.))
            .p_1()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface_2)
            .shadow(t.shadow_pop.to_vec())
            .occlude();
        for (ix, o) in options.into_iter().enumerate() {
            let (id, close) = (app.id.clone(), key.clone());
            let (scope, remote, branch) = (o.scope, o.remote, o.branch);
            let (hover, pressed) = (t.surface_3, t.bg);
            menu = menu.child(widgets::focusable(
                div()
                    .id(("source-option", ix))
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_h(px(metric::H_CONTROL))
                    .px_3()
                    .py_1()
                    .rounded(px(metric::RADIUS_SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(pressed))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text::SM)
                                    .font_weight(weight::MEDIUM)
                                    .text_color(t.fg)
                                    .child(o.title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text::XS)
                                    .text_color(t.muted)
                                    .child(o.detail),
                            ),
                    )
                    .children(o.current.then(|| widgets::icon("check", 16., t.accent)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.store.update(cx, |s, cx| {
                            s.choose_source(&id, scope, &remote, &branch);
                            cx.notify();
                        });
                        this.reset_shots();
                        this.set_flag(&close, false, cx);
                    })),
                t,
            ));
        }
        let close = key;
        wrap = wrap
            .child(
                deferred(
                    anchored()
                        .position(point(px(0.), px(0.)))
                        .child(self.scrim_catcher(
                            "sources-scrim",
                            None,
                            cx.listener(move |this, _, _, cx| this.set_flag(&close, false, cx)),
                        )),
                )
                .priority(1),
            )
            .child(deferred(menu).priority(2));
        Some(wrap.into_any_element())
    }

    /// "System install · from Flathub (stable)": where the tag will put the app, or where it is.
    fn install_line(&self, app: &Arc<App>, cx: &Context<Self>) -> Option<String> {
        let store = self.store.read(cx);
        let title_of = |name: &str| {
            store
                .remotes
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.title.clone())
                .unwrap_or_else(|| name.to_string())
        };
        if let Some(r) = store.installed_app(&store.page_key(app)) {
            let from = match store.origin_of(r) {
                Origin::File => emporio_core::fl!("page-source-file-short"),
                _ => format!("{} ({})", title_of(&r.origin), r.branch),
            };
            return Some(emporio_core::fl!(
                "page-install-line",
                scope = scope_key(r.scope),
                source = from
            ));
        }
        if store.bundles.contains_key(&app.id) || store.refs.contains_key(&app.id) {
            return Some(emporio_core::fl!(
                "page-install-line",
                scope = scope_key(Scope::User),
                source = emporio_core::fl!("page-source-file-short")
            ));
        }
        let (scope, remote) = store.install_target(app)?;
        Some(emporio_core::fl!(
            "page-install-line",
            scope = scope_key(scope),
            source = format!("{} ({})", title_of(remote), app.branch())
        ))
    }

    /// The header's large tag, with what else the state needs: Open next to an Update, the
    /// running job's step and Cancel, the reason of a failure.
    fn primary_action(
        &mut self,
        app: &Arc<App>,
        download: Option<u64>,
        full: bool,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocked = self.blocked(cx);
        let store = self.store.read(cx);
        let id = app.id.clone();
        let key = store.page_key(app);
        let installed = store.installed_app(&key).cloned();
        let from_file = store
            .bundles
            .get(&id)
            .map(|loaded| Op::InstallBundle {
                file: loaded.file.clone(),
                id: id.clone(),
                scope: Scope::User,
            })
            .or_else(|| {
                store.refs.get(&id).map(|loaded| Op::InstallRef {
                    file: loaded.file.clone(),
                    id: id.clone(),
                    scope: Scope::User,
                })
            });
        let target = store
            .install_target(app)
            .map(|(scope, remote)| (scope, remote.to_string()));
        let retry = store
            .failed_job_for(&key)
            .map(|j| (j.op.clone(), j.title.clone()));
        let failure = store.failed_job_for(&key).and_then(|j| match &j.state {
            JobState::Failed(why) => Some(why.clone()),
            _ => None,
        });
        let running = store.job_for(&key).map(|j| {
            let status = match &j.state {
                JobState::Running { step, speed, .. } => {
                    let step = step.clone().unwrap_or_else(|| j.title.clone());
                    match speed {
                        Some(speed) => format!("{step} · {speed}"),
                        None => step,
                    }
                }
                _ => emporio_core::fl!("page-waiting"),
            };
            (j.id, status)
        });
        let state = match store.tag_state(&key) {
            TagState::Get { .. } if installed.is_none() && from_file.is_some() => {
                TagState::Install { solid: true }
            }
            TagState::Get { .. } => TagState::Get { solid: true },
            TagState::Update { .. } => TagState::Update { solid: true },
            other => other,
        };
        let source = store
            .remotes
            .iter()
            .find(|r| r.name == app.remote)
            .and_then(|r| r.title.clone())
            .unwrap_or_else(|| app.remote.clone());

        let mut run: Option<(Op, String)> = None;
        let mut launch = None;
        let mut disabled = blocked.clone();
        let mut tip = String::new();
        match state {
            TagState::Install { .. } => {
                run = from_file.map(|op| {
                    (
                        op,
                        emporio_core::fl!("page-job-installing", name = app.name.as_str()),
                    )
                });
                tip = emporio_core::fl!("page-tip-install-file", name = app.name.as_str());
            }
            TagState::Get { .. } => {
                tip = match download {
                    Some(bytes) => {
                        emporio_core::fl!(
                            "page-tip-install-from-size",
                            name = app.name.as_str(),
                            source = source.as_str(),
                            size = widgets::bytes(bytes)
                        )
                    }
                    None => emporio_core::fl!(
                        "page-tip-install-from",
                        name = app.name.as_str(),
                        source = source.as_str()
                    ),
                };
                match target {
                    Some((scope, remote)) => {
                        run = Some((
                            Op::Install {
                                remote,
                                id: id.clone(),
                                branch: app.branch().to_string(),
                                scope,
                            },
                            emporio_core::fl!("page-job-installing", name = app.name.as_str()),
                        ));
                    }
                    None => {
                        disabled = disabled.or_else(|| {
                            Some(SharedString::from(emporio_core::fl!(
                                "page-remote-missing",
                                remote = app.remote.as_str()
                            )))
                        });
                    }
                }
            }
            TagState::Update { .. } => {
                tip = emporio_core::fl!("page-tip-update", name = app.name.as_str());
                run = installed.as_ref().map(|r| {
                    (
                        Op::update_ref(&id, &r.branch, r.scope),
                        emporio_core::fl!("page-job-updating", name = app.name.as_str()),
                    )
                });
            }
            TagState::Open => {
                tip = emporio_core::fl!("page-tip-open", name = app.name.as_str());
                launch = installed.as_ref().map(|r| (id.clone(), r.scope));
            }
            TagState::Failed => {
                tip = emporio_core::fl!("page-tip-retry", name = app.name.as_str());
                run = retry;
            }
            _ => {}
        }

        let mut tag = widgets::tag("app-tag", state, TagSize::Lg, t.panel, disabled.clone(), t);
        if full {
            tag = tag.w_full();
        }
        let tag: AnyElement = if disabled.is_some() {
            tag.into_any_element()
        } else if let Some((op, title)) = run {
            widgets::with_tooltip(tag, tip)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.enqueue(op.clone(), title.clone(), cx);
                }))
                .into_any_element()
        } else if let Some((id, scope)) = launch {
            widgets::with_tooltip(tag, tip)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.update(cx, |s, cx| s.launch(&id, scope, cx))
                }))
                .into_any_element()
        } else {
            tag.into_any_element()
        };

        let mut row = div().flex().items_center().gap_3();
        row = if full {
            row.flex_1().child(div().flex_1().child(tag))
        } else {
            row.child(tag)
        };
        if let Some(r) = installed.filter(|_| !matches!(state, TagState::Open) && running.is_none())
        {
            let id = id.clone();
            row = row.child(
                widgets::button(
                    "open",
                    &emporio_core::fl!("page-open"),
                    Kind::Default,
                    blocked.clone(),
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.update(cx, |s, cx| s.launch(&id, r.scope, cx))
                })),
            );
        }
        if let Some((job_id, status)) = running {
            row = row
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(text::XS)
                        .text_color(t.muted)
                        .child(status),
                )
                .child(
                    widgets::button(
                        "cancel",
                        &emporio_core::fl!("page-cancel"),
                        Kind::Ghost,
                        None,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.store.update(cx, |s, cx| s.cancel(job_id, cx))
                    })),
                );
        } else if let Some(why) = failure.filter(|_| matches!(state, TagState::Failed)) {
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .text_size(text::XS)
                    .text_color(t.danger)
                    .child(widgets::icon("warning", 12., t.danger))
                    .child(div().min_w_0().truncate().child(why)),
            );
        }
        row.into_any_element()
    }

    /// The ⋯ menu: Permissions, copy actions, flathub.org, Uninstall.
    fn more_menu(&mut self, app: &Arc<App>, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("menu:{}", app.id);
        let open = self.store.read(cx).details.is_open(&key);
        let toggle_key = key.clone();
        let button =
            widgets::icon_button("app-more", "dots", &emporio_core::fl!("page-more"), None, t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let open = this.store.read(cx).details.is_open(&toggle_key);
                    this.set_flag(&toggle_key, !open, cx);
                }));
        let mut wrap = div().relative().child(button);
        if !open {
            return wrap.into_any_element();
        }
        let store = self.store.read(cx);
        let copy = store.page_key(app);
        let installed = store.installed_app(&copy).cloned();
        let from_file = store.bundles.contains_key(&app.id) || store.refs.contains_key(&app.id);
        let busy = store.job_for(&copy).is_some();
        let copied = |what: &str| store.details.is_open(&format!("copied:{}:{what}", app.id));
        let (cmd_copied, id_copied) = (copied("cmd"), copied("id"));

        let mut menu = div()
            .flex()
            .flex_col()
            .min_w(px(232.))
            .p_1()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface_2)
            .shadow(t.shadow_pop.to_vec())
            .occlude();
        if installed.is_some() {
            let (id, close, copy) = (app.id.clone(), key.clone(), copy.clone());
            menu = menu.child(
                menu_item(
                    "menu-permissions",
                    "lock",
                    &emporio_core::fl!("page-menu-permissions"),
                    t.fg,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_flag(&close, false, cx);
                    this.open_permissions(Target::App(id.clone()), Some(copy.clone()), cx);
                })),
            );
        }
        if !from_file {
            let command = if app.branch() == "stable" {
                format!("flatpak install {} {}", app.remote, app.id)
            } else {
                format!(
                    "flatpak install {} {}//{}",
                    app.remote,
                    app.id,
                    app.branch()
                )
            };
            let flash = format!("copied:{}:cmd", app.id);
            menu = menu.child(
                menu_item(
                    "menu-copy-command",
                    if cmd_copied { "check" } else { "copy" },
                    &if cmd_copied {
                        emporio_core::fl!("page-menu-copied")
                    } else {
                        emporio_core::fl!("page-menu-copy-command")
                    },
                    t.fg,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                    this.flash(flash.clone(), cx);
                })),
            );
        }
        let (copy_id, flash) = (app.id.clone(), format!("copied:{}:id", app.id));
        menu = menu.child(
            menu_item(
                "menu-copy-id",
                if id_copied { "check" } else { "copy" },
                &if id_copied {
                    emporio_core::fl!("page-menu-copied")
                } else {
                    emporio_core::fl!("page-menu-copy-id")
                },
                t.fg,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_id.clone()));
                this.flash(flash.clone(), cx);
            })),
        );
        if app.remote == "flathub" {
            let (url, close) = (format!("https://flathub.org/apps/{}", app.id), key.clone());
            menu = menu.child(
                menu_item(
                    "menu-flathub",
                    "external",
                    &emporio_core::fl!("page-menu-flathub"),
                    t.fg,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_flag(&close, false, cx);
                    crate::markdown::open_external(&url, cx);
                })),
            );
        }
        if installed.is_some() && !busy {
            let (confirm, close) = (format!("uninstall:{}", app.id), key.clone());
            // Deleting the data is opted into on each opening, never remembered.
            let data = format!("uninstall-data:{}", app.id);
            let app_id = app.id.clone();
            menu = menu.child(div().my_1().h(px(1.)).bg(t.border)).child(
                menu_item(
                    "menu-uninstall",
                    "close",
                    &emporio_core::fl!("page-menu-uninstall"),
                    t.danger,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_flag(&close, false, cx);
                    this.set_flag(&data, false, cx);
                    this.store
                        .update(cx, |s, cx| s.check_user_data(&app_id, cx));
                    this.set_flag(&confirm, true, cx);
                })),
            );
        }
        let close = key;
        wrap = wrap
            .child(
                deferred(
                    anchored()
                        .position(point(px(0.), px(0.)))
                        .child(self.scrim_catcher(
                            "menu-scrim",
                            None,
                            cx.listener(move |this, _, _, cx| this.set_flag(&close, false, cx)),
                        )),
                )
                .priority(1),
            )
            .child(
                div()
                    .absolute()
                    .right_0()
                    .top(px(metric::H_CONTROL + 4.))
                    .child(
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .snap_to_window()
                                .child(menu),
                        )
                        .priority(2),
                    ),
            );
        wrap.into_any_element()
    }

    /// A transparent (or `overlay`-tinted) layer over the whole window that runs `on_down`.
    fn scrim_catcher(
        &self,
        id: &'static str,
        tint: Option<Rgba>,
        on_down: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Stateful<gpui::Div> {
        let mut layer = div()
            .id(id)
            .w(px(4000.))
            .h(px(4000.))
            .occlude()
            .on_mouse_down(MouseButton::Left, on_down);
        if let Some(tint) = tint {
            layer = layer.bg(tint);
        }
        layer
    }

    /// The confirmation of Uninstall: a dialog over a scrim.
    fn uninstall_dialog(
        &mut self,
        app: &Arc<App>,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = format!("uninstall:{}", app.id);
        let store = self.store.read(cx);
        if !store.details.is_open(&key) {
            return None;
        }
        let r = store.installed_app(&store.page_key(app)).cloned()?;
        // Shown once the check of `~/.var/app/<id>` answers, which takes a moment at most.
        let has_data = store.details.user_data(&app.id)?;
        let data_key = format!("uninstall-data:{}", app.id);
        let delete_data = has_data && store.details.is_open(&data_key);
        let cancel_key = key.clone();
        let cancel = widgets::button(
            "uninstall-cancel",
            &emporio_core::fl!("page-cancel"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.set_flag(&cancel_key, false, cx)));
        let (id, branch, scope, title) = (
            app.id.clone(),
            r.branch.clone(),
            r.scope,
            emporio_core::fl!("page-job-removing", name = app.name.as_str()),
        );
        let confirm_key = key.clone();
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
            this.set_flag(&confirm_key, false, cx);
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
                        name = app.name.as_str()
                    )),
            )
            .child(
                div()
                    .text_size(text::BASE)
                    .text_color(t.fg_2)
                    .child(if !has_data {
                        emporio_core::fl!("page-uninstall-body-no-data")
                    } else if delete_data {
                        emporio_core::fl!("page-uninstall-body-data", id = app.id.as_str())
                    } else {
                        emporio_core::fl!("page-uninstall-body", id = app.id.as_str())
                    }),
            )
            .when(has_data, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(text::BASE)
                        .text_color(t.fg)
                        .child(widgets::switch("uninstall-data", delete_data, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.set_flag(&data_key, !delete_data, cx)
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
        let close = key;
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    widgets::dialog_scrim("uninstall-scrim", window, t)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| this.set_flag(&close, false, cx)),
                        )
                        .child(dialog),
                ),
            )
            .priority(3)
            .into_any_element(),
        )
    }

    // Metadata strip

    fn strip(
        &mut self,
        app: &Arc<App>,
        info: &Option<Load<Arc<AppInfo>>>,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut cells: Vec<gpui::Div> = Vec::new();

        // Safety: the level first, so it is seen without scrolling.
        match info {
            Some(Load::Ready(info)) => {
                let (icon, color) = crate::safety::rating_style(info.safety.rating, t);
                let sub = info.safety.findings.first().map_or_else(
                    || emporio_core::fl!("page-strip-no-access"),
                    |f| f.title.clone(),
                );
                cells.push(cell(
                    &emporio_core::fl!("page-strip-safety"),
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(widgets::icon(icon, 20., color))
                        .child(strip_text(info.safety.rating.label(), color))
                        .into_any_element(),
                    Some(sub),
                    t,
                ));
            }
            Some(Load::Loading) => cells.push(cell(
                &emporio_core::fl!("page-strip-safety"),
                widgets::skeleton("strip-safety", px(110.), 20., 4., t).into_any_element(),
                None,
                t,
            )),
            _ => {}
        }

        // Downloads, from Flathub's stats.
        if app.remote == "flathub" {
            let extras = self.store.update(cx, |s, cx| s.extras(&app.id, cx));
            self.extras_cells(&extras, &mut cells, t);
        }

        // Size: on disk when installed, else what Flathub says it takes.
        let installed = {
            let s = self.store.read(cx);
            s.installed_app(&s.page_key(app)).cloned()
        };
        if let Some(r) = &installed {
            match self.store.update(cx, |s, cx| s.disk_size(r, cx)) {
                Load::Ready(bytes) => cells.push(cell(
                    &emporio_core::fl!("page-strip-size-on-disk"),
                    strip_value(widgets::bytes(bytes), t.fg).into_any_element(),
                    None,
                    t,
                )),
                Load::Loading => cells.push(cell(
                    &emporio_core::fl!("page-strip-size-on-disk"),
                    widgets::skeleton("strip-size", px(80.), 20., 4., t).into_any_element(),
                    None,
                    t,
                )),
                Load::Failed(_) => {}
            }
        } else if let Some(Load::Ready(info)) = info
            && let Some(bytes) = info.download_size
        {
            cells.push(cell(
                &emporio_core::fl!("page-strip-download-size"),
                strip_value(widgets::bytes(bytes), t.fg).into_any_element(),
                info.installed_size
                    .map(|b| emporio_core::fl!("page-strip-on-disk", size = widgets::bytes(b))),
                t,
            ));
        }

        if let Some(license) = &app.license {
            let (head, rest) = license_parts(license);
            cells.push(cell(
                &emporio_core::fl!("page-strip-license"),
                strip_text(head, t.fg).into_any_element(),
                rest,
                t,
            ));
        }

        if let Some(release) = app.releases.first() {
            match (release.timestamp, release.version.is_empty()) {
                (Some(ts), has_no_version) => cells.push(cell(
                    &emporio_core::fl!("page-strip-updated"),
                    strip_value(date_long(ts), t.fg).into_any_element(),
                    (!has_no_version).then(|| {
                        emporio_core::fl!(
                            "page-strip-version-sub",
                            version = release.version.as_str()
                        )
                    }),
                    t,
                )),
                (None, false) => cells.push(cell(
                    &emporio_core::fl!("page-strip-version"),
                    strip_value(release.version.clone(), t.fg).into_any_element(),
                    None,
                    t,
                )),
                (None, true) => {}
            }
        }
        // The age rating arrives with the other Flathub figures; keep it last.
        if let Some(age) = self.age_cell(app, cx, t) {
            cells.push(age);
        }
        // ODRS's rating, which arrives last of all.
        cells.extend(self.rating_cell(app, cx, t));
        if cells.is_empty() {
            return None;
        }

        let strip = match class {
            WidthClass::Expanded => div()
                .flex()
                .border_t_1()
                .border_b_1()
                .border_color(t.border)
                .children(cells.into_iter().enumerate().map(|(i, c)| {
                    // Sized by content: equal shares cut "Potentially unsafe" to an ellipsis.
                    let c = c
                        .flex_auto()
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
            WidthClass::Medium => div()
                .id("meta-strip")
                .flex()
                .overflow_x_scroll()
                .border_t_1()
                .border_b_1()
                .border_color(t.border)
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
            WidthClass::Compact => div()
                .flex()
                .flex_wrap()
                .border_t_1()
                .border_b_1()
                .border_color(t.border)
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
        };
        Some(strip)
    }

    /// Downloads, and the loading placeholder of both Flathub-only cells.
    fn extras_cells(&self, extras: &Load<Arc<Extras>>, cells: &mut Vec<gpui::Div>, t: &Theme) {
        match extras {
            Load::Loading => cells.push(cell(
                &emporio_core::fl!("page-strip-downloads"),
                widgets::skeleton("strip-downloads", px(70.), 20., 4., t).into_any_element(),
                None,
                t,
            )),
            Load::Ready(extras) => {
                if let Some(n) = extras.installs {
                    cells.push(cell(
                        &emporio_core::fl!("page-strip-downloads"),
                        strip_value(short_count(n), t.fg).into_any_element(),
                        Some(emporio_core::fl!("page-strip-all-time")),
                        t,
                    ));
                }
            }
            Load::Failed(_) => {}
        }
    }

    /// The age the entry's own `<content_rating>` asks for, else Flathub's figure for an app
    /// of Flathub whose entry carries none.
    fn age_cell(&mut self, app: &App, cx: &mut Context<Self>, t: &Theme) -> Option<gpui::Div> {
        let age = match &app.age_rating {
            Some(age) => age.clone(),
            None if app.remote == "flathub" => {
                let Load::Ready(extras) = self.store.update(cx, |s, cx| s.extras(&app.id, cx))
                else {
                    return None;
                };
                extras.age.clone()?
            }
            None => return None,
        };
        let sub = emporio_core::fl!("page-strip-flags", count = (age.flags as u64));
        Some(cell(
            &emporio_core::fl!("page-strip-age"),
            strip_value(format!("{}+", age.minimum_age), t.fg).into_any_element(),
            Some(sub),
            t,
        ))
    }

    // Screenshots

    fn carousel(
        &mut self,
        app: &Arc<App>,
        window: &Window,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let n = app.screenshots.len();
        let height = if class == WidthClass::Compact {
            220.
        } else {
            metric::H_SHOT
        };
        let slide_max = self.content_width(window, class).min(metric::MEASURE);
        let lead = lead_shot(&self.shots, n);

        // Scrolled by the wheel, the touchpad, the arrows and Left and Right; a click opens
        // the slide full size.
        let mut track = div()
            .id("shots")
            .flex()
            .gap_4()
            .h(px(height))
            .overflow_x_scroll()
            // Only sideways swipes: the wheel keeps scrolling the page.
            .restrict_scroll_to_axis()
            .track_scroll(&self.shots);
        for (ix, shot) in app.screenshots.iter().enumerate() {
            // Loaded once near the view: the slides seen so far and the next two.
            let path = (ix <= lead + 2)
                .then(|| self.store.update(cx, |s, cx| s.image(&shot.full, cx)))
                .flatten();
            let group = SharedString::from(format!("shot-{ix}"));
            let caption = shot.caption.clone().map(|caption| {
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .px_3()
                    .py_2()
                    .bg(t.media_ctrl)
                    .text_color(t.media_ctrl_fg)
                    .text_size(text::XS)
                    .truncate()
                    .opacity(0.)
                    .group_hover(group.clone(), |s| s.opacity(1.))
                    .child(caption)
            });
            let slide = div()
                .id(("shot", ix))
                .group(group)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .h(px(height))
                .max_w(px(slide_max))
                .rounded(px(metric::RADIUS_LG))
                .overflow_hidden()
                .bg(t.art)
                .cursor_pointer()
                .child(match path {
                    Some(path) => img(path)
                        .h(px(height))
                        .max_w(px(slide_max))
                        .object_fit(ObjectFit::Contain)
                        .into_any_element(),
                    None => div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px((height * 16. / 9.).min(slide_max)))
                        .h(px(height))
                        .child(widgets::icon("image", 48., t.art_fg))
                        .into_any_element(),
                })
                .children(caption);
            track = track.child(
                widgets::with_tooltip(
                    widgets::focusable(slide, t),
                    emporio_core::fl!("page-shot-open"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.zoom = Some(ix);
                    cx.notify();
                })),
            );
        }

        // Each arrow while there is more that way; they float over the slides, so nothing
        // moves when one goes.
        let (prev, next) = strip_ends(&self.shots, n);
        let arrow = |id: &'static str, icon: &'static str, label: String, delta: isize| {
            media_button(id, icon, label, 36., t)
                .absolute()
                .top(px(height / 2. - 18.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if strip_step(&this.shots, n, delta) {
                        cx.notify();
                    }
                }))
        };
        div()
            .relative()
            .w_full()
            .child(track)
            .when(prev, |stage| {
                stage.child(
                    arrow(
                        "shot-prev",
                        "chevron-left",
                        emporio_core::fl!("page-shot-prev"),
                        -1,
                    )
                    .left(px(12.)),
                )
            })
            .when(next, |stage| {
                stage.child(
                    arrow(
                        "shot-next",
                        "chevron-right",
                        emporio_core::fl!("page-shot-next"),
                        1,
                    )
                    .right(px(12.)),
                )
            })
            .into_any_element()
    }

    /// The screenshot viewer: the one picked in the strip as large as the window allows, its
    /// caption, and the way to the others. A click beside it or Escape closes it.
    fn shot_viewer(
        &mut self,
        app: &Arc<App>,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let n = app.screenshots.len();
        let cur = self.zoom?.min(n.checked_sub(1)?);
        let shot = &app.screenshots[cur];
        let path = self.store.update(cx, |s, cx| s.image(&shot.full, cx));
        let size = window.viewport_size();
        // Room for the arrows at the sides, the close button above and the caption below.
        let max_w = (f32::from(size.width) - 2. * (VIEWER_ARROW + 32.)).max(120.);
        let max_h = (f32::from(size.height) - 128.).max(120.);
        let picture = match path {
            Some(path) => img(path)
                .max_w(px(max_w))
                .max_h(px(max_h))
                .object_fit(ObjectFit::Contain)
                .rounded(px(metric::RADIUS_LG))
                .into_any_element(),
            None => div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(max_w.min(640.)))
                .h(px(max_h.min(360.)))
                .rounded(px(metric::RADIUS_LG))
                .bg(t.art)
                .child(widgets::icon("image", 48., t.art_fg))
                .into_any_element(),
        };
        let step = |id: &'static str, icon: &'static str, label: String, to: usize| {
            media_button(id, icon, label, VIEWER_ARROW, t)
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.zoom = Some(to);
                    cx.notify();
                }))
        };
        // A missing arrow keeps its place, so that the picture stays put.
        let gap = || div().flex_none().size(px(VIEWER_ARROW));
        let prev = match cur.checked_sub(1) {
            Some(to) => step(
                "viewer-prev",
                "chevron-left",
                emporio_core::fl!("page-shot-prev"),
                to,
            )
            .into_any_element(),
            None => gap().into_any_element(),
        };
        let next = if cur + 1 < n {
            step(
                "viewer-next",
                "chevron-right",
                emporio_core::fl!("page-shot-next"),
                cur + 1,
            )
            .into_any_element()
        } else {
            gap().into_any_element()
        };
        let close = media_button(
            "viewer-close",
            "close",
            emporio_core::fl!("page-shot-close"),
            VIEWER_ARROW,
            t,
        )
        .absolute()
        .top_4()
        .right_4()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|this, _, _, cx| {
            this.zoom = None;
            cx.notify();
        }));
        let footer = div()
            .flex()
            .items_center()
            .justify_center()
            .gap_4()
            .max_w(px(max_w))
            .text_size(text::SM)
            .text_color(t.media_ctrl_fg)
            .children(
                shot.caption
                    .clone()
                    .map(|caption| div().min_w_0().truncate().child(caption)),
            )
            .child(
                div()
                    .flex_none()
                    .mono()
                    .opacity(0.7)
                    .child(format!("{} / {n}", cur + 1)),
            );
        let viewer = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(prev)
                    .child(
                        div()
                            .id("viewer-picture")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(picture),
                    )
                    .child(next),
            )
            .child(footer);
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    widgets::dialog_scrim("viewer-scrim", window, t)
                        .relative()
                        .bg(t.media_ctrl)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.zoom = None;
                                cx.notify();
                            }),
                        )
                        .child(viewer)
                        .child(close),
                ),
            )
            .priority(3)
            .into_any_element(),
        )
    }

    // Left column

    fn about(&mut self, app: &Arc<App>, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("about:{}", app.id);
        let all = self.store.read(cx).details.is_open(&key);
        let long = app.description.len() > ABOUT_SHOWN;
        let shown = if all || !long {
            &app.description[..]
        } else {
            &app.description[..ABOUT_SHOWN]
        };
        let mut body = div().flex().flex_col().gap_2().child(blocks(shown, t));
        if long {
            body = body.child(self.expander(
                "about-toggle",
                &if all {
                    emporio_core::fl!("page-show-less")
                } else {
                    emporio_core::fl!("page-show-more")
                },
                if all { "chevron-up" } else { "chevron-down" },
                key,
                t,
                cx,
            ));
        }
        self.block(&emporio_core::fl!("page-about"), body, t)
            .into_any_element()
    }

    /// A ghost button with a trailing chevron that flips the section flag `key`.
    fn expander(
        &self,
        id: &'static str,
        label: &str,
        icon: &'static str,
        key: String,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = t.surface_2;
        div()
            .flex()
            .child(
                widgets::focusable(
                    div()
                        .id(id)
                        .flex()
                        .items_center()
                        .gap_1()
                        .h(px(metric::H_CONTROL_SM))
                        .px_2()
                        .rounded(px(metric::RADIUS_SM))
                        .text_size(text::SM)
                        .font_weight(weight::MEDIUM)
                        .text_color(t.fg_2)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(label.to_string())
                        .child(widgets::icon(icon, 14., t.muted)),
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let open = this.store.read(cx).details.is_open(&key);
                    this.set_flag(&key, !open, cx);
                })),
            )
            .into_any_element()
    }

    fn whats_new(&mut self, app: &Arc<App>, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("releases:{}", app.id);
        let all = self.store.read(cx).details.is_open(&key);
        let count = if all { app.releases.len() } else { 1 };
        let releases =
            div()
                .flex()
                .flex_col()
                .gap_4()
                .children(app.releases.iter().take(count).map(|r| {
                    let mut head = div().flex().items_baseline().gap_3().child(
                        div()
                            .mono()
                            .text_size(text::BASE)
                            .font_weight(weight::STRONG)
                            .text_color(t.fg)
                            .child(r.version.clone()),
                    );
                    if let Some(ts) = r.timestamp {
                        head = head.child(
                            div()
                                .num()
                                .text_size(text::SM)
                                .text_color(t.muted)
                                .child(date_long(ts)),
                        );
                    }
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(head)
                        .children((!r.description.is_empty()).then(|| blocks(&r.description, t)))
                }));
        let mut body = div().flex().flex_col().gap_3().child(releases);
        if app.releases.len() > 1 {
            body = body.child(self.expander(
                "releases-toggle",
                &if all {
                    emporio_core::fl!("page-latest-only")
                } else {
                    emporio_core::fl!("page-all-versions")
                },
                if all { "chevron-up" } else { "chevron-right" },
                key,
                t,
                cx,
            ));
        }
        self.block(&emporio_core::fl!("page-whats-new"), body, t)
            .into_any_element()
    }

    pub(crate) fn block(&self, title: &str, body: impl IntoElement, t: &Theme) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(widgets::section_title(title, t))
            .child(body)
    }

    // Right column

    fn details(&mut self, app: &Arc<App>, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let installed = store.installed_app(&store.page_key(app)).cloned();
        let from_file = store.bundles.contains_key(&app.id) || store.refs.contains_key(&app.id);
        let title_of = |name: &str| {
            store
                .remotes
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.title.clone())
                .unwrap_or_else(|| name.to_string())
        };
        let source = match &installed {
            Some(r) if store.origin_of(r) == Origin::File => emporio_core::fl!("page-source-file"),
            Some(r) => format!("{} · {}", title_of(&r.origin), r.branch),
            None if from_file => emporio_core::fl!("page-source-file"),
            None if app.system => emporio_core::fl!("sysapps-source"),
            None => format!("{} · {}", title_of(&app.remote), app.branch()),
        };
        let scope = match &installed {
            Some(r) => Some(r.scope),
            None if from_file => Some(Scope::User),
            None => store.install_target(app).map(|(scope, _)| scope),
        };

        let mut rows: Vec<(String, AnyElement)> = Vec::new();
        let plain = |s: String| div().min_w_0().truncate().child(s).into_any_element();
        let mono = |s: String| {
            div()
                .min_w_0()
                .truncate()
                .mono()
                .text_size(text::XS)
                .child(s)
                .into_any_element()
        };
        if let Some(dev) = &app.developer {
            rows.push((
                emporio_core::fl!("page-detail-developer"),
                plain(dev.clone()),
            ));
        }
        if let Some(version) = app
            .releases
            .first()
            .map(|r| r.version.clone())
            .filter(|v| !v.is_empty())
        {
            rows.push((emporio_core::fl!("page-detail-version"), mono(version)));
        }
        if let Some(license) = &app.license {
            rows.push((
                emporio_core::fl!("page-detail-license"),
                plain(license.clone()),
            ));
        }
        rows.push((emporio_core::fl!("page-detail-source"), plain(source)));
        if let Some(scope) = scope {
            rows.push((
                emporio_core::fl!("page-detail-installation"),
                plain(scope_label(scope).to_string()),
            ));
        }
        if let Some(runtime) = &app.runtime {
            rows.push((
                emporio_core::fl!("page-detail-runtime"),
                mono(runtime.clone()),
            ));
        }
        if let Some(bundle) = &app.bundle {
            rows.push((emporio_core::fl!("page-detail-ref"), mono(bundle.clone())));
        }
        let copied = store.details.is_open(&format!("copied:{}:detail", app.id));
        let (copy_id, flash) = (app.id.clone(), format!("copied:{}:detail", app.id));
        let hover = t.surface_3;
        let id_value = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(mono(app.id.clone()))
            .child(widgets::with_tooltip(
                widgets::focusable(
                    div()
                        .id("copy-id")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(24.))
                        .rounded(px(metric::RADIUS_XS))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(widgets::icon(
                            if copied { "check" } else { "copy" },
                            14.,
                            if copied { t.success } else { t.muted },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_id.clone()));
                            this.flash(flash.clone(), cx);
                        })),
                    t,
                ),
                emporio_core::fl!("page-menu-copy-id"),
            ))
            .into_any_element();
        rows.push((emporio_core::fl!("page-detail-app-id"), id_value));

        div()
            .flex()
            .flex_col()
            .px_4()
            .py_1()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(i, (label, value))| kv(label, value, i == 0, t)),
            )
            .into_any_element()
    }

    fn links(&mut self, app: &Arc<App>, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover = t.surface_2;
        div()
            .flex()
            .flex_col()
            .px_1()
            .py_1()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .children(app.urls.iter().enumerate().map(|(ix, (kind, url))| {
                let target = url.clone();
                let row = widgets::focusable(
                    div()
                        .id(("url", ix))
                        .flex()
                        .items_center()
                        .gap_3()
                        .h(px(38.))
                        .px_3()
                        .rounded(px(metric::RADIUS_SM))
                        .text_size(text::SM)
                        .text_color(t.fg)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(div().flex_1().min_w_0().truncate().child(url_label(*kind)))
                        .child(widgets::icon("external", 14., t.muted))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            crate::markdown::open_external(&target, cx)
                        })),
                    t,
                );
                widgets::with_tooltip(row, url.clone())
            }))
            .into_any_element()
    }
}
