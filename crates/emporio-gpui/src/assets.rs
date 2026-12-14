//! The SVG icons compiled into the binary, served to gpui's `svg()` by path.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        [$((
            concat!("icons/", $name, ".svg"),
            include_bytes!(concat!("../assets/icons/", $name, ".svg")).as_slice(),
        )),*]
    };
}

/// The icons, by path.
pub struct Icons(&'static [(&'static str, &'static [u8])]);

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(self
            .0
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(self
            .0
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

pub fn source() -> Icons {
    Icons(ICONS)
}

static ICONS: &[(&str, &[u8])] = &icons![
    "explore",
    "curated",
    "installed",
    "updates",
    "activity",
    "back",
    "forward",
    "verified",
    "search",
    "close",
    "shield-check",
    "shield-alert",
    "warning",
    "info",
    "package",
    "chevron-down",
    "chevron-up",
    "bookmark",
    "bookmark-filled",
    "star",
    "star-filled",
    "user",
    "mark",
    "wordmark",
    "check",
    "clock",
    "lock",
    "refresh",
    "dots",
    "file-plus",
    "copy",
    "external",
    "chevron-left",
    "chevron-right",
    "arrow-up",
    "sliders",
    "wrench",
    "chip",
    "drive",
    "monitor",
    "keyboard",
    "camera",
    "usb",
    "gamepad",
    "globe",
    "play",
    "code",
    "briefcase",
    "image",
    "book",
    "grid",
    "key"
];
