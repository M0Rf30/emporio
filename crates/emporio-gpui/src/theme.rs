//! The design system's tokens: colour roles for bottega (dark) and carta (light), metrics,
//! spacing, type scale and motion, plus the width class that drives the shell.

use std::sync::{Arc, RwLock};

use gpui::{
    App, BoxShadow, FontFeatures, Global, Pixels, Rgba, SharedString, Styled, Window,
    WindowAppearance, px, rgb,
};

use emporio_core::prefs::Style;

use crate::{
    colour::{self, mix, opaque, readable, with_alpha},
    settings::UserPrefs,
    system_look::{Scheme, SystemLook, SystemPalette},
};

/// `rgba(r, g, b, alpha)` with the channels as one `0xRRGGBB`.
pub fn rgba(hex: u32, alpha: f32) -> Rgba {
    let mut c = rgb(hex);
    c.a = alpha;
    c
}

/// Fully transparent, for the resting fill of a hoverable element.
pub fn clear() -> Rgba {
    rgba(0x000000, 0.0)
}

/// Every colour role of one theme; the names are the custom properties of `tokens.css`.
/// No component branches on `dark` except the logo variant.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    // surface: raised is lighter in both themes
    /// Window canvas: sidebar, rail, tab bar, gaps.
    pub bg: Rgba,
    /// Page body and top bar.
    pub panel: Rgba,
    /// Cards, hero, inputs, list groups.
    pub surface: Rgba,
    /// Hover, popovers, menus.
    pub surface_2: Rgba,
    /// Pressed, chips, quiet tag, the track of a filling tag.
    pub surface_3: Rgba,
    /// Dialog scrim.
    pub overlay: Rgba,
    // foreground
    pub fg: Rgba,
    pub fg_2: Rgba,
    pub muted: Rgba,
    /// Timestamps, units, placeholders, disabled: the lowest text role.
    pub meta: Rgba,
    // border
    pub border: Rgba,
    pub border_soft: Rgba,
    /// Outline tags and default buttons (decorative).
    pub border_strong: Rgba,
    /// Edge of inputs, checkboxes and switch-off: 3:1 non-text contrast.
    pub control_edge: Rgba,
    // accent
    /// Live or primary tag fill, active nav mark, switch on.
    pub accent: Rgba,
    /// Accent as text, icon or ring.
    pub accent_fg: Rgba,
    /// Text on an `accent` fill.
    pub accent_on: Rgba,
    pub accent_hover: Rgba,
    /// Selection and the Update tag fill.
    pub accent_tint: Rgba,
    /// Selection under focus, tag hover.
    pub accent_tint_2: Rgba,
    // state: always next to an icon and a word
    pub success: Rgba,
    pub warn: Rgba,
    pub danger: Rgba,
    pub info: Rgba,
    pub success_tint: Rgba,
    pub warn_tint: Rgba,
    pub danger_tint: Rgba,
    pub info_tint: Rgba,
    // media
    /// Placeholder behind an icon or screenshot that has not loaded.
    pub art: Rgba,
    pub art_fg: Rgba,
    pub skeleton: Rgba,
    pub skeleton_hi: Rgba,
    pub media_ctrl: Rgba,
    pub media_ctrl_fg: Rgba,
    // elevation and focus; listed bottom layer first, which is gpui's paint order
    pub shadow_pop: [BoxShadow; 2],
    pub shadow_dialog: [BoxShadow; 2],
    /// A 2px `accent_fg` ring with a 2px gap in the surface behind (`bg` dark, `panel` light).
    pub focus_ring: [BoxShadow; 2],
}

impl Global for Theme {}

fn shadow(y: f32, blur: f32, color: Rgba) -> BoxShadow {
    BoxShadow::new(px(0.), px(y), color.into()).blur_radius(px(blur))
}

fn edge(color: Rgba) -> BoxShadow {
    BoxShadow::new(px(0.), px(0.), color.into()).spread_radius(px(1.))
}

