//! The design system's building blocks, shared by every page: the tag, buttons, badges,
//! chips, segmented control, switch, banner, skeletons, empty state, section header, field
//! frame, icons and tooltips. Colours come from [`Theme`], sizes from [`metric`].

use std::{path::PathBuf, rc::Rc, time::Duration};

use gpui::{
    Animation, AnimationExt, AnyElement, App, AppContext, Div, ElementId, FontWeight,
    HighlightStyle, InteractiveElement, IntoElement, Length, ObjectFit, ParentElement, Rems,
    Render, Rgba, SharedString, Stateful, StatefulInteractiveElement, Styled, StyledImage,
    StyledText, Window, div, img, linear_color_stop, linear_gradient, px, relative, svg,
};

use crate::theme::{FiguresExt, Theme, clear, metric, text, ui_font, weight};

/// Shown on every action while the `flatpak` binary is missing.
pub fn no_flatpak() -> String {
    emporio_core::fl!("shell-no-flatpak")
}

/// `c` with its alpha replaced.
pub fn alpha(mut c: Rgba, a: f32) -> Rgba {
    c.a = a;
    c
}

struct Tip {
    text: SharedString,
    keys: Option<SharedString>,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx);
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py(px(5.))
            .rounded(px(metric::RADIUS_SM))
            .bg(t.surface_2)
            .shadow(t.shadow_pop.to_vec())
            .font_family(ui_font())
            .text_color(t.fg)
            .text_size(text::XS)
            .child(self.text.clone())
            .children(self.keys.clone().map(|k| kbd(k, &t)))
    }
}

/// Attaches a plain-text tooltip.
pub fn with_tooltip(el: Stateful<Div>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text: SharedString = text.into();
    el.tooltip(move |_, cx: &mut App| {
        cx.new(|_| Tip {
            text: text.clone(),
            keys: None,
        })
        .into()
    })
}

/// A tooltip that also shows the shortcut as a key cap, e.g. `Ctrl O`.
pub fn with_shortcut(
    el: Stateful<Div>,
    text: impl Into<SharedString>,
    keys: &'static str,
) -> Stateful<Div> {
    let text: SharedString = text.into();
    el.tooltip(move |_, cx: &mut App| {
        cx.new(|_| Tip {
            text: text.clone(),
            keys: Some(keys.into()),
        })
        .into()
    })
}

/// A tinted SVG from `assets/icons`.
pub fn icon(name: &'static str, size: f32, color: Rgba) -> impl IntoElement {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(size))
        .flex_none()
        .text_color(color)
}

/// Keyboard focus ring (2 px gap, 2 px `accent_fg`), shown only after keyboard navigation.
pub fn focusable(el: Stateful<Div>, t: &Theme) -> Stateful<Div> {
    let ring = t.focus_ring.to_vec();
    el.focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.shadow(ring))
}

/// A semantic state colour pair, always shown with an icon and a word.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Success,
    Warn,
    Danger,
    Info,
}

impl Tone {
    pub fn color(self, t: &Theme) -> Rgba {
        match self {
            Self::Neutral => t.muted,
            Self::Success => t.success,
            Self::Warn => t.warn,
            Self::Danger => t.danger,
            Self::Info => t.info,
        }
    }

    pub fn tint(self, t: &Theme) -> Rgba {
        match self {
            Self::Neutral => t.surface_3,
            Self::Success => t.success_tint,
            Self::Warn => t.warn_tint,
            Self::Danger => t.danger_tint,
            Self::Info => t.info_tint,
        }
    }

    /// The icon that goes with the tone in banners.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Neutral | Self::Info => "info",
            Self::Success => "check",
            Self::Warn => "warning",
            Self::Danger => "shield-alert",
        }
    }
}

// ───────────────────────────── the tag ─────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TagSize {
    /// 24 high: rows, card footers.
    Sm,
    /// 32 high: "Update all", compact app page, dialogs.
    Md,
    /// 40 high: app-page header, hero.
    Lg,
    /// 40 high, 208 wide: Activity running rows.
    Xl,
}

