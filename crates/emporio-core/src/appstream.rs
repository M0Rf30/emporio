//! The catalog: appstream components of every enabled remote, plus search.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use flate2::read::GzDecoder;
use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use crate::addons::Addon;
use crate::{App, Block, Error, Icon, Installation, Release, Remote, Result, Screenshot, UrlKind};

/// Every app of the given remotes, one entry per id: the default source of each (see
/// [`Catalog::load`]), with the other remotes, branches and installations that offer the same
/// id kept apart as [`Catalog::sources`]. Missing appstream files are skipped, not errors.
#[derive(Default)]
pub struct Catalog {
    apps: Vec<App>,
    index: HashMap<String, usize>,
    /// Every offering, default first, of the ids that have more than one.
    sources: HashMap<String, Vec<App>>,
    /// Lowercased search fields, parallel to `apps`.
    haystacks: Vec<Haystack>,
    /// Add-on components by the app id they extend; one entry per branch.
    addons: HashMap<String, Vec<Addon>>,
}

/// What one appstream file holds: the apps the store lists and the add-ons that extend them.
#[derive(Default)]
pub struct Parsed {
    pub apps: Vec<App>,
    pub addons: Vec<Addon>,
}

struct Haystack {
    id: String,
    /// Last dot-separated segment of the id: `gimp` for `org.gimp.GIMP`.
    id_tail: String,
    name: String,
    name_words: Vec<String>,
    keywords: Vec<String>,
    summary: String,
    developer: String,
}

impl Haystack {
    fn new(app: &App) -> Haystack {
        let id = app.id.to_lowercase();
        let name = app.name.to_lowercase();
        Haystack {
            id_tail: id.rsplit('.').next().unwrap_or_default().to_string(),
            name_words: name
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect(),
            name,
            id,
            keywords: app.keywords.iter().map(|k| k.to_lowercase()).collect(),
            summary: app.summary.to_lowercase(),
            developer: app.developer.as_deref().unwrap_or_default().to_lowercase(),
        }
    }

    /// The mean score of the terms; `None` when one of them matches nothing.
    fn score_all(&self, terms: &[&str]) -> Option<u32> {
        let mut total = 0;
        for term in terms {
            match self.score(term) {
                0 => return None,
                score => total += score,
            }
        }
        Some(total / terms.len() as u32)
    }

    /// How well one search term matches, 0 for no match. Matches at the start of a word
    /// count; a term found only inside a word counts for names alone, and only when it is
    /// long enough to mean something (`orf` is not in `Colorful`, `office` is in
    /// `LibreOffice`).
    fn score(&self, term: &str) -> u32 {
        let starts = |text: &str| {
            text.split(|c: char| !c.is_alphanumeric())
                .any(|w| w.starts_with(term))
        };
        if self.id == term || self.name == term {
            100
        } else if self.id_tail == term {
            90
        } else if self.name.starts_with(term) {
            80
        } else if self.id_tail.starts_with(term) || self.id.starts_with(term) {
            70
        } else if self.name_words.iter().any(|w| w.starts_with(term)) {
            60
        } else if self.id.split('.').skip(1).any(|s| s.starts_with(term)) {
            50
        } else if term.chars().count() >= MIN_INNER_MATCH && self.name.contains(term) {
            40
        } else if term.chars().count() >= MIN_INNER_MATCH && self.id.contains(term) {
            45
        } else if self.keywords.iter().any(|k| starts(k)) {
            30
        } else if starts(&self.summary) {
            20
        } else if term.chars().count() >= MIN_INNER_MATCH
            && !term.chars().all(char::is_alphanumeric)
            && (self.summary.contains(term) || self.keywords.iter().any(|k| k.contains(term)))
        {
            15
        } else if starts(&self.developer) {
            10
        } else {
            0
        }
    }
}

/// Search scores from this up are the best matches: the name or id is the query or starts
/// with it (the mean over the terms of a multi-word query).
pub const BEST_MATCH: u32 = 70;

/// The shortest term that may match inside a word of the name.
const MIN_INNER_MATCH: usize = 4;

/// The freedesktop main categories shown in the sidebar.
const MAIN_CATEGORIES: [&str; 13] = [
    "AudioVideo",
    "Audio",
    "Video",
    "Development",
    "Education",
    "Game",
    "Graphics",
    "Network",
    "Office",
    "Science",
    "Settings",
    "System",
    "Utility",
];

impl Catalog {
    /// Loads `<installation>/appstream/<remote>/<arch>/active/appstream.xml.gz` (or `.xml`)
    /// for each `(installation, remote)` pair. OCI remotes (`oci+https://`) have no OSTree
    /// `active` checkout: flatpak writes their file straight into `<arch>/`.
    ///
    /// An id offered by several remotes keeps every offering. The default one is the
    /// remote with the highest priority (`xa.prio`), then the user installation's, then the
    /// first in the caller's order; within a remote, `stable` comes before other branches.
    pub fn load(sources: &[(Installation, Remote)], arch: &str) -> Catalog {
        let mut ordered: Vec<&(Installation, Remote)> = sources
            .iter()
            .filter(|(_, remote)| remote.enabled)
            .collect();
        // Stable: the caller's remote order decides what is left.
        ordered.sort_by_key(|(installation, remote)| {
            (
                std::cmp::Reverse(remote.priority),
                installation.scope != crate::Scope::User,
            )
        });

        let mut catalog = Catalog::default();
        for (installation, remote) in ordered {
            let arch_dir = installation
                .path
                .join("appstream")
                .join(&remote.name)
                .join(arch);
            let file = [arch_dir.join("active"), arch_dir]
                .iter()
                .flat_map(|dir| ["appstream.xml.gz", "appstream.xml"].map(|name| dir.join(name)))
                .find(|path| path.is_file());
            let Some(file) = file else { continue };
            match Catalog::parse_file(&file, &remote.name) {
                Ok(mut parsed) => {
                    for app in &mut parsed.apps {
                        app.scope = Some(installation.scope);
                    }
                    parsed.apps.sort_by_key(|app| app.branch() != "stable");
                    catalog.extend(parsed.apps);
                    catalog.add_addons(parsed.addons);
                }
                Err(e) => log::warn!("appstream {}: {e}", file.display()),
            }
        }
        catalog
    }

    /// Indexes add-ons under every app they extend; an id on the same bundle twice is kept once.
    fn add_addons(&mut self, addons: Vec<Addon>) {
        for addon in addons {
            for extended in &addon.extends {
                // An app id may end in `.desktop`, and older add-ons name the desktop file
                // of an app whose id does not: index under both.
                for app in [Some(extended.as_str()), extended.strip_suffix(".desktop")]
                    .into_iter()
                    .flatten()
                {
                    let known = self.addons.entry(app.to_string()).or_default();
                    if !known
                        .iter()
                        .any(|a| a.id == addon.id && a.bundle == addon.bundle)
                    {
                        known.push(addon.clone());
                    }
                }
            }
        }
    }

    fn extend(&mut self, apps: Vec<App>) {
        for app in apps {
            let Some(&ix) = self.index.get(&app.id) else {
                self.index.insert(app.id.clone(), self.apps.len());
                self.haystacks.push(Haystack::new(&app));
                self.apps.push(app);
                continue;
            };
            let known = self
                .sources
                .entry(app.id.clone())
                .or_insert_with(|| vec![self.apps[ix].clone()]);
            if !known
                .iter()
                .any(|a| (a.scope, &a.remote, a.branch()) == (app.scope, &app.remote, app.branch()))
            {
                known.push(app);
            }
        }
    }

    /// Parses one appstream file; icons resolve against its `icons/` sibling directory.
    pub fn parse_file(path: &Path, remote: &str) -> Result<Parsed> {
        let icon_dir = path.parent().unwrap_or(Path::new(".")).join("icons");
        Catalog::parse_file_with_icons(path, &icon_dir, remote)
    }

    /// Parses one appstream file (`.xml`, or `.xml.gz`) whose `cached` icons live in
    /// `icon_dir/<width>x<height>/`. The root may be `<components>` or a single
    /// `<component>`, as in a metainfo file.
    pub fn parse_file_with_icons(path: &Path, icon_dir: &Path, remote: &str) -> Result<Parsed> {
        let file = BufReader::with_capacity(1 << 16, File::open(path)?);
        if path.extension().is_some_and(|e| e == "gz") {
            parse(
                BufReader::with_capacity(1 << 16, GzDecoder::new(file)),
                icon_dir,
                remote,
            )
        } else {
            parse(file, icon_dir, remote)
        }
    }