/// The shadows of a popover and of a dialog, in a theme whose lines are `line`.
fn elevation(dark: bool, line: Rgba) -> ([BoxShadow; 2], [BoxShadow; 2]) {
    if dark {
        (
            [
                shadow(12., 32., rgba(0x000000, 0.55)),
                edge(with_alpha(line, 0.08)),
            ],
            [
                shadow(24., 64., rgba(0x000000, 0.62)),
                edge(with_alpha(line, 0.10)),
            ],
        )
    } else {
        (
            [
                shadow(10., 28., with_alpha(line, 0.22)),
                edge(with_alpha(line, 0.12)),
            ],
            [
                shadow(24., 56., with_alpha(line, 0.30)),
                edge(with_alpha(line, 0.14)),
            ],
        )
    }
}

fn ring(gap: Rgba, accent_fg: Rgba) -> [BoxShadow; 2] {
    [
        BoxShadow::new(px(0.), px(0.), accent_fg.into()).spread_radius(px(4.)),
        BoxShadow::new(px(0.), px(0.), gap.into()).spread_radius(px(2.)),
    ]
}

impl Theme {
    /// Bottega: bronze-tinted ink, the default.
    pub fn dark() -> Self {
        let accent_fg = rgb(0x62d3ba);
        let line = 0xfcf6e0;
        Self {
            dark: true,
            bg: rgb(0x10100d),
            panel: rgb(0x171713),
            surface: rgb(0x1e1e19),
            surface_2: rgb(0x272721),
            surface_3: rgb(0x32322a),
            overlay: rgba(0x080806, 0.68),
            fg: rgb(0xf1efe6),
            fg_2: rgb(0xd4d1c5),
            muted: rgb(0xa5a296),
            meta: rgb(0x9e9b8f),
            border: rgba(line, 0.09),
            border_soft: rgba(line, 0.05),
            border_strong: rgba(line, 0.18),
            control_edge: rgba(line, 0.36),
            accent: rgb(0x46c3a8),
            accent_fg,
            accent_on: rgb(0x062119),
            accent_hover: rgb(0x5ad0b6),
            accent_tint: rgba(0x46c3a8, 0.13),
            accent_tint_2: rgba(0x46c3a8, 0.24),
            success: rgb(0x98c766),
            warn: rgb(0xe9a24a),
            danger: rgb(0xef7a6b),
            info: rgb(0x8ab4de),
            success_tint: rgba(0x98c766, 0.14),
            warn_tint: rgba(0xe9a24a, 0.15),
            danger_tint: rgba(0xef7a6b, 0.15),
            info_tint: rgba(0x8ab4de, 0.14),
            art: rgb(0x2a2a23),
            art_fg: rgb(0x5f5d52),
            skeleton: rgb(0x25251f),
            skeleton_hi: rgb(0x2f2f28),
            media_ctrl: rgba(0x10100d, 0.78),
            media_ctrl_fg: rgb(0xf1efe6),
            shadow_pop: elevation(true, rgb(line)).0,
            shadow_dialog: elevation(true, rgb(line)).1,
            focus_ring: ring(rgb(0x10100d), accent_fg),
        }
    }