impl TagSize {
    fn h(self) -> f32 {
        match self {
            Self::Sm => metric::TAG_H_SM,
            Self::Md => metric::TAG_H_MD,
            Self::Lg | Self::Xl => metric::TAG_H_LG,
        }
    }

    fn min_w(self) -> f32 {
        match self {
            Self::Sm => metric::TAG_W_SM,
            Self::Md => metric::TAG_W_MD,
            Self::Lg => metric::TAG_W_LG,
            Self::Xl => metric::TAG_W_XL,
        }
    }

    fn hole(self) -> f32 {
        match self {
            Self::Sm => metric::TAG_HOLE_SM,
            Self::Md => metric::TAG_HOLE_MD,
            Self::Lg | Self::Xl => metric::TAG_HOLE_LG,
        }
    }

    fn radius(self) -> f32 {
        match self {
            Self::Sm => metric::RADIUS_SM,
            _ => metric::RADIUS_TAG,
        }
    }

    fn font(self) -> Rems {
        match self {
            Self::Sm => text::XS,
            _ => text::BASE,
        }
    }

    fn icon(self) -> f32 {
        match self {
            Self::Sm => 12.,
            _ => 13.,
        }
    }

    /// Fixed width while a job runs: the label only changes its digits.
    fn ink_width(self, removing: bool) -> f32 {
        match (self, removing) {
            (Self::Sm, false) => 64.,
            (Self::Md, false) => 88.,
            (Self::Lg, false) => 168.,
            (Self::Sm, true) => 96.,
            (Self::Md, true) => 112.,
            (Self::Lg, true) => 128.,
            (Self::Xl, _) => metric::TAG_W_XL,
        }
    }
}

/// What an app is, on this machine. When several things are true the order is
/// Failed > Installing / Removing > Queued > Update > Open > Get;
/// [`crate::store::Store::tag_state`] applies it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TagState {
    /// Not installed; `solid` is the one primary tag of a view.
    Get {
        solid: bool,
    },
    /// Painted like `Get`, labelled "Install" (installing from a file).
    Install {
        solid: bool,
    },
    Open,
    Update {
        solid: bool,
    },
    /// Painted like `Update`, labelled "Restart" (the OS update is installed, not running).
    Restart {
        solid: bool,
    },
    /// Painted like a quiet `Get`, labelled "Repair" (an installed OS version lost a file).
    Repair,
    /// Painted like `Repair`, labelled "Retry download" (an OS download was interrupted).
    Retry,
    /// The ink fills the tag to `percent`.
    Installing {
        percent: u8,
        updating: bool,
    },
    /// Neutral ink; there is no percentage, so it sits at 40%.
    Removing,
    /// Behind other jobs; `position` is 1-based, shown on the xl tag.
    Queued {
        position: Option<usize>,
    },
    Failed,
}

impl TagState {
    /// Short forms at `Sm`, long forms above; never more than three words.
    pub fn label(self, size: TagSize) -> String {
        match self {
            Self::Get { .. } => emporio_core::fl!("shell-tag-get"),
            Self::Install { .. } => emporio_core::fl!("shell-tag-install"),
            Self::Open => emporio_core::fl!("shell-tag-open"),
            Self::Update { .. } => emporio_core::fl!("shell-tag-update"),
            Self::Restart { .. } => emporio_core::fl!("os-tag-restart"),
            Self::Repair => emporio_core::fl!("os-tag-repair"),
            Self::Retry => emporio_core::fl!("os-tag-retry"),
            Self::Installing { percent, updating } => {
                if matches!(size, TagSize::Sm | TagSize::Md) {
                    format!("{percent}%")
                } else if updating {
                    emporio_core::fl!("shell-tag-updating", percent = percent)
                } else {
                    emporio_core::fl!("shell-tag-installing", percent = percent)
                }
            }
            Self::Removing => emporio_core::fl!("shell-tag-removing"),
            Self::Queued { position } => match position {
                Some(n) if size == TagSize::Xl => {
                    emporio_core::fl!("shell-tag-queued-position", position = n)
                }
                _ => emporio_core::fl!("shell-tag-queued"),
            },
            Self::Failed => emporio_core::fl!("shell-tag-retry"),
        }
    }

