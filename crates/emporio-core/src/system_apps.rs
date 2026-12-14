//! Apps that ship with the operating system image.
//!
//! Their appstream data is the distribution's: the system catalog
//! (`/usr/share/swcatalog/xml/*.xml[.gz]`, or the legacy `/usr/share/app-info/xmls`) and the
//! `metainfo` file each package installs (`/usr/share/metainfo/*.{metainfo,appdata}.xml`).
//! Only components with a matching desktop file in `/usr/share/applications` are kept: those
//! are the ones a user can start. Inside a Flatpak sandbox the host's `/usr` is read under
//! `/run/host` (the manifest grants `host-os:ro`).
//!
//! Such an app is always installed, cannot be removed here and is updated with the OS, so it
//! has no Flatpak ref: [`App::system`] marks it and [`launch`] starts it through the host.

use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
};

use crate::{
    App, Error, Icon, Result,
    appstream::Catalog,
    keyfile::KeyFile,
    transaction::{Detached, host_command, start_detached},
};

/// Catalog directories under `/usr/share`, current name first.
const CATALOGS: [&str; 2] = ["swcatalog/xml", "app-info/xmls"];
/// Where the host's `/usr` is mounted inside a Flatpak sandbox.
const HOST_ROOT: &str = "/run/host";
/// The desktop files, on the host.
const APPLICATIONS: &str = "/usr/share/applications";
/// Icon sizes tried in hicolor, best first; `scalable` is an SVG.
const ICON_SIZES: [&str; 9] = [
    "128x128", "scalable", "256x256", "512x512", "192x192", "96x96", "64x64", "48x48", "32x32",
];

/// The apps of the running operating system, by name.
pub fn load() -> Vec<App> {
    let root = if crate::install::sandboxed() {
        Path::new(HOST_ROOT)
    } else {
        Path::new("/")
    };
    load_from(root)
}

/// [`load`] for the system whose root directory is `root`.
pub fn load_from(root: &Path) -> Vec<App> {
    let share = root.join("usr/share");
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    let mut take = |parsed: Vec<App>| {
        for mut app in parsed {
            if !seen.contains(&app.id) && complete(root, &mut app) {
                seen.insert(app.id.clone());
                apps.push(app);
            }
        }
    };
    for dir in CATALOGS {
        let dir = share.join(dir);
        let icons = dir.parent().unwrap_or(&share).join("icons");
        for file in files(&dir, |name| {
            name.ends_with(".xml") || name.ends_with(".xml.gz")
        }) {
            // Compose caches a catalog's icons under `icons/<origin>`, named like the file.
            let stem = file
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            let stem = stem.strip_suffix(".gz").unwrap_or(stem);
            let stem = stem.strip_suffix(".xml").unwrap_or(stem);
            take(parse(&file, &icons.join(stem)));
        }
    }
    for file in files(&share.join("metainfo"), |name| {
        name.ends_with(".metainfo.xml") || name.ends_with(".appdata.xml")
    }) {
        take(parse(&file, Path::new("")));
    }
    apps.sort_by_cached_key(|app| app.name.to_lowercase());
    apps
}

/// The files of `dir` whose name `wanted` accepts, in name order; none when it is missing.
fn files(dir: &Path, wanted: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_str().is_some_and(&wanted))
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files
}

fn parse(file: &Path, icons: &Path) -> Vec<App> {
    match Catalog::parse_file_with_icons(file, icons, "") {
        Ok(parsed) => parsed.apps,
        Err(e) => {
            log::warn!("system appstream {}: {e}", file.display());
            Vec::new()
        }
    }
}

/// What the desktop file says that the component may lack.
struct Desktop {
    name: Option<String>,
    comment: Option<String>,
    icon: Option<String>,
    categories: Vec<String>,
}