    /// Carta: linen ledger paper, never pure white.
    pub fn light() -> Self {
        let accent_fg = rgb(0x145c4d);
        let line = 0x322c14;
        Self {
            dark: false,
            bg: rgb(0xe7e5da),
            panel: rgb(0xf3f2ea),
            surface: rgb(0xfbfaf5),
            surface_2: rgb(0xeae9de),
            surface_3: rgb(0xdedcce),
            overlay: rgba(0x221e10, 0.42),
            fg: rgb(0x1c1b16),
            fg_2: rgb(0x38362e),
            muted: rgb(0x57554a),
            meta: rgb(0x5f5d52),
            border: rgba(line, 0.14),
            border_soft: rgba(line, 0.08),
            border_strong: rgba(line, 0.28),
            control_edge: rgba(line, 0.54),
            accent: rgb(0x1c7a68),
            accent_fg,
            accent_on: rgb(0xf1f8f5),
            accent_hover: rgb(0x166b5a),
            accent_tint: rgba(0x1c7a68, 0.11),
            accent_tint_2: rgba(0x1c7a68, 0.20),
            success: rgb(0x3f6b1c),
            warn: rgb(0x8a5300),
            danger: rgb(0xa63128),
            info: rgb(0x2d5f8e),
            success_tint: rgba(0x3f6b1c, 0.12),
            warn_tint: rgba(0x8a5300, 0.12),
            danger_tint: rgba(0xa63128, 0.11),
            info_tint: rgba(0x2d5f8e, 0.11),
            art: rgb(0xdedcce),
            art_fg: rgb(0x8d8b7c),
            skeleton: rgb(0xe3e1d4),
            skeleton_hi: rgb(0xecebe0),
            media_ctrl: rgba(0x10100d, 0.78),
            media_ctrl_fg: rgb(0xf1efe6),
            shadow_pop: elevation(false, rgb(line)).0,
            shadow_dialog: elevation(false, rgb(line)).1,
            focus_ring: ring(rgb(0xf3f2ea), accent_fg),
        }
    }

    /// The theme for `appearance`: `EMPORIO_THEME=light|dark` when set (a developer override),
    /// then the user's light or dark `style`, otherwise the system's look (see
    /// [`Theme::resolve`]).
    pub fn pick(appearance: WindowAppearance, look: &SystemLook, style: Style) -> Self {
        let forced = match std::env::var("EMPORIO_THEME").as_deref() {
            Ok("light") => Some(false),
            Ok("dark") => Some(true),
            _ => None,
        };
        let system_dark = matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        Self::resolve(forced.or_else(|| Self::chosen(style)), system_dark, look)
    }

    /// The user's explicit choice of dark (`true`) or light; `None` for the system's.
    fn chosen(style: Style) -> Option<bool> {
        match style {
            Style::System => None,
            Style::Light => Some(false),
            Style::Dark => Some(true),
        }
    }

    /// `forced` is an explicit choice of dark (`true`) or light, which keeps the built-in
    /// colours. Otherwise the system's: its palette, else its accent on the built-in theme
    /// of its light or dark scheme (`system_dark` when it names none).
    pub fn resolve(forced: Option<bool>, system_dark: bool, look: &SystemLook) -> Self {
        if let Some(dark) = forced {
            return if dark { Self::dark() } else { Self::light() };
        }
        if let Some(palette) = &look.palette {
            let mut theme = if colour::is_dark(palette.bg) {
                Self::dark()
            } else {
                Self::light()
            };
            theme.apply_palette(palette);
            return theme;
        }
        let dark = look.scheme.map_or(system_dark, |s| s == Scheme::Dark);
        let mut theme = if dark { Self::dark() } else { Self::light() };
        if let Some(accent) = look.accent {
            theme.apply_accent(accent, None);
        }
        theme
    }

    /// Re-derives the accent roles from `accent`, with `on` for the text on its fill.
    fn apply_accent(&mut self, accent: Rgba, on: Option<Rgba>) {
        let accent = opaque(accent);
        let behind = [self.bg, self.panel, self.surface];
        self.accent = accent;
        self.accent_on = on
            .map(opaque)
            .filter(|on| colour::contrast(*on, accent) >= 3.)
            .unwrap_or_else(|| colour::on(accent));
        self.accent_fg = readable(accent, self.fg, &behind, 4.5);
        self.accent_hover = mix(accent, self.fg, 0.12);
        let (tint, tint_2) = if self.dark {
            (0.13, 0.24)
        } else {
            (0.11, 0.20)
        };
        self.accent_tint = with_alpha(accent, tint);
        self.accent_tint_2 = with_alpha(accent, tint_2);
        let gap = if self.dark { self.bg } else { self.panel };
        self.focus_ring = ring(gap, self.accent_fg);
    }

