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
        "queue",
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
        "user"
    ])
}