    /// Parses appstream XML from memory or any reader; see [`Catalog::parse_file_with_icons`].
    pub fn parse_reader(reader: impl BufRead, icon_dir: &Path, remote: &str) -> Result<Parsed> {
        parse(reader, icon_dir, remote)
    }

    pub fn len(&self) -> usize {
        self.apps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn apps(&self) -> &[App] {
        &self.apps
    }

    /// Every add-on component that extends `app_id`, one per id and branch, in file order
    /// (see [`crate::addons::select`] for picking the branch that fits an app).
    pub fn addons_for(&self, app_id: &str) -> &[Addon] {
        self.addons.get(app_id).map_or(&[], Vec::as_slice)
    }

    /// The default source of `id`.
    pub fn get(&self, id: &str) -> Option<&App> {
        self.index.get(id).map(|&i| &self.apps[i])
    }

    /// Every offering of `id` (remote, branch and installation), the default one first; empty
    /// when no remote lists it.
    pub fn sources(&self, id: &str) -> &[App] {
        match self.sources.get(id) {
            Some(all) => all,
            None => self
                .index
                .get(id)
                .map_or(&[], |&i| std::slice::from_ref(&self.apps[i])),
        }
    }

    /// Ranked matches for `query` (case-insensitive): the name or id being or starting with
    /// it, then a word of the name or an id segment, then keywords, summary and developer
    /// words, best first, at most `limit`. Every whitespace-separated term must match
    /// somewhere, and a term only inside a word counts for names alone.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&App> {
        self.search_scored(query, limit)
            .into_iter()
            .map(|(_, app)| app)
            .collect()
    }

    /// [`Catalog::search`] with each hit's score (see [`BEST_MATCH`]), for merging with
    /// other results.
    pub fn search_scored(&self, query: &str, limit: usize) -> Vec<(u32, &App)> {
        let query = query.to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(u32, usize)> = self
            .haystacks
            .iter()
            .enumerate()
            .filter_map(|(i, haystack)| Some((haystack.score_all(&terms)?, i)))
            .collect();
        hits.sort_unstable_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| self.haystacks[a.1].name.cmp(&self.haystacks[b.1].name))
                .then(a.1.cmp(&b.1))
        });
        hits.into_iter()
            .take(limit)
            .map(|(score, i)| (score, &self.apps[i]))
            .collect()
    }

    /// Distinct main categories (freedesktop main categories only) with app counts,
    /// most populated first.
    pub fn categories(&self) -> Vec<(String, usize)> {
        self.categories_where(|_| true)
    }

    /// [`Catalog::categories`] counting only the apps `keep` accepts.
    pub fn categories_where(&self, keep: impl Fn(&App) -> bool) -> Vec<(String, usize)> {
        let mut counts: Vec<(String, usize)> = MAIN_CATEGORIES
            .iter()
            .map(|&category| {
                let n = self
                    .apps
                    .iter()
                    .filter(|a| a.categories.iter().any(|c| c == category) && keep(a))
                    .count();
                (category.to_string(), n)
            })
            .filter(|(_, n)| *n > 0)
            .collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        counts
    }

    /// Apps listing `category`, by name.
    pub fn in_category(&self, category: &str) -> Vec<&App> {
        let mut apps: Vec<(&str, &App)> = self
            .haystacks
            .iter()
            .zip(&self.apps)
            .filter(|(_, app)| app.categories.iter().any(|c| c == category))
            .map(|(h, app)| (h.name.as_str(), app))
            .collect();
        apps.sort_by(|a, b| a.0.cmp(b.0));
        apps.into_iter().map(|(_, app)| app).collect()
    }
}

/// [`Catalog::search`] over a few apps that are not in a catalog (the installed ones the
/// remotes do not list), unsorted: the hits with their scores.
pub fn search_among<'a>(
    apps: impl IntoIterator<Item = &'a App>,
    query: &str,
) -> Vec<(u32, &'a App)> {
    let query = query.to_lowercase();
    let terms: Vec<&str> = query.split_whitespace().collect();
    if terms.is_empty() {
        return Vec::new();
    }
    apps.into_iter()
        .filter_map(|app| Some((Haystack::new(app).score_all(&terms)?, app)))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    Component,
    Id,
    Name,
    Summary,
    License,
    Developer,
    DeveloperName,
    Description,
    P,
    Ul,
    Ol,
    Li,
    Category,
    Keyword,
    Url,
    Icon,
    Screenshot,
    Caption,
    Image,
    Release,
    Bundle,
    Launchable,
    Value,
    Extends,
    ContentRating,
    ContentAttribute,
    Other,
}

impl Tag {
    fn of(name: &str) -> Tag {
        match name {
            "component" => Tag::Component,
            "id" => Tag::Id,
            "name" => Tag::Name,
            "summary" => Tag::Summary,
            "project_license" => Tag::License,
            "developer" => Tag::Developer,
            "developer_name" => Tag::DeveloperName,
            "description" => Tag::Description,
            "p" => Tag::P,
            "ul" => Tag::Ul,
            "ol" => Tag::Ol,
            "li" => Tag::Li,
            "category" => Tag::Category,
            "keyword" => Tag::Keyword,
            "url" => Tag::Url,
            "icon" => Tag::Icon,
            "screenshot" => Tag::Screenshot,
            "caption" => Tag::Caption,
            "image" => Tag::Image,
            "release" => Tag::Release,
            "bundle" => Tag::Bundle,
            "launchable" => Tag::Launchable,
            "value" => Tag::Value,
            "extends" => Tag::Extends,
            "content_rating" => Tag::ContentRating,
            "content_attribute" => Tag::ContentAttribute,
            _ => Tag::Other,
        }
    }

    /// Tags whose text content is read.
    fn collects_text(self) -> bool {
        matches!(
            self,
            Tag::Id
                | Tag::Name
                | Tag::Summary
                | Tag::License
                | Tag::DeveloperName
                | Tag::P
                | Tag::Li
                | Tag::Category
                | Tag::Keyword
                | Tag::Url
                | Tag::Icon
                | Tag::Caption
                | Tag::Image
                | Tag::Bundle
                | Tag::Launchable
                | Tag::Value
                | Tag::Extends
                | Tag::ContentAttribute
        )
    }

    /// Tags whose attributes are read.
    fn has_attrs(self) -> bool {
        matches!(
            self,
            Tag::Component
                | Tag::Url
                | Tag::Icon
                | Tag::Screenshot
                | Tag::Image
                | Tag::Release
                | Tag::Bundle
                | Tag::Launchable
                | Tag::Value
                | Tag::ContentRating
                | Tag::ContentAttribute
        )
    }
}

#[derive(Default)]
struct Attrs {
    kind: Option<String>,
    width: Option<String>,
    height: Option<String>,
    scale: Option<String>,
    key: Option<String>,
    id: Option<String>,
    runtime: Option<String>,
    sdk: Option<String>,
    version: Option<String>,
    timestamp: Option<String>,
    date: Option<String>,
}

impl Attrs {
    fn read(e: &BytesStart<'_>) -> Attrs {
        let mut attrs = Attrs::default();
        for attr in e.attributes().flatten() {
            let slot = match attr.key.as_ref() {
                "type" => &mut attrs.kind,
                "width" => &mut attrs.width,
                "height" => &mut attrs.height,
                "scale" => &mut attrs.scale,
                "key" => &mut attrs.key,
                "id" => &mut attrs.id,
                "runtime" => &mut attrs.runtime,
                "sdk" => &mut attrs.sdk,
                "version" => &mut attrs.version,
                "timestamp" => &mut attrs.timestamp,
                "date" => &mut attrs.date,
                _ => continue,
            };
            if let Ok(value) = attr.normalized_value(XmlVersion::Implicit1_0) {
                *slot = Some(value.into_owned());
            }
        }
        attrs
    }

    fn width(&self) -> u32 {
        self.width
            .as_deref()
            .and_then(|w| w.parse().ok())
            .unwrap_or(0)
    }

    fn height(&self) -> u32 {
        self.height
            .as_deref()
            .and_then(|h| h.parse().ok())
            .unwrap_or(0)
    }

    /// Scale 1 (or unspecified).
    fn unscaled(&self) -> bool {
        self.scale.as_deref().is_none_or(|s| s == "1")
    }
}

#[derive(Default)]
struct ShotBuilder {
    default: bool,
    caption: Option<String>,
    /// `(is_source, width, url)`
    images: Vec<(bool, u32, String)>,
}