    /// Paints every role from the system palette: the given colours as they are, the rest
    /// derived from them; the built-in theme keeps what a palette has no say in.
    fn apply_palette(&mut self, p: &SystemPalette) {
        let (bg, fg) = (opaque(p.bg), opaque(p.fg));
        self.dark = colour::is_dark(bg);
        let panel = p.panel.map_or_else(|| mix(bg, fg, 0.03), opaque);
        let surface = p.surface.map_or_else(|| mix(panel, fg, 0.04), opaque);
        let surface_2 = p
            .surface_raised
            .map_or_else(|| mix(surface, fg, 0.04), opaque);
        let surface_3 = mix(surface_2, fg, 0.05);
        self.bg = bg;
        self.panel = panel;
        self.surface = surface;
        self.surface_2 = surface_2;
        self.surface_3 = surface_3;
        self.overlay = with_alpha(mix(bg, rgb(0x000000), 0.7), self.overlay.a);

        // Text steps down from `fg` towards the background, never below AA.
        let behind = [bg, panel, surface];
        let step = |t: f32| readable(mix(fg, bg, t), fg, &behind, 4.5);
        self.fg = fg;
        self.fg_2 = step(0.2);
        self.muted = step(0.36);
        self.meta = step(0.42);

        let border = p.border.unwrap_or_else(|| with_alpha(fg, 0.1));
        let strong_alpha = (border.a * 2.).min(1.);
        self.border = border;
        self.border_soft = with_alpha(border, border.a * 0.55);
        self.border_strong = with_alpha(mix(border, fg, 0.3), strong_alpha);
        // 3:1 against everything an input sits on.
        self.control_edge = readable(mix(bg, fg, 0.4), fg, &behind, 3.);

        let state = |given: Option<Rgba>, own: Rgba, tint: Rgba| {
            let c = readable(given.map_or(own, opaque), fg, &behind, 4.5);
            (c, with_alpha(c, tint.a))
        };
        (self.success, self.success_tint) = state(p.success, self.success, self.success_tint);
        (self.warn, self.warn_tint) = state(p.warning, self.warn, self.warn_tint);
        (self.danger, self.danger_tint) = state(p.error, self.danger, self.danger_tint);
        (self.info, self.info_tint) = state(None, self.info, self.info_tint);

        self.art = surface_3;
        self.art_fg = mix(surface_3, fg, 0.35);
        self.skeleton = mix(surface, fg, 0.06);
        self.skeleton_hi = mix(surface, fg, if self.dark { 0.09 } else { 0.03 });

        (self.shadow_pop, self.shadow_dialog) = elevation(self.dark, fg);
        self.apply_accent(p.accent.unwrap_or(self.accent), p.accent_fg);
    }

    /// Switches to the theme for `appearance` and the system look, and says whether it
    /// changed; the caller redraws.
    pub fn refresh(appearance: WindowAppearance, cx: &mut App) -> bool {
        let look = cx.try_global::<SystemLook>().cloned().unwrap_or_default();
        let style = cx
            .try_global::<UserPrefs>()
            .map_or(Style::System, |p| p.0.style);
        let theme = Self::pick(appearance, &look, style);
        if cx.try_global::<Theme>() == Some(&theme) {
            return false;
        }
        cx.set_global(theme);
        true
    }

    /// Switches to the theme for `window`'s appearance, redrawing only on a change.
    pub fn sync(window: &Window, cx: &mut App) {
        if Self::refresh(window.appearance(), cx) {
            cx.refresh_windows();
        }
    }

    pub fn get(cx: &App) -> Self {
        cx.global::<Theme>().clone()
    }
}

