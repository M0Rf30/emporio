//! The desktop's look as the Settings portal publishes it: light or dark, accent, the Mandara
//! palette, text scale and fonts (see the `io.github.m0rf30.Palette` namespace). Read once at
//! startup and followed live through `SettingChanged`, into the [`SystemLook`] global. With no
//! portal, or a key missing, the built-in look stays: nothing here is an error.

use std::collections::HashMap;

use gpui::{App, Global, Rgba};

use crate::{colour, theme::Theme};

const APPEARANCE: &str = "org.freedesktop.appearance";
const INTERFACE: &str = "org.gnome.desktop.interface";
const PALETTE: &str = "io.github.m0rf30.Palette";

/// Text scale limits, so that a stray value cannot make the UI unusable.
pub(crate) const SCALE_RANGE: (f32, f32) = (0.5, 3.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Dark,
    Light,
}

/// The colours of `io.github.m0rf30.Palette`. The background and the text are the minimum for
/// a palette to be used; every other key falls back to a colour derived from those two.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemPalette {
    pub bg: Rgba,
    pub fg: Rgba,
    pub panel: Option<Rgba>,
    pub surface: Option<Rgba>,
    pub surface_raised: Option<Rgba>,
    pub titlebar: Option<Rgba>,
    pub border: Option<Rgba>,
    pub accent: Option<Rgba>,
    pub accent_fg: Option<Rgba>,
    pub success: Option<Rgba>,
    pub warning: Option<Rgba>,
    pub error: Option<Rgba>,
}

/// What the desktop says about its look; the fonts are families that are installed.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemLook {
    pub scheme: Option<Scheme>,
    pub accent: Option<Rgba>,
    pub palette: Option<SystemPalette>,
    pub text_scale: f32,
    pub ui_font: Option<String>,
    pub mono_font: Option<String>,
}

impl Default for SystemLook {
    fn default() -> Self {
        Self {
            scheme: None,
            accent: None,
            palette: None,
            text_scale: 1.,
            ui_font: None,
            mono_font: None,
        }
    }
}

impl Global for SystemLook {}

/// One setting off the bus; anything of another type is [`Setting::Other`].
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    Text(String),
    Uint(u32),
    Float(f64),
    Color([f64; 3]),
    Other,
}

/// Settings by namespace, then key.
pub type Settings = HashMap<String, HashMap<String, Setting>>;

/// Fonts that count as the family of a GNOME font string like `Inter Semi-Bold 11`: the
/// string without its size, then without trailing style words, for each family of a list.
fn font_candidates(name: &str) -> Vec<String> {
    const STYLES: [&str; 20] = [
        "thin",
        "extra-light",
        "ultra-light",
        "light",
        "semi-light",
        "book",
        "regular",
        "normal",
        "medium",
        "semi-bold",
        "demi-bold",
        "bold",
        "extra-bold",
        "ultra-bold",
        "heavy",
        "black",
        "italic",
        "oblique",
        "condensed",
        "expanded",
    ];
    let mut candidates = Vec::new();
    for family in name.split(',') {
        let mut words: Vec<&str> = family.split_whitespace().collect();
        if words.last().is_some_and(|w| w.parse::<f32>().is_ok()) {
            words.pop();
        }
        while !words.is_empty() {
            candidates.push(words.join(" "));
            let last = words[words.len() - 1].to_lowercase();
            if words.len() > 1 && STYLES.contains(&last.as_str()) {
                words.pop();
            } else {
                break;
            }
        }
    }
    candidates
}

