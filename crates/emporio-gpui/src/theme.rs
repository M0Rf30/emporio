//! The design system's tokens: colour roles for bottega (dark) and carta (light), metrics,
//! spacing, type scale and motion, plus the width class that drives the shell.

use std::sync::Arc;

use gpui::{
    App, BoxShadow, FontFeatures, Global, Pixels, Rgba, Styled, Window, WindowAppearance, px, rgb,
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
#[derive(Clone, Debug)]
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
            shadow_pop: [
                shadow(12., 32., rgba(0x000000, 0.55)),
                edge(rgba(line, 0.08)),
            ],
            shadow_dialog: [
                shadow(24., 64., rgba(0x000000, 0.62)),
                edge(rgba(line, 0.10)),
            ],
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
            shadow_pop: [shadow(10., 28., rgba(line, 0.22)), edge(rgba(line, 0.12))],
            shadow_dialog: [shadow(24., 56., rgba(line, 0.30)), edge(rgba(line, 0.14))],
            focus_ring: ring(rgb(0xf3f2ea), accent_fg),
        }
    }

    /// `EMPORIO_THEME=light|dark` when set, otherwise the system's light or dark preference.
    pub fn pick(appearance: WindowAppearance) -> Self {
        match std::env::var("EMPORIO_THEME").as_deref() {
            Ok("light") => Self::light(),
            Ok("dark") => Self::dark(),
            _ => match appearance {
                WindowAppearance::Light | WindowAppearance::VibrantLight => Self::light(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
            },
        }
    }

    /// Switches to the theme for `window`'s appearance, redrawing only on a change.
    pub fn sync(window: &Window, cx: &mut App) {
        let theme = Self::pick(window.appearance());
        if cx.global::<Theme>().dark != theme.dark {
            cx.set_global(theme);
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
    pub const RADIUS_MD: f32 = 10.;
    pub const RADIUS_LG: f32 = 16.;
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

/// The type scale (px).
pub mod text {
    pub const MICRO: f32 = 11.;
    pub const XS: f32 = 12.;
    pub const SM: f32 = 13.;
    pub const BASE: f32 = 14.;
    pub const MD: f32 = 16.;
    pub const LG: f32 = 20.;
    pub const XL: f32 = 24.;
    pub const XXL: f32 = 32.;
    pub const XXXL: f32 = 44.;
}

pub mod weight {
    use gpui::FontWeight;

    pub const MEDIUM: FontWeight = FontWeight::MEDIUM;
    pub const STRONG: FontWeight = FontWeight::SEMIBOLD;
    /// The hero title only.
    pub const BOLD: FontWeight = FontWeight::BOLD;
}

/// Font families, registered in `fonts.rs`.
pub const FONT: &str = "Geist";
pub const FONT_MONO: &str = "Geist Mono";

/// Figures and identifiers: `num` is tabular figures of the UI font (counts, percentages,
/// sizes, dates), `mono` is Geist Mono with the slashed zero (versions, app IDs, shortcuts).
pub trait FiguresExt: Styled + Sized {
    fn num(self) -> Self {
        self.font_features(FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])))
    }

    fn mono(self) -> Self {
        self.font_family(FONT_MONO)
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

    #[test]
    fn width_classes_split_at_the_breakpoints() {
        assert_eq!(WidthClass::of_width(px(639.)), WidthClass::Compact);
        assert_eq!(WidthClass::of_width(px(640.)), WidthClass::Medium);
        assert_eq!(WidthClass::of_width(px(1039.)), WidthClass::Medium);
        assert_eq!(WidthClass::of_width(px(1040.)), WidthClass::Expanded);
    }
}
