//! The Curated page: a vertical list of rows (sections of apps, a featured carousel, banners,
//! article lists) written by the distributor in YAML, in Bazaar's format:
//!
//! ```yaml
//! rows:
//!   - banner: { height: 250, image: { uri: ..., fit: cover }, dark-color: "#2b1f3d" }
//!   - section:
//!       title: "Web Browsers"
//!       subtitle: { string: "Markdown *text*" }
//!       list-type: rich          # or compact (default)
//!       overflow-count: 8        # "Show more" past this many apps (at most 20 shown)
//!       enable-bulk-install: true
//!       appids: { list: [org.mozilla.firefox, org.chromium.Chromium] }
//!   - featured-carousel: { disable-auto-rotate: true, appids: { list: [...] } }
//!   - articles: { aspect-ratio: 1.777, uri: <feed>, list: [{ title, subtitle, image, uri }] }
//! ```
//!
//! Every string may instead be a map from language code to text. Relative paths are relative
//! to the YAML file. Several files concatenate in the order given.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};

use super::Environment;
use super::markdown::percent_decode;
use crate::flathub::{agent, http_error};
use crate::{Error, Result};

/// Where an image or article lives.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    Path(PathBuf),
    /// `http://`, `https://` or any other URI with a scheme.
    Url(String),
}

impl Location {
    /// `file://` URIs and plain paths (relative ones joined to `base`) are local files; any
    /// other URI is remote.
    pub fn parse(uri: &str, base: &Path) -> Location {
        if let Some(path) = uri.strip_prefix("file://") {
            return Location::Path(PathBuf::from(percent_decode(path)));
        }
        if uri.contains("://") {
            return Location::Url(uri.to_string());
        }
        Location::Path(base.join(uri))
    }

    pub fn local_path(&self) -> Option<&Path> {
        match self {
            Location::Path(p) => Some(p),
            Location::Url(_) => None,
        }
    }