/// Makes `app` an app of the system: finds its desktop file and fills what the component
/// lacks from it. `false` when there is no launchable desktop file.
fn complete(root: &Path, app: &mut App) -> bool {
    let applications = root.join(APPLICATIONS.trim_start_matches('/'));
    let named = format!("{}.desktop", app.id);
    let found = app
        .launchable
        .iter()
        .chain(std::iter::once(&named))
        .filter(|name| is_file_name(name))
        .find_map(|name| Some((name.clone(), desktop(&applications.join(name))?)));
    let Some((name, entry)) = found else {
        return false;
    };
    app.launchable = Some(name);
    app.system = true;
    if app.name.is_empty() {
        app.name = entry.name.unwrap_or_else(|| app.id.clone());
    }
    if app.summary.is_empty() {
        app.summary = entry.comment.unwrap_or_default();
    }
    if app.categories.is_empty() {
        app.categories = entry.categories;
    }
    if !matches!(app.icon, Some(Icon::Local(_))) {
        let theme_name = entry.icon.as_deref().unwrap_or(&app.id);
        app.icon = icon(root, theme_name)
            .or_else(|| icon(root, &app.id))
            .map(Icon::Local)
            .or(app.icon.take());
    }
    true
}

/// A plain file name: `<id>.desktop`, never a path out of the applications directory.
fn is_file_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none()
}