    fn icon(self) -> Option<&'static str> {
        match self {
            Self::Queued { .. } => Some("clock"),
            Self::Failed => Some("refresh"),
            _ => None,
        }
    }
}

/// The tag: a rounded rectangle with a punched hole whose colour is `behind` (the surface it
/// sits on). The caller attaches `on_click` and, where it helps, a tooltip. With `disabled`
/// set (no flatpak, no permission) the label stays but fill and accent drop, and the
/// reason is the tooltip. A running tag ignores `disabled`.
pub fn tag(
    id: impl Into<ElementId>,
    state: TagState,
    size: TagSize,
    behind: Rgba,
    disabled: Option<SharedString>,
    t: &Theme,
) -> Stateful<Div> {
    let (h, hole, radius) = (size.h(), size.hole(), size.radius());
    let label = state.label(size);
    // The label is centred in the area right of the hole.
    let lead = h / 2. + hole / 2. + 4.;
    let hole_dot = div()
        .absolute()
        .left(px(h / 2. - hole / 2.))
        .top(px(h / 2. - hole / 2.))
        .size(px(hole))
        .rounded_full()
        .bg(behind);

    let ink = match state {
        TagState::Installing { percent, .. } => Some((
            f32::from(percent.min(100)) / 100.,
            t.accent,
            t.accent_on,
            false,
        )),
        TagState::Removing => Some((0.4, t.fg_2, t.bg, true)),
        _ => None,
    };
    if let Some((fraction, ink, on_ink, removing)) = ink {
        let w = size.ink_width(removing);
        let layer = |color: Rgba| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(w))
                .h(px(h))
                .flex()
                .items_center()
                .justify_center()
                .pl(px(lead))
                .pr(px(8.))
                .text_color(color)
                .text_size(size.font())
                .font_weight(weight::STRONG)
                .whitespace_nowrap()
                .num()
                .child(label.clone())
        };
        let outer = div()
            .id(id)
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .rounded(px(radius))
            .overflow_hidden()
            .bg(t.surface_3)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(relative(fraction))
                    .bg(ink),
            )
            .child(layer(t.fg))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(relative(fraction))
                    .overflow_hidden()
                    .child(layer(on_ink)),
            )
            .child(hole_dot);
        return outer;
    }

    // fill, edge, dashed, text, weight, hover fill, pressed fill
    let (fill, edge, dashed, fg, wt, hover, pressed) = match state {
        TagState::Get { solid: true } | TagState::Install { solid: true } => (
            t.accent,
            clear(),
            false,
            t.accent_on,
            weight::STRONG,
            t.accent_hover,
            t.accent_hover,
        ),
        TagState::Get { solid: false }
        | TagState::Install { solid: false }
        | TagState::Repair
        | TagState::Retry => (
            t.surface_3,
            clear(),
            false,
            t.fg,
            weight::STRONG,
            t.surface_2,
            t.surface,
        ),
        TagState::Open => (
            clear(),
            t.border_strong,
            false,
            t.fg_2,
            weight::MEDIUM,
            t.surface_2,
            t.surface_3,
        ),
        TagState::Update { solid: true } | TagState::Restart { solid: true } => (
            t.accent,
            clear(),
            false,
            t.accent_on,
            weight::STRONG,
            t.accent_hover,
            t.accent_hover,
        ),
        TagState::Update { solid: false } | TagState::Restart { solid: false } => (
            t.accent_tint,
            t.accent,
            false,
            t.accent_fg,
            weight::STRONG,
            t.accent_tint_2,
            t.accent_tint,
        ),
        TagState::Queued { .. } => (
            clear(),
            t.control_edge,
            true,
            t.muted,
            weight::MEDIUM,
            t.surface_2,
            t.surface_3,
        ),
        TagState::Failed => (
            t.danger_tint,
            t.danger,
            false,
            t.danger,
            weight::STRONG,
            alpha(t.danger, 0.25),
            t.danger_tint,
        ),
        TagState::Installing { .. } | TagState::Removing => unreachable!("handled above"),
    };
    let disabled_now = disabled.is_some();
    let (fill, edge, dashed, fg, wt) = if disabled_now {
        (clear(), t.border, false, t.meta, weight::MEDIUM)
    } else {
        (fill, edge, dashed, fg, wt)
    };
    let mut el = div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .h(px(h))
        .min_w(px(size.min_w()))
        .pl(px(lead))
        .pr(px(if size == TagSize::Sm { 8. } else { 12. }))
        .rounded(px(radius))
        .border_1()
        .border_color(edge)
        .bg(fill)
        .text_color(fg)
        .text_size(size.font())
        .font_weight(wt)
        .whitespace_nowrap()
        .num();
    if dashed {
        el = el.border_dashed();
    }
    if let Some(name) = state.icon() {
        el = el.child(icon(name, size.icon(), fg));
    }
    let el = el.child(label).child(hole_dot);
    match disabled {
        Some(reason) => with_tooltip(el, reason),
        None => focusable(
            el.cursor_pointer()
                .hover(move |s| s.bg(hover))
                .active(move |s| s.bg(pressed)),
            t,
        ),
    }
}

