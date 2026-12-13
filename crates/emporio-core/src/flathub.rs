//! The Flathub web API, `https://flathub.org/api/v2`.

use std::collections::HashMap;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::addons::ExtensionPoint;
use crate::appstream::description_blocks;
use crate::permissions::{FlathubPermissions, Permissions};
use crate::{App, Error, Icon, Release, Result, Screenshot, UrlKind};

pub(crate) const BASE: &str = "https://flathub.org/api/v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Collection {
    Popular,
    Trending,
    RecentlyUpdated,
    RecentlyAdded,
    Verified,
}

impl Collection {
    fn path(self) -> &'static str {
        match self {
            Collection::Popular => "popular",
            Collection::Trending => "trending",
            Collection::RecentlyUpdated => "recently-updated",
            Collection::RecentlyAdded => "recently-added",
            Collection::Verified => "verified",
        }
    }
}

/// One search or collection hit.
#[derive(Clone, Debug)]
pub struct Hit {
    /// The real app id (`org.mozilla.firefox`), not the sanitized `id` field of the API.
    pub id: String,
    pub name: String,
    pub summary: String,
    pub icon: Option<String>,
    pub installs_last_month: Option<u64>,
    pub verified: bool,
}

/// `/summary/{id}`: sizes and the permissions the app's `metadata` declares, for apps that
/// are not installed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// Bytes to download for the stable branch, without the runtime.
    pub download_size: Option<u64>,
    /// Bytes on disk once installed, without the runtime.
    pub installed_size: Option<u64>,
    pub permissions: Permissions,
    pub extensions: Vec<ExtensionPoint>,
}

#[derive(Deserialize)]
struct SummaryJson {
    download_size: Option<u64>,
    installed_size: Option<u64>,
    metadata: Option<SummaryMetadataJson>,
}

#[derive(Deserialize)]
struct SummaryMetadataJson {
    permissions: Option<FlathubPermissions>,
    extensions: Option<HashMap<String, Value>>,
}

impl From<SummaryJson> for Summary {
    fn from(json: SummaryJson) -> Summary {
        let (permissions, extensions) = match json.metadata {
            Some(m) => (
                m.permissions.map(Permissions::from).unwrap_or_default(),
                m.extensions
                    .as_ref()
                    .map(ExtensionPoint::from_flathub)
                    .unwrap_or_default(),
            ),
            None => (Permissions::default(), Vec::new()),
        };
        Summary {
            download_size: json.download_size,
            installed_size: json.installed_size,
            permissions,
            extensions,
        }
    }
}

#[derive(Clone)]
pub struct Flathub {
    agent: ureq::Agent,
}

impl Default for Flathub {
    fn default() -> Flathub {
        Flathub::new()
    }
}

/// An HTTP agent identifying as `emporio/<version>`.
pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .user_agent(concat!("emporio/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub(crate) fn http_error(e: ureq::Error) -> Error {
    Error::Http(e.to_string())
}

/// `/app-picks/app-of-the-day/{day}`.
#[derive(Deserialize)]
struct DayPickJson {
    app_id: Option<String>,
}

/// `/app-picks/apps-of-the-week/{day}`.
#[derive(Deserialize)]
struct WeekPicksJson {
    #[serde(default)]
    apps: Vec<WeekPickJson>,
}

#[derive(Deserialize)]
struct WeekPickJson {
    app_id: Option<String>,
    position: Option<u32>,
}

/// Flathub's editorial picks for one day.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picks {
    /// `YYYY-MM-DD`
    pub date: String,
    pub day: Option<String>,
    /// By position.
    pub week: Vec<String>,
}

impl Picks {
    fn new(date: &str, day: Option<DayPickJson>, week: Option<WeekPicksJson>) -> Picks {
        let mut week = week.map(|w| w.apps).unwrap_or_default();
        week.sort_by_key(|a| a.position.unwrap_or(u32::MAX));
        Picks {
            date: date.to_string(),
            day: day.and_then(|d| d.app_id).filter(|id| !id.is_empty()),
            week: week
                .into_iter()
                .filter_map(|a| a.app_id)
                .filter(|id| !id.is_empty())
                .collect(),
        }
    }

    /// The app of the day, then the apps of the week, each once.
    pub fn ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        for id in self.day.iter().chain(&self.week) {
            if !ids.contains(&id.as_str()) {
                ids.push(id);
            }
        }
        ids
    }
}