impl SystemLook {
    /// The look the portal's `settings` describe. `installed` tells whether a font family is
    /// available.
    pub fn from_settings(settings: &Settings, installed: impl Fn(&str) -> bool) -> Self {
        let get = |namespace: &str, key: &str| settings.get(namespace)?.get(key);
        let color = |key: &str| match get(PALETTE, key) {
            Some(Setting::Text(text)) => colour::parse_hex(text),
            _ => None,
        };
        let font = |key: &str| match get(INTERFACE, key) {
            Some(Setting::Text(name)) => font_candidates(name).into_iter().find(|f| installed(f)),
            _ => None,
        };

        let scheme = match get(APPEARANCE, "color-scheme") {
            Some(Setting::Uint(1)) => Some(Scheme::Dark),
            Some(Setting::Uint(2)) => Some(Scheme::Light),
            _ => None,
        };
        // Components out of 0 to 1 mean that no accent is set.
        let accent = match get(APPEARANCE, "accent-color") {
            Some(&Setting::Color([r, g, b]))
                if [r, g, b].iter().all(|c| (0. ..=1.).contains(c)) =>
            {
                Some(Rgba {
                    r: r as f32,
                    g: g as f32,
                    b: b as f32,
                    a: 1.,
                })
            }
            _ => None,
        };
        let palette = match (color("bg"), color("fg")) {
            (Some(bg), Some(fg)) => Some(SystemPalette {
                bg,
                fg,
                panel: color("panel"),
                surface: color("surface"),
                surface_raised: color("surface-raised"),
                titlebar: color("titlebar"),
                border: color("border"),
                accent: color("accent"),
                accent_fg: color("accent-fg"),
                success: color("success"),
                warning: color("warning"),
                error: color("error"),
            }),
            _ => None,
        };
        let text_scale = match get(INTERFACE, "text-scaling-factor") {
            Some(&Setting::Float(f)) if f.is_finite() && f > 0. => {
                (f as f32).clamp(SCALE_RANGE.0, SCALE_RANGE.1)
            }
            _ => 1.,
        };
        Self {
            scheme,
            accent,
            palette,
            text_scale,
            ui_font: font("font-name"),
            mono_font: font("monospace-font-name"),
        }
    }
}

/// Reads the portal, follows its changes, and keeps [`SystemLook`] and the [`Theme`] up to
/// date. Call before the theme is first built.
pub fn start(cx: &mut App) {
    #[cfg(target_os = "linux")]
    {
        let feed = portal::spawn();
        let mut settings = Settings::new();
        // The first read is quick when a portal answers; do not hold the start for a stuck one.
        let mut updates = feed.updates;
        if feed.ready.recv_timeout(portal::FIRST_READ).is_ok() {
            while let Ok(batch) = updates.try_recv() {
                merge(&mut settings, batch);
            }
        }
        apply(&settings, cx);
        cx.spawn(async move |cx| {
            use futures::StreamExt;
            while let Some(batch) = updates.next().await {
                merge(&mut settings, batch);
                cx.update(|cx| apply(&settings, cx));
            }
        })
        .detach();
    }
    #[cfg(not(target_os = "linux"))]
    cx.set_global(SystemLook::default());
}

#[cfg(target_os = "linux")]
fn merge(settings: &mut Settings, batch: Settings) {
    for (namespace, keys) in batch {
        settings.entry(namespace).or_default().extend(keys);
    }
}

/// Installs the look `settings` describe, redrawing when it changed.
fn apply(settings: &Settings, cx: &mut App) {
    let names = std::cell::OnceCell::new();
    let look = SystemLook::from_settings(settings, |family| {
        names
            .get_or_init(|| cx.text_system().all_font_names())
            .iter()
            .any(|n| n == family)
    });
    if cx.try_global::<SystemLook>() == Some(&look) {
        return;
    }
    crate::theme::set_families(look.ui_font.as_deref(), look.mono_font.as_deref());
    cx.set_global(look);
    Theme::refresh(cx.window_appearance(), cx);
    cx.refresh_windows();
}

#[cfg(target_os = "linux")]
mod portal {
    use std::{sync::mpsc, time::Duration};

    use futures::{StreamExt, channel::mpsc::UnboundedReceiver};
    use zbus::{Connection, OwnedVariant, Proxy, Variant};