// ───────────────────────────── buttons ─────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Accent fill; at most one per view and never next to a solid tag.
    Primary,
    /// Surface fill with a strong edge.
    Default,
    /// No fill.
    Ghost,
    /// Default look with danger text; solid danger only in its confirm dialog.
    Danger,
}

/// A 32 px button. With `disabled` set it shows the reason as a tooltip and ignores clicks;
/// otherwise the caller attaches `on_click`.
pub fn button(
    id: impl Into<ElementId>,
    label: &str,
    kind: Kind,
    disabled: Option<SharedString>,
    t: &Theme,
) -> Stateful<Div> {
    let (fill, edge, fg, hover, pressed) = match kind {
        Kind::Primary => (
            t.accent,
            clear(),
            t.accent_on,
            t.accent_hover,
            t.accent_hover,
        ),
        Kind::Default => (t.surface, t.border_strong, t.fg, t.surface_2, t.surface_3),
        Kind::Ghost => (clear(), clear(), t.fg_2, t.surface_2, t.surface_3),
        Kind::Danger => (
            t.surface,
            t.border_strong,
            t.danger,
            t.surface_2,
            t.surface_3,
        ),
    };
    let el = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(metric::H_CONTROL))
        .px(px(14.))
        .rounded(px(metric::RADIUS_SM))
        .border_1()
        .whitespace_nowrap()
        .text_size(text::SM)
        .font_weight(weight::STRONG)
        .child(label.to_string());
    match disabled {
        Some(reason) => with_tooltip(
            el.border_color(if kind == Kind::Ghost {
                clear()
            } else {
                t.border
            })
            .text_color(t.meta),
            reason,
        ),
        None => focusable(
            el.border_color(edge)
                .bg(fill)
                .text_color(fg)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .active(move |s| s.bg(pressed)),
            t,
        ),
    }
}

/// A 32 px icon button with a tooltip; `keys` is the shortcut shown in it.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: &'static str,
    tip: &str,
    keys: Option<&'static str>,
    t: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (t.surface_2, t.surface_3);
    let el = focusable(
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(metric::H_CONTROL))
            .rounded(px(metric::RADIUS_SM))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
            .child(icon(name, 16., t.muted)),
        t,
    );
    match keys {
        Some(keys) => with_shortcut(el, tip.to_string(), keys),
        None => with_tooltip(el, tip.to_string()),
    }
}

/// [`icon_button`] with nothing to do now, as Forward before Back was used: dimmed, out of
/// the Tab order and deaf to clicks, but in its place, so that what follows stays put.
pub fn icon_button_disabled(
    id: impl Into<ElementId>,
    name: &'static str,
    tip: &str,
    keys: Option<&'static str>,
    t: &Theme,
) -> Stateful<Div> {
    let el = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(metric::H_CONTROL))
        .opacity(0.4)
        .child(icon(name, 16., t.muted));
    match keys {
        Some(keys) => with_shortcut(el, tip.to_string(), keys),
        None => with_tooltip(el, tip.to_string()),
    }
}

