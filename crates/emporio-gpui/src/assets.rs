//! The SVG icons compiled into the binary, served to gpui's `svg()` by path.

use std::borrow::Cow;

use gpui::AssetRegistry;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        [$((
            concat!("icons/", $name, ".svg"),
            Cow::Borrowed(include_bytes!(concat!("../assets/icons/", $name, ".svg")).as_slice()),
        )),*]
    };
}

pub fn registry() -> AssetRegistry {
    AssetRegistry::from_iter(icons![
        "explore",
        "curated",
        "installed",
        "updates",
        "activity",
        "back",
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
    ])
}