    use super::{APPEARANCE, INTERFACE, PALETTE, Setting, Settings};

    /// How long the start waits for the first read.
    pub const FIRST_READ: Duration = Duration::from_millis(300);

    const DESTINATION: &str = "org.freedesktop.portal.Desktop";
    const PATH: &str = "/org/freedesktop/portal/desktop";
    const INTERFACE_NAME: &str = "org.freedesktop.portal.Settings";
    const NAMESPACES: [&str; 3] = [APPEARANCE, INTERFACE, PALETTE];

    pub struct Feed {
        /// Signalled once the first read is in `updates`.
        pub ready: mpsc::Receiver<()>,
        /// The first read, then the changes.
        pub updates: UnboundedReceiver<Settings>,
    }

    /// Starts watching the portal on a thread of its own.
    pub fn spawn() -> Feed {
        let (ready_tx, ready) = mpsc::channel();
        let (updates_tx, updates) = futures::channel::mpsc::unbounded();
        let spawned = std::thread::Builder::new()
            .name("emporio-look".into())
            .spawn(move || {
                if let Err(e) = futures::executor::block_on(watch(&ready_tx, &updates_tx)) {
                    log::debug!("not following the system look: {e}");
                }
            });
        if let Err(e) = spawned {
            log::debug!("not following the system look: {e}");
        }
        Feed { ready, updates }
    }

    fn setting(value: &Variant<'_>) -> Setting {
        match value {
            Variant::Variant(inner) => setting(inner),
            Variant::Str(s) => Setting::Text(s.to_string()),
            Variant::U32(u) => Setting::Uint(*u),
            Variant::F64(f) => Setting::Float(*f),
            Variant::Structure(s) => match s.fields() {
                [Variant::F64(r), Variant::F64(g), Variant::F64(b)] => Setting::Color([*r, *g, *b]),
                _ => Setting::Other,
            },
            _ => Setting::Other,
        }
    }