// ───────────────────────── badges, kbd, chips ─────────────────────────

/// A key cap such as `Ctrl F`.
pub fn kbd(label: impl Into<SharedString>, t: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(18.))
        .px(px(5.))
        .rounded(px(metric::RADIUS_XS))
        .bg(t.surface_2)
        .border_1()
        .border_color(t.control_edge)
        .text_color(t.muted)
        .text_size(text::MICRO)
        .mono()
        .font_weight(weight::MEDIUM)
        .child(label.into())
}

/// A neutral count (Installed, Updates, Activity), never accent.
pub fn badge(n: usize, t: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(20.))
        .h(px(18.))
        .px(px(6.))
        .rounded_full()
        .bg(t.surface_3)
        .text_color(t.fg_2)
        .text_size(text::MICRO)
        .mono()
        .font_weight(weight::MEDIUM)
        .child(n.to_string())
}

/// A state badge: tint fill, state colour, optional icon and a word ("From file").
pub fn status_badge(
    icon_name: Option<&'static str>,
    label: &str,
    tone: Tone,
    t: &Theme,
) -> impl IntoElement {
    let color = tone.color(t);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(18.))
        .px(px(6.))
        .rounded(px(metric::RADIUS_XS))
        .bg(tone.tint(t))
        .text_color(color)
        .text_size(text::MICRO)
        .font_weight(weight::MEDIUM)
        .whitespace_nowrap()
        .children(icon_name.map(|n| icon(n, 11., color)))
        .child(label.to_string())
}

/// A filter chip: 28 high, selected is accent-tinted. The caller attaches `on_click`.
pub fn chip(
    id: impl Into<ElementId>,
    label: &str,
    count: Option<usize>,
    selected: bool,
    t: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (t.surface_2, t.surface_3);
    let mut el = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(metric::H_CONTROL_SM))
        .px_3()
        .rounded_full()
        .border_1()
        .border_color(if selected { t.accent } else { t.control_edge })
        .bg(if selected { t.accent_tint } else { t.surface })
        .text_size(text::SM)
        .font_weight(weight::MEDIUM)
        .text_color(if selected { t.accent_fg } else { t.fg_2 })
        .whitespace_nowrap()
        .cursor_pointer()
        .child(label.to_string());
    if !selected {
        el = el
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed));
    }
    if let Some(n) = count {
        el = el.child(
            div()
                .text_size(text::XS)
                .text_color(if selected { t.accent_fg } else { t.muted })
                .num()
                .child(n.to_string()),
        );
    }
    focusable(el, t)
}

/// A segmented control (Apps | Runtimes): `on_select` gets the index of the clicked option.
pub fn segmented(
    id: &'static str,
    options: &[&str],
    selected: usize,
    t: &Theme,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let on_select = Rc::new(on_select);
    let (hover, track) = (t.surface_2, t.surface);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .h(px(metric::H_CONTROL))
        .rounded(px(metric::RADIUS_SM))
        .bg(track)
        .border_1()
        .border_color(t.border)
        .children(options.iter().enumerate().map(|(ix, label)| {
            let on = ix == selected;
            let on_select = on_select.clone();
            let seg = div()
                .id((id, ix))
                .flex()
                .items_center()
                .h_full()
                .px_3()
                .rounded(px(metric::RADIUS_XS))
                .text_size(text::SM)
                .cursor_pointer()
                .whitespace_nowrap()
                .on_click(move |_, window, cx| on_select(ix, window, cx))
                .child(label.to_string());
            let seg = if on {
                seg.bg(t.surface_3)
                    .text_color(t.fg)
                    .font_weight(weight::STRONG)
            } else {
                seg.text_color(t.muted)
                    .font_weight(weight::MEDIUM)
                    .hover(move |s| s.bg(hover))
            };
            focusable(seg, t)
        }))
}

// ───────────────────────── switch, checkbox, progress ─────────────────────────