/// Layout sizes of `tokens.css` (px).
pub mod metric {
    // chrome
    pub const H_TOPBAR: f32 = 56.;
    pub const H_CONTROL: f32 = 32.;
    pub const H_CONTROL_SM: f32 = 28.;
    pub const H_CONTROL_TOUCH: f32 = 44.;
    pub const H_SEARCH: f32 = 36.;
    pub const W_SIDEBAR: f32 = 232.;
    pub const W_RAIL: f32 = 64.;
    pub const H_TABBAR: f32 = 56.;
    pub const H_NAV_ITEM: f32 = 36.;
    pub const NAV_MARK_W: f32 = 3.;
    pub const NAV_MARK_H: f32 = 16.;
    pub const BP_MEDIUM: f32 = 640.;
    pub const BP_EXPANDED: f32 = 1040.;
    // content
    pub const CONTENT_MAX: f32 = 1120.;
    pub const MEASURE: f32 = 640.;
    pub const PAGE_PAD: f32 = 32.;
    pub const H_HERO: f32 = 340.;
    pub const H_SHOT: f32 = 360.;
    pub const W_SHELF_CARD: f32 = 224.;
    pub const W_ASIDE: f32 = 304.;
    pub const H_ROW_APP: f32 = 64.;
    pub const H_ROW_COMPACT: f32 = 44.;
    pub const H_META_CELL: f32 = 88.;
    // the tag
    pub const TAG_H_SM: f32 = 24.;
    pub const TAG_W_SM: f32 = 64.;
    pub const TAG_HOLE_SM: f32 = 4.;
    pub const TAG_H_MD: f32 = 32.;
    pub const TAG_W_MD: f32 = 88.;
    pub const TAG_HOLE_MD: f32 = 6.;
    pub const TAG_H_LG: f32 = 40.;
    pub const TAG_W_LG: f32 = 128.;
    pub const TAG_HOLE_LG: f32 = 7.;
    pub const TAG_W_XL: f32 = 208.;
    // radius
    pub const RADIUS_XS: f32 = 4.;
    pub const RADIUS_SM: f32 = 6.;
    pub const RADIUS_TAG: f32 = 8.;
    pub const RADIUS_MD: f32 = 8.;
    pub const RADIUS_LG: f32 = 12.;
    /// App icon corner = size × this (gpui has no squircle).
    pub const RADIUS_ICON: f32 = 0.22;
    // app icons
    pub const ICON_XS: f32 = 28.;
    pub const ICON_SM: f32 = 40.;
    pub const ICON_MD: f32 = 48.;
    pub const ICON_LG: f32 = 64.;
    pub const ICON_XL: f32 = 112.;
}

/// The 4 px spacing scale.
pub mod space {
    pub const S1: f32 = 4.;
    pub const S2: f32 = 8.;
    pub const S3: f32 = 12.;
    pub const S4: f32 = 16.;
    pub const S5: f32 = 24.;
    pub const S6: f32 = 32.;
}

/// The type scale. In rems of [`REM`] px, so that the window's rem size scales it with the
/// system's text scale.
pub mod text {
    use gpui::{Rems, rems};

    /// What a rem is at a text scale of 1.
    pub const REM: f32 = 16.;

    const fn px(size: f32) -> Rems {
        rems(size / REM)
    }

    pub const MICRO: Rems = px(11.);
    pub const XS: Rems = px(12.);
    pub const SM: Rems = px(13.);
    pub const BASE: Rems = px(14.);
    pub const MD: Rems = px(16.);
    pub const LG: Rems = px(20.);
    pub const XL: Rems = px(24.);
    pub const XXL: Rems = px(32.);
    pub const XXXL: Rems = px(44.);
}

pub mod weight {
    use gpui::FontWeight;

    pub const MEDIUM: FontWeight = FontWeight::MEDIUM;
    pub const STRONG: FontWeight = FontWeight::SEMIBOLD;
    /// The hero title only.
    pub const BOLD: FontWeight = FontWeight::BOLD;
}

/// The bundled families, registered in `fonts.rs`.
const BUNDLED_FONT: &str = "Geist";
const BUNDLED_MONO: &str = "Geist Mono";

