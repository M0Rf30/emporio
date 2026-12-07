//! Colour roles for the dark and light themes, kept in a gpui global.

use gpui::{App, Global, Rgba, rgb};

/// `rgba(r, g, b, alpha)` with the channels as one `0xRRGGBB`.
fn rgba(hex: u32, alpha: f32) -> Rgba {
    let mut c = rgb(hex);
    c.alpha = alpha;
    c
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub dark: bool,
    /// Window canvas, behind the sidebar and pages.
    pub bg: Rgba,
    /// Sidebar and page bodies.
    pub panel: Rgba,
    /// Cards, inputs, buttons.
    pub surface: Rgba,
    /// Hover and pressed states.
    pub surface_2: Rgba,
    pub fg: Rgba,
    pub fg_2: Rgba,
    pub muted: Rgba,
    pub border: Rgba,
    /// Fills: primary button, progress bar.
    pub accent: Rgba,
    /// Text on an `accent` fill.
    pub accent_fg: Rgba,
    /// Links in running text.
    pub link: Rgba,
    /// Selected sidebar item.
    pub accent_tint: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub error: Rgba,
}

impl Global for Theme {}

impl Theme {
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg: rgb(0x08090a),
            panel: rgb(0x0f1011),
            surface: rgb(0x16171a),
            surface_2: rgb(0x212226),
            fg: rgb(0xf7f8f8),
            fg_2: rgb(0xd0d6e0),
            muted: rgb(0x8a8f98),
            border: rgba(0xffffff, 0.08),
            accent: rgb(0x5e6ad2),
            accent_fg: rgb(0xffffff),
            link: rgb(0x949dfa),
            accent_tint: rgba(0x7170ff, 0.16),
            success: rgb(0x3fb950),
            warning: rgb(0xe3b341),
            error: rgb(0xf0524f),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            bg: rgb(0xeceef0),
            panel: rgb(0xffffff),
            surface: rgb(0xf6f7f8),
            surface_2: rgb(0xe6e9ec),
            fg: rgb(0x111214),
            fg_2: rgb(0x2c3036),
            muted: rgb(0x646a73),
            border: rgba(0x0f1216, 0.10),
            accent: rgb(0x5e6ad2),
            accent_fg: rgb(0xffffff),
            link: rgb(0x4650b8),
            accent_tint: rgba(0x5e6ad2, 0.11),
            success: rgb(0x1f883d),
            warning: rgb(0x9a6700),
            error: rgb(0xcf222e),
        }
    }

    /// The theme chosen at startup (`EMPORIO_THEME=light`, dark otherwise).
    pub fn from_env() -> Self {
        match std::env::var("EMPORIO_THEME").as_deref() {
            Ok("light") => Self::light(),
            _ => Self::dark(),
        }
    }

    pub fn get(cx: &App) -> Self {
        *cx.global::<Theme>()
    }
}