/// A 28×16 switch; the caller attaches `on_click`.
pub fn switch(id: impl Into<ElementId>, on: bool, t: &Theme) -> Stateful<Div> {
    let track = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(28.))
        .h(px(16.))
        .p(px(1.))
        .rounded_full()
        .border_1()
        .border_color(if on { t.accent } else { t.control_edge })
        .bg(if on { t.accent } else { t.surface_3 })
        .cursor_pointer();
    let track = if on { track.justify_end() } else { track };
    focusable(
        track.child(
            div()
                .size(px(12.))
                .rounded_full()
                .bg(if on { t.accent_on } else { t.muted }),
        ),
        t,
    )
}

/// The scrim a dialog sits on: covers the window and centers its child. Sized to the
/// viewport, since a dialog centered in a larger box would land off screen. The caller adds
/// the click that closes it and the dialog, and anchors it at the window's origin.
pub fn dialog_scrim(id: impl Into<ElementId>, window: &Window, t: &Theme) -> Stateful<Div> {
    let size = window.viewport_size();
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .w(size.width)
        .h(size.height)
        .bg(t.overlay)
        .occlude()
}

// ───────────────────────── banner, empty state, headers ─────────────────────────

/// A banner: state tint, icon, a bold lead sentence plus one explanatory sentence, and the
/// actions on the right. One at a time, directly under the top bar. `pad` is the page padding.
pub fn banner(
    tone: Tone,
    lead: &str,
    body: &str,
    actions: Vec<AnyElement>,
    pad: f32,
    t: &Theme,
) -> Div {
    let color = tone.color(t);
    let full = if body.is_empty() {
        lead.to_string()
    } else {
        format!("{lead} {body}")
    };
    let bold = HighlightStyle {
        color: Some(t.fg.into()),
        font_weight: Some(weight::STRONG),
        ..Default::default()
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_3()
        .min_h(px(48.))
        .px(px(pad))
        .py_2()
        .bg(tone.tint(t))
        .border_b_1()
        .border_color(t.border_soft)
        .text_size(text::BASE)
        .text_color(t.fg_2)
        .child(icon(tone.icon(), 20., color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(StyledText::new(full).with_highlights([(0..lead.len(), bold)])),
        )
        .children(actions)
}

/// What is empty and what to do about it: a 64 px outline icon, a sentence, a hint, an action.
pub fn empty_state(
    icon_name: &'static str,
    title: &str,
    hint: &str,
    action: Option<AnyElement>,
    t: &Theme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_3()
        .py(px(metric::ICON_LG))
        .px_4()
        .text_center()
        .child(icon(icon_name, 64., t.meta))
        .child(
            div()
                .text_size(text::LG)
                .font_weight(weight::STRONG)
                .text_color(t.fg)
                .child(title.to_string()),
        )
        .children((!hint.is_empty()).then(|| {
            div()
                .max_w(px(metric::MEASURE))
                .text_size(text::BASE)
                .text_color(t.muted)
                .child(hint.to_string())
        }))
        .children(action.map(|a| div().pt_2().child(a)))
}

/// A shelf title (20/600) with an optional trailing element such as [`see_all`].
pub fn section_header(title: &str, trailing: Option<AnyElement>, t: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_3()
        .h(px(metric::H_CONTROL))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(section_title(title, t)),
        )
        .children(trailing)
}

/// "2 sources" for an app that several remotes, branches or installations offer; nothing for
/// one, which is the usual case and needs no note.
pub fn sources_hint(count: usize) -> Option<String> {
    (count > 1).then(|| emporio_core::fl!("sources-count", count = (count as u64)))
}

/// A sources hint as a small muted label. It keeps its size, so on a narrow card the text
/// beside it is what gives way.
pub fn sources_label(hint: String, t: &Theme) -> Div {
    div()
        .flex_none()
        .whitespace_nowrap()
        .text_size(text::XS)
        .text_color(t.muted)
        .child(hint)
}

/// The name line of an app card: the name (truncated when the card is narrow), the verified
/// mark, and the sources hint when the app has several.
pub fn app_title(
    name: &str,
    verified: bool,
    hint: Option<String>,
    font: FontWeight,
    t: &Theme,
) -> Div {
    let mut title = div().flex().items_center().gap(px(6.)).child(
        div()
            .min_w_0()
            .truncate()
            .text_size(text::BASE)
            .font_weight(font)
            .text_color(t.fg)
            .child(name.to_string()),
    );
    if verified {
        title = title.child(icon("verified", 14., t.muted));
    }
    title.children(hint.map(|hint| sources_label(hint, t)))
}

/// The "See all ›" ghost link of a section header; the caller attaches `on_click`.
pub fn see_all(id: impl Into<ElementId>, t: &Theme) -> Stateful<Div> {
    let hover = t.surface_2;
    focusable(
        div()
            .id(id)
            .flex()
            .flex_none()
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
            .child(emporio_core::fl!("shell-see-all"))
            .child(icon("chevron-right", 14., t.muted)),
        t,
    )
}

pub fn section_title(title: &str, t: &Theme) -> impl IntoElement {
    div()
        .text_size(text::LG)
        .font_weight(weight::STRONG)
        .text_color(t.fg)
        .child(title.to_string())
}

/// The frame of a text field: `surface` fill, `control-edge` (accent and the ring while
/// focused). Put an icon and `input::field` inside.
pub fn field_frame(focused: bool, height: f32, t: &Theme) -> Div {
    let el = div()
        .flex()
        .items_center()
        .gap_2()
        .h(px(height))
        .px_3()
        .rounded(px(metric::RADIUS_SM))
        .bg(t.surface)
        .border_1()
        .border_color(if focused { t.accent_fg } else { t.control_edge });
    if focused {
        el.shadow(t.focus_ring.to_vec())
    } else {
        el
    }
}

// ───────────────────────────── skeletons ─────────────────────────────

/// A loading block with the geometry of what it stands for; a crest of `skeleton_hi` sweeps
/// across every 1.4 s (still under reduced motion).
pub fn skeleton(
    id: impl Into<ElementId>,
    width: impl Into<Length>,
    height: f32,
    radius: f32,
    t: &Theme,
) -> Div {
    let width: Length = width.into();
    let (base, hi) = (t.skeleton, t.skeleton_hi);
    let faded = alpha(hi, 0.0);
    let crest = div()
        .absolute()
        .top_0()
        .h_full()
        .w(relative(0.5))
        .flex()
        .child(div().h_full().flex_1().bg(linear_gradient(
            90.,
            linear_color_stop(faded, 0.),
            linear_color_stop(hi, 1.),
        )))
        .child(div().h_full().flex_1().bg(linear_gradient(
            90.,
            linear_color_stop(hi, 0.),
            linear_color_stop(faded, 1.),
        )))
        .with_animation(
            id,
            Animation::new(Duration::from_millis(1400)).repeat(),
            |el, d| el.left(relative(-0.5 + 1.5 * d)),
        );
    div()
        .relative()
        .flex_none()
        .w(width)
        .h(px(height))
        .rounded(px(radius))
        .overflow_hidden()
        .bg(base)
        .child(crest)
}

/// A skeleton tag: a block of the tag's size with the hole cut in the `behind` colour.
pub fn skeleton_tag(id: impl Into<ElementId>, size: TagSize, behind: Rgba, t: &Theme) -> Div {
    let (h, hole) = (size.h(), size.hole());
    skeleton(id, px(size.min_w()), h, size.radius(), t).child(
        div()
            .absolute()
            .left(px(h / 2. - hole / 2.))
            .top(px(h / 2. - hole / 2.))
            .size(px(hole))
            .rounded_full()
            .bg(behind),
    )
}

/// A list row while loading: icon square, two text bars (60% and 35%) and a tag block.
pub fn skeleton_row(ix: usize, behind: Rgba, t: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .h(px(metric::H_ROW_APP))
        .child(skeleton(
            ("sk-icon", ix),
            px(metric::ICON_SM),
            metric::ICON_SM,
            metric::ICON_SM * metric::RADIUS_ICON,
            t,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(8.))
                .child(skeleton(("sk-name", ix), relative(0.6), 12., 4., t))
                .child(skeleton(("sk-sub", ix), relative(0.35), 10., 4., t)),
        )
        .child(skeleton_tag(("sk-tag", ix), TagSize::Sm, behind, t))
}

// ───────────────────────────── icons and avatars ─────────────────────────────

/// An app icon: the image when `path` is known, else the flat `art` placeholder with a glyph.
pub fn app_icon(path: Option<PathBuf>, _name: &str, size: f32, t: &Theme) -> AnyElement {
    let tile = div()
        .size(px(size))
        .flex_none()
        .rounded(px(size * metric::RADIUS_ICON))
        .overflow_hidden();
    match path {
        Some(path) => tile
            .child(img(path).size_full().object_fit(ObjectFit::Contain))
            .into_any_element(),
        None => tile
            .bg(t.art)
            .flex()
            .items_center()
            .justify_center()
            .child(icon("package", size * 0.5, t.art_fg))
            .into_any_element(),
    }
}

/// A round user picture: the image when `path` is known, else the initial of `name`.
pub fn avatar(path: Option<PathBuf>, name: &str, size: f32, t: &Theme) -> AnyElement {
    let disc = div()
        .size(px(size))
        .flex_none()
        .rounded_full()
        .overflow_hidden();
    match path {
        Some(path) => disc
            .child(img(path).size_full().object_fit(ObjectFit::Cover))
            .into_any_element(),
        None => disc
            .bg(t.accent_tint)
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.fg_2)
            .text_size(px(size * 0.45))
            .font_weight(weight::STRONG)
            .child(
                name.chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default(),
            )
            .into_any_element(),
    }
}