/// The families in use: the system's when it names an installed one, else the bundled.
static FAMILIES: RwLock<(Option<SharedString>, Option<SharedString>)> = RwLock::new((None, None));

/// Takes the system's UI and monospace families, `None` for the bundled one.
pub fn set_families(ui: Option<&str>, mono: Option<&str>) {
    *FAMILIES.write().unwrap_or_else(|e| e.into_inner()) =
        (ui.map(SharedString::from), mono.map(SharedString::from));
}

/// The family of text.
pub fn ui_font() -> SharedString {
    let families = FAMILIES.read().unwrap_or_else(|e| e.into_inner());
    families.0.clone().unwrap_or_else(|| BUNDLED_FONT.into())
}

/// The family of figures and identifiers.
pub fn mono_font() -> SharedString {
    let families = FAMILIES.read().unwrap_or_else(|e| e.into_inner());
    families.1.clone().unwrap_or_else(|| BUNDLED_MONO.into())
}

/// Figures and identifiers: `num` is tabular figures of the UI font (counts, percentages,
/// sizes, dates), `mono` is the monospace font (Geist Mono) with the slashed zero (versions, app IDs, shortcuts).
pub trait FiguresExt: Styled + Sized {
    fn num(self) -> Self {
        self.font_features(FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])))
    }

    fn mono(self) -> Self {
        self.font_family(mono_font())
            .font_features(FontFeatures(Arc::new(vec![("zero".to_owned(), 1)])))
    }
}

impl<T: Styled + Sized> FiguresExt for T {}

/// Window width bucket, driving the chrome: sidebar, rail or bottom tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WidthClass {
    /// Below 640: bottom tab bar.
    Compact,
    /// 640 to 1039: 64 px icon rail.
    Medium,
    /// 1040 and up: 232 px sidebar.
    Expanded,
}

impl WidthClass {
    pub fn of_width(width: Pixels) -> Self {
        let w = f32::from(width);
        if w < metric::BP_MEDIUM {
            Self::Compact
        } else if w < metric::BP_EXPANDED {
            Self::Medium
        } else {
            Self::Expanded
        }
    }

    pub fn of(window: &Window) -> Self {
        Self::of_width(window.viewport_size().width)
    }

    /// Width the chrome takes from the left of the window.
    pub fn sidebar(self) -> f32 {
        match self {
            Self::Compact => 0.,
            Self::Medium => metric::W_RAIL,
            Self::Expanded => metric::W_SIDEBAR,
        }
    }