/// The launchable entry in `path`: `None` when it is missing, not an application, or hidden.
fn desktop(path: &Path) -> Option<Desktop> {
    let keys = KeyFile::parse(&fs::read_to_string(path).ok()?);
    let get = |key: &str| {
        keys.get("Desktop Entry", key)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let hidden = |key: &str| keys.get("Desktop Entry", key) == Some("true");
    if keys
        .get("Desktop Entry", "Type")
        .is_some_and(|t| t != "Application")
        || hidden("NoDisplay")
        || hidden("Hidden")
    {
        return None;
    }
    Some(Desktop {
        name: get("Name"),
        comment: get("Comment"),
        icon: get("Icon"),
        categories: get("Categories")
            .map(|c| {
                c.split(';')
                    .filter(|c| !c.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// The file of the icon `name` (a theme name, or an absolute path on the system) in the
/// system's hicolor theme, else `/usr/share/pixmaps`; PNG before SVG at each size.
fn icon(root: &Path, name: &str) -> Option<PathBuf> {
    let under_root = |path: &Path| root.join(path.strip_prefix("/").unwrap_or(path));
    let image = |p: &Path| {
        p.is_file()
            && p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("png") || e.eq_ignore_ascii_case("svg"))
    };
    let direct = Path::new(name);
    if direct.is_absolute() {
        let path = under_root(direct);
        return (!path.components().any(|c| c == Component::ParentDir) && image(&path))
            .then_some(path);
    }
    if !is_file_name(name) {
        return None;
    }
    let share = root.join("usr/share");
    let hicolor = share.join("icons/hicolor");
    ICON_SIZES
        .iter()
        .map(|size| hicolor.join(size).join("apps"))
        .chain(std::iter::once(share.join("pixmaps")))
        .flat_map(|dir| ["png", "svg"].map(|ext| dir.join(format!("{name}.{ext}"))))
        .find(|p| image(p))
}

/// Starts `app` through the host's `gio launch` (`gtk-launch` when that is missing or fails),
/// so the desktop file's own `Exec`, environment and startup notification apply. Blocks for
/// a moment to report an early failure.
pub fn launch(app: &App) -> Result<()> {
    let desktop = app
        .launchable
        .clone()
        .unwrap_or_else(|| format!("{}.desktop", app.id));
    let path = Path::new(APPLICATIONS).join(&desktop);
    let gio = ["launch".to_string(), path.to_string_lossy().into_owned()];
    let Err(first) = start_detached(host_command("gio", &gio)) else {
        return Ok(());
    };
    if start_detached(host_command("gtk-launch", &[desktop])).is_ok() {
        return Ok(());
    }
    Err(Error::Io(match first {
        Detached::Spawn(e) => e,
        Detached::Exited(stderr) => {
            let stderr = String::from_utf8_lossy(&stderr);
            let line = stderr.lines().rev().find(|l| !l.trim().is_empty());
            std::io::Error::other(match line {
                Some(line) => line.trim().to_string(),
                None => crate::fl!("sysapps-launch-failed", name = app.name.as_str()),
            })
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("emporio-sysapps-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(root: &Path, path: &str, content: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn component(kind: &str, id: &str, extra: &str) -> String {
        format!(
            "<component type=\"{kind}\"><id>{id}</id><name>{id} name</name>\
             <summary>about {id}</summary>{extra}</component>"
        )
    }

    fn entry(extra: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName=Desk\nExec=x\n{extra}\n")
    }

    fn ids(apps: &[App]) -> Vec<&str> {
        apps.iter().map(|a| a.id.as_str()).collect()
    }

    #[test]
    fn only_components_with_a_launchable_desktop_file_are_kept() {
        let root = root("launchable");
        put(
            &root,
            "usr/share/metainfo/org.a.Viewer.metainfo.xml",
            &component("desktop-application", "org.a.Viewer", ""),
        );
        put(
            &root,
            "usr/share/applications/org.a.Viewer.desktop",
            &entry(""),
        );
        // No desktop file: not something to launch.
        put(
            &root,
            "usr/share/metainfo/org.b.Daemon.metainfo.xml",
            &component("console-application", "org.b.Daemon", ""),
        );
        // A desktop file that hides itself.
        put(
            &root,
            "usr/share/metainfo/org.c.Hidden.appdata.xml",
            &component("desktop-application", "org.c.Hidden", ""),
        );
        put(
            &root,
            "usr/share/applications/org.c.Hidden.desktop",
            &entry("NoDisplay=true"),
        );
        // Not an application at all.
        put(
            &root,
            "usr/share/metainfo/org.d.os.metainfo.xml",
            &component("operating-system", "org.d.os", ""),
        );
        put(&root, "usr/share/applications/org.d.os.desktop", &entry(""));

        let apps = load_from(&root);
        assert_eq!(ids(&apps), ["org.a.Viewer"]);
        assert!(apps[0].system);
        assert_eq!(apps[0].launchable.as_deref(), Some("org.a.Viewer.desktop"));
        assert_eq!(apps[0].summary, "about org.a.Viewer");
    }

    #[test]
    fn the_launchable_names_the_desktop_file_and_cannot_leave_the_directory() {
        let root = root("named");
        put(
            &root,
            "usr/share/metainfo/org.a.Edit.metainfo.xml",
            &component(
                "desktop-application",
                "org.a.Edit",
                "<launchable type=\"desktop-id\">edit.desktop</launchable>",
            ),
        );
        put(&root, "usr/share/applications/edit.desktop", &entry(""));
        put(
            &root,
            "usr/share/metainfo/org.a.Evil.metainfo.xml",
            &component(
                "desktop-application",
                "org.a.Evil",
                "<launchable type=\"desktop-id\">../../org.a.Evil.desktop</launchable>",
            ),
        );
        put(&root, "usr/share/org.a.Evil.desktop", &entry(""));

        let apps = load_from(&root);
        assert_eq!(ids(&apps), ["org.a.Edit"]);
        assert_eq!(apps[0].launchable.as_deref(), Some("edit.desktop"));
    }

    #[test]
    fn the_system_catalog_comes_first_and_an_id_is_listed_once() {
        let root = root("catalog");
        let catalog = format!(
            "<components origin=\"os\" version=\"0.16\">{}{}</components>",
            component(
                "desktop-application",
                "org.a.Viewer",
                "<project_license>MIT</project_license>"
            ),
            component("desktop-application", "org.a.Gz", ""),
        );
        let path = root.join("usr/share/swcatalog/xml");
        fs::create_dir_all(&path).unwrap();
        let mut gz = flate2::write::GzEncoder::new(
            fs::File::create(path.join("os.xml.gz")).unwrap(),
            flate2::Compression::fast(),
        );
        gz.write_all(catalog.as_bytes()).unwrap();
        gz.finish().unwrap();
        put(
            &root,
            "usr/share/app-info/xmls/legacy.xml",
            &format!(
                "<components>{}</components>",
                component("desktop-application", "org.a.Legacy", "")
            ),
        );
        // The package's own metainfo repeats the catalog's component.
        put(
            &root,
            "usr/share/metainfo/org.a.Viewer.metainfo.xml",
            &component(
                "desktop-application",
                "org.a.Viewer",
                "<project_license>GPL-2.0</project_license>",
            ),
        );
        for id in ["org.a.Viewer", "org.a.Gz", "org.a.Legacy"] {
            put(
                &root,
                &format!("usr/share/applications/{id}.desktop"),
                &entry(""),
            );
        }

        let apps = load_from(&root);
        assert_eq!(ids(&apps), ["org.a.Gz", "org.a.Legacy", "org.a.Viewer"]);
        let viewer = apps.iter().find(|a| a.id == "org.a.Viewer").unwrap();
        assert_eq!(viewer.license.as_deref(), Some("MIT"));
    }

    #[test]
    fn icons_come_from_hicolor_then_pixmaps_and_the_desktop_file_names_them() {
        let root = root("icons");
        for (id, icon_line) in [
            ("org.a.Svg", ""),
            ("org.a.Named", "Icon=custom-name"),
            ("org.a.Pix", "Icon=old"),
            ("org.a.Abs", "Icon=/usr/share/art/abs.png"),
            ("org.a.None", "Icon=missing"),
        ] {
            put(
                &root,
                &format!("usr/share/metainfo/{id}.metainfo.xml"),
                &component(
                    "desktop-application",
                    id,
                    "<icon type=\"stock\">stock-name</icon>",
                ),
            );
            put(
                &root,
                &format!("usr/share/applications/{id}.desktop"),
                &entry(icon_line),
            );
        }
        put(
            &root,
            "usr/share/icons/hicolor/scalable/apps/org.a.Svg.svg",
            "<svg/>",
        );
        put(
            &root,
            "usr/share/icons/hicolor/64x64/apps/org.a.Svg.png",
            "png",
        );
        put(
            &root,
            "usr/share/icons/hicolor/48x48/apps/custom-name.png",
            "png",
        );
        put(&root, "usr/share/pixmaps/old.png", "png");
        put(&root, "usr/share/art/abs.png", "png");

        let apps = load_from(&root);
        let icon_of = |id: &str| match apps.iter().find(|a| a.id == id).unwrap().icon.clone() {
            Some(Icon::Local(p)) => Some(p.strip_prefix(&root).unwrap().to_path_buf()),
            other => {
                assert!(other.is_none());
                None
            }
        };
        // The scalable icon comes before the 64 px PNG.
        assert_eq!(
            icon_of("org.a.Svg"),
            Some("usr/share/icons/hicolor/scalable/apps/org.a.Svg.svg".into())
        );
        assert_eq!(
            icon_of("org.a.Named"),
            Some("usr/share/icons/hicolor/48x48/apps/custom-name.png".into())
        );
        assert_eq!(
            icon_of("org.a.Pix"),
            Some("usr/share/pixmaps/old.png".into())
        );
        assert_eq!(icon_of("org.a.Abs"), Some("usr/share/art/abs.png".into()));
        assert_eq!(icon_of("org.a.None"), None);
    }

    #[test]
    #[ignore = "reads the real system (EMPORIO_SYSROOT, default /)"]
    fn real_system() {
        let root = std::env::var("EMPORIO_SYSROOT").unwrap_or_else(|_| "/".into());
        let apps = load_from(Path::new(&root));
        for app in &apps {
            println!(
                "{} {:?} {:?} {:?} {}",
                app.id,
                app.name,
                app.launchable,
                app.icon,
                app.releases.len()
            );
        }
        assert!(!apps.is_empty());
    }

    #[test]
    fn a_missing_system_has_no_apps() {
        assert!(load_from(&root("empty").join("nope")).is_empty());
    }
}