#[derive(Deserialize)]
struct HitsJson {
    hits: Vec<HitJson>,
}

#[derive(Deserialize)]
struct HitJson {
    app_id: Option<String>,
    name: Option<String>,
    summary: Option<String>,
    icon: Option<String>,
    installs_last_month: Option<u64>,
    verification_verified: Option<bool>,
}

impl From<HitJson> for Option<Hit> {
    fn from(h: HitJson) -> Option<Hit> {
        Some(Hit {
            id: h.app_id?,
            name: h.name.unwrap_or_default(),
            summary: h.summary.unwrap_or_default(),
            icon: h.icon,
            installs_last_month: h.installs_last_month,
            verified: h.verification_verified.unwrap_or(false),
        })
    }
}

#[derive(Deserialize)]
struct AppJson {
    id: String,
    name: Option<String>,
    summary: Option<String>,
    description: Option<String>,
    developer_name: Option<String>,
    project_license: Option<String>,
    categories: Option<Vec<String>>,
    keywords: Option<Vec<String>>,
    icon: Option<String>,
    screenshots: Option<Vec<ShotJson>>,
    releases: Option<Vec<ReleaseJson>>,
    urls: Option<HashMap<String, Option<String>>>,
    bundle: Option<BundleJson>,
    is_eol: Option<bool>,
    eol_reason: Option<String>,
    metadata: Option<HashMap<String, Value>>,
}

#[derive(Deserialize)]
struct ShotJson {
    caption: Option<String>,
    default: Option<bool>,
    #[serde(default)]
    sizes: Vec<SizeJson>,
}

#[derive(Deserialize)]
struct SizeJson {
    #[serde(default)]
    src: String,
    #[serde(default, deserialize_with = "text_or_number")]
    width: Option<String>,
    #[serde(default, deserialize_with = "text_or_number")]
    scale: Option<String>,
}

/// A string that Flathub sometimes sends as a number.
fn text_or_number<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::String(s)) => Some(s),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

/// `id` as one URL path segment.
fn segment(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[derive(Deserialize)]
struct ReleaseJson {
    version: Option<String>,
    #[serde(default, deserialize_with = "text_or_number")]
    timestamp: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize)]
struct BundleJson {
    value: Option<String>,
    runtime: Option<String>,
}

fn url_kind(key: &str) -> UrlKind {
    match key {
        "homepage" => UrlKind::Homepage,
        "bugtracker" => UrlKind::BugTracker,
        "donation" => UrlKind::Donation,
        "help" => UrlKind::Help,
        "translate" => UrlKind::Translate,
        "vcs_browser" => UrlKind::VcsBrowser,
        "contact" => UrlKind::Contact,
        _ => UrlKind::Other,
    }
}

/// Display order of the API's `urls` object, whose own order is arbitrary.
fn url_rank(key: &str) -> usize {
    const ORDER: [&str; 7] = [
        "homepage",
        "help",
        "bugtracker",
        "vcs_browser",
        "donation",
        "translate",
        "contact",
    ];
    ORDER.iter().position(|k| *k == key).unwrap_or(ORDER.len())
}

impl ShotJson {
    /// `full` is the widest image; the thumbnail the narrowest other one at least 224px wide.
    fn into_screenshot(self) -> Option<(bool, Screenshot)> {
        let mut sizes: Vec<(u32, String)> = self
            .sizes
            .into_iter()
            .filter(|s| !s.src.is_empty())
            .filter(|s| s.scale.as_deref().is_none_or(|scale| scale == "1x"))
            .map(|s| (s.width.and_then(|w| w.parse().ok()).unwrap_or(0), s.src))
            .collect();
        sizes.sort_by_key(|s| s.0);
        let (_, full) = sizes.pop()?;
        let thumbnail = sizes.into_iter().find(|s| s.0 >= 224).map(|s| s.1);
        Some((
            self.default.unwrap_or(false),
            Screenshot {
                caption: self.caption.filter(|c| !c.is_empty()),
                full,
                thumbnail,
            },
        ))
    }
}