impl ShotBuilder {
    fn finish(self) -> Option<(bool, Screenshot)> {
        let full = self
            .images
            .iter()
            .filter(|i| i.0)
            .max_by_key(|i| i.1)
            .or_else(|| self.images.iter().max_by_key(|i| i.1))?
            .2
            .clone();
        let thumbnail = self
            .images
            .iter()
            .filter(|i| !i.0 && i.1 >= 224)
            .min_by_key(|i| i.1)
            .map(|i| i.2.clone());
        Some((
            self.default,
            Screenshot {
                caption: self.caption,
                full,
                thumbnail,
            },
        ))
    }
}

/// An app being assembled from one `<component>`.
#[derive(Default)]
struct Builder {
    app: App,
    /// `(width, height, file)` of `type="cached"` icons.
    cached_icons: Vec<(u32, u32, String)>,
    remote_icon: Option<String>,
    shot: ShotBuilder,
    /// `(is_default, screenshot)`
    shots: Vec<(bool, Screenshot)>,
    blocks: Vec<Block>,
    list: Option<(bool, Vec<String>)>,
    release_description: Vec<Block>,
    /// `type="addon"`: becomes an [`Addon`], not an app.
    is_addon: bool,
    /// `<extends>` ids.
    extends: Vec<String>,
    /// `sdk=` of the flatpak bundle.
    sdk: Option<String>,
    /// `(id, level)` of the `<content_attribute>`s of the `<content_rating>` being read.
    rating: Vec<(String, String)>,
}

/// A finished `<component>`.
enum Component {
    App(Box<App>),
    Addon(Addon),
}

fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn url_kind(kind: &str) -> UrlKind {
    match kind {
        "homepage" => UrlKind::Homepage,
        "bugtracker" => UrlKind::BugTracker,
        "donation" => UrlKind::Donation,
        "help" => UrlKind::Help,
        "translate" => UrlKind::Translate,
        "vcs-browser" => UrlKind::VcsBrowser,
        "contact" => UrlKind::Contact,
        _ => UrlKind::Other,
    }
}

/// Seconds since the epoch of `YYYY-MM-DD` (UTC midnight).
fn parse_date(date: &str) -> Option<i64> {
    let mut parts = date.get(..10)?.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400)
}

impl Builder {
    fn end(&mut self, tag: Tag, parent: Option<Tag>, attrs: &Attrs, text: &str) {
        match tag {
            // Only the component's own <id>, not <provides><id> or similar.
            Tag::Id if parent == Some(Tag::Component) => {
                self.app.id = text.trim().to_string();
            }
            Tag::Name if parent == Some(Tag::Developer) => {
                self.app.developer = Some(collapse(text))
            }
            Tag::Name if parent == Some(Tag::Component) => self.app.name = collapse(text),
            Tag::Summary => self.app.summary = collapse(text),
            Tag::License => self.app.license = Some(text.trim().to_string()),
            Tag::DeveloperName => {
                if self.app.developer.is_none() {
                    self.app.developer = Some(collapse(text));
                }
            }
            Tag::P => {
                let paragraph = collapse(text);
                if !paragraph.is_empty() {
                    self.blocks.push(Block::Paragraph(paragraph));
                }
            }
            Tag::Ul | Tag::Ol => {
                if let Some((ordered, items)) = self.list.take()
                    && !items.is_empty()
                {
                    self.blocks.push(Block::List { ordered, items });
                }
            }
            Tag::Li => {
                let item = collapse(text);
                if let Some((_, items)) = &mut self.list
                    && !item.is_empty()
                {
                    items.push(item);
                }
            }
            Tag::Description => {
                let blocks = std::mem::take(&mut self.blocks);
                if parent == Some(Tag::Release) {
                    self.release_description = blocks;
                } else {
                    self.app.description = blocks;
                }
            }
            Tag::Category => self.app.categories.push(text.trim().to_string()),
            Tag::Keyword => self.app.keywords.push(collapse(text)),
            // A release's own `<url type="details">` is not one of the app's links.
            Tag::Url if parent == Some(Tag::Component) => {
                let url = text.trim();
                if !url.is_empty() {
                    self.app.urls.push((
                        url_kind(attrs.kind.as_deref().unwrap_or_default()),
                        url.to_string(),
                    ));
                }
            }
            Tag::Icon => self.end_icon(attrs, text.trim()),
            Tag::Caption => self.shot.caption = Some(collapse(text)),
            Tag::Image => {
                let url = text.trim();
                if !url.is_empty() {
                    let source = attrs.kind.as_deref() != Some("thumbnail");
                    self.shot
                        .images
                        .push((source, attrs.width(), url.to_string()));
                }
            }
            Tag::Screenshot => {
                let mut shot = std::mem::take(&mut self.shot);
                shot.default = attrs.kind.as_deref() == Some("default");
                if let Some(done) = shot.finish() {
                    self.shots.push(done);
                }
            }
            Tag::Release => {
                let timestamp = attrs
                    .timestamp
                    .as_deref()
                    .and_then(|t| t.parse().ok())
                    .or_else(|| attrs.date.as_deref().and_then(parse_date));
                self.app.releases.push(Release {
                    version: attrs.version.clone().unwrap_or_default(),
                    timestamp,
                    description: std::mem::take(&mut self.release_description),
                });
            }
            Tag::Bundle => {
                if attrs.kind.as_deref() == Some("flatpak") {
                    self.app.bundle = Some(text.trim().to_string());
                    self.app.runtime = attrs.runtime.clone();
                    self.sdk = attrs.sdk.clone();
                }
            }
            Tag::Launchable if parent == Some(Tag::Component) => {
                let desktop_id = text.trim();
                if attrs.kind.as_deref() == Some("desktop-id")
                    && !desktop_id.is_empty()
                    && self.app.launchable.is_none()
                {
                    self.app.launchable = Some(desktop_id.to_string());
                }
            }
            Tag::Value => {
                if attrs.key.as_deref() == Some("flathub::verification::verified") {
                    self.app.verified = text.trim() == "true";
                }
            }
            Tag::ContentAttribute => {
                if let Some(id) = &attrs.id {
                    self.rating.push((id.clone(), text.trim().to_string()));
                }
            }
            // `oars-1.0` and `oars-1.1` share the attribute names and ages.
            Tag::ContentRating => {
                let attributes = std::mem::take(&mut self.rating);
                if attrs
                    .kind
                    .as_deref()
                    .is_some_and(|k| k.starts_with("oars-"))
                {
                    self.app.age_rating = Some(crate::content_rating::age_rating(
                        attributes
                            .iter()
                            .map(|(id, level)| (id.as_str(), level.as_str())),
                    ));
                }
            }
            Tag::Extends if parent == Some(Tag::Component) => {
                self.extends.push(text.trim().to_string());
            }
            Tag::Id
            | Tag::Name
            | Tag::Extends
            | Tag::Launchable
            | Tag::Url
            | Tag::Component
            | Tag::Developer
            | Tag::Other => {}
        }
    }

    /// The app's id is the name of its ref: some really end in `.desktop`
    /// (`org.telegram.desktop`). Only a component without an `app/` bundle may still carry
    /// the desktop file suffix of older appstream, which is dropped.
    fn settle_id(&mut self) {
        let name = self
            .app
            .bundle
            .as_deref()
            .and_then(|b| b.strip_prefix("app/"))
            .and_then(|b| b.split('/').next())
            .filter(|name| !name.is_empty());
        if let Some(name) = name {
            if name != self.app.id {
                name.clone_into(&mut self.app.id);
            }
        } else {
            let bare = without_desktop(&self.app.id).len();
            self.app.id.truncate(bare);
        }
    }

    fn end_icon(&mut self, attrs: &Attrs, text: &str) {
        if text.is_empty() || !attrs.unscaled() {
            return;
        }
        match attrs.kind.as_deref() {
            Some("cached") => {
                self.cached_icons
                    .push((attrs.width(), attrs.height(), text.to_string()))
            }
            Some("remote") if self.remote_icon.is_none() => {
                self.remote_icon = Some(text.to_string())
            }
            _ => {}
        }
    }