    /// Page padding: 32 / 24 / 16.
    pub fn page_pad(self) -> f32 {
        match self {
            Self::Compact => space::S4,
            Self::Medium => space::S5,
            Self::Expanded => metric::PAGE_PAD,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Rgba {
        colour::parse_hex(text).unwrap()
    }

    fn palette() -> SystemPalette {
        SystemPalette {
            bg: hex("#1a1b26"),
            fg: hex("#c0caf5"),
            panel: Some(hex("#16161e")),
            surface: Some(hex("#24283b")),
            surface_raised: Some(hex("#2f334d")),
            titlebar: None,
            border: Some(hex("#ffffff1a")),
            accent: Some(hex("#7aa2f7")),
            accent_fg: Some(hex("#10131f")),
            success: Some(hex("#9ece6a")),
            warning: Some(hex("#e0af68")),
            error: Some(hex("#f7768e")),
        }
    }

    fn look(palette: Option<SystemPalette>) -> SystemLook {
        SystemLook {
            palette,
            ..SystemLook::default()
        }
    }

    #[test]
    fn the_system_palette_fills_the_roles_it_names() {
        let p = palette();
        let t = Theme::resolve(None, false, &look(Some(p.clone())));
        assert!(t.dark);
        assert_eq!(t.bg, p.bg);
        assert_eq!(t.panel, p.panel.unwrap());
        assert_eq!(t.surface, p.surface.unwrap());
        assert_eq!(t.surface_2, p.surface_raised.unwrap());
        assert_eq!(t.fg, p.fg);
        assert_eq!(t.border, p.border.unwrap());
        assert_eq!(t.accent, p.accent.unwrap());
        assert_eq!(t.accent_on, p.accent_fg.unwrap());
        assert_eq!(t.success, p.success.unwrap());
        assert_eq!(t.warn, p.warning.unwrap());
        assert_eq!(t.danger, p.error.unwrap());
    }

    #[test]
    fn derived_roles_stay_legible_on_the_palette() {
        let t = Theme::resolve(None, true, &look(Some(palette())));
        for (name, text) in [
            ("fg_2", t.fg_2),
            ("muted", t.muted),
            ("meta", t.meta),
            ("accent_fg", t.accent_fg),
        ] {
            for behind in [t.bg, t.panel, t.surface] {
                assert!(colour::contrast(text, behind) >= 4.5, "{name}");
            }
        }
        for behind in [t.bg, t.panel, t.surface] {
            assert!(colour::contrast(t.control_edge, behind) >= 3.);
        }
        assert!(colour::contrast(t.accent_on, t.accent) >= 3.);
    }

    #[test]
    fn a_palette_with_only_background_and_text_still_themes() {
        let bare = SystemPalette {
            bg: hex("#f6f5f4"),
            fg: hex("#2e3436"),
            panel: None,
            surface: None,
            surface_raised: None,
            titlebar: None,
            border: None,
            accent: None,
            accent_fg: None,
            success: None,
            warning: None,
            error: None,
        };
        let t = Theme::resolve(None, true, &look(Some(bare.clone())));
        // The palette decides light or dark, not the scheme or the window.
        assert!(!t.dark);
        assert_eq!(t.bg, bare.bg);
        assert_eq!(t.accent, Theme::light().accent);
        assert!(colour::contrast(t.muted, t.surface) >= 4.5);
    }

    #[test]
    fn an_explicit_theme_ignores_the_system_look() {
        let system = SystemLook {
            scheme: Some(Scheme::Light),
            accent: Some(hex("#ff00ff")),
            palette: Some(palette()),
            ..SystemLook::default()
        };
        assert_eq!(Theme::resolve(Some(true), false, &system), Theme::dark());
        assert_eq!(Theme::resolve(Some(false), true, &system), Theme::light());
    }

    #[test]
    fn the_users_style_forces_the_built_in_colours() {
        assert_eq!(Theme::chosen(Style::System), None);
        assert_eq!(Theme::chosen(Style::Light), Some(false));
        assert_eq!(Theme::chosen(Style::Dark), Some(true));
    }

    #[test]
    fn the_scheme_beats_the_window_and_the_accent_is_all_that_changes_without_a_palette() {
        let mut system = SystemLook::default();
        assert_eq!(Theme::resolve(None, true, &system), Theme::dark());
        assert_eq!(Theme::resolve(None, false, &system), Theme::light());
        system.scheme = Some(Scheme::Dark);
        assert_eq!(Theme::resolve(None, false, &system), Theme::dark());

        system.accent = Some(hex("#d9480f"));
        let t = Theme::resolve(None, false, &system);
        let plain = Theme::dark();
        assert_eq!(t.accent, hex("#d9480f"));
        assert_ne!(t.accent_tint, plain.accent_tint);
        assert!(colour::contrast(t.accent_fg, t.bg) >= 4.5);
        assert_eq!((t.bg, t.surface, t.fg), (plain.bg, plain.surface, plain.fg));
    }

    #[test]
    fn width_classes_split_at_the_breakpoints() {
        assert_eq!(WidthClass::of_width(px(639.)), WidthClass::Compact);
        assert_eq!(WidthClass::of_width(px(640.)), WidthClass::Medium);
        assert_eq!(WidthClass::of_width(px(1039.)), WidthClass::Medium);
        assert_eq!(WidthClass::of_width(px(1040.)), WidthClass::Expanded);
    }
}