    /// The text behind it. Blocking.
    pub fn read_text(&self) -> Result<String> {
        match self {
            Location::Path(path) => Ok(std::fs::read_to_string(path)?),
            Location::Url(url) => agent(Duration::from_secs(30))
                .get(url)
                .call()
                .map_err(http_error)?
                .body_mut()
                .read_to_string()
                .map_err(http_error),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Fit {
    Fill,
    #[default]
    Contain,
    Cover,
    ScaleDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Fill,
    Start,
    End,
    Center,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Image {
    pub uri: Option<Location>,
    pub light_uri: Option<Location>,
    pub dark_uri: Option<Location>,
    pub alt: Option<String>,
    pub can_shrink: bool,
    pub fit: Fit,
    pub halign: Align,
}

impl Image {
    /// The variant for the color scheme, falling back to the plain `uri`.
    pub fn pick(&self, dark: bool) -> Option<&Location> {
        let variant = if dark {
            &self.dark_uri
        } else {
            &self.light_uri
        };
        variant.as_ref().or(self.uri.as_ref())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    pub color: Color,
    /// 0.0 to 1.0 when given.
    pub position: Option<f32>,
}

/// A banner background: the CSS subset of a solid color or a `linear-gradient(...)`.
#[derive(Clone, Debug, PartialEq)]
pub enum Background {
    Solid(Color),
    /// `angle` in degrees, CSS convention: 0 points up, 90 points right.
    LinearGradient {
        angle: f32,
        stops: Vec<GradientStop>,
    },
}

fn parse_color(s: &str) -> Option<Color> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let digit = |i: usize| u8::from_str_radix(&hex[i..=i], 16).ok().map(|d| d * 17);
        let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        return match hex.len() {
            3 => Some(Color {
                r: digit(0)?,
                g: digit(1)?,
                b: digit(2)?,
                a: 255,
            }),
            4 => Some(Color {
                r: digit(0)?,
                g: digit(1)?,
                b: digit(2)?,
                a: digit(3)?,
            }),
            6 => Some(Color {
                r: pair(0)?,
                g: pair(2)?,
                b: pair(4)?,
                a: 255,
            }),
            8 => Some(Color {
                r: pair(0)?,
                g: pair(2)?,
                b: pair(4)?,
                a: pair(6)?,
            }),
            _ => None,
        };
    }
    match s.to_ascii_lowercase().as_str() {
        "transparent" => {
            return Some(Color {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            });
        }
        "white" => {
            return Some(Color {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            });
        }
        "black" => {
            return Some(Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            });
        }
        _ => {}
    }
    let args = s.strip_suffix(')')?;
    let args = args
        .strip_prefix("rgba(")
        .or_else(|| args.strip_prefix("rgb("))?;
    let parts: Vec<&str> = args.split(',').map(str::trim).collect();
    let channel = |p: &str| {
        p.parse::<f32>()
            .ok()
            .map(|v| v.round().clamp(0.0, 255.0) as u8)
    };
    match parts.as_slice() {
        [r, g, b] => Some(Color {
            r: channel(r)?,
            g: channel(g)?,
            b: channel(b)?,
            a: 255,
        }),
        [r, g, b, a] => {
            let alpha = a.strip_suffix('%').map_or_else(
                || a.parse::<f32>().ok(),
                |p| p.parse::<f32>().ok().map(|v| v / 100.0),
            )?;
            Some(Color {
                r: channel(r)?,
                g: channel(g)?,
                b: channel(b)?,
                a: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
            })
        }
        _ => None,
    }
}

/// Splits on commas outside parentheses.
fn split_top_level(s: &str) -> Vec<&str> {
    let (mut depth, mut start, mut parts) = (0i32, 0, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(s[start..].trim());
    parts
}

fn parse_angle(s: &str) -> Option<f32> {
    let s = s.trim();
    if let Some(side) = s.strip_prefix("to ") {
        let mut sides: Vec<&str> = side.split_whitespace().collect();
        sides.sort_unstable();
        return Some(match sides.as_slice() {
            ["top"] => 0.0,
            ["right"] => 90.0,
            ["bottom"] => 180.0,
            ["left"] => 270.0,
            ["right", "top"] => 45.0,
            ["bottom", "right"] => 135.0,
            ["bottom", "left"] => 225.0,
            ["left", "top"] => 315.0,
            _ => return None,
        });
    }
    if let Some(v) = s.strip_suffix("deg") {
        return v.trim().parse().ok();
    }
    if let Some(v) = s.strip_suffix("turn") {
        return v.trim().parse::<f32>().ok().map(|t| t * 360.0);
    }
    if let Some(v) = s.strip_suffix("rad") {
        return v.trim().parse::<f32>().ok().map(f32::to_degrees);
    }
    None
}

/// A banner color as CSS. Unsupported forms (`url(...)`, `radial-gradient(...)`, named
/// colors beyond `white`, `black`, `transparent`) give `None`.
pub fn parse_background(css: &str) -> Option<Background> {
    let css = css.trim();
    let Some(args) = css
        .strip_prefix("linear-gradient(")
        .and_then(|r| r.strip_suffix(')'))
    else {
        return parse_color(css).map(Background::Solid);
    };
    let mut parts = split_top_level(args).into_iter().peekable();
    let angle = match parts.peek().and_then(|p| parse_angle(p)) {
        Some(angle) => {
            parts.next();
            angle
        }
        None => 180.0,
    };
    let mut stops = Vec::new();
    for part in parts {
        // `color [position%]`: the color may contain spaces only inside parentheses.
        let (color, position) = match part.rsplit_once(' ') {
            Some((color, pos)) if pos.ends_with('%') => (
                color,
                pos[..pos.len() - 1].parse::<f32>().ok().map(|p| p / 100.0),
            ),
            _ => (part, None),
        };
        stops.push(GradientStop {
            color: parse_color(color)?,
            position,
        });
    }
    (stops.len() >= 2).then_some(Background::LinearGradient { angle, stops })
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Banner {
    pub image: Option<Image>,
    pub light_color: Option<Background>,
    pub dark_color: Option<Background>,
    /// Pixels, 150 to 400 (default 250).
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ListType {
    /// Compact app tiles.
    #[default]
    Compact,
    /// Larger cards with an install button.
    Rich,
}

/// Most apps a section shows before "Show more".
pub const SECTION_MAX_VISIBLE: usize = 20;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Section {
    pub title: Option<String>,
    /// Markdown.
    pub subtitle: Option<String>,
    pub app_ids: Vec<String>,
    pub list_type: ListType,
    pub enable_bulk_install: bool,
    pub overflow_count: Option<usize>,
}

impl Section {
    /// Apps shown before "Show more"; with bulk install every app is shown, up to the maximum.
    pub fn visible_count(&self) -> usize {
        match self.overflow_count {
            Some(n) if n > 0 && !self.enable_bulk_install => n.min(SECTION_MAX_VISIBLE),
            _ => SECTION_MAX_VISIBLE,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct FeaturedCarousel {
    pub app_ids: Vec<String>,
    pub disable_auto_rotate: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Article {
    pub title: String,
    pub subtitle: Option<String>,
    pub image: Option<Location>,
    /// Markdown document.
    pub uri: Option<Location>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Articles {
    /// Width over height of the thumbnails.
    pub aspect_ratio: f32,
    /// A remote or local YAML list of articles, preferred over `list` when it can be read.
    pub feed: Option<Location>,
    pub list: Vec<Article>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Section(Section),
    FeaturedCarousel(FeaturedCarousel),
    Banner(Banner),
    Articles(Articles),
}

/// Every row of every curated file, plus what went wrong.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Curated {
    pub rows: Vec<Row>,
    /// Files that could not be read or parsed; their rows are missing.
    pub errors: Vec<(PathBuf, String)>,
    /// Local images, articles and feeds the rows refer to, to watch for changes.
    pub local_files: Vec<PathBuf>,
}

impl Curated {
    pub fn load(paths: &[PathBuf], env: &Environment) -> Curated {
        let mut curated = Curated::default();
        for path in paths {
            let base = path.parent().unwrap_or(Path::new(""));
            match std::fs::read_to_string(path)
                .map_err(Error::from)
                .and_then(|text| parse(&text, base, env))
            {
                Ok(rows) => curated.rows.extend(rows),
                Err(e) => {
                    log::warn!("curated config {}: {e}", path.display());
                    curated.errors.push((path.clone(), e.to_string()));
                }
            }
        }
        curated.local_files = curated.rows.iter().flat_map(row_files).collect();
        curated.local_files.sort();
        curated.local_files.dedup();
        curated
    }
}

fn row_files(row: &Row) -> Vec<PathBuf> {
    let image_files = |image: &Image| {
        [&image.uri, &image.light_uri, &image.dark_uri]
            .into_iter()
            .flatten()
            .filter_map(|l| l.local_path().map(Path::to_path_buf))
            .collect::<Vec<_>>()
    };
    match row {
        Row::Section(_) | Row::FeaturedCarousel(_) => Vec::new(),
        Row::Banner(b) => b.image.iter().flat_map(image_files).collect(),
        Row::Articles(a) => a
            .feed
            .iter()
            .chain(
                a.list
                    .iter()
                    .flat_map(|art| art.image.iter().chain(art.uri.iter())),
            )
            .filter_map(|l| l.local_path().map(Path::to_path_buf))
            .collect(),
    }
}

// Raw documents: what the YAML looks like, before translation and path resolution.

/// A scalar read as text, whatever its YAML type.
struct Scalar(String);

impl<'de> Deserialize<'de> for Scalar {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Scalar;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a scalar")
            }
            fn visit_str<E>(self, v: &str) -> std::result::Result<Scalar, E> {
                Ok(Scalar(v.to_string()))
            }
            fn visit_string<E>(self, v: String) -> std::result::Result<Scalar, E> {
                Ok(Scalar(v))
            }
            fn visit_bool<E>(self, v: bool) -> std::result::Result<Scalar, E> {
                Ok(Scalar(v.to_string()))
            }
            fn visit_i64<E>(self, v: i64) -> std::result::Result<Scalar, E> {
                Ok(Scalar(v.to_string()))
            }
            fn visit_u64<E>(self, v: u64) -> std::result::Result<Scalar, E> {
                Ok(Scalar(v.to_string()))
            }
            fn visit_f64<E>(self, v: f64) -> std::result::Result<Scalar, E> {
                Ok(Scalar(v.to_string()))
            }
            fn visit_unit<E>(self) -> std::result::Result<Scalar, E> {
                Ok(Scalar(String::new()))
            }
        }
        d.deserialize_any(V)
    }
}

/// A string, or a map from language code to string.
#[derive(Default)]
struct Translated {
    plain: Option<String>,
    by_language: Vec<(String, String)>,
}

impl<'de> Deserialize<'de> for Translated {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        // Scalars of any type are plain text; only maps are translations.
        struct V;
        fn plain<E>(text: String) -> std::result::Result<Translated, E> {
            Ok(Translated {
                plain: Some(text),
                by_language: Vec::new(),
            })
        }
        impl<'de> Visitor<'de> for V {
            type Value = Translated;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a string or a map of language codes to strings")
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Translated, A::Error> {
                let mut by_language = Vec::new();
                while let Some((code, text)) = map.next_entry::<Scalar, Scalar>()? {
                    by_language.push((code.0, text.0));
                }
                Ok(Translated {
                    plain: None,
                    by_language,
                })
            }
            fn visit_unit<E>(self) -> std::result::Result<Translated, E> {
                Ok(Translated::default())
            }
            fn visit_str<E>(self, v: &str) -> std::result::Result<Translated, E> {
                plain(v.to_string())
            }
            fn visit_string<E>(self, v: String) -> std::result::Result<Translated, E> {
                plain(v)
            }
            fn visit_bool<E>(self, v: bool) -> std::result::Result<Translated, E> {
                plain(v.to_string())
            }
            fn visit_i64<E>(self, v: i64) -> std::result::Result<Translated, E> {
                plain(v.to_string())
            }
            fn visit_u64<E>(self, v: u64) -> std::result::Result<Translated, E> {
                plain(v.to_string())
            }
            fn visit_f64<E>(self, v: f64) -> std::result::Result<Translated, E> {
                plain(v.to_string())
            }
        }
        d.deserialize_any(V)
    }
}

impl Translated {
    /// A plain string as is. A map: the first entry whose language the user speaks, else the
    /// `en` entry, else nothing.
    fn resolve(&self, languages: &[String]) -> Option<String> {
        if let Some(plain) = &self.plain {
            return Some(plain.clone());
        }
        self.by_language
            .iter()
            .find(|(code, _)| languages.contains(code))
            .or_else(|| self.by_language.iter().find(|(code, _)| code == "en"))
            .map(|(_, text)| text.clone())
    }
}

#[derive(Deserialize, Default)]
struct RawDoc {
    rows: Option<Vec<RawRow>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct RawRow {
    section: Option<RawSection>,
    featured_carousel: Option<RawCarousel>,
    banner: Option<RawBanner>,
    articles: Option<RawArticles>,
}

#[derive(Deserialize, Default)]
struct RawAppIds {
    list: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
struct RawMarkdown {
    string: Option<Translated>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct RawSection {
    title: Option<Translated>,
    subtitle: Option<RawMarkdown>,
    appids: Option<RawAppIds>,
    list_type: Option<String>,
    enable_bulk_install: Option<bool>,
    overflow_count: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct RawCarousel {
    appids: Option<RawAppIds>,
    disable_auto_rotate: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct RawImage {
    uri: Option<String>,
    alt: Option<Translated>,
    light_uri: Option<String>,
    dark_uri: Option<String>,
    can_shrink: Option<bool>,
    fit: Option<String>,
    halign: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct RawBanner {
    image: Option<RawImage>,
    light_color: Option<String>,
    dark_color: Option<String>,
    height: Option<i64>,
}

#[derive(Deserialize, Default)]
struct RawArticle {
    title: Option<Translated>,
    subtitle: Option<Translated>,
    image: Option<String>,
    uri: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct RawArticles {
    aspect_ratio: Option<f32>,
    uri: Option<String>,
    list: Option<Vec<RawArticle>>,
}

fn location(uri: Option<String>, base: &Path) -> Option<Location> {
    uri.filter(|u| !u.is_empty())
        .map(|u| Location::parse(&u, base))
}

fn image(raw: RawImage, base: &Path, langs: &[String]) -> Image {
    let fit = match raw.fit.as_deref() {
        None => Fit::default(),
        Some("fill") => Fit::Fill,
        Some("contain") => Fit::Contain,
        Some("cover") => Fit::Cover,
        Some("scale-down") => Fit::ScaleDown,
        Some(other) => {
            log::warn!("curated: unknown image fit {other:?}");
            Fit::default()
        }
    };
    let halign = match raw.halign.as_deref() {
        None | Some("fill") | Some("baseline-fill") => Align::Fill,
        Some("start") | Some("baseline") | Some("baseline-center") => Align::Start,
        Some("end") => Align::End,
        Some("center") => Align::Center,
        Some(other) => {
            log::warn!("curated: unknown image halign {other:?}");
            Align::default()
        }
    };
    Image {
        uri: location(raw.uri, base),
        light_uri: location(raw.light_uri, base),
        dark_uri: location(raw.dark_uri, base),
        alt: raw.alt.and_then(|a| a.resolve(langs)),
        can_shrink: raw.can_shrink.unwrap_or(false),
        fit,
        halign,
    }
}

fn app_ids(ids: Option<RawAppIds>) -> Vec<String> {
    ids.and_then(|i| i.list).unwrap_or_default()
}

fn article(raw: RawArticle, base: &Path, langs: &[String]) -> Article {
    Article {
        title: raw.title.and_then(|t| t.resolve(langs)).unwrap_or_default(),
        subtitle: raw
            .subtitle
            .and_then(|t| t.resolve(langs))
            .filter(|s| !s.is_empty()),
        image: location(raw.image, base),
        uri: location(raw.uri, base),
    }
}

fn background(css: Option<String>) -> Option<Background> {
    let css = css?;
    let parsed = parse_background(&css);
    if parsed.is_none() {
        log::warn!("curated: unsupported banner color {css:?}");
    }
    parsed
}

/// Parses one curated file. A row sets one kind of content; when a row names several, the
/// first of section, featured carousel, banner, articles wins, as in Bazaar.
pub fn parse(text: &str, base: &Path, env: &Environment) -> Result<Vec<Row>> {
    let doc: Option<RawDoc> =
        serde_saphyr::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
    let langs = &env.locales;
    let mut rows = Vec::new();
    for raw in doc.unwrap_or_default().rows.unwrap_or_default() {
        let row = if let Some(s) = raw.section {
            Row::Section(Section {
                title: s
                    .title
                    .and_then(|t| t.resolve(langs))
                    .filter(|t| !t.is_empty()),
                subtitle: s
                    .subtitle
                    .and_then(|m| m.string)
                    .and_then(|t| t.resolve(langs))
                    .filter(|t| !t.trim().is_empty()),
                app_ids: app_ids(s.appids),
                list_type: match s.list_type.as_deref() {
                    Some("rich") => ListType::Rich,
                    _ => ListType::Compact,
                },
                enable_bulk_install: s.enable_bulk_install.unwrap_or(false),
                overflow_count: s.overflow_count.map(|n| n.max(0) as usize),
            })
        } else if let Some(c) = raw.featured_carousel {
            Row::FeaturedCarousel(FeaturedCarousel {
                app_ids: app_ids(c.appids),
                disable_auto_rotate: c.disable_auto_rotate.unwrap_or(false),
            })
        } else if let Some(b) = raw.banner {
            Row::Banner(Banner {
                image: b.image.map(|i| image(i, base, langs)),
                light_color: background(b.light_color),
                dark_color: background(b.dark_color),
                height: match b.height {
                    None | Some(0) => 250,
                    Some(h) => h.clamp(150, 400) as u32,
                },
            })
        } else if let Some(a) = raw.articles {
            Row::Articles(Articles {
                aspect_ratio: a
                    .aspect_ratio
                    .filter(|r| r.is_finite() && *r > 0.0)
                    .map_or(16.0 / 9.0, |r| r.clamp(0.5, 4.0)),
                feed: location(a.uri, base),
                list: a
                    .list
                    .unwrap_or_default()
                    .into_iter()
                    .map(|x| article(x, base, langs))
                    .collect(),
            })
        } else {
            log::warn!("curated: empty row ignored");
            continue;
        };
        rows.push(row);
    }
    Ok(rows)
}

/// Parses an article feed: a YAML list of `{title, subtitle, image, uri}`.
pub fn parse_feed(text: &str, base: &Path, env: &Environment) -> Result<Vec<Article>> {
    let list: Option<Vec<RawArticle>> =
        serde_saphyr::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
    Ok(list
        .unwrap_or_default()
        .into_iter()
        .map(|a| article(a, base, &env.locales))
        .collect())
}

/// Reads and parses a feed. Blocking.
///
/// A feed fetched from the network is not trusted: its articles and images may only be
/// `http(s)` URLs, never local files (`file://`, absolute or `../` paths).
pub fn load_feed(feed: &Location, base: &Path, env: &Environment) -> Result<Vec<Article>> {
    let mut articles = parse_feed(&feed.read_text()?, base, env)?;
    if matches!(feed, Location::Url(_)) {
        restrict_to_web(&mut articles);
    }
    Ok(articles)
}

fn restrict_to_web(articles: &mut [Article]) {
    let web = |l: &mut Option<Location>| {
        if !matches!(l, Some(Location::Url(u)) if u.starts_with("https://") || u.starts_with("http://"))
        {
            *l = None;
        }
    };
    for a in articles {
        web(&mut a.image);
        web(&mut a.uri);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "/etc/emporio";

    fn env() -> Environment {
        Environment::fixed(&["es_ES.UTF-8", "es_ES", "es", "C"], &[])
    }

    fn rows(text: &str) -> Vec<Row> {
        parse(text, Path::new(BASE), &env()).unwrap()
    }

    /// Bazaar's `docs/example.yaml`, abridged.
    const EXAMPLE: &str = r##"
rows:
  - banner:
      height: 250
      image:
        light-uri: https://www.example.com/light.png # regular "uri" option is also available
        dark-uri: https://cdn.example.com/dark.png # you can also use file://
        fit: contain # contain, fill, cover or scale-down
        alt: "Raccoon"
        can-shrink: true
        halign: center
      dark-color: "#2b1f3d"
      light-color: "linear-gradient(135deg, #2b1f3d 0%, #778cf7 100%)" # Can also be a type of gradient
  - section:
      title: "Welcome to Bazaar"
      subtitle:
        string: | # Basic markdown is supported here.
          Discover apps you'll love. Here's one to get you started: [GNOME Calculator](appstream://org.gnome.Calculator).
      overflow-count: 8
      appids:
        list:
          - org.gnome.Calendar
          - org.gnome.Contacts
  - articles:
      aspect-ratio: 1.777
      uri: https://usebazaar.org/curated/articles.yaml # Can be used as a feed.
      list: # Used only if URI fails, or is not given.
        - title: "Introducing GNOME 50, “Tokyo”"
          subtitle: "First Half of 2026"
          image: https://release.gnome.org/50.webp
          uri: file:///var/home/xander/test-article.md
        - title: "#254 Commit Graph"
          subtitle: "This Week in GNOME"
          image: thumbs/twig.webp
          uri: twig.md
  - featured-carousel:
      disable-auto-rotate: true
      appids:
        list:
          - io.github.kolunmi.Bazaar
          - be.alexandervanhee.gradia
  - section:
      title: "Web Browsers"
      list-type: rich
      appids:
        list:
          - org.mozilla.firefox
          - com.google.Chrome
  - section:
      title: "Developer Tools"
      subtitle:
        string: |
          Install these to become the *ultimate* developer
      list-type: rich
      appids:
        list: [me.iepure.devtoolbox, org.gnome.Builder]
      enable-bulk-install: true
  - banner:
      image:
        uri: https://images.example.com/photo.jpg?q=80&w=1471&auto=format
        fit: cover
        can-shrink: true
"##;

    #[test]
    fn bazaar_example_yaml() {
        let rows = rows(EXAMPLE);
        assert_eq!(rows.len(), 7);

        let Row::Banner(banner) = &rows[0] else {
            panic!("{:?}", rows[0])
        };
        assert_eq!(banner.height, 250);
        let image = banner.image.as_ref().unwrap();
        assert_eq!(
            image.pick(false),
            Some(&Location::Url("https://www.example.com/light.png".into()))
        );
        assert_eq!(
            image.pick(true),
            Some(&Location::Url("https://cdn.example.com/dark.png".into()))
        );
        assert_eq!(
            (
                image.fit,
                image.halign,
                image.can_shrink,
                image.alt.as_deref()
            ),
            (Fit::Contain, Align::Center, true, Some("Raccoon"))
        );
        assert_eq!(
            banner.dark_color,
            Some(Background::Solid(Color {
                r: 0x2b,
                g: 0x1f,
                b: 0x3d,
                a: 255
            }))
        );
        let Some(Background::LinearGradient { angle, stops }) = &banner.light_color else {
            panic!()
        };
        assert_eq!(*angle, 135.0);
        assert_eq!(stops.len(), 2);
        assert_eq!(
            stops[1],
            GradientStop {
                color: Color {
                    r: 0x77,
                    g: 0x8c,
                    b: 0xf7,
                    a: 255
                },
                position: Some(1.0)
            }
        );

        let Row::Section(welcome) = &rows[1] else {
            panic!()
        };
        assert_eq!(welcome.title.as_deref(), Some("Welcome to Bazaar"));
        assert!(
            welcome
                .subtitle
                .as_deref()
                .unwrap()
                .contains("(appstream://org.gnome.Calculator)")
        );
        assert_eq!(
            welcome.app_ids,
            ["org.gnome.Calendar", "org.gnome.Contacts"]
        );
        assert_eq!(
            (
                welcome.list_type,
                welcome.overflow_count,
                welcome.visible_count()
            ),
            (ListType::Compact, Some(8), 8)
        );

        let Row::Articles(articles) = &rows[2] else {
            panic!()
        };
        assert!((articles.aspect_ratio - 1.777).abs() < 1e-6);
        assert_eq!(
            articles.feed,
            Some(Location::Url(
                "https://usebazaar.org/curated/articles.yaml".into()
            ))
        );
        assert_eq!(articles.list.len(), 2);
        assert_eq!(articles.list[0].title, "Introducing GNOME 50, “Tokyo”");
        assert_eq!(
            articles.list[0].uri,
            Some(Location::Path("/var/home/xander/test-article.md".into()))
        );
        assert_eq!(articles.list[1].title, "#254 Commit Graph");
        assert_eq!(
            articles.list[1].image,
            Some(Location::Path("/etc/emporio/thumbs/twig.webp".into()))
        );
        assert_eq!(
            articles.list[1].uri,
            Some(Location::Path("/etc/emporio/twig.md".into()))
        );

        let Row::FeaturedCarousel(carousel) = &rows[3] else {
            panic!()
        };
        assert!(carousel.disable_auto_rotate);
        assert_eq!(
            carousel.app_ids,
            ["io.github.kolunmi.Bazaar", "be.alexandervanhee.gradia"]
        );

        let Row::Section(browsers) = &rows[4] else {
            panic!()
        };
        assert_eq!(
            (browsers.list_type, browsers.visible_count()),
            (ListType::Rich, SECTION_MAX_VISIBLE)
        );
        assert_eq!(browsers.subtitle, None);

        let Row::Section(devtools) = &rows[5] else {
            panic!()
        };
        assert!(devtools.enable_bulk_install);
        assert_eq!(
            devtools.subtitle.as_deref().map(str::trim),
            Some("Install these to become the *ultimate* developer")
        );

        let Row::Banner(last) = &rows[6] else {
            panic!()
        };
        assert_eq!((last.height, last.light_color.clone()), (250, None));
        let image = last.image.as_ref().unwrap();
        assert_eq!(image.fit, Fit::Cover);
        assert_eq!(
            image.pick(true),
            image.pick(false),
            "a plain uri serves both color schemes"
        );
        assert!(
            matches!(&image.uri, Some(Location::Url(u)) if u.ends_with("q=80&w=1471&auto=format"))
        );
    }

    #[test]
    fn translated_strings_follow_the_users_languages() {
        let text = "
rows:
  - section:
      title:
        en: \"My Favorite Apps\"
        es: \"Mis Aplicaciones Favoritas\"
        ko: \"내가 가장 좋아하는 앱들\"
      subtitle:
        string:
          en: \"These are really good\"
          ko: \"이것들은 정말 좋으니\"
      appids: { list: [a.B] }
";
        let title = |env: &Environment| match &parse(text, Path::new(BASE), env).unwrap()[0] {
            Row::Section(s) => (s.title.clone(), s.subtitle.clone()),
            _ => panic!(),
        };
        assert_eq!(
            title(&env()),
            (
                Some("Mis Aplicaciones Favoritas".into()),
                Some("These are really good".into())
            ),
            "es title, English fallback subtitle"
        );
        assert_eq!(
            title(&Environment::fixed(&["ko_KR", "ko", "C"], &[]))
                .0
                .as_deref(),
            Some("내가 가장 좋아하는 앱들")
        );
        assert_eq!(
            title(&Environment::fixed(&["fr", "C"], &[])).0.as_deref(),
            Some("My Favorite Apps")
        );
        // No `en` and no match: nothing to show.
        let only_ko =
            "rows:\n  - section:\n      title: { ko: x }\n      appids: { list: [a.B] }\n";
        assert!(
            matches!(&parse(only_ko, Path::new(BASE), &env()).unwrap()[0], Row::Section(s) if s.title.is_none())
        );
    }

    #[test]
    fn scalars_of_any_type_are_text() {
        let rows = rows(
            "rows:\n  - section:\n      title: 2024\n      appids: { list: [a.B] }\n  - articles:\n      list: [{ title: true, uri: 7.md }]\n",
        );
        assert!(matches!(&rows[0], Row::Section(s) if s.title.as_deref() == Some("2024")));
        assert!(matches!(&rows[1], Row::Articles(a) if a.list[0].title == "true"));
    }

    #[test]
    fn banner_height_is_clamped() {
        let height = |h: &str| match &rows(&format!("rows:\n  - banner:\n      height: {h}\n"))[0] {
            Row::Banner(b) => b.height,
            _ => panic!(),
        };
        assert_eq!(
            (height("0"), height("100"), height("300"), height("9000")),
            (250, 150, 300, 400)
        );
    }

    #[test]
    fn rows_pick_one_kind_and_empty_rows_are_dropped() {
        let both = rows("rows:\n  - banner: { height: 200 }\n    section: { title: T }\n  - {}\n");
        assert_eq!(both.len(), 1);
        assert!(
            matches!(&both[0], Row::Section(_)),
            "section outranks banner"
        );
        assert!(rows("").is_empty() && rows("rows:\n").is_empty());
        assert!(parse("rows: [", Path::new(BASE), &env()).is_err());
    }

    #[test]
    fn section_overflow() {
        let section = |extra: &str| Section {
            app_ids: Vec::new(),
            ..match &rows(&format!(
                "rows:\n  - section:\n      appids: {{ list: [] }}\n{extra}"
            ))[0]
            {
                Row::Section(s) => s.clone(),
                _ => panic!(),
            }
        };
        assert_eq!(section("").visible_count(), 20);
        assert_eq!(section("      overflow-count: 8\n").visible_count(), 8);
        assert_eq!(section("      overflow-count: 50\n").visible_count(), 20);
        assert_eq!(
            section("      overflow-count: 8\n      enable-bulk-install: true\n").visible_count(),
            20
        );
    }

    #[test]
    fn css_colors_and_gradients() {
        let c = |r, g, b, a| Color { r, g, b, a };
        assert_eq!(
            parse_background("#fff"),
            Some(Background::Solid(c(255, 255, 255, 255)))
        );
        assert_eq!(
            parse_background("#11223344"),
            Some(Background::Solid(c(0x11, 0x22, 0x33, 0x44)))
        );
        assert_eq!(
            parse_background("rgb(1, 2, 3)"),
            Some(Background::Solid(c(1, 2, 3, 255)))
        );
        assert_eq!(
            parse_background("rgba(0, 0, 0, 0.5)"),
            Some(Background::Solid(c(0, 0, 0, 128)))
        );
        assert_eq!(parse_background("#12"), None);
        assert_eq!(
            parse_background("url('file:///x.jpg') center / cover no-repeat"),
            None
        );
        let Some(Background::LinearGradient { angle, stops }) =
            parse_background("linear-gradient(to right, rgb(255, 0, 0) 10%, #00f)")
        else {
            panic!()
        };
        assert_eq!(angle, 90.0);
        assert_eq!(
            stops[0],
            GradientStop {
                color: c(255, 0, 0, 255),
                position: Some(0.1)
            }
        );
        assert_eq!(stops[1].position, None);
        let Some(Background::LinearGradient { angle, .. }) =
            parse_background("linear-gradient(#000, #fff)")
        else {
            panic!()
        };
        assert_eq!(angle, 180.0, "CSS default direction is to bottom");
        assert_eq!(parse_background("linear-gradient(#000)"), None);
    }

    #[test]
    fn feeds_and_locations() {
        let feed = "- title: One\n  subtitle: first\n  image: a.png\n  uri: https://example.org/one.md\n- title: { en: Two, es: Dos }\n  uri: file:///tmp/two%20x.md\n";
        let articles = parse_feed(feed, Path::new("/feeds"), &env()).unwrap();
        assert_eq!(articles.len(), 2);
        assert_eq!(
            articles[0].image,
            Some(Location::Path("/feeds/a.png".into()))
        );
        assert_eq!(
            articles[0].uri,
            Some(Location::Url("https://example.org/one.md".into()))
        );
        assert_eq!(
            (articles[1].title.as_str(), articles[1].subtitle.clone()),
            ("Dos", None)
        );
        assert_eq!(
            articles[1].uri,
            Some(Location::Path("/tmp/two x.md".into()))
        );
        assert_eq!(
            Location::parse("/abs/x.md", Path::new("/base")),
            Location::Path("/abs/x.md".into())
        );
    }

    #[test]
    fn load_concatenates_files_in_order_and_reports_broken_ones() {
        let dir = std::env::temp_dir().join(format!("emporio-curated-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.yaml"), "rows:\n  - section: { title: A, appids: { list: [a.A] } }\n  - banner: { image: { uri: pic.png } }\n").unwrap();
        std::fs::write(dir.join("broken.yaml"), "rows: [").unwrap();
        std::fs::write(
            dir.join("b.yaml"),
            "rows:\n  - section: { title: B, appids: { list: [b.B] } }\n",
        )
        .unwrap();
        let paths: Vec<PathBuf> = ["a.yaml", "broken.yaml", "missing.yaml", "b.yaml"]
            .iter()
            .map(|n| dir.join(n))
            .collect();
        let curated = Curated::load(&paths, &env());
        std::fs::remove_dir_all(&dir).ok();
        let titles: Vec<_> = curated
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::Section(s) => s.title.clone(),
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["A", "B"]);
        assert_eq!(curated.errors.len(), 2);
        assert_eq!(curated.local_files, [dir.join("pic.png")]);
    }

    #[test]
    fn remote_feeds_cannot_reach_local_files() {
        let feed = "- title: A\n  image: file:///etc/passwd\n  uri: ../../secret.md\n- title: B\n  image: https://e.org/i.png\n  uri: ftp://e.org/x\n- title: C\n  uri: http://e.org/c.md\n";
        let mut articles = parse_feed(feed, Path::new("/feeds"), &env()).unwrap();
        restrict_to_web(&mut articles);
        assert_eq!(
            (articles[0].image.clone(), articles[0].uri.clone()),
            (None, None)
        );
        assert_eq!(
            articles[1].image,
            Some(Location::Url("https://e.org/i.png".into()))
        );
        assert_eq!(articles[1].uri, None);
        assert_eq!(
            articles[2].uri,
            Some(Location::Url("http://e.org/c.md".into()))
        );
    }
}
