//! Small building blocks shared by every page: buttons, chips, badges, icons, tooltips.

use std::path::PathBuf;

use gpui::{
    AnyElement, App, AppContext, Div, FontWeight, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, Render, SharedString, Stateful, StatefulInteractiveElement, Styled, StyledImage,
    Window, div, img, px, svg,
};

use crate::theme::Theme;

/// Shown on every action while the `flatpak` binary is missing.
pub const NO_FLATPAK: &str = "flatpak not found";

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx);
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(t.surface_2)
            .border_1()
            .border_color(t.border)
            .text_color(t.fg)
            .text_xs()
            .child(self.0.clone())
    }
}

/// Attaches a plain-text tooltip.
pub fn with_tooltip(el: Stateful<Div>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text: SharedString = text.into();
    el.tooltip(move |_, cx: &mut App| cx.new(|_| Tip(text.clone())).into())
}

/// A tinted SVG from `assets/icons`.
pub fn icon(name: &'static str, size: f32, color: gpui::Rgba) -> impl IntoElement {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(size))
        .flex_none()
        .text_color(color)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Secondary,
    Danger,
}

/// A button. With `disabled` set it is dimmed, ignores clicks and shows the reason as a
/// tooltip; otherwise the caller attaches `on_click`.
pub fn button(
    id: impl Into<gpui::ElementId>,
    label: &str,
    kind: Kind,
    disabled: Option<SharedString>,
    t: &Theme,
) -> Stateful<Div> {
    let (bg, fg, hover) = match kind {
        Kind::Primary => (t.accent, t.accent_fg, t.accent),
        Kind::Secondary => (t.surface_2, t.fg, t.border),
        Kind::Danger => (t.surface_2, t.error, t.border),
    };
    let el = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(32.0))
        .px_4()
        .rounded_md()
        .bg(bg)
        .text_color(fg)
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .child(label.to_string());
    match disabled {
        Some(reason) => with_tooltip(el.opacity(0.45), reason),
        None => el.cursor_pointer().hover(move |s| {
            if kind == Kind::Primary {
                s.opacity(0.9)
            } else {
                s.bg(hover)
            }
        }),
    }
}

/// A pill: category chip or toggle.
pub fn chip(
    id: impl Into<gpui::ElementId>,
    label: &str,
    count: Option<usize>,
    selected: bool,
    t: &Theme,
) -> Stateful<Div> {
    let hover_bg = t.surface_2;
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .h(px(30.0))
        .px_3()
        .rounded_full()
        .border_1()
        .border_color(if selected { t.accent } else { t.border })
        .bg(if selected { t.accent_tint } else { t.surface })
        .text_sm()
        .text_color(t.fg_2)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .child(label.to_string());
    if let Some(n) = count {
        el = el.child(div().text_xs().text_color(t.muted).child(n.to_string()));
    }
    el
}

/// An on/off switch; the caller attaches `on_click`.
pub fn switch(id: impl Into<gpui::ElementId>, on: bool, t: &Theme) -> Stateful<Div> {
    let track = div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(40.0))
        .h(px(22.0))
        .p(px(3.0))
        .rounded_full()
        .bg(if on { t.accent } else { t.surface_2 })
        .border_1()
        .border_color(if on { t.accent } else { t.border })
        .cursor_pointer();
    let track = if on { track.justify_end() } else { track };
    track
        .id(id)
        .child(
            div()
                .size(px(14.0))
                .rounded_full()
                .bg(if on { t.accent_fg } else { t.muted }),
        )
}

/// A small filled counter, e.g. the number of pending updates.
pub fn badge(n: usize, t: &Theme) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .min_w(px(20.0))
        .h(px(18.0))
        .px(px(6.0))
        .rounded_full()
        .bg(t.accent)
        .text_color(t.accent_fg)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .child(n.to_string())
}

/// A thin horizontal progress bar; `percent` of `None` draws it empty.
pub fn progress(percent: Option<u8>, t: &Theme) -> impl IntoElement {
    let p = f32::from(percent.unwrap_or(0).min(100)) / 100.0;
    div()
        .w_full()
        .h(px(4.0))
        .rounded_full()
        .bg(t.surface_2)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui::relative(p))
                .rounded_full()
                .bg(t.accent),
        )
}

/// An app icon: the image when `path` is known, else a rounded tile with the name's initial.
pub fn app_icon(path: Option<PathBuf>, name: &str, size: f32, t: &Theme) -> AnyElement {
    let tile = div()
        .size(px(size))
        .flex_none()
        .rounded(px(size * 0.2))
        .overflow_hidden();
    match path {
        Some(path) => tile
            .child(img(path).size_full().object_fit(ObjectFit::Contain))
            .into_any_element(),
        None => tile
            .bg(t.surface_2)
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.muted)
            .text_size(px(size * 0.42))
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                name.chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default(),
            )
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
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                name.chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default(),
            )
            .into_any_element(),
    }
}

pub fn section_title(text: &str, t: &Theme) -> impl IntoElement {
    div()
        .text_lg()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.fg)
        .child(text.to_string())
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
    while v >= 1000.0 && unit < UNITS.len() - 1 {
        v /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[unit])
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