    fn finish(mut self, icon_dir: &Path, remote: &str) -> Option<Component> {
        if self.app.id.is_empty() {
            return None;
        }
        self.settle_id();
        self.app.remote = remote.to_string();
        if self.is_addon {
            let sdk_branch = self
                .sdk
                .as_deref()
                .and_then(|sdk| sdk.split('/').nth(2))
                .map(str::to_string);
            return Some(Component::Addon(Addon {
                id: self.app.id,
                name: self.app.name,
                summary: self.app.summary,
                extends: self.extends,
                bundle: self.app.bundle,
                sdk_branch,
                remote: self.app.remote,
            }));
        }
        self.app.icon = [128, 64]
            .iter()
            .find_map(|&size| {
                let (w, h, file) = self.cached_icons.iter().find(|i| i.0 == size)?;
                // The file name comes from the XML: it must stay inside the icon directory.
                if !Path::new(file)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                {
                    return None;
                }
                let path = icon_dir.join(format!("{w}x{h}")).join(file);
                path.is_file().then_some(Icon::Local(path))
            })
            .or(self.remote_icon.map(Icon::Remote));
        // `type="default"` first, otherwise file order.
        self.shots.sort_by_key(|(default, _)| !default);
        self.app.screenshots = self.shots.into_iter().map(|(_, s)| s).collect();
        self.app
            .releases
            .sort_by_key(|r| std::cmp::Reverse(r.timestamp.unwrap_or(i64::MIN)));
        Some(Component::App(Box::new(self.app)))
    }
}

fn without_desktop(id: &str) -> &str {
    id.strip_suffix(".desktop").unwrap_or(id)
}

/// The component of `id` among those a deploy or bundle ships for itself, under that id. A
/// metainfo file names no bundle, so its `.desktop` suffix may or may not be part of the id.
pub(crate) fn component_for(mut apps: Vec<App>, id: &str) -> Option<App> {
    let ix = apps.iter().position(|a| a.id == id).or_else(|| {
        apps.iter()
            .position(|a| without_desktop(&a.id) == without_desktop(id))
    })?;
    let mut app = apps.swap_remove(ix);
    if app.id != id {
        id.clone_into(&mut app.id);
    }
    Some(app)
}

/// Flattens an HTML or AppStream description (`<p>`, `<ul>`, `<ol>`, `<li>`) into blocks; also
/// the notes of a firmware release.
pub fn description_blocks(html: &str) -> Vec<Block> {
    // Input that closes the wrapper could add components of its own.
    if !html.to_ascii_lowercase().contains("</description") {
        let xml = format!(
            "<components><component type=\"desktop-application\"><id>x</id>\
             <description>{}</description></component></components>",
            xmlize(html)
        );
        match parse(xml.as_bytes(), Path::new(""), "") {
            Ok(mut parsed) => {
                if let Some(app) = parsed.apps.pop() {
                    return app.description;
                }
            }
            Err(e) => log::debug!("description markup: {e}"),
        }
    }
    // Malformed markup: keep the text, lose the structure.
    let text = collapse(&strip_tags(html));
    if text.is_empty() {
        Vec::new()
    } else {
        vec![Block::Paragraph(text)]
    }
}

/// A few HTML entities XML does not define, as they show up in descriptions.
fn html_entity(name: &str) -> Option<char> {
    Some(match name {
        "nbsp" => '\u{a0}',
        "copy" => '\u{a9}',
        "reg" => '\u{ae}',
        "trade" => '\u{2122}',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        "bull" => '\u{2022}',
        "middot" => '\u{b7}',
        "times" => '\u{d7}',
        "deg" => '\u{b0}',
        "eacute" => '\u{e9}',
        _ => return None,
    })
}

/// The entity at the start of `s` (after the `&`): its name and length including `;`.
fn entity_at(s: &str) -> Option<(&str, usize)> {
    let end = s.find(';').filter(|&e| e <= 10)?;
    let name = &s[..end];
    let body = name.strip_prefix('#').unwrap_or(name);
    (!body.is_empty() && body.bytes().all(|b| b.is_ascii_alphanumeric())).then_some((name, end + 1))
}