/// A quiet one-line message in the muted colour.
pub fn note(text: impl Into<SharedString>, t: &Theme) -> impl IntoElement {
    div().text_sm().text_color(t.muted).child(text.into())
}

/// Bytes as `12.3 MB`.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "kB", "MB", "GB"];
    let mut v = n as f64;
    let mut unit = 0;
    // Divide until the value, as it will be shown (one decimal), is below 1000.
    while unit < UNITS.len() - 1 && (v * 10.0).round() / 10.0 >= 1000.0 {
        v /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1}", v = v).replace('.', &emporio_core::fl!("shell-decimal-separator"))
            + " "
            + UNITS[unit]
    }
}

/// Unix seconds as `YYYY-MM-DD` (proleptic Gregorian, civil-from-days).
pub fn date(unix: i64) -> String {
    let z = unix.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_pick_the_unit_after_rounding() {
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(1_000), "1.0 kB");
        assert_eq!(bytes(999_949), "999.9 kB");
        assert_eq!(bytes(999_960), "1.0 MB");
        assert_eq!(bytes(999_960_000), "1.0 GB");
    }

    #[test]
    fn queue_position_shows_on_the_largest_tag_only() {
        let queued = TagState::Queued { position: Some(3) };
        assert_eq!(queued.label(TagSize::Xl), "Queued · #3");
        assert_eq!(queued.label(TagSize::Lg), "Queued");
    }

    #[test]
    fn tag_labels_grow_with_size() {
        let s = TagState::Installing {
            percent: 42,
            updating: true,
        };
        assert_eq!(s.label(TagSize::Sm), "42%");
        assert_eq!(s.label(TagSize::Md), "42%");
        assert_eq!(s.label(TagSize::Lg), "Updating 42%");
        assert_eq!(
            TagState::Queued { position: Some(3) }.label(TagSize::Sm),
            "Queued"
        );
    }

    #[test]
    fn the_sources_hint_counts_only_apps_with_several() {
        assert_eq!(sources_hint(0), None);
        assert_eq!(sources_hint(1), None);
        assert_eq!(sources_hint(2).as_deref(), Some("2 sources"));
        assert_eq!(sources_hint(11).as_deref(), Some("11 sources"));
    }

    #[test]
    fn date_formats_civil_days() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_796_774_400), "2026-12-09");
    }
}
