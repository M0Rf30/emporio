//! The Settings page: the user's own choices (style, text size, language, background), saved
//! in `settings.json` (see [`emporio_core::prefs`]), and the About section.
//!
//! The choices live in the [`UserPrefs`] global, which the theme, the window's rem size and
//! the shell read; changing one saves the file and repaints every window at once.

use std::sync::Mutex;

use emporio_core::{
    i18n,
    prefs::{Prefs, Style},
};
use gpui::{
    AnyElement, App, Context, Global, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, px,
};

use crate::{
    app::Emporio,
    perms::{segments, setting_row, settings_group, settings_scroll},
    shell::{self, AppStore},
    system_look::{SCALE_RANGE, SystemLook},
    theme::{FiguresExt, Theme, text, weight},
    widgets::{self, Kind},
};

/// The user's settings, loaded at startup.
pub struct UserPrefs(pub Prefs);

impl Global for UserPrefs {}

/// The text scales the stepper goes through.
const TEXT_SIZES: [f32; 7] = [0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

/// The text scale in use: the user's, else the system's.
pub fn text_scale(cx: &App) -> f32 {
    cx.global::<UserPrefs>()
        .0
        .text_scale
        .unwrap_or_else(|| cx.global::<SystemLook>().text_scale)
        .clamp(SCALE_RANGE.0, SCALE_RANGE.1)
}

/// The preset `steps` places from `current` (negative is smaller). A size between two presets
/// goes to the next one in that direction, and the ends stay put.
fn step_scale(current: f32, steps: i32) -> f32 {
    const EPSILON: f32 = 0.005;
    let mut scale = current;
    for _ in 0..steps.unsigned_abs() {
        let next = if steps > 0 {
            TEXT_SIZES.iter().copied().find(|s| *s > scale + EPSILON)
        } else {
            TEXT_SIZES
                .iter()
                .rev()
                .copied()
                .find(|s| *s < scale - EPSILON)
        };
        scale = next.unwrap_or(scale);
    }
    scale.clamp(SCALE_RANGE.0, SCALE_RANGE.1)
}

fn percent(scale: f32) -> i32 {
    (scale * 100.0).round() as i32
}

/// Changes the settings, then saves them in the background and repaints. A failure to save
/// shows as a notice; the change still holds for this run.
fn update_prefs(cx: &mut App, change: impl FnOnce(&mut Prefs)) {
    /// The newest settings not yet written: a save takes them, so that two quick changes
    /// never write the older one last.
    static PENDING: Mutex<Option<Prefs>> = Mutex::new(None);
    static WRITING: Mutex<()> = Mutex::new(());

    let prefs = &mut cx.global_mut::<UserPrefs>().0;
    change(prefs);
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(prefs.clone());

    Theme::refresh(cx.window_appearance(), cx);
    cx.refresh_windows();

    cx.spawn(async move |cx| {
        let saved = cx
            .background_executor()
            .spawn(async move {
                let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
                let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
                pending.map_or(Ok(()), |p| p.save())
            })
            .await;
        if let Err(e) = saved {
            log::error!("saving the settings: {e}");
            cx.update(|cx| {
                cx.global::<AppStore>().0.clone().update(cx, |store, cx| {
                    store.notice = Some(emporio_core::fl!(
                        "settings-save-failed",
                        error = e.to_string()
                    ));
                    cx.notify();
                })
            });
        }
    })
    .detach();
}

// ───────────────────────────── About ─────────────────────────────
// The facts below are those of data/io.github.m0rf30.emporio.metainfo.xml, the source of
// truth; names, links and the version are not translated.

const AUTHOR: &str = "Gianluca Boiano (M0Rf30)";
const AUTHOR_URL: &str = "https://github.com/M0Rf30";
const LICENSE: &str = "MIT OR Apache-2.0";
const WEBSITE_URL: &str = "https://github.com/M0Rf30/emporio";
const BUGS_URL: &str = "https://github.com/M0Rf30/emporio/issues";

/// Who translated each language, by tag; a new language adds a line.
const TRANSLATORS: [(&str, &str); 1] = [("it", "Gianluca Boiano")];

/// `mark.svg` is cropped to the tag, 62×101.
const MARK_H: f32 = 44.0;
const MARK_W: f32 = MARK_H * 62.0 / 101.0;

impl Emporio {
    /// One step through the text sizes, from the size in use: `1` bigger, `-1` smaller.
    pub fn step_text_size(&mut self, steps: i32, cx: &mut Context<Self>) {
        let next = step_scale(text_scale(cx), steps);
        update_prefs(cx, |p| p.text_scale = Some(next));
    }

    /// Back to the system's text size.
    pub fn reset_text_size(&mut self, cx: &mut Context<Self>) {
        update_prefs(cx, |p| p.text_scale = None);
    }

    pub fn render_settings(
        &mut self,
        _window: &mut Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let header = self.header(&emporio_core::fl!("settings-title"), Vec::new(), t, cx);
        let page = div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .child(self.appearance_group(t, cx))
            .child(self.language_group(t, cx))
            .child(self.background_group(t, cx))
            .child(self.keyboard_group(t, cx))
            .child(self.about_group(t, cx));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(settings_scroll("settings-page", page))
            .into_any_element()
    }

    fn appearance_group(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.global::<UserPrefs>().0.style;
        let styles = segments(
            "settings-style",
            &[
                (Style::System, emporio_core::fl!("settings-style-system")),
                (Style::Light, emporio_core::fl!("settings-style-light")),
                (Style::Dark, emporio_core::fl!("settings-style-dark")),
            ],
            style,
            |style, _, cx| update_prefs(cx, |p| p.style = style),
            t,
            cx,
        );

        let custom = cx.global::<UserPrefs>().0.text_scale.is_some();
        let system = cx.global::<SystemLook>().text_scale;
        let mut size = div().flex().items_center().gap_2();
        if custom {
            size = size.child(
                widgets::button(
                    "settings-text-follow",
                    &emporio_core::fl!("settings-text-follow", percent = percent(system)),
                    Kind::Ghost,
                    None,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| this.reset_text_size(cx))),
            );
        }
        size = size
            .child(
                widgets::button("settings-text-smaller", "−", Kind::Default, None, t)
                    .on_click(cx.listener(|this, _, _, cx| this.step_text_size(-1, cx))),
            )
            .child(
                div()
                    .min_w(px(48.0))
                    .flex()
                    .justify_center()
                    .text_size(text::BASE)
                    .font_weight(weight::MEDIUM)
                    .text_color(t.fg)
                    .num()
                    .child(format!("{}%", percent(text_scale(cx)))),
            )
            .child(
                widgets::button("settings-text-bigger", "+", Kind::Default, None, t)
                    .on_click(cx.listener(|this, _, _, cx| this.step_text_size(1, cx))),
            );

        settings_group(
            &emporio_core::fl!("settings-appearance-title"),
            None,
            vec![
                setting_row(
                    emporio_core::fl!("settings-style"),
                    Some(emporio_core::fl!("settings-style-hint")),
                    false,
                    false,
                    styles,
                    t,
                )
                .into_any_element(),
                setting_row(
                    emporio_core::fl!("settings-text-size"),
                    Some(emporio_core::fl!("settings-text-size-hint")),
                    false,
                    custom,
                    size.into_any_element(),
                    t,
                )
                .into_any_element(),
            ],
            t,
        )
    }

    fn language_group(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let tags = i18n::available_languages();
        let chosen = cx.global::<UserPrefs>().0.language.clone();
        // 0 is "follow the system", then the languages in order.
        let selected = chosen
            .as_ref()
            .and_then(|c| tags.iter().position(|t| t == c))
            .map_or(0, |ix| ix + 1);
        let mut options = vec![(0, emporio_core::fl!("settings-language-follow"))];
        options.extend(
            tags.iter()
                .enumerate()
                .map(|(ix, tag)| (ix + 1, i18n::language_name(tag))),
        );
        let store = self.store.clone();
        let picker = segments(
            "settings-language",
            &options,
            selected,
            move |ix, _, cx| {
                let tag = ix.checked_sub(1).map(|ix| tags[ix].clone());
                i18n::select(tag.as_deref());
                update_prefs(cx, |p| p.language = tag);
                store.update(cx, |s, cx| {
                    s.details.retranslate();
                    cx.notify();
                });
            },
            t,
            cx,
        );
        settings_group(
            &emporio_core::fl!("settings-language-title"),
            Some(&emporio_core::fl!("settings-language-note")),
            vec![
                setting_row(
                    emporio_core::fl!("settings-language"),
                    Some(emporio_core::fl!("settings-language-hint")),
                    false,
                    false,
                    picker,
                    t,
                )
                .into_any_element(),
            ],
            t,
        )
    }

    fn background_group(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let on = shell::background_enabled(cx);
        let toggle = widgets::switch("settings-background", on, t)
            .on_click(cx.listener(move |_, _, _, cx| {
                update_prefs(cx, |p| p.run_in_background = Some(!on));
            }))
            .into_any_element();
        settings_group(
            &emporio_core::fl!("settings-background-title"),
            None,
            vec![
                setting_row(
                    emporio_core::fl!("settings-background"),
                    Some(emporio_core::fl!("settings-background-hint")),
                    false,
                    false,
                    toggle,
                    t,
                )
                .into_any_element(),
            ],
            t,
        )
    }

    fn keyboard_group(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let show = widgets::button(
            "settings-shortcuts",
            &emporio_core::fl!("settings-shortcuts-show"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| this.show_shortcuts(cx)))
        .into_any_element();
        settings_group(
            &emporio_core::fl!("settings-keyboard-title"),
            None,
            vec![
                setting_row(
                    emporio_core::fl!("settings-shortcuts"),
                    Some(emporio_core::fl!("settings-shortcuts-hint")),
                    false,
                    false,
                    show,
                    t,
                )
                .into_any_element(),
            ],
            t,
        )
    }

    fn about_group(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let link = |id: &'static str,
                    label: &str,
                    url: &'static str,
                    kind: Kind,
                    cx: &mut Context<Self>| {
            widgets::button(id, label, kind, None, t)
                .on_click(cx.listener(move |_, _, _, cx| crate::markdown::open_external(url, cx)))
                .into_any_element()
        };
        let plain = |value: String| {
            div()
                .text_size(text::SM)
                .text_color(t.fg_2)
                .child(value)
                .into_any_element()
        };

        let identity = div()
            .flex()
            .items_center()
            .gap_4()
            .px_4()
            .py_4()
            .child(
                gpui::svg()
                    .path("icons/mark.svg")
                    .flex_none()
                    .w(px(MARK_W))
                    .h(px(MARK_H))
                    .text_color(t.accent),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(text::LG)
                                    .font_weight(weight::STRONG)
                                    .text_color(t.fg)
                                    .child("emporio"),
                            )
                            .child(div().text_size(text::SM).text_color(t.muted).num().child(
                                emporio_core::fl!(
                                    "settings-about-version",
                                    version = env!("CARGO_PKG_VERSION")
                                ),
                            )),
                    )
                    .child(
                        div()
                            .text_size(text::SM)
                            .text_color(t.muted)
                            .child(emporio_core::fl!("settings-about-tagline")),
                    ),
            )
            .into_any_element();

        let translators = div()
            .flex()
            .flex_col()
            .items_end()
            .gap_1()
            .children(
                TRANSLATORS
                    .iter()
                    .map(|(tag, name)| plain(format!("{} · {name}", i18n::language_name(tag)))),
            )
            .into_any_element();
        let links = div()
            .flex()
            .items_center()
            .gap_2()
            .child(link(
                "settings-website",
                &emporio_core::fl!("settings-about-website"),
                WEBSITE_URL,
                Kind::Default,
                cx,
            ))
            .child(link(
                "settings-report",
                &emporio_core::fl!("settings-about-report"),
                BUGS_URL,
                Kind::Default,
                cx,
            ))
            .into_any_element();
        let author = link("settings-author", AUTHOR, AUTHOR_URL, Kind::Ghost, cx);

        settings_group(
            &emporio_core::fl!("settings-about-title"),
            None,
            vec![
                identity,
                setting_row(
                    emporio_core::fl!("settings-about-author"),
                    None,
                    false,
                    false,
                    author,
                    t,
                )
                .into_any_element(),
                setting_row(
                    emporio_core::fl!("settings-about-license"),
                    None,
                    false,
                    false,
                    plain(LICENSE.to_owned()),
                    t,
                )
                .into_any_element(),
                setting_row(
                    emporio_core::fl!("settings-about-translations"),
                    None,
                    false,
                    false,
                    translators,
                    t,
                )
                .into_any_element(),
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(t.border_soft)
                    .child(links)
                    .into_any_element(),
            ],
            t,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepping_goes_to_the_next_preset_and_stops_at_the_ends() {
        assert_eq!(step_scale(1.0, 1), 1.1);
        assert_eq!(step_scale(1.0, -1), 0.9);
        assert_eq!(step_scale(1.0, 2), 1.25);
        assert_eq!(step_scale(2.0, 1), 2.0);
        assert_eq!(step_scale(0.9, -1), 0.9);
    }

    #[test]
    fn a_size_between_presets_moves_toward_the_step() {
        assert_eq!(step_scale(1.15, 1), 1.25);
        assert_eq!(step_scale(1.15, -1), 1.1);
        // A system size outside the presets still steps back into them.
        assert_eq!(step_scale(3.0, -1), 2.0);
        assert_eq!(step_scale(0.5, 1), 0.9);
        assert_eq!(step_scale(0.5, -1), 0.5);
    }
}