impl From<AppJson> for App {
    fn from(a: AppJson) -> App {
        let verified = a
            .metadata
            .as_ref()
            .and_then(|m| m.get("flathub::verification::verified"))
            .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
        let mut urls: Vec<(String, String)> = a
            .urls
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(kind, url)| Some((kind, url.filter(|u| !u.is_empty())?)))
            .collect();
        urls.sort_by(|a, b| {
            url_rank(&a.0)
                .cmp(&url_rank(&b.0))
                .then_with(|| a.0.cmp(&b.0))
        });
        let mut shots: Vec<(bool, Screenshot)> = a
            .screenshots
            .unwrap_or_default()
            .into_iter()
            .filter_map(ShotJson::into_screenshot)
            .collect();
        shots.sort_by_key(|(default, _)| !default);
        let mut releases: Vec<Release> = a
            .releases
            .unwrap_or_default()
            .into_iter()
            .map(|r| Release {
                version: r.version.unwrap_or_default(),
                timestamp: r.timestamp.and_then(|t| t.parse().ok()),
                description: r
                    .description
                    .map(|d| description_blocks(&d))
                    .unwrap_or_default(),
            })
            .collect();
        releases.sort_by_key(|r| std::cmp::Reverse(r.timestamp.unwrap_or(i64::MIN)));
        let (bundle, runtime) = match a.bundle {
            Some(b) => (b.value, b.runtime),
            None => (None, None),
        };
        App {
            id: a.id,
            name: a.name.unwrap_or_default(),
            summary: a.summary.unwrap_or_default(),
            description: a
                .description
                .map(|d| description_blocks(&d))
                .unwrap_or_default(),
            developer: a.developer_name.filter(|d| !d.is_empty()),
            license: a.project_license.filter(|l| !l.is_empty()),
            categories: a.categories.unwrap_or_default(),
            keywords: a.keywords.unwrap_or_default(),
            icon: a.icon.filter(|i| !i.is_empty()).map(Icon::Remote),
            screenshots: shots.into_iter().map(|(_, s)| s).collect(),
            releases,
            urls: urls
                .into_iter()
                .map(|(kind, url)| (url_kind(&kind), url))
                .collect(),
            bundle,
            runtime,
            remote: "flathub".to_string(),
            scope: None,
            verified,
            eol: a.is_eol.unwrap_or(false).then(|| {
                a.eol_reason
                    .filter(|r| !r.is_empty())
                    .unwrap_or_else(|| crate::fl!("core-eol-default"))
            }),
        }
    }
}

impl Flathub {
    pub fn new() -> Flathub {
        Flathub {
            agent: agent(Duration::from_secs(30)),
        }
    }

    /// Like [`Flathub::new`], giving up on a request after `timeout`.
    pub fn with_timeout(timeout: Duration) -> Flathub {
        Flathub {
            agent: agent(timeout),
        }
    }

    /// Flathub's editorial picks for `day` (`YYYY-MM-DD`). One of the two answering is
    /// enough; the error of the first is returned when neither does.
    pub fn picks(&self, day: &str) -> Result<Picks> {
        let today = self
            .agent
            .get(&format!("{BASE}/app-picks/app-of-the-day/{day}"))
            .call()
            .map_err(http_error)
            .and_then(|mut r| r.body_mut().read_json::<DayPickJson>().map_err(http_error));
        let week = self
            .agent
            .get(&format!("{BASE}/app-picks/apps-of-the-week/{day}"))
            .call()
            .map_err(http_error)
            .and_then(|mut r| {
                r.body_mut()
                    .read_json::<WeekPicksJson>()
                    .map_err(http_error)
            });
        match (today, week) {
            (Err(e), Err(_)) => Err(e),
            (today, week) => Ok(Picks::new(day, today.ok(), week.ok())),
        }
    }

    pub fn collection(&self, collection: Collection, page: u32, per_page: u32) -> Result<Vec<Hit>> {
        let url = format!(
            "{BASE}/collection/{}?page={page}&per_page={per_page}",
            collection.path()
        );
        let json: HitsJson = self
            .agent
            .get(&url)
            .call()
            .map_err(http_error)?
            .body_mut()
            .read_json()
            .map_err(http_error)?;
        Ok(json.hits.into_iter().filter_map(Option::from).collect())
    }

    pub fn search(&self, query: &str) -> Result<Vec<Hit>> {
        let json: HitsJson = self
            .agent
            .post(&format!("{BASE}/search"))
            .send_json(serde_json::json!({ "query": query }))
            .map_err(http_error)?
            .body_mut()
            .read_json()
            .map_err(http_error)?;
        Ok(json.hits.into_iter().filter_map(Option::from).collect())
    }

