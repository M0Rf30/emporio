//! Add-ons: appstream `addon` components that extend an app (plugins, manuals, themes),
//! installed as runtimes (`runtime/<id>/<arch>/<branch>`).

use std::collections::HashMap;

use serde_json::Value;

use crate::keyfile::KeyFile;

/// One `<component type="addon">`. The same id appears once per branch in a catalog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Addon {
    /// `org.gimp.GIMP.Plugin.Resynthesizer`
    pub id: String,
    pub name: String,
    pub summary: String,
    /// `<extends>` ids, without a trailing `.desktop`.
    pub extends: Vec<String>,
    /// `<bundle type="flatpak">`: `runtime/org.gimp.GIMP.Plugin.Resynthesizer/x86_64/3`.
    pub bundle: Option<String>,
    /// The bundle's `sdk=` branch (`50` for `org.gnome.Sdk/x86_64/50`), the runtime the add-on was built on.
    pub sdk_branch: Option<String>,
    pub remote: String,
}

impl Addon {
    fn bundle_part(&self, index: usize) -> Option<&str> {
        self.bundle
            .as_deref()
            .and_then(|b| b.split('/').nth(index))
            .filter(|s| !s.is_empty())
    }

    pub fn arch(&self) -> Option<&str> {
        self.bundle_part(2)
    }

    /// Branch from the bundle ref, defaulting to `stable`.
    pub fn branch(&self) -> &str {
        self.bundle_part(3).unwrap_or("stable")
    }
}

/// An extension point of an app, from its metadata: `[Extension org.gimp.GIMP.Plugin]`
/// with `version=3`. Add-ons whose id starts with `name` plug into it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionPoint {
    pub name: String,
    /// `version` and `versions`; empty means "the app's own branch".
    pub versions: Vec<String>,
}

impl ExtensionPoint {
    /// Every `[Extension <name>]` group.
    pub fn from_keyfile(file: &KeyFile) -> Vec<ExtensionPoint> {
        file.groups
            .iter()
            .filter_map(|(group, keys)| {
                let name = group.strip_prefix("Extension ")?;
                let mut versions = Vec::new();
                for (key, value) in keys {
                    if key == "version" || key == "versions" {
                        versions.extend(
                            value
                                .split(';')
                                .map(str::trim)
                                .filter(|v| !v.is_empty())
                                .map(str::to_string),
                        );
                    }
                }
                Some(ExtensionPoint {
                    name: name.trim().to_string(),
                    versions,
                })
            })
            .collect()
    }

    /// Flathub's summary `metadata.extensions`: `{name: {"version": "3", "versions": null, ...}}`.
    pub fn from_flathub(extensions: &HashMap<String, Value>) -> Vec<ExtensionPoint> {
        let mut points: Vec<ExtensionPoint> = extensions
            .iter()
            .map(|(name, fields)| {
                let mut versions = Vec::new();
                for key in ["version", "versions"] {
                    if let Some(text) = fields.get(key).and_then(Value::as_str) {
                        versions.extend(
                            text.split(';')
                                .map(str::trim)
                                .filter(|v| !v.is_empty())
                                .map(str::to_string),
                        );
                    }
                }
                ExtensionPoint {
                    name: name.clone(),
                    versions,
                }
            })
            .collect();
        points.sort_by(|a, b| a.name.cmp(&b.name));
        points
    }