    async fn watch(
        ready: &mpsc::Sender<()>,
        updates: &futures::channel::mpsc::UnboundedSender<Settings>,
    ) -> zbus::Result<()> {
        let connection = Connection::session().await?;
        let proxy = Proxy::new(&connection, DESTINATION, PATH, INTERFACE_NAME).await?;
        // Subscribed before reading, so that no change falls between the two.
        let mut changes = proxy.receive_signal("SettingChanged").await?;
        let all: std::collections::HashMap<
            String,
            std::collections::HashMap<String, OwnedVariant>,
        > = proxy.call("ReadAll", &(&NAMESPACES[..],)).await?;
        let first = all
            .into_iter()
            .map(|(namespace, keys)| {
                let keys = keys.iter().map(|(k, v)| (k.clone(), setting(v))).collect();
                (namespace, keys)
            })
            .collect();
        if updates.unbounded_send(first).is_err() {
            return Ok(());
        }
        ready.send(()).ok();

        while let Some(message) = changes.next().await {
            let Ok((namespace, key, value)) = message
                .body()
                .deserialize::<(String, String, OwnedVariant)>()
            else {
                continue;
            };
            if !NAMESPACES.contains(&namespace.as_str()) {
                continue;
            }
            let batch =
                Settings::from([(namespace, [(key, setting(&value))].into_iter().collect())]);
            if updates.unbounded_send(batch).is_err() {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(entries: &[(&str, &str, Setting)]) -> Settings {
        let mut s = Settings::new();
        for (ns, key, value) in entries {
            s.entry((*ns).to_owned())
                .or_default()
                .insert((*key).to_owned(), value.clone());
        }
        s
    }

    fn text(s: &str) -> Setting {
        Setting::Text(s.into())
    }

    fn everything(_: &str) -> bool {
        true
    }

    #[test]
    fn nothing_published_is_the_built_in_look() {
        assert_eq!(
            SystemLook::from_settings(&Settings::new(), everything),
            SystemLook::default()
        );
    }

    #[test]
    fn scheme_accent_and_scale_are_read() {
        let s = settings(&[
            (APPEARANCE, "color-scheme", Setting::Uint(1)),
            (APPEARANCE, "accent-color", Setting::Color([1., 0., 0.5])),
            (INTERFACE, "text-scaling-factor", Setting::Float(1.25)),
        ]);
        let look = SystemLook::from_settings(&s, everything);
        assert_eq!(look.scheme, Some(Scheme::Dark));
        assert_eq!(look.text_scale, 1.25);
        let accent = look.accent.unwrap();
        assert_eq!((accent.r, accent.g, accent.b, accent.a), (1., 0., 0.5, 1.));

        let s = settings(&[(APPEARANCE, "color-scheme", Setting::Uint(2))]);
        assert_eq!(
            SystemLook::from_settings(&s, everything).scheme,
            Some(Scheme::Light)
        );
    }

    #[test]
    fn no_preference_unset_accent_and_absurd_scale_are_ignored() {
        let s = settings(&[
            (APPEARANCE, "color-scheme", Setting::Uint(0)),
            (APPEARANCE, "accent-color", Setting::Color([-1., -1., -1.])),
            (INTERFACE, "text-scaling-factor", Setting::Float(0.)),
        ]);
        let look = SystemLook::from_settings(&s, everything);
        assert_eq!(
            (look.scheme, look.accent, look.text_scale),
            (None, None, 1.)
        );

        let s = settings(&[(INTERFACE, "text-scaling-factor", Setting::Float(40.))]);
        assert_eq!(SystemLook::from_settings(&s, everything).text_scale, 3.);
    }

    #[test]
    fn a_palette_needs_its_background_and_text() {
        let s = settings(&[
            (PALETTE, "bg", text("#101010")),
            (PALETTE, "accent", text("#336699")),
        ]);
        assert!(SystemLook::from_settings(&s, everything).palette.is_none());

        let s = settings(&[
            (PALETTE, "bg", text("#101010")),
            (PALETTE, "fg", text("#f0f0f0")),
            (PALETTE, "surface-raised", text("#202020")),
            (PALETTE, "error", text("#cc0000cc")),
            (PALETTE, "warning", text("not a colour")),
            (PALETTE, "name", text("wallpaper · Tonal Spot")),
        ]);
        let palette = SystemLook::from_settings(&s, everything).palette.unwrap();
        assert_eq!(palette.surface_raised, colour::parse_hex("#202020"));
        assert_eq!(palette.error.unwrap().a, 0xcc as f32 / 255.);
        assert_eq!(palette.warning, None);
        assert_eq!(palette.panel, None);
    }

    #[test]
    fn font_strings_lose_their_size_and_style() {
        assert_eq!(font_candidates("Inter 11"), ["Inter"]);
        assert_eq!(font_candidates("Noto Sans 10.5"), ["Noto Sans"]);
        assert_eq!(
            font_candidates("Cantarell Bold Italic 12"),
            ["Cantarell Bold Italic", "Cantarell Bold", "Cantarell"]
        );
        assert_eq!(
            font_candidates("Fira Code, Monospace 9"),
            ["Fira Code", "Monospace"]
        );
        assert_eq!(font_candidates("Bold"), ["Bold"]);
        assert!(font_candidates("").is_empty());
    }

    #[test]
    fn only_installed_fonts_are_taken() {
        let s = settings(&[
            (INTERFACE, "font-name", text("Inter Medium 11")),
            (INTERFACE, "monospace-font-name", text("Ghost Mono 11")),
        ]);
        let look = SystemLook::from_settings(&s, |f| f == "Inter");
        assert_eq!(look.ui_font.as_deref(), Some("Inter"));
        assert_eq!(look.mono_font, None);
    }
}