    /// `/summary/{id}`: sizes, permissions and extension points. 404 for ids Flathub lacks.
    pub fn summary(&self, id: &str) -> Result<Summary> {
        let json: SummaryJson = self
            .agent
            .get(&format!("{BASE}/summary/{}", segment(id)))
            .call()
            .map_err(http_error)?
            .body_mut()
            .read_json()
            .map_err(http_error)?;
        Ok(json.into())
    }

    /// `/appstream/{id}` as a catalog entry (`remote` = "flathub").
    pub fn app(&self, id: &str) -> Result<App> {
        let json: AppJson = self
            .agent
            .get(&format!("{BASE}/appstream/{}", segment(id)))
            .call()
            .map_err(http_error)?
            .body_mut()
            .read_json()
            .map_err(http_error)?;
        Ok(json.into())
    }
}

/// How many people installed an app: `/stats/{id}`.
#[derive(Deserialize)]
struct StatsJson {
    installs_total: Option<u64>,
}

/// The age an app's OARS content rating asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct AgeRating {
    /// Years.
    pub minimum_age: u32,
    /// "Early Childhood", "Teen", ...
    pub label: Option<String>,
    /// Content categories rated above "none".
    pub flags: usize,
}

#[derive(Deserialize)]
struct RatingJson {
    #[serde(rename = "minimumAge")]
    minimum_age: Option<u32>,
    #[serde(rename = "minimumAgeText")]
    minimum_age_text: Option<String>,
    #[serde(default)]
    categories: Vec<RatingCategoryJson>,
}

#[derive(Deserialize)]
struct RatingCategoryJson {
    level: Option<String>,
}

#[derive(Deserialize)]
struct RatedJson {
    content_rating_details: Option<HashMap<String, RatingJson>>,
}

impl From<RatingJson> for Option<AgeRating> {
    fn from(r: RatingJson) -> Option<AgeRating> {
        Some(AgeRating {
            minimum_age: r.minimum_age?,
            label: r.minimum_age_text.filter(|t| !t.is_empty()),
            flags: r
                .categories
                .iter()
                .filter(|c| c.level.as_deref().is_some_and(|l| l != "none"))
                .count(),
        })
    }
}

impl Flathub {
    /// `/stats/{id}`: installs of the app since Flathub counts them. `None` when it has no
    /// figure; 404 for ids Flathub lacks.
    pub fn installs_total(&self, id: &str) -> Result<Option<u64>> {
        let json: StatsJson = self
            .agent
            .get(&format!("{BASE}/stats/{}", segment(id)))
            .call()
            .map_err(http_error)?
            .body_mut()
            .read_json()
            .map_err(http_error)?;
        Ok(json.installs_total)
    }