/// Makes loose HTML parse as XML: stray `&` become `&amp;`, HTML entities become characters,
/// and void tags (`<br>`) are closed.
fn xmlize(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find(['&', '<']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(after) = rest.strip_prefix('&') {
            match entity_at(after) {
                Some((name, len))
                    if matches!(name, "amp" | "lt" | "gt" | "quot" | "apos")
                        || name.starts_with('#') =>
                {
                    out.push('&');
                    out.push_str(&after[..len]);
                    rest = &after[len..];
                }
                Some((name, len)) if html_entity(name).is_some() => {
                    out.push(html_entity(name).unwrap_or_default());
                    rest = &after[len..];
                }
                _ => {
                    out.push_str("&amp;");
                    rest = after;
                }
            }
        } else if let Some(end) = rest.find('>') {
            let tag = &rest[..end];
            let name = tag[1..]
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if matches!(name.as_str(), "br" | "hr" | "img" | "wbr") {
                // A void tag only separates words.
                out.push(' ');
            } else {
                out.push_str(tag);
                out.push('>');
            }
            rest = &rest[end + 1..];
        } else {
            // A lone `<`.
            out.push_str("&lt;");
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The text of `html` without tags, with entities resolved.
fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find(['&', '<']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(after) = rest.strip_prefix('&') {
            let decoded = entity_at(after).and_then(|(name, len)| {
                let c = match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    _ => match name.strip_prefix('#') {
                        Some(n) => {
                            let code = match n.strip_prefix(['x', 'X']) {
                                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                                None => n.parse().ok()?,
                            };
                            char::from_u32(code)?
                        }
                        None => html_entity(name)?,
                    },
                };
                Some((c, len))
            });
            match decoded {
                Some((c, len)) => {
                    out.push(c);
                    rest = &after[len..];
                }
                None => {
                    out.push('&');
                    rest = after;
                }
            }
        } else if let Some(end) = rest.find('>') {
            out.push(' ');
            rest = &rest[end + 1..];
        } else {
            out.push('<');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Component types the store lists.
fn is_application(kind: Option<&str>) -> bool {
    matches!(
        kind,
        Some("desktop-application" | "desktop" | "console-application")
    )
}

/// Streams `reader` (appstream XML), building one [`App`] per application component and one
/// [`Addon`] per add-on component.
fn parse(reader: impl BufRead, icon_dir: &Path, remote: &str) -> Result<Parsed> {
    let mut reader = Reader::from_reader(reader);
    let mut buf = Vec::new();
    let mut parsed = Parsed::default();
    let mut builder: Option<Builder> = None;
    let mut frames: Vec<(Tag, Attrs)> = Vec::new();
    let mut text = String::new();
    let mut collecting = false;
    // Depth inside an element being ignored (translated or non-application).
    let mut skip = 0usize;

    loop {
        buf.clear();
        let event = match reader.read_event_into(&mut buf) {
            Ok(event) => event,
            // A damaged or truncated file keeps what was read before the damage: one bad
            // byte must not drop the whole remote.
            Err(e) if !parsed.apps.is_empty() || !parsed.addons.is_empty() => {
                log::warn!(
                    "appstream: {e}; keeping the {} apps read so far",
                    parsed.apps.len()
                );
                break;
            }
            Err(e) => return Err(Error::Parse(e.to_string())),
        };
        let (start, empty) = match &event {
            Event::Start(e) => (Some(e), false),
            Event::Empty(e) => (Some(e), true),
            _ => (None, false),
        };
        if let Some(e) = start {
            if skip > 0 {
                if !empty {
                    skip += 1;
                }
                continue;
            }
            let tag = Tag::of(e.name().local_name().as_ref());
            let attrs = if tag.has_attrs() {
                Attrs::read(e)
            } else {
                Attrs::default()
            };
            let ignored = match &builder {
                None if tag == Tag::Component => {
                    !(is_application(attrs.kind.as_deref())
                        || attrs.kind.as_deref() == Some("addon"))
                }
                None => continue,
                Some(_) => e.attributes_raw().contains("xml:lang"),
            };
            if ignored {
                if !empty {
                    skip = 1;
                }
                continue;
            }
            if tag == Tag::Component && builder.is_none() {
                builder = Some(Builder {
                    is_addon: attrs.kind.as_deref() == Some("addon"),
                    ..Builder::default()
                });
            }
            let b = builder.as_mut().expect("inside a component");
            match tag {
                Tag::Ul | Tag::Ol => b.list = Some((tag == Tag::Ol, Vec::new())),
                _ if tag.collects_text() => {
                    text.clear();
                    collecting = true;
                }
                _ => {}
            }
            if empty {
                let parent = frames.last().map(|f| f.0);
                b.end(tag, parent, &attrs, "");
                collecting = false;
                if tag == Tag::Component {
                    builder = None;
                }
            } else {
                frames.push((tag, attrs));
            }
            continue;
        }
        match event {
            Event::End(_) => {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let Some((tag, attrs)) = frames.pop() else {
                    continue;
                };
                let parent = frames.last().map(|f| f.0);
                let Some(b) = builder.as_mut() else { continue };
                b.end(tag, parent, &attrs, &text);
                // Inline markup (`<em>`) inside `<p>`/`<li>` is not a frame of interest, so
                // text keeps accumulating until the enclosing text tag closes.
                if tag.collects_text() {
                    collecting = false;
                }
                if tag == Tag::Component
                    && let Some(done) = builder.take().and_then(|b| b.finish(icon_dir, remote))
                {
                    match done {
                        Component::App(app) => parsed.apps.push(*app),
                        Component::Addon(addon) => parsed.addons.push(addon),
                    }
                }
            }
            Event::Text(t) if collecting && skip == 0 => text.push_str(&t),
            Event::CData(c) if collecting && skip == 0 => text.push_str(&c),
            Event::GeneralRef(r) if collecting && skip == 0 => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    text.push(c);
                } else {
                    match &*r {
                        "amp" => text.push('&'),
                        "lt" => text.push('<'),
                        "gt" => text.push('>'),
                        "quot" => text.push('"'),
                        "apos" => text.push('\''),
                        other => text.extend(html_entity(other)),
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const FIXTURE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<components version="0.16" origin="flathub">
  <component type="desktop-application">
    <id>org.example.Paint.desktop</id>
    <provides><id>paint.desktop</id><binary>paint</binary></provides>
    <name>Paint</name>
    <name xml:lang="de">Malen</name>
    <summary>Draw &amp; edit</summary>
    <summary xml:lang="de">Zeichnen</summary>
    <project_license>GPL-3.0+</project_license>
    <developer id="org.example"><name>Example Team</name></developer>
    <developer_name>Old Team</developer_name>
    <description>
      <p>Hello   <em>big</em> <code>world</code>.
         Second line.</p>
      <ul><li>One</li><li>Two <em>2</em></li></ul>
      <ol><li>First</li></ol>
      <p>Tail</p>
    </description>
    <description xml:lang="de"><p>Hallo</p></description>
    <icon height="64" type="cached" width="64">paint.png</icon>
    <icon height="128" type="cached" width="128">paint.png</icon>
    <icon type="stock">paint</icon>
    <icon height="128" type="remote" width="128">https://example.org/paint.png</icon>
    <url type="homepage">https://example.org</url>
    <url type="bugtracker">https://example.org/bugs</url>
    <url type="vcs-browser">https://example.org/src</url>
    <url type="faq">https://example.org/faq</url>
    <categories><category>Graphics</category><category>2DGraphics</category></categories>
    <keywords><keyword>draw</keyword><keyword xml:lang="de">zeichnen</keyword><keyword>sketch</keyword></keywords>
    <screenshots>
      <screenshot>
        <caption>Other</caption>
        <image type="source" width="800">https://example.org/other.png</image>
      </screenshot>
      <screenshot type="default">
        <caption>Main window</caption>
        <image type="source" width="1920">https://example.org/big.png</image>
        <image type="thumbnail" width="752">https://example.org/752.png</image>
        <image type="thumbnail" width="224">https://example.org/224.png</image>
        <image type="thumbnail" width="112">https://example.org/112.png</image>
      </screenshot>
    </screenshots>
    <releases>
      <release version="1.0" timestamp="1000"/>
      <release version="2.0" timestamp="300000"><description><p>Big &#x26; new</p></description></release>
      <release version="1.5" date="1970-01-02"><url type="details">https://example.org/1.5</url></release>
    </releases>
    <custom><value key="flathub::verification::verified">true</value></custom>
    <bundle type="flatpak" runtime="org.gnome.Platform/x86_64/47">app/org.example.Paint/x86_64/stable</bundle>
  </component>
  <component type="runtime"><id>org.example.Runtime</id><name>Runtime</name></component>
  <component type="console-application">
    <id>org.example.Term</id><name>Term</name>
    <developer_name>Solo</developer_name>
    <icon type="remote" width="64" height="64">https://example.org/term.png</icon>
  </component>
  <component type="desktop-application"><id>org.example.Paint</id><name>Dup</name></component>
  <component type="addon">
    <id>org.example.Paint.Plugin.Blur</id>
    <name>Blur</name>
    <name xml:lang="de">Unschärfe</name>
    <summary>Blur filters</summary>
    <extends>org.example.Paint</extends>
    <extends>org.example.Term.desktop</extends>
    <bundle type="flatpak" sdk="org.gnome.Sdk/x86_64/46">runtime/org.example.Paint.Plugin.Blur/x86_64/2-40</bundle>
  </component>
  <component type="addon">
    <id>org.example.Paint.Plugin.Blur</id>
    <name>Blur</name>
    <extends>org.example.Paint.desktop</extends>
    <bundle type="flatpak" sdk="org.gnome.Sdk/x86_64/50">runtime/org.example.Paint.Plugin.Blur/x86_64/3</bundle>
  </component>
  <component type="addon">
    <id>org.example.Lonely</id>
    <name>No bundle</name>
    <extends>org.example.Paint</extends>
  </component>
</components>"#;

    fn parse_fixture(icons: &Path) -> Vec<App> {
        parse(FIXTURE.as_bytes(), icons, "flathub").unwrap().apps
    }

    #[test]
    fn parses_addons_separately_from_apps() {
        let parsed = parse(FIXTURE.as_bytes(), Path::new(""), "flathub").unwrap();
        // Addons never show up as apps.
        assert_eq!(parsed.apps.len(), 3);
        assert_eq!(parsed.addons.len(), 3);
        let blur = &parsed.addons[0];
        assert_eq!(blur.id, "org.example.Paint.Plugin.Blur");
        assert_eq!(blur.name, "Blur");
        assert_eq!(blur.summary, "Blur filters");
        assert_eq!(
            blur.extends,
            ["org.example.Paint", "org.example.Term.desktop"]
        );
        assert_eq!(
            blur.bundle.as_deref(),
            Some("runtime/org.example.Paint.Plugin.Blur/x86_64/2-40")
        );
        assert_eq!(
            (blur.arch(), blur.branch(), blur.sdk_branch.as_deref()),
            (Some("x86_64"), "2-40", Some("46"))
        );
        assert_eq!(blur.remote, "flathub");
        assert_eq!(parsed.addons[1].extends, ["org.example.Paint.desktop"]);
        assert_eq!(parsed.addons[2].bundle, None);
    }

    #[test]
    fn the_bundle_ref_names_the_app_and_only_legacy_ids_lose_the_suffix() {
        let xml = r#"<components>
  <component type="desktop-application">
    <id>org.telegram.desktop</id>
    <bundle type="flatpak">app/org.telegram.desktop/x86_64/stable</bundle>
  </component>
  <component type="desktop-application">
    <id>org.example.Old.desktop</id>
    <bundle type="flatpak">app/org.example.Old/x86_64/stable</bundle>
  </component>
  <component type="desktop-application"><id>org.example.Bare.desktop</id></component>
  <component type="addon">
    <id>org.telegram.desktop.Theme</id>
    <extends>org.telegram.desktop</extends>
    <bundle type="flatpak">runtime/org.telegram.desktop.Theme/x86_64/stable</bundle>
  </component>
</components>"#;
        let parsed = parse(xml.as_bytes(), Path::new(""), "flathub").unwrap();
        let ids: Vec<&str> = parsed.apps.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "org.telegram.desktop",
                "org.example.Old",
                "org.example.Bare"
            ]
        );
        let mut catalog = Catalog::default();
        catalog.add_addons(parsed.addons);
        assert_eq!(catalog.addons_for("org.telegram.desktop").len(), 1);
        // A metainfo file names no bundle: the installed ref decides the id.
        let shipped = component_for(parsed.apps, "org.example.Bare.desktop").unwrap();
        assert_eq!(shipped.id, "org.example.Bare.desktop");
    }

    #[test]
    fn catalog_indexes_addons_by_extended_app() {
        let mut catalog = Catalog::default();
        catalog.add_addons(
            parse(FIXTURE.as_bytes(), Path::new(""), "flathub")
                .unwrap()
                .addons,
        );
        // The same component repeated in another remote's file does not double up.
        catalog.add_addons(
            parse(FIXTURE.as_bytes(), Path::new(""), "other")
                .unwrap()
                .addons,
        );
        let paint: Vec<_> = catalog
            .addons_for("org.example.Paint")
            .iter()
            .map(|a| (a.id.as_str(), a.branch()))
            .collect();
        assert_eq!(
            paint,
            [
                ("org.example.Paint.Plugin.Blur", "2-40"),
                ("org.example.Paint.Plugin.Blur", "3"),
                ("org.example.Lonely", "stable")
            ]
        );
        assert_eq!(catalog.addons_for("org.example.Term").len(), 1);
        assert!(catalog.addons_for("org.example.Nothing").is_empty());
        let chosen = crate::addons::select(
            catalog.addons_for("org.example.Paint"),
            &[],
            "stable",
            Some("50"),
        );
        assert_eq!(
            chosen
                .iter()
                .map(|a| (a.name.as_str(), a.branch()))
                .collect::<Vec<_>>(),
            [("Blur", "3"), ("No bundle", "stable")]
        );
    }

    #[test]
    fn parses_every_field() {
        let dir = std::env::temp_dir().join(format!("emporio-appstream-{}", std::process::id()));
        fs::create_dir_all(dir.join("128x128")).unwrap();
        fs::write(dir.join("128x128/paint.png"), b"png").unwrap();
        let apps = parse_fixture(&dir);
        assert_eq!(
            apps.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            ["org.example.Paint", "org.example.Term", "org.example.Paint"]
        );

        let a = &apps[0];
        assert_eq!(a.name, "Paint");
        assert_eq!(a.summary, "Draw & edit");
        assert_eq!(a.license.as_deref(), Some("GPL-3.0+"));
        assert_eq!(a.developer.as_deref(), Some("Example Team"));
        assert_eq!(a.categories, ["Graphics", "2DGraphics"]);
        assert_eq!(a.keywords, ["draw", "sketch"]);
        assert_eq!(a.icon, Some(Icon::Local(dir.join("128x128/paint.png"))));
        assert_eq!(
            a.urls,
            [
                (UrlKind::Homepage, "https://example.org".to_string()),
                (UrlKind::BugTracker, "https://example.org/bugs".to_string()),
                (UrlKind::VcsBrowser, "https://example.org/src".to_string()),
                (UrlKind::Other, "https://example.org/faq".to_string()),
            ]
        );
        assert_eq!(
            a.bundle.as_deref(),
            Some("app/org.example.Paint/x86_64/stable")
        );
        assert_eq!(a.runtime.as_deref(), Some("org.gnome.Platform/x86_64/47"));
        assert_eq!(a.branch(), "stable");
        assert!(a.verified);
        assert_eq!(a.remote, "flathub");

        assert_eq!(a.screenshots.len(), 2);
        assert_eq!(a.screenshots[0].caption.as_deref(), Some("Main window"));
        assert_eq!(a.screenshots[0].full, "https://example.org/big.png");
        assert_eq!(
            a.screenshots[0].thumbnail.as_deref(),
            Some("https://example.org/224.png")
        );
        assert_eq!(a.screenshots[1].thumbnail, None);

        let versions: Vec<_> = a.releases.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["2.0", "1.5", "1.0"]);
        assert_eq!(
            a.releases[0].description,
            [Block::Paragraph("Big & new".into())]
        );
        assert_eq!(a.releases[1].timestamp, Some(86_400));

        let term = &apps[1];
        assert_eq!(term.developer.as_deref(), Some("Solo"));
        assert_eq!(
            term.icon,
            Some(Icon::Remote("https://example.org/term.png".into()))
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn flattens_descriptions() {
        let apps = parse_fixture(Path::new("/nonexistent"));
        assert_eq!(
            apps[0].description,
            [
                Block::Paragraph("Hello big world. Second line.".into()),
                Block::List {
                    ordered: false,
                    items: vec!["One".into(), "Two 2".into()]
                },
                Block::List {
                    ordered: true,
                    items: vec!["First".into()]
                },
                Block::Paragraph("Tail".into()),
            ]
        );
        // No cached file on disk: falls back to the remote URL.
        assert_eq!(
            apps[0].icon,
            Some(Icon::Remote("https://example.org/paint.png".into()))
        );
    }

    #[test]
    fn dedupes_first_wins() {
        let mut catalog = Catalog::default();
        catalog.extend(parse_fixture(Path::new("/nonexistent")));
        assert_eq!(catalog.len(), 2);
        assert_eq!(catalog.get("org.example.Paint").unwrap().name, "Paint");
    }

    fn app(
        id: &str,
        name: &str,
        summary: &str,
        keywords: &[&str],
        developer: &str,
        categories: &[&str],
    ) -> App {
        App {
            id: id.into(),
            name: name.into(),
            summary: summary.into(),
            developer: Some(developer.into()),
            keywords: keywords.iter().map(|k| k.to_string()).collect(),
            categories: categories.iter().map(|c| c.to_string()).collect(),
            ..App::default()
        }
    }

    fn sample_catalog() -> Catalog {
        let mut c = Catalog::default();
        c.extend(vec![
            app(
                "a.Dev",
                "Zeta",
                "mentions gimp inside",
                &[],
                "Nobody",
                &["Utility"],
            ),
            app(
                "b.Dev",
                "Image Gimp Tool",
                "",
                &[],
                "",
                &["Graphics", "Utility"],
            ),
            app("c.Dev", "Editor", "", &["gimp"], "", &["Graphics"]),
            app("d.Dev", "Gimpish", "", &[], "", &["Graphics"]),
            app("e.Dev", "Other", "", &[], "The Gimp Team", &["Game"]),
            app(
                "org.gimp.GIMP",
                "GNU Image Manipulation Program",
                "",
                &["GIMP"],
                "",
                &["Graphics"],
            ),
            app("f.Dev", "Gimp", "", &[], "", &["Graphics"]),
        ]);
        c
    }

    #[test]
    fn search_ranking_order() {
        let c = sample_catalog();
        let ids: Vec<_> = c.search("GIMP", 20).iter().map(|a| a.id.as_str()).collect();
        // exact name, id tail, name prefix, word prefix, keyword, summary, developer
        assert_eq!(
            ids,
            [
                "f.Dev",
                "org.gimp.GIMP",
                "d.Dev",
                "b.Dev",
                "c.Dev",
                "a.Dev",
                "e.Dev"
            ]
        );
        assert_eq!(c.search("gimp", 2).len(), 2);
        assert!(c.search("  ", 5).is_empty());
    }

    #[test]
    fn multi_term_requires_every_term() {
        let c = sample_catalog();
        let ids: Vec<_> = c
            .search("image gimp", 20)
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(ids, ["org.gimp.GIMP", "b.Dev"]);
        assert!(c.search("gimp zzz", 20).is_empty());
    }

    fn short_query_catalog() -> Catalog {
        let mut c = Catalog::default();
        c.extend(vec![
            app(
                "io.github.m0rf30.orf",
                "Orf",
                "Music player",
                &[],
                "M0Rf30",
                &[],
            ),
            app("a.Dev", "Orfeo", "", &[], "", &[]),
            app("b.Dev", "The Orf Tool", "", &[], "", &[]),
            app("org.orfview.Viewer", "Viewer", "", &[], "", &[]),
            app("c.Dev", "Orfviewer Pro", "", &[], "", &[]),
            app("d.Dev", "Colorful", "Paints", &[], "", &[]),
            app("e.Dev", "Dorfromantik", "Build villages", &[], "", &[]),
            app(
                "org.cutecom.Cutecom",
                "Cutecom",
                "Serial terminal, platform independent",
                &["transfer"],
                "",
                &[],
            ),
            app(
                "f.Dev",
                "Libre Office",
                "Documents",
                &[],
                "Information Corp",
                &[],
            ),
            app("g.Dev", "LibreOffice", "Suite", &[], "", &[]),
        ]);
        c
    }

    #[test]
    fn names_and_ids_that_start_with_the_query_come_first() {
        let c = short_query_catalog();
        let ids: Vec<_> = c.search("orf", 20).iter().map(|a| a.id.as_str()).collect();
        // exact name and id tail, name prefix (alphabetical), word of the name, id segment
        assert_eq!(
            ids,
            [
                "io.github.m0rf30.orf",
                "a.Dev",
                "c.Dev",
                "b.Dev",
                "org.orfview.Viewer"
            ]
        );
    }

    #[test]
    fn short_terms_do_not_match_inside_words() {
        let c = short_query_catalog();
        let ids: Vec<_> = c.search("orf", 20).iter().map(|a| a.id.as_str()).collect();
        for weak in ["d.Dev", "e.Dev", "org.cutecom.Cutecom", "f.Dev"] {
            assert!(!ids.contains(&weak), "{weak} matched `orf`");
        }
        // Long enough to mean something: inside a name still counts, below word starts.
        let ids: Vec<_> = c
            .search("office", 20)
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(ids, ["f.Dev", "g.Dev"]);
        let ids: Vec<_> = c.search("fice", 20).iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["f.Dev", "g.Dev"]);
        // Summary and keywords match on word starts.
        assert_eq!(c.search("trans", 20)[0].id, "org.cutecom.Cutecom");
        assert_eq!(c.search("plat", 20)[0].id, "org.cutecom.Cutecom");
    }

    #[test]
    fn best_matches_are_name_and_id_starts() {
        let c = short_query_catalog();
        let scored = c.search_scored("orf", 20);
        let best: Vec<_> = scored
            .iter()
            .filter(|(score, _)| *score >= BEST_MATCH)
            .map(|(_, a)| a.id.as_str())
            .collect();
        assert_eq!(best, ["io.github.m0rf30.orf", "a.Dev", "c.Dev"]);
        // The mean over the terms, so a two-word query keeps the same bar.
        let scored = c.search_scored("orf tool", 20);
        assert_eq!(scored[0].1.id, "b.Dev");
        assert!(scored[0].0 < BEST_MATCH);
    }

    #[test]
    fn categories_main_only_sorted() {
        let c = sample_catalog();
        assert_eq!(
            c.categories(),
            [
                ("Graphics".to_string(), 5),
                ("Utility".to_string(), 2),
                ("Game".to_string(), 1)
            ]
        );
        let names: Vec<_> = c
            .in_category("Utility")
            .iter()
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(names, ["Image Gimp Tool", "Zeta"]);
    }

    #[test]
    fn loads_oci_remote_without_active_dir() {
        // OCI remotes keep appstream.xml.gz and icons/ directly under <arch>/.
        let root =
            std::env::temp_dir().join(format!("emporio-oci-appstream-{}", std::process::id()));
        let arch_dir = root.join("appstream/artcraft-oci/x86_64");
        fs::create_dir_all(arch_dir.join("icons/64x64")).unwrap();
        fs::write(arch_dir.join("icons/64x64/ai.x.Photo.png"), b"png").unwrap();
        let xml = r#"<components version="0.8" origin="flatpak">
  <component type="desktop-application"><id>ai.x.Photo</id><name>PhotoCraft</name>
    <summary>Edit photos</summary>
    <icon type="cached" width="64" height="64">ai.x.Photo.png</icon></component>
</components>"#;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, xml.as_bytes()).unwrap();
        fs::write(arch_dir.join("appstream.xml.gz"), gz.finish().unwrap()).unwrap();

        let installation = Installation {
            scope: crate::Scope::System,
            path: root.clone(),
        };
        let remote = Remote {
            scope: crate::Scope::System,
            name: "artcraft-oci".into(),
            title: None,
            url: "oci+https://getartcraft.com".into(),
            enabled: true,
            disabled: false,
            priority: crate::DEFAULT_PRIORITY,
        };
        let catalog = Catalog::load(&[(installation, remote)], "x86_64");
        fs::remove_dir_all(&root).unwrap();

        let app = catalog.get("ai.x.Photo").expect("OCI app loaded");
        assert_eq!(app.name, "PhotoCraft");
        assert_eq!(app.remote, "artcraft-oci");
        assert_eq!(
            app.icon,
            Some(Icon::Local(arch_dir.join("icons/64x64/ai.x.Photo.png")))
        );
    }

    /// Writes `<root>/appstream/<remote>/x86_64/active/appstream.xml` with one app per
    /// `(id, branch)` and returns the source for [`Catalog::load`].
    fn offer(
        root: &Path,
        scope: crate::Scope,
        remote: &str,
        priority: i32,
        apps: &[(&str, &str)],
    ) -> (Installation, Remote) {
        let active = root.join(format!("appstream/{remote}/x86_64/active"));
        fs::create_dir_all(&active).unwrap();
        let mut xml = String::from("<components version=\"0.8\">");
        for (id, branch) in apps {
            xml.push_str(&format!(
                "<component type=\"desktop-application\"><id>{id}</id><name>{id} from {remote}</name>\
                 <bundle type=\"flatpak\">app/{id}/x86_64/{branch}</bundle></component>"
            ));
        }
        xml.push_str("</components>");
        fs::write(active.join("appstream.xml"), xml).unwrap();
        (
            Installation {
                scope,
                path: root.to_path_buf(),
            },
            Remote {
                scope,
                name: remote.into(),
                title: None,
                url: String::new(),
                enabled: true,
                disabled: false,
                priority,
            },
        )
    }

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("emporio-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// `(scope, remote, branch)` of each offering of `id`.
    fn offerings(catalog: &Catalog, id: &str) -> Vec<(crate::Scope, String, String)> {
        catalog
            .sources(id)
            .iter()
            .map(|a| (a.scope.unwrap(), a.remote.clone(), a.branch().to_string()))
            .collect()
    }

    /// An entry of a remote that is not Flathub is read in full from that remote's own
    /// appstream, and stays apart from the same id on Flathub.
    #[test]
    fn a_third_party_remote_carries_its_own_metadata() {
        let root = scratch_dir("third-party");
        let flathub = offer(
            &root,
            crate::Scope::User,
            "flathub",
            1,
            &[("io.github.example.Tunes", "stable")],
        );
        // `offer` writes a catalog of its own; the fixture takes its place.
        let example = offer(&root, crate::Scope::User, "example", 1, &[]);
        let active = root.join("appstream/example/x86_64/active");
        fs::create_dir_all(active.join("icons/128x128")).unwrap();
        fs::write(
            active.join("icons/128x128/io.github.example.Tunes.png"),
            b"png",
        )
        .unwrap();
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/third-party-appstream.xml"),
            active.join("appstream.xml"),
        )
        .unwrap();
        let sources = [flathub, example];
        let catalog = Catalog::load(&sources, "x86_64");

        assert_eq!(
            offerings(&catalog, "io.github.example.Tunes")
                .iter()
                .map(|(_, remote, _)| remote.as_str())
                .collect::<Vec<_>>(),
            ["flathub", "example"]
        );
        let tunes = &catalog.sources("io.github.example.Tunes")[1];
        assert_eq!(tunes.remote, "example");
        assert_eq!(tunes.summary, "Play the music you own");
        assert_eq!(tunes.developer.as_deref(), Some("Example Audio"));
        assert_eq!(tunes.license.as_deref(), Some("GPL-3.0-or-later"));
        assert_eq!(tunes.categories, ["Audio", "Music"]);
        assert_eq!(
            tunes.description,
            [
                Block::Paragraph("Tunes plays, tags and organises a local music library.".into()),
                Block::List {
                    ordered: false,
                    items: vec!["Gapless playback".into(), "Tag editing".into()]
                }
            ]
        );
        assert_eq!(tunes.screenshots.len(), 1);
        assert_eq!(tunes.screenshots[0].caption.as_deref(), Some("The library"));
        assert_eq!(
            tunes.screenshots[0].full,
            "https://example.org/tunes/library.png"
        );
        let versions: Vec<_> = tunes.releases.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["1.2.0", "1.1.0"]);
        assert_eq!(
            tunes.releases[0].description,
            [Block::Paragraph("Faster scans.".into())]
        );
        assert_eq!(
            tunes.urls,
            [
                (UrlKind::Homepage, "https://example.org/tunes".to_string()),
                (
                    UrlKind::BugTracker,
                    "https://example.org/tunes/issues".to_string()
                ),
            ]
        );
        assert_eq!(
            tunes.icon,
            Some(Icon::Local(
                active.join("icons/128x128/io.github.example.Tunes.png")
            ))
        );
        assert_eq!(
            tunes.bundle.as_deref(),
            Some("app/io.github.example.Tunes/x86_64/stable")
        );
        assert_eq!(
            tunes.runtime.as_deref(),
            Some("org.freedesktop.Platform/x86_64/25.08")
        );
        // The highest of the flagged attributes: moderate chat is 10+, nothing flagged is 3+.
        let age = tunes.age_rating.as_ref().expect("rated");
        assert_eq!((age.minimum_age, age.flags), (10, 2));
        assert!(!tunes.verified);

        // Fields a remote leaves out stay empty instead of failing the entry.
        let bare = catalog.get("io.github.example.Bare").unwrap();
        assert_eq!(bare.branch(), "beta");
        assert!(bare.summary.is_empty() && bare.description.is_empty());
        assert!(bare.releases.is_empty() && bare.screenshots.is_empty());
        assert!(bare.developer.is_none() && bare.license.is_none() && bare.icon.is_none());
        assert_eq!(bare.age_rating, None);
        let plain = catalog.get("io.github.example.Plain").unwrap();
        let age = plain.age_rating.as_ref().unwrap();
        assert_eq!((age.minimum_age, age.flags), (3, 0));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn keeps_every_remote_and_the_higher_priority_is_the_default() {
        use crate::Scope::User;
        let root = scratch_dir("prio");
        let sources = [
            offer(&root, User, "flathub", 1, &[("org.x.App", "stable")]),
            offer(&root, User, "mirror", 5, &[("org.x.App", "stable")]),
            offer(&root, User, "third", 1, &[("org.x.App", "stable")]),
        ];
        let catalog = Catalog::load(&sources, "x86_64");
        fs::remove_dir_all(&root).unwrap();

        // One card per id, offered by the high-priority remote; the others follow in config order.
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog.get("org.x.App").unwrap().remote, "mirror");
        let remotes: Vec<_> = offerings(&catalog, "org.x.App")
            .into_iter()
            .map(|o| o.1)
            .collect();
        assert_eq!(remotes, ["mirror", "flathub", "third"]);
        // Each offering keeps its own metadata.
        assert_eq!(
            catalog.sources("org.x.App")[1].name,
            "org.x.App from flathub"
        );
        assert!(catalog.sources("org.nope").is_empty());
    }

    #[test]
    fn same_priority_prefers_the_user_installation_then_config_order() {
        use crate::Scope::{System, User};
        let user = scratch_dir("scope-user");
        let system = scratch_dir("scope-system");
        let sources = [
            offer(&system, System, "flathub", 1, &[("org.x.App", "stable")]),
            offer(&user, User, "flathub", 1, &[("org.x.App", "stable")]),
            offer(&system, System, "other", 1, &[("org.x.App", "stable")]),
        ];
        let catalog = Catalog::load(&sources, "x86_64");
        fs::remove_dir_all(&user).unwrap();
        fs::remove_dir_all(&system).unwrap();

        assert_eq!(
            offerings(&catalog, "org.x.App"),
            [
                (User, "flathub".to_string(), "stable".to_string()),
                (System, "flathub".to_string(), "stable".to_string()),
                (System, "other".to_string(), "stable".to_string()),
            ]
        );
        // The priority outranks the installation.
        let user = scratch_dir("scope-user");
        let system = scratch_dir("scope-system");
        let sources = [
            offer(&system, System, "flathub", 3, &[("org.x.App", "stable")]),
            offer(&user, User, "flathub", 1, &[("org.x.App", "stable")]),
        ];
        let catalog = Catalog::load(&sources, "x86_64");
        fs::remove_dir_all(&user).unwrap();
        fs::remove_dir_all(&system).unwrap();
        assert_eq!(catalog.get("org.x.App").unwrap().scope, Some(System));
    }

    #[test]
    fn keeps_each_branch_of_a_remote_with_stable_first() {
        use crate::Scope::User;
        let root = scratch_dir("branches");
        let sources = [offer(
            &root,
            User,
            "flathub-beta",
            1,
            &[
                ("org.x.App", "beta"),
                ("org.x.App", "stable"),
                ("org.x.App", "beta"),
            ],
        )];
        let catalog = Catalog::load(&sources, "x86_64");
        fs::remove_dir_all(&root).unwrap();

        let branches: Vec<_> = offerings(&catalog, "org.x.App")
            .into_iter()
            .map(|o| o.2)
            .collect();
        // The repeated beta entry is the same offering.
        assert_eq!(branches, ["stable", "beta"]);
        assert_eq!(catalog.len(), 1);
    }

    #[test]
    fn disabled_remotes_offer_nothing() {
        use crate::Scope::User;
        let root = scratch_dir("disabled");
        let mut off = offer(&root, User, "off", 9, &[("org.x.App", "stable")]);
        off.1.enabled = false;
        let on = offer(&root, User, "on", 1, &[("org.x.App", "stable")]);
        let catalog = Catalog::load(&[off, on], "x86_64");
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(offerings(&catalog, "org.x.App").len(), 1);
        assert_eq!(catalog.get("org.x.App").unwrap().remote, "on");
    }

    /// A deployed `share/metainfo/<id>.metainfo.xml`: a single `<component>` root, comments,
    /// `<metadata_license>` and `date=` releases.
    #[test]
    fn parses_a_bare_metainfo_component() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- SPDX-License-Identifier: CC0-1.0 -->
<component type="desktop-application">
  <id>io.github.m0rf30.orf</id>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>GPL-3.0-or-later</project_license>
  <name>orf</name>
  <developer id="io.github.m0rf30"><name>Gianluca Boiano</name></developer>
  <summary>A Soulseek client</summary>
  <description>
    <p>Searches, downloads and shares music.</p>
  </description>
  <launchable type="desktop-id">io.github.m0rf30.orf.desktop</launchable>
  <categories><category>Network</category></categories>
  <url type="homepage">https://github.com/M0Rf30/orf</url>
  <content_rating type="oars-1.1" />
  <releases>
    <release version="0.1.2" date="2026-12-09" />
    <release version="0.1.0" date="2026-12-08" />
  </releases>
</component>"#;
        let parsed = parse(xml.as_bytes(), Path::new(""), "orf-origin").unwrap();
        assert!(parsed.addons.is_empty());
        let [app] = parsed.apps.as_slice() else {
            panic!("one app expected, got {}", parsed.apps.len());
        };
        assert_eq!(
            (app.id.as_str(), app.name.as_str(), app.summary.as_str()),
            ("io.github.m0rf30.orf", "orf", "A Soulseek client")
        );
        assert_eq!(app.license.as_deref(), Some("GPL-3.0-or-later"));
        assert_eq!(app.developer.as_deref(), Some("Gianluca Boiano"));
        assert_eq!(app.categories, ["Network"]);
        assert_eq!(
            app.launchable.as_deref(),
            Some("io.github.m0rf30.orf.desktop")
        );
        assert_eq!(
            app.description,
            [Block::Paragraph(
                "Searches, downloads and shares music.".into()
            )]
        );
        assert_eq!(app.remote, "orf-origin");
        let versions: Vec<_> = app.releases.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["0.1.2", "0.1.0"]);
        assert!(app.releases[0].timestamp > app.releases[1].timestamp);
    }

    #[test]
    #[ignore = "reads the real ~/.local/share/flatpak catalog"]
    fn real_catalog() {
        let user = crate::install::installations()
            .into_iter()
            .find(|i| i.scope == crate::Scope::User)
            .unwrap();
        let sources: Vec<_> = crate::install::remotes(&user)
            .unwrap()
            .into_iter()
            .map(|r| (user.clone(), r))
            .collect();
        let start = std::time::Instant::now();
        let catalog = Catalog::load(&sources, crate::install::default_arch());
        println!("{} apps in {:?}", catalog.len(), start.elapsed());
        assert!(catalog.len() > 1000);
        assert!(!catalog.search("gimp", 5).is_empty());
    }

    #[test]
    fn loose_description_markup_keeps_its_text() {
        assert_eq!(
            description_blocks("<p>Q & A</p>"),
            [Block::Paragraph("Q & A".into())]
        );
        assert_eq!(
            description_blocks("<p>x<br>y&nbsp;z &copy;</p><ul><li>a</li></ul>"),
            [
                Block::Paragraph("x y z \u{a9}".into()),
                Block::List {
                    ordered: false,
                    items: vec!["a".into()]
                }
            ]
        );
        // Unclosed tags fall back to plain text.
        assert_eq!(
            description_blocks("<p>one <b>two</p>"),
            [Block::Paragraph("one two".into())]
        );
        // The wrapper cannot be closed from inside.
        assert_eq!(
            description_blocks("a</description><component type=\"addon\"><id>y</id></component>"),
            [Block::Paragraph("a y".into())]
        );
    }

    #[test]
    fn truncated_catalog_keeps_the_apps_before_the_damage() {
        let xml = "<components><component type=\"desktop-application\"><id>a.A</id><name>A</name></component><component type=\"desktop-application\"><id>b.B</id></nope></components>";
        let parsed = Catalog::parse_reader(xml.as_bytes(), Path::new(""), "r").unwrap();
        assert_eq!(parsed.apps.len(), 1);
        assert!(
            Catalog::parse_reader("<components></nope>".as_bytes(), Path::new(""), "r").is_err()
        );
    }

    #[test]
    fn dotted_terms_match_ids() {
        let mut c = Catalog::default();
        c.extend(vec![App {
            id: "org.gimp.GIMP".into(),
            name: "GIMP".into(),
            ..App::default()
        }]);
        assert_eq!(c.search("org.gimp", 5).len(), 1);
    }
}