    fn accepts(&self, addon_id: &str) -> bool {
        addon_id
            .strip_prefix(&self.name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    }
}

/// One entry per add-on id out of `candidates` (every branch the catalog lists), sorted by name.
///
/// With extension points known, an add-on needs one that accepts its id and a candidate on
/// one of its versions (`app_branch` when it names none); the newest such candidate wins.
/// An id no point accepts, or no points at all, falls back to the candidate built on
/// `runtime_branch`, else the last listed (the catalog lists branches oldest first).
pub fn select<'a>(
    candidates: impl IntoIterator<Item = &'a Addon>,
    points: &[ExtensionPoint],
    app_branch: &str,
    runtime_branch: Option<&str>,
) -> Vec<&'a Addon> {
    let mut order: Vec<&str> = Vec::new();
    let mut by_id: HashMap<&str, Vec<&'a Addon>> = HashMap::new();
    for addon in candidates {
        by_id.entry(addon.id.as_str()).or_insert_with(|| {
            order.push(addon.id.as_str());
            Vec::new()
        });
        by_id
            .get_mut(addon.id.as_str())
            .expect("just inserted")
            .push(addon);
    }
    let mut chosen: Vec<&'a Addon> = order
        .into_iter()
        .filter_map(|id| {
            let versions = &by_id[id];
            match points
                .iter()
                .filter(|p| p.accepts(id))
                .max_by_key(|p| p.name.len())
            {
                Some(point) => {
                    let wanted: Vec<&str> = if point.versions.is_empty() {
                        vec![app_branch]
                    } else {
                        point.versions.iter().map(String::as_str).collect()
                    };
                    versions
                        .iter()
                        .rev()
                        .find(|a| wanted.contains(&a.branch()))
                        .copied()
                }
                None => runtime_branch
                    .and_then(|rb| {
                        versions
                            .iter()
                            .rev()
                            .find(|a| a.sdk_branch.as_deref() == Some(rb))
                    })
                    .or(versions.last())
                    .copied(),
            }
        })
        .collect();
    chosen.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addon(id: &str, name: &str, branch: &str, sdk: &str) -> Addon {
        Addon {
            id: id.into(),
            name: name.into(),
            extends: vec!["org.gimp.GIMP".into()],
            bundle: Some(format!("runtime/{id}/x86_64/{branch}")),
            sdk_branch: Some(sdk.into()),
            remote: "flathub".into(),
            ..Addon::default()
        }
    }

    fn pick<'a>(
        all: &'a [Addon],
        points: &[ExtensionPoint],
        runtime: Option<&str>,
    ) -> Vec<(&'a str, &'a str)> {
        select(all, points, "stable", runtime)
            .into_iter()
            .map(|a| (a.name.as_str(), a.branch()))
            .collect()
    }

    #[test]
    fn bundle_parts() {
        let a = addon("org.x.Plugin.A", "A", "2-40", "46");
        assert_eq!(a.arch(), Some("x86_64"));
        assert_eq!(a.branch(), "2-40");
        assert_eq!(Addon::default().branch(), "stable");
    }

    #[test]
    fn extension_points_from_metadata() {
        let kf = KeyFile::parse(
            "[Application]\nname=x\n[Extension org.gimp.GIMP.Plugin]\nversion=3\ndirectory=extensions\n\
             [Extension org.gimp.GIMP.Debug]\nversions=a;b;\n[Extension org.gimp.GIMP.Sources]\ndirectory=s\n",
        );
        let points = ExtensionPoint::from_keyfile(&kf);
        assert_eq!(points.len(), 3);
        assert_eq!(
            points[0],
            ExtensionPoint {
                name: "org.gimp.GIMP.Plugin".into(),
                versions: vec!["3".into()]
            }
        );
        assert_eq!(points[1].versions, ["a", "b"]);
        assert!(points[2].versions.is_empty());
    }

    #[test]
    fn extension_points_from_flathub() {
        let json: HashMap<String, Value> = serde_json::from_value(serde_json::json!({
            "org.gimp.GIMP.Plugin": {"version": "3", "versions": null, "directory": "extensions"},
            "org.gimp.GIMP.Manual": {"version": null, "versions": "3.2;3.0"}
        }))
        .unwrap();
        let points = ExtensionPoint::from_flathub(&json);
        assert_eq!(points[0].name, "org.gimp.GIMP.Manual");
        assert_eq!(points[0].versions, ["3.2", "3.0"]);
        assert_eq!(points[1].versions, ["3"]);
    }

    #[test]
    fn point_versions_choose_the_branch() {
        let all = [
            addon(
                "org.gimp.GIMP.Plugin.Resynthesizer",
                "Resynthesizer",
                "2-3.36",
                "3.36",
            ),
            addon(
                "org.gimp.GIMP.Plugin.Resynthesizer",
                "Resynthesizer",
                "2-40",
                "46",
            ),
            addon(
                "org.gimp.GIMP.Plugin.Resynthesizer",
                "Resynthesizer",
                "3",
                "50",
            ),
            addon("org.gimp.GIMP.Plugin.Old", "Old plugin", "2-40", "46"),
        ];
        let points = [ExtensionPoint {
            name: "org.gimp.GIMP.Plugin".into(),
            versions: vec!["3".into()],
        }];
        // `Old` only exists on a branch the app does not use: not offered.
        assert_eq!(pick(&all, &points, None), [("Resynthesizer", "3")]);
        // An add-on id outside every known point is not filtered by it.
        let other = [ExtensionPoint {
            name: "org.gimp.GIMP.Manual".into(),
            versions: vec!["3".into()],
        }];
        assert_eq!(
            pick(&all, &other, None),
            [("Old plugin", "2-40"), ("Resynthesizer", "3")]
        );
    }

    #[test]
    fn the_most_specific_point_wins() {
        let all = [
            addon("org.x.Foo.Debug.Bar", "Bar", "1", "46"),
            addon("org.x.Foo.Debug.Bar", "Bar", "2", "46"),
        ];
        let point = |name: &str, version: &str| ExtensionPoint {
            name: name.into(),
            versions: vec![version.into()],
        };
        // Whatever the order, `org.x.Foo.Debug` decides, not its shorter prefix.
        for points in [
            [point("org.x.Foo", "1"), point("org.x.Foo.Debug", "2")],
            [point("org.x.Foo.Debug", "2"), point("org.x.Foo", "1")],
        ] {
            assert_eq!(pick(&all, &points, None), [("Bar", "2")]);
        }
    }

    #[test]
    fn without_points_the_runtime_decides() {
        let all = [
            addon("org.x.App.Plugin.A", "A", "1", "46"),
            addon("org.x.App.Plugin.A", "A", "2", "50"),
            addon("org.x.App.Plugin.A", "A", "3", "51"),
        ];
        assert_eq!(pick(&all, &[], Some("50")), [("A", "2")]);
        assert_eq!(pick(&all, &[], Some("99")), [("A", "3")]);
        assert_eq!(pick(&all, &[], None), [("A", "3")]);
    }

    #[test]
    fn point_without_versions_means_the_app_branch() {
        let all = [
            addon("org.x.App.Debug", "Debug", "stable", "1"),
            addon("org.x.App.Debug", "Debug", "beta", "1"),
        ];
        let points = [ExtensionPoint {
            name: "org.x.App.Debug".into(),
            versions: vec![],
        }];
        assert_eq!(pick(&all, &points, None), [("Debug", "stable")]);
        // `org.x.App.DebugTools` is not under the point `org.x.App.Debug`.
        assert!(!points[0].accepts("org.x.App.DebugTools"));
    }
}