    /// The content rating of `/appstream/{id}`; `None` for apps without one.
    pub fn age_rating(&self, id: &str) -> Result<Option<AgeRating>> {
        let json: RatedJson = self
            .agent
            .get(&format!("{BASE}/appstream/{}", segment(id)))
            .call()
            .map_err(http_error)?
            .body_mut()
            .read_json()
            .map_err(http_error)?;
        Ok(json
            .content_rating_details
            .and_then(|details| details.into_values().next())
            .and_then(Option::from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_content_rating() {
        let json = serde_json::json!({"content_rating_details": {"en_US": {
            "minimumAge": 13, "minimumAgeText": "Teen",
            "categories": [{"id": "social", "level": "mild"}, {"id": "drugs", "level": "none"}]
        }}});
        let rated: RatedJson = serde_json::from_value(json).unwrap();
        let rating: Option<AgeRating> = rated
            .content_rating_details
            .unwrap()
            .into_values()
            .next()
            .unwrap()
            .into();
        assert_eq!(
            rating,
            Some(AgeRating {
                minimum_age: 13,
                label: Some("Teen".into()),
                flags: 1
            })
        );
        let none: RatedJson =
            serde_json::from_value(serde_json::json!({"content_rating_details": null})).unwrap();
        assert!(none.content_rating_details.is_none());
    }

    #[test]
    fn maps_appstream_json() {
        let json = serde_json::json!({
            "id": "org.x.App",
            "name": "X",
            "summary": "Does x",
            "description": "<p>Hello <em>there</em></p><ul><li>a</li></ul>",
            "developer_name": "Devs",
            "project_license": "MIT",
            "categories": ["Graphics"],
            "keywords": null,
            "icon": "https://dl.flathub.org/i.png",
            "screenshots": [
                {"caption": null, "sizes": [{"src": "small", "width": "100", "scale": "1x"}]},
                {"caption": "Main", "default": true, "sizes": [
                    {"src": "orig", "width": "1920", "scale": "1x"},
                    {"src": "752", "width": "752", "scale": "1x"},
                    {"src": "224", "width": "224", "scale": "1x"},
                    {"src": "2x", "width": "2000", "scale": "2x"},
                    {"src": "112", "width": "112", "scale": "1x"}]}
            ],
            "releases": [
                {"version": "1", "timestamp": "100", "description": null},
                {"version": "2", "timestamp": "200", "description": "<p>New</p>"}
            ],
            "urls": {"donation": "https://d", "homepage": "https://h", "faq": null},
            "bundle": {"value": "app/org.x.App/x86_64/stable", "runtime": "org.gnome.Platform/x86_64/47"},
            "is_eol": true,
            "metadata": {"flathub::verification::verified": true}
        });
        let app: App = serde_json::from_value::<AppJson>(json).unwrap().into();
        assert_eq!(app.remote, "flathub");
        assert!(app.verified);
        assert_eq!(app.eol.as_deref(), Some("No longer maintained"));
        assert_eq!(
            app.icon,
            Some(Icon::Remote("https://dl.flathub.org/i.png".into()))
        );
        assert_eq!(app.description.len(), 2);
        assert_eq!(
            app.urls,
            [
                (UrlKind::Homepage, "https://h".to_string()),
                (UrlKind::Donation, "https://d".to_string())
            ]
        );
        assert_eq!(app.screenshots[0].full, "orig");
        assert_eq!(app.screenshots[0].thumbnail.as_deref(), Some("224"));
        assert_eq!(app.screenshots[1].full, "small");
        assert_eq!(app.releases[0].version, "2");
        assert_eq!(app.runtime.as_deref(), Some("org.gnome.Platform/x86_64/47"));
    }

    #[test]
    fn tolerates_null_flags() {
        let json = serde_json::json!({
            "id": "com.brave.Browser", "is_eol": null,
            "screenshots": [{"caption": null, "default": null, "sizes": [{"src": "a", "width": "300", "scale": "1x"}]}]
        });
        let app: App = serde_json::from_value::<AppJson>(json).unwrap().into();
        assert_eq!(app.eol, None);
        assert_eq!(app.screenshots.len(), 1);
        let hits: HitsJson = serde_json::from_value(serde_json::json!({"hits": [
            {"app_id": "com.brave.Browser", "verification_verified": null}]}))
        .unwrap();
        assert!(!hits.hits[0].verification_verified.unwrap_or(false));
    }

    /// Hits keep the dotted `app_id`, not the sanitized `id`.
    #[test]
    fn hit_uses_app_id() {
        let json: HitsJson = serde_json::from_value(serde_json::json!({"hits": [
            {"id": "org_mozilla_firefox", "app_id": "org.mozilla.firefox", "name": "Firefox", "verification_verified": true},
            {"id": "broken"}
        ]}))
        .unwrap();
        let hits: Vec<Hit> = json.hits.into_iter().filter_map(Option::from).collect();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "org.mozilla.firefox");
        assert!(hits[0].verified);
    }

    #[test]
    fn picks_put_the_app_of_the_day_first_and_skip_repeats() {
        let day: DayPickJson =
            serde_json::from_str(r#"{"day":"2026-12-09","app_id":"org.gnome.Characters"}"#)
                .unwrap();
        let week: WeekPicksJson = serde_json::from_str(
            r#"{"apps":[
                {"app_id":"com.b.B","position":2,"isFullscreen":false},
                {"app_id":"org.gnome.Characters","position":3},
                {"app_id":"de.a.A","position":1},
                {"position":4},
                {"app_id":"","position":5}]}"#,
        )
        .unwrap();
        let picks = Picks::new("2026-12-09", Some(day), Some(week));
        assert_eq!(picks.day.as_deref(), Some("org.gnome.Characters"));
        assert_eq!(picks.ids(), ["org.gnome.Characters", "de.a.A", "com.b.B"]);
        let nothing = Picks::new("2026-12-09", None, None);
        assert!(nothing.ids().is_empty());
        let empty_week: WeekPicksJson = serde_json::from_str("{}").unwrap();
        assert!(
            Picks::new("2026-12-09", None, Some(empty_week))
                .ids()
                .is_empty()
        );
    }

    #[test]
    fn maps_summary_json() {
        let json = serde_json::json!({
            "download_size": 102614733u64,
            "installed_size": 268781568u64,
            "timestamp": 1,
            "metadata": {
                "runtime": "org.gnome.Platform/x86_64/51",
                "extensions": {
                    "org.gimp.GIMP.Plugin": {"version": "3", "versions": null, "directory": "extensions"},
                    "org.gimp.GIMP.Debug": {"version": null, "directory": "lib/debug"}
                },
                "permissions": {
                    "shared": ["ipc", "network"],
                    "sockets": ["fallback-x11", "wayland"],
                    "devices": ["all"],
                    "filesystems": ["host", "xdg-config/gtk-3.0:ro"],
                    "session-bus": {"talk": ["org.gtk.vfs.*"]}
                }
            }
        });
        let summary: Summary = serde_json::from_value::<SummaryJson>(json).unwrap().into();
        assert_eq!(
            (summary.download_size, summary.installed_size),
            (Some(102_614_733), Some(268_781_568))
        );
        assert_eq!(summary.permissions.shared, ["ipc", "network"]);
        assert_eq!(summary.permissions.filesystems.len(), 2);
        assert_eq!(summary.permissions.session_bus[0].name, "org.gtk.vfs.*");
        assert_eq!(
            summary
                .extensions
                .iter()
                .map(|e| (e.name.as_str(), e.versions.len()))
                .collect::<Vec<_>>(),
            [("org.gimp.GIMP.Debug", 0), ("org.gimp.GIMP.Plugin", 1)]
        );
    }

    #[test]
    fn summary_tolerates_missing_metadata() {
        let summary: Summary =
            serde_json::from_value::<SummaryJson>(serde_json::json!({"download_size": null}))
                .unwrap()
                .into();
        assert_eq!(summary, Summary::default());
        let nulls: Summary =
            serde_json::from_value::<SummaryJson>(serde_json::json!({"metadata": {"permissions": {"sockets": null, "session-bus": null}}})).unwrap().into();
        assert!(nulls.permissions.is_empty());
    }

    #[test]
    #[ignore = "talks to flathub.org"]
    fn live_api() {
        let hub = Flathub::new();
        let popular = hub.collection(Collection::Popular, 1, 5).unwrap();
        println!(
            "popular: {:?}",
            popular
                .iter()
                .map(|h| (&h.id, h.installs_last_month))
                .collect::<Vec<_>>()
        );
        assert_eq!(popular.len(), 5);
        let picks = hub.picks("2026-12-09").unwrap();
        println!("picks: {picks:?}");
        assert!(!picks.ids().is_empty());
        let found = hub.search("gimp").unwrap();
        println!(
            "search gimp: {:?}",
            found.iter().take(3).map(|h| &h.id).collect::<Vec<_>>()
        );
        assert!(found.iter().any(|h| h.id == "org.gimp.GIMP"));
        let app = hub.app("org.gimp.GIMP").unwrap();
        println!(
            "{} | {} | {} blocks | {} shots | {} releases | verified {} | {:?}",
            app.name,
            app.summary,
            app.description.len(),
            app.screenshots.len(),
            app.releases.len(),
            app.verified,
            app.urls.first()
        );
        assert_eq!(app.id, "org.gimp.GIMP");
        assert!(app.verified && !app.screenshots.is_empty());
        let summary = hub.summary("org.gimp.GIMP").unwrap();
        println!(
            "summary: {:?} {:?} {:?}",
            summary.download_size, summary.installed_size, summary.permissions
        );
        assert!(summary.download_size.is_some() && !summary.permissions.is_empty());
    }

    #[test]
    fn ids_are_encoded_as_one_path_segment() {
        assert_eq!(segment("org.gimp.GIMP"), "org.gimp.GIMP");
        assert_eq!(segment("a/b?c#d e"), "a%2Fb%3Fc%23d%20e");
    }

    #[test]
    fn numeric_sizes_and_timestamps_do_not_fail_the_entry() {
        let shot: ShotJson = serde_json::from_str(
            r#"{"sizes":[{"src":"a","width":752,"scale":1},{"width":"9"},{"src":"b","width":"1920"}]}"#,
        )
        .unwrap();
        let (_, shot) = shot.into_screenshot().unwrap();
        assert_eq!(shot.full, "b");
        let r: ReleaseJson = serde_json::from_str(r#"{"timestamp":1700000000}"#).unwrap();
        assert_eq!(r.timestamp.as_deref(), Some("1700000000"));
    }
}
