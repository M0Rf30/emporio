//! Ratings and reviews from ODRS, the Open Desktop Ratings Service (odrs.gnome.org) that GNOME
//! Software reads and writes. The API is the one `gs-odrs-provider.c` talks to:
//!
//! - `GET /ratings`: every app's star histogram in one JSON object, cached on disk and kept
//!   until [`RATINGS_TTL`] has passed;
//! - `POST /fetch`: the reviews of one app, anonymous: it is sent without `user_hash`;
//! - `POST /submit`, `/upvote`, `/downvote`, `/report` and `/remove`.
//!
//! `user_hash` is GNOME Software's: the SHA-1 of `gnome-software[<user name>:<machine-id>]`, so
//! the votes and the review made here and there count as one person's. It identifies the
//! account on this machine to ODRS and nothing else; neither the user name nor the machine id
//! can be recovered from it. It is sent only when the user submits, votes, reports or removes
//! something (a vote needs the per-app key ODRS derives for a hash, which only a request that
//! carries it returns, so that one action asks once for it first). Reading reviews sends none;
//! the user's own review is found by comparing the reviewers' hashes ODRS lists with the local
//! one. Every call blocks.

use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

use serde::Deserialize;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};

use crate::{Error, Result, flathub::http_error, images::cache_dir, install::sandboxed};

const BASE: &str = "https://odrs.gnome.org/1.0/reviews/api";
/// How long the downloaded ratings are used before they are fetched again.
const RATINGS_TTL: Duration = Duration::from_secs(3 * 24 * 60 * 60);
/// The ratings of every app ODRS knows are about 2 MB; a larger answer is not ours to keep.
const MAX_RATINGS_BYTES: u64 = 32 * 1024 * 1024;
/// A page of reviews is at most this large.
const MAX_REVIEWS_BYTES: u64 = 8 * 1024 * 1024;
/// Reviews asked for at once, as GNOME Software does; ODRS puts the most helpful first.
pub const FETCH_LIMIT: u32 = 50;
/// The server refuses a longer summary or text.
pub const MAX_SUMMARY: usize = 70;
pub const MAX_TEXT: usize = 3000;
/// The server refuses a shorter summary or text.
pub const MIN_TEXT: usize = 2;

/// How many reviews gave each number of stars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Histogram {
    /// Reviews of one star first, five stars last.
    pub stars: [u32; 5],
}

impl Histogram {
    pub fn total(&self) -> u32 {
        self.stars.iter().sum()
    }

    /// The reviews that gave `stars` (1 to 5) stars.
    pub fn count(&self, stars: u8) -> u32 {
        self.stars
            .get(usize::from(stars).wrapping_sub(1))
            .copied()
            .unwrap_or(0)
    }

    /// The mean number of stars; `None` without reviews.
    pub fn average(&self) -> Option<f32> {
        let total = self.total();
        (total > 0).then(|| {
            let sum: u64 = self
                .stars
                .iter()
                .enumerate()
                .map(|(i, n)| (i as u64 + 1) * u64::from(*n))
                .sum();
            sum as f32 / total as f32
        })
    }
}

/// One entry of `/ratings`: `star1` to `star5` are the counts (`star0` and `total` are not
/// needed); an entry that is not an object is skipped, as GNOME Software skips it.
#[derive(Deserialize)]
#[serde(untagged)]
enum RatingEntry {
    Stars(RatingJson),
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct RatingJson {
    #[serde(default)]
    star1: u32,
    #[serde(default)]
    star2: u32,
    #[serde(default)]
    star3: u32,
    #[serde(default)]
    star4: u32,
    #[serde(default)]
    star5: u32,
}

type Table = HashMap<String, Histogram>;
/// The parsed ratings and when they were read.
type Loaded = (Instant, Arc<Table>);

fn parse_ratings(json: &[u8]) -> Result<Table> {
    let raw: HashMap<String, RatingEntry> =
        serde_json::from_slice(json).map_err(|e| Error::Parse(format!("ODRS ratings: {e}")))?;
    Ok(raw
        .into_iter()
        .filter_map(|(id, entry)| match entry {
            RatingEntry::Stars(s) => Some((
                id,
                Histogram {
                    stars: [s.star1, s.star2, s.star3, s.star4, s.star5],
                },
            )),
            RatingEntry::Other(_) => None,
        })
        .collect())
}

/// The ratings of `id`: ODRS keeps some apps under `<id>.desktop`, the id older appstream
/// files used. The plain id wins, as in GNOME Software.
fn rating_of(table: &Table, id: &str) -> Option<Histogram> {
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    [id.to_string(), format!("{id}.desktop")]
        .iter()
        .filter_map(|key| table.get(key))
        .find(|h| h.total() > 0)
        .copied()
}

/// What a review of an app says.
#[derive(Clone, Debug, PartialEq)]
pub struct Review {
    pub id: i64,
    /// The id ODRS keeps the review under: votes name it, not the app's own id.
    pub app_id: String,
    /// The name the reviewer gave, if any.
    pub author: Option<String>,
    /// Unix seconds.
    pub date: Option<i64>,
    pub version: Option<String>,
    pub distro: Option<String>,
    /// One to five.
    pub stars: u8,
    pub summary: String,
    pub text: String,
    pub up: u32,
    pub down: u32,
    /// ODRS's ranking of how useful the review is for this reader: higher first.
    pub score: i32,
    /// This user wrote it.
    pub mine: bool,
    /// This user already voted on it or reported it.
    pub voted: bool,
    reviewer: Option<String>,
    /// This computer has a user hash, so votes and removals can be signed.
    actionable: bool,
}

impl Review {
    /// Whether the user can vote, report or remove it.
    pub fn actionable(&self) -> bool {
        self.actionable
    }
}

#[derive(Deserialize)]
struct ReviewJson {
    review_id: Option<i64>,
    #[serde(default)]
    app_id: String,
    date_created: Option<f64>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    distro: Option<String>,
    #[serde(default)]
    karma_down: u32,
    #[serde(default)]
    karma_up: u32,
    #[serde(default)]
    rating: u32,
    #[serde(default)]
    score: i32,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    user_display: Option<String>,
    user_hash: Option<String>,
    user_skey: Option<String>,
    #[serde(default)]
    version: Option<String>,
    vote_id: Option<Value>,
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The reviews in an answer of `/fetch`, one per reviewer. `me` is this computer's `user_hash`, only compared with the
/// reviewers', never sent.
/// An app without reviews is answered with one placeholder entry that only carries the
/// asker's key; it has no `review_id` and is dropped.
fn parse_reviews(json: &[u8], me: Option<&str>) -> Result<Vec<Review>> {
    let raw: Vec<ReviewJson> =
        serde_json::from_slice(json).map_err(|e| Error::Parse(format!("ODRS reviews: {e}")))?;
    let mut seen = HashSet::new();
    let mut reviews = Vec::new();
    for r in raw {
        let (Some(id), Some(reviewer)) = (r.review_id, r.user_hash.clone()) else {
            continue;
        };
        // GNOME Software keeps one review per reviewer too.
        if !seen.insert(reviewer.clone()) {
            continue;
        }
        let summary = non_empty(r.summary).unwrap_or_default();
        let text = non_empty(r.description).unwrap_or_default();
        if summary.is_empty() && text.is_empty() {
            continue;
        }
        reviews.push(Review {
            id,
            app_id: r.app_id,
            author: non_empty(r.user_display),
            date: r.date_created.map(|d| d as i64),
            version: non_empty(r.version),
            distro: non_empty(r.distro),
            // ODRS rates from 1 to 100; five stars are 20 points each.
            stars: ((r.rating as f32 / 20.).round() as u8).clamp(1, 5),
            summary,
            text,
            up: r.karma_up,
            down: r.karma_down,
            score: r.score,
            mine: me == Some(reviewer.as_str()),
            voted: r.vote_id.is_some(),
            reviewer: Some(reviewer),
            actionable: me.is_some(),
        });
    }
    Ok(reviews)
}

/// What a reader can say about someone else's review.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vote {
    Helpful,
    NotHelpful,
    /// Abuse: the moderators look at it.
    Report,
}

impl Vote {
    fn path(self) -> &'static str {
        match self {
            Vote::Helpful => "upvote",
            Vote::NotHelpful => "downvote",
            Vote::Report => "report",
        }
    }
}

/// A review to publish.
pub struct NewReview<'a> {
    pub app_id: &'a str,
    pub version: &'a str,
    /// One to five.
    pub stars: u8,
    /// The name shown with the review.
    pub display_name: &'a str,
    pub summary: &'a str,
    pub text: &'a str,
}

impl NewReview<'_> {
    /// Why ODRS would refuse the review, if it would: the checks it applies, which the dialog
    /// runs as the user types.
    pub fn problem(&self) -> Option<Problem> {
        let (summary, text) = (self.summary.trim(), self.text.trim());
        if !(1..=5).contains(&self.stars) {
            Some(Problem::NoStars)
        } else if self.display_name.trim().is_empty() {
            Some(Problem::NoName)
        } else if summary.chars().count() < MIN_TEXT || text.chars().count() < MIN_TEXT {
            Some(Problem::TooShort)
        } else if summary.chars().count() > MAX_SUMMARY || text.chars().count() > MAX_TEXT {
            Some(Problem::TooLong)
        } else if summary.contains('<') || text.contains('<') {
            Some(Problem::Markup)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    NoStars,
    NoName,
    TooShort,
    TooLong,
    /// ODRS does not take `<`.
    Markup,
}

/// The identity of this user and machine, and where it runs.
struct Identity {
    /// `None` without a machine id: nothing can then be personalised.
    user_hash: Option<String>,
    real_name: Option<String>,
    distro: String,
    locale: String,
}

/// The salted hash GNOME Software calls the user hash. `machine_id` is the file's text as it
/// is, newline included: that is what GNOME Software hashes.
fn user_hash_of(user: &str, machine_id: &str) -> String {
    format!(
        "{:x}",
        Sha1::digest(format!("gnome-software[{user}:{machine_id}]"))
    )
}

/// `/etc/machine-id`, the host's (`/run/host/etc/machine-id`) when sandboxed.
fn machine_id() -> Option<String> {
    let host = Path::new("/run/host/etc/machine-id");
    let paths = if sandboxed() {
        [host, Path::new("/etc/machine-id")]
    } else {
        [Path::new("/etc/machine-id"), host]
    };
    paths
        .iter()
        .find_map(|p| fs::read_to_string(p).ok())
        .filter(|id| !id.trim().is_empty())
}

/// The login name and the real name (the first part of the GECOS field) of the user running
/// this process, from `/etc/passwd`; the login name falls back to `$USER`.
fn account() -> (Option<String>, Option<String>) {
    let uid = fs::metadata("/proc/self").ok().map(|m| m.uid());
    let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let found = uid.and_then(|uid| passwd_entry(&passwd, uid));
    match found {
        Some((name, real)) => (Some(name), real),
        None => (
            ["USER", "LOGNAME"]
                .iter()
                .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())),
            None,
        ),
    }
}

/// `name:x:uid:gid:gecos:home:shell` of the line of `uid`: its name and real name.
fn passwd_entry(passwd: &str, uid: u32) -> Option<(String, Option<String>)> {
    passwd.lines().find_map(|line| {
        let f: Vec<&str> = line.split(':').collect();
        if f.len() < 5 || f[2].parse::<u32>().ok() != Some(uid) {
            return None;
        }
        let real = f[4].split(',').next().unwrap_or_default().trim();
        Some((
            f[0].to_string(),
            (!real.is_empty()).then(|| real.to_string()),
        ))
    })
}

/// `it_IT` from `LC_ALL`, `LC_MESSAGES` or `LANG`; the C locale is English. ODRS shows a
/// reader the reviews in their language.
fn locale_of(vars: &[Option<String>]) -> String {
    vars.iter()
        .flatten()
        .map(|v| v.split(['.', '@']).next().unwrap_or_default())
        .find(|v| !v.is_empty())
        .filter(|v| !matches!(*v, "C" | "POSIX"))
        .unwrap_or("en_US")
        .to_string()
}

fn identity() -> Identity {
    let (user, real_name) = account();
    let user_hash = machine_id()
        .zip(user.clone())
        .map(|(id, user)| user_hash_of(&user, &id));
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    Identity {
        user_hash,
        real_name: real_name.or(user),
        distro: crate::sysupdate::os_release()
            .and_then(|o| o.name)
            .unwrap_or_else(|| "Unknown".to_string()),
        locale: locale_of(&[var("LC_ALL"), var("LC_MESSAGES"), var("LANG")]),
    }
}

fn agent() -> ureq::Agent {
    // Refusals carry a JSON message the caller reports, so a 4xx is not an error here.
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent(concat!("emporio/", env!("CARGO_PKG_VERSION")))
        .http_status_as_error(false)
        .build()
        .into()
}

#[derive(Clone)]
pub struct Odrs {
    agent: ureq::Agent,
    dir: PathBuf,
    identity: Arc<OnceLock<Identity>>,
    table: Arc<Mutex<Option<Loaded>>>,
}

impl Default for Odrs {
    fn default() -> Odrs {
        Odrs::new()
    }
}

impl Odrs {
    /// Caches under `$XDG_CACHE_HOME/emporio/odrs`.
    pub fn new() -> Odrs {
        Odrs::in_dir(cache_dir().join("odrs"))
    }

    fn in_dir(dir: PathBuf) -> Odrs {
        Odrs {
            agent: agent(),
            dir,
            identity: Arc::default(),
            table: Arc::default(),
        }
    }

    fn who(&self) -> &Identity {
        self.identity.get_or_init(identity)
    }

    /// Who ODRS knows this user as; `None` when the machine has no id.
    pub fn user_hash(&self) -> Option<&str> {
        self.who().user_hash.as_deref()
    }

    /// The name to offer for a new review: the user's real name, else the login name.
    pub fn default_name(&self) -> Option<&str> {
        self.who().real_name.as_deref()
    }

    /// The star histogram of an app; `None` when ODRS has no review of it.
    pub fn ratings(&self, id: &str) -> Result<Option<Histogram>> {
        Ok(rating_of(&*self.table()?, id))
    }

    fn table(&self) -> Result<Arc<Table>> {
        let mut slot = self.table.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, table)) = &*slot
            && at.elapsed() < RATINGS_TTL
        {
            return Ok(table.clone());
        }
        let table = Arc::new(self.load_table()?);
        *slot = Some((Instant::now(), table.clone()));
        Ok(table)
    }

    /// The file on disk while it is fresh, else a download that replaces it; a stale file
    /// still serves when the download fails.
    fn load_table(&self) -> Result<Table> {
        let file = self.dir.join("ratings.json");
        let age = fs::metadata(&file)
            .and_then(|m| m.modified())
            .ok()
            .map(|t| SystemTime::now().duration_since(t).unwrap_or_default());
        if age.is_some_and(|a| a < RATINGS_TTL) {
            match fs::read(&file)
                .map_err(Error::from)
                .and_then(|b| parse_ratings(&b))
            {
                Ok(table) => return Ok(table),
                Err(e) => {
                    log::debug!("cached ODRS ratings: {e}");
                    let _ = fs::remove_file(&file);
                }
            }
        }
        let downloaded = self.download_ratings(&file);
        match (downloaded, age) {
            (Ok(table), _) => Ok(table),
            (Err(e), Some(_)) if file.is_file() => {
                log::debug!("ODRS ratings: {e}; using the older copy");
                fs::read(&file)
                    .map_err(Error::from)
                    .and_then(|b| parse_ratings(&b))
            }
            (Err(e), _) => Err(e),
        }
    }

    fn download_ratings(&self, file: &Path) -> Result<Table> {
        let mut resp = self
            .agent
            .get(&format!("{BASE}/ratings"))
            .call()
            .map_err(http_error)?;
        check_status(&mut resp)?;
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_RATINGS_BYTES)
            .read_to_vec()
            .map_err(http_error)?;
        // Only a body that parses is kept.
        let table = parse_ratings(&body)?;
        fs::create_dir_all(&self.dir)?;
        let tmp = file.with_extension(format!("tmp{}", std::process::id()));
        if let Err(e) = fs::write(&tmp, &body).and_then(|()| fs::rename(&tmp, file)) {
            let _ = fs::remove_file(&tmp);
            log::debug!("caching the ODRS ratings: {e}");
        }
        Ok(table)
    }

    /// The reviews of an app, most helpful first (ODRS's own ranking for an anonymous reader). `version` is the app's current version.
    pub fn reviews(&self, id: &str, version: &str) -> Result<Vec<Review>> {
        let who = self.who();
        let id = id.strip_suffix(".desktop").unwrap_or(id);
        let request = json!({
            "app_id": id,
            "locale": who.locale,
            "distro": who.distro,
            "version": non_blank(version),
            "limit": FETCH_LIMIT,
            "compat_ids": [format!("{id}.desktop")],
        });
        let body = self.fetch(&request)?;
        parse_reviews(&body, who.user_hash.as_deref())
    }

    fn fetch(&self, request: &Value) -> Result<Vec<u8>> {
        let mut resp = self
            .agent
            .post(&format!("{BASE}/fetch"))
            .send_json(request)
            .map_err(http_error)?;
        check_status(&mut resp)?;
        resp.body_mut()
            .with_config()
            .limit(MAX_REVIEWS_BYTES)
            .read_to_vec()
            .map_err(http_error)
    }

    /// The key ODRS derives for this user and `app_id`, which a vote or removal must show.
    /// Only an answer to a request carrying the hash has it.
    fn skey(&self, hash: &str, app_id: &str) -> Result<String> {
        let body = self.fetch(&json!({
            "app_id": app_id,
            "locale": self.who().locale,
            "distro": self.who().distro,
            "version": "unknown",
            "limit": 1,
            "user_hash": hash,
        }))?;
        let items: Vec<ReviewJson> = serde_json::from_slice(&body)
            .map_err(|e| Error::Parse(format!("ODRS reviews: {e}")))?;
        items
            .into_iter()
            .find_map(|r| non_empty(r.user_skey))
            .ok_or_else(|| Error::Http("ODRS gave no key for this review".into()))
    }

    /// Publishes a review. The server refuses a second review of an app by the same user.
    pub fn submit(&self, review: &NewReview) -> Result<()> {
        if review.problem().is_some() {
            return Err(Error::Http("the review is not valid".into()));
        }
        let who = self.who();
        let hash = self.signed_in()?;
        self.post(
            "submit",
            json!({
                "user_hash": hash,
                "app_id": review.app_id.strip_suffix(".desktop").unwrap_or(review.app_id),
                "locale": who.locale,
                "distro": who.distro,
                "version": non_blank(review.version),
                "user_display": review.display_name.trim(),
                "summary": review.summary.trim(),
                "description": review.text.trim(),
                // Five stars are 100.
                "rating": u32::from(review.stars) * 20,
            }),
        )
    }

    /// Votes on or reports someone's review; ODRS takes one vote per user and review.
    pub fn vote(&self, review: &Review, vote: Vote) -> Result<()> {
        self.post(vote.path(), self.about(review)?)
    }

    /// Withdraws the user's own review.
    pub fn remove(&self, review: &Review) -> Result<()> {
        self.post("remove", self.about(review)?)
    }

    fn signed_in(&self) -> Result<&str> {
        self.user_hash()
            .ok_or_else(|| Error::Http("this computer has no machine id".into()))
    }

    /// The body that names a review in a vote or removal.
    fn about(&self, review: &Review) -> Result<Value> {
        let hash = self.signed_in()?;
        let skey = self.skey(hash, &review.app_id)?;
        Ok(json!({
            "user_hash": hash,
            "user_skey": skey,
            "app_id": review.app_id,
            "review_id": review.id,
        }))
    }

    /// POSTs to an endpoint that answers `{"success": …, "msg": …}`.
    fn post(&self, endpoint: &str, body: Value) -> Result<()> {
        let mut resp = self
            .agent
            .post(&format!("{BASE}/{endpoint}"))
            .send_json(&body)
            .map_err(http_error)?;
        let ok = resp.status().is_success();
        let answer: Option<Value> = resp.body_mut().read_json().ok();
        match answer {
            Some(a) if ok && a["success"].as_bool() == Some(true) => Ok(()),
            Some(a) if a["msg"].is_string() => Err(Error::Http(a["msg"].as_str().unwrap().into())),
            _ if ok => Err(Error::Http("unexpected answer from ODRS".into())),
            _ => Err(Error::Http(format!("HTTP {}", resp.status()))),
        }
    }
}

/// `unknown` for an app whose version is not known: ODRS wants a value.
fn non_blank(version: &str) -> &str {
    let v = version.trim();
    if v.is_empty() { "unknown" } else { v }
}

/// An error status becomes the message ODRS gave, else the status line.
fn check_status(resp: &mut ureq::http::Response<ureq::Body>) -> Result<()> {
    if resp.status().is_success() {
        return Ok(());
    }
    let status = resp.status();
    let msg = resp
        .body_mut()
        .read_json::<Value>()
        .ok()
        .and_then(|v| v["msg"].as_str().map(str::to_string));
    Err(Error::Http(msg.unwrap_or_else(|| format!("HTTP {status}"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATINGS: &[u8] = include_bytes!("../tests/fixtures/odrs-ratings.json");
    const KODI: &[u8] = include_bytes!("../tests/fixtures/odrs-fetch-kodi.json");
    const NONE: &[u8] = include_bytes!("../tests/fixtures/odrs-fetch-none.json");

    #[test]
    fn real_ratings_give_a_histogram_and_an_average() {
        let table = parse_ratings(RATINGS).unwrap();
        let kodi = rating_of(&table, "tv.kodi.Kodi").unwrap();
        assert_eq!(kodi.stars, [40, 4, 5, 10, 37]);
        assert_eq!(kodi.total(), 96);
        assert_eq!(kodi.count(5), 37);
        assert_eq!(kodi.count(0), 0);
        assert_eq!(kodi.count(6), 0);
        let average = kodi.average().unwrap();
        assert!((average - 3.0).abs() < 1e-4, "{average}");
        assert_eq!(Histogram::default().average(), None);
    }

    #[test]
    fn ids_are_tried_with_and_without_the_desktop_suffix() {
        let table = parse_ratings(RATINGS).unwrap();
        // Only the suffixed form exists for this id.
        assert_eq!(rating_of(&table, "kodi").unwrap().total(), 30);
        assert_eq!(rating_of(&table, "kodi.desktop").unwrap().total(), 30);
        // The plain id wins when both exist.
        assert_eq!(
            rating_of(&table, "tv.kodi.Kodi.desktop").unwrap().total(),
            96
        );
    }

    #[test]
    fn entries_that_are_not_ratings_are_skipped() {
        let table = parse_ratings(
            br#"{"a.b.C": {"star0":0,"star1":0,"star2":0,"star3":1,"star4":0,"star5":2,"total":3},
                 "x": null, "y": 5, "s": "text", "org.empty.App": {"star1": 0}}"#,
        )
        .unwrap();
        assert_eq!(table.len(), 2);
        assert_eq!(
            rating_of(&table, "a.b.C.desktop").unwrap().stars,
            [0, 0, 1, 0, 2]
        );
        // An app nobody rated is as good as unknown.
        assert_eq!(rating_of(&table, "org.empty.App"), None);
        assert!(parse_ratings(b"<html>").is_err());
    }

    #[test]
    fn real_reviews_are_read_with_stars_dates_and_authors() {
        let reviews = parse_reviews(KODI, None).unwrap();
        assert_eq!(reviews.len(), 5);
        let first = &reviews[0];
        assert_eq!(first.stars, 2);
        assert_eq!(first.summary, "java for dvd/blue-ray");
        assert_eq!(first.author.as_deref(), Some("Benjamin Scott Hawke"));
        assert_eq!(first.version.as_deref(), Some("21.3-Omega"));
        assert_eq!(first.distro.as_deref(), Some("Fedora Linux"));
        assert_eq!(first.date, Some(1_791_966_940));
        assert_eq!(first.app_id, "tv.kodi.Kodi");
        assert!(first.text.contains("Java isn't available"));
        assert_eq!(reviews[3].stars, 5);
        assert!(
            reviews
                .iter()
                .all(|r| !r.mine && !r.voted && !r.actionable())
        );
        // Without a key there is nothing to vote with.
        let json = br#"[{"review_id": 1, "user_hash": "h", "summary": "ok", "rating": 100}]"#;
        assert!(!parse_reviews(json, None).unwrap()[0].actionable());
    }

    #[test]
    fn the_askers_own_review_is_marked() {
        let reviewer = {
            let raw: Vec<Value> = serde_json::from_slice(KODI).unwrap();
            raw[1]["user_hash"].as_str().unwrap().to_string()
        };
        let reviews = parse_reviews(KODI, Some(&reviewer)).unwrap();
        let mine: Vec<_> = reviews.iter().filter(|r| r.mine).collect();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].author.as_deref(), Some("T"));
    }

    #[test]
    fn an_app_without_reviews_is_answered_with_a_placeholder() {
        assert!(parse_reviews(NONE, Some("whoever")).unwrap().is_empty());
        assert!(parse_reviews(b"[]", None).unwrap().is_empty());
    }

    #[test]
    fn reviews_are_deduplicated_per_reviewer_and_blank_ones_dropped() {
        let json = br#"[
            {"review_id": 1, "user_hash": "a", "summary": " Good ", "description": "", "rating": 80, "vote_id": 1},
            {"review_id": 2, "user_hash": "a", "summary": "again", "rating": 20},
            {"review_id": 3, "user_hash": "b", "summary": " ", "description": "  ", "rating": 20},
            {"review_id": 4, "user_hash": "c", "summary": "odd", "rating": 7, "date_created": 12},
            {"review_id": 5, "user_hash": "d", "summary": "wow", "rating": 100, "user_display": " "}
        ]"#;
        let reviews = parse_reviews(json, Some("c")).unwrap();
        assert_eq!(reviews.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 4, 5]);
        assert_eq!(reviews[0].summary, "Good");
        assert_eq!(reviews[0].stars, 4);
        assert!(reviews[0].voted);
        // Out-of-range ratings are kept on the scale.
        assert_eq!(reviews[1].stars, 1);
        assert!(reviews[1].mine);
        assert_eq!(reviews[1].date, Some(12));
        assert_eq!(reviews[2].author, None);
        assert!(parse_reviews(b"{}", None).is_err());
    }

    #[test]
    fn the_user_hash_is_the_one_gnome_software_makes() {
        // `printf 'gnome-software[alice:<id>\n]' | sha1sum`: the id keeps its newline.
        assert_eq!(
            user_hash_of("alice", "0123456789abcdef0123456789abcdef\n"),
            "1ccfcb1c97ce69ecd6abfa7cb272d2c5e5146fb3"
        );
        assert_ne!(
            user_hash_of("alice", "0123456789abcdef0123456789abcdef"),
            user_hash_of("alice", "0123456789abcdef0123456789abcdef\n")
        );
    }

    #[test]
    fn the_account_is_found_by_uid() {
        let passwd = "root:x:0:0:Super User:/root:/bin/bash\n\
                      gianluca:x:1000:1000:Gianluca Boiano,,,:/home/gianluca:/bin/zsh\n\
                      svc:x:1001:1001::/var/svc:/sbin/nologin\n\
                      bad:line\n";
        assert_eq!(
            passwd_entry(passwd, 1000),
            Some(("gianluca".into(), Some("Gianluca Boiano".into())))
        );
        assert_eq!(passwd_entry(passwd, 1001), Some(("svc".into(), None)));
        assert_eq!(passwd_entry(passwd, 7), None);
    }

    #[test]
    fn the_locale_drops_the_codeset_and_c_is_english() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(locale_of(&[None, None, s("it_IT.UTF-8")]), "it_IT");
        assert_eq!(
            locale_of(&[s("de_DE@euro"), None, s("it_IT.UTF-8")]),
            "de_DE"
        );
        assert_eq!(locale_of(&[s("C.UTF-8")]), "en_US");
        assert_eq!(locale_of(&[s("POSIX")]), "en_US");
        assert_eq!(locale_of(&[None, None, None]), "en_US");
    }

    fn problem(stars: u8, name: &str, summary: &str, text: &str) -> Option<Problem> {
        NewReview {
            app_id: "tv.kodi.Kodi",
            version: "21",
            stars,
            display_name: name,
            summary,
            text,
        }
        .problem()
    }

    #[test]
    fn a_review_is_checked_as_the_server_checks_it() {
        assert_eq!(problem(4, "Ada", "Fine", "Works well."), None);
        assert_eq!(
            problem(0, "Ada", "Fine", "Works well."),
            Some(Problem::NoStars)
        );
        assert_eq!(
            problem(6, "Ada", "Fine", "Works well."),
            Some(Problem::NoStars)
        );
        assert_eq!(
            problem(4, "  ", "Fine", "Works well."),
            Some(Problem::NoName)
        );
        assert_eq!(
            problem(4, "Ada", " a ", "Works well."),
            Some(Problem::TooShort)
        );
        assert_eq!(problem(4, "Ada", "Fine", ""), Some(Problem::TooShort));
        assert_eq!(
            problem(4, "Ada", &"x".repeat(71), "Works"),
            Some(Problem::TooLong)
        );
        assert_eq!(
            problem(4, "Ada", "Fine", &"x".repeat(3001)),
            Some(Problem::TooLong)
        );
        assert_eq!(problem(4, "Ada", "Fine", &"x".repeat(3000)), None);
        assert_eq!(problem(4, "Ada", "Fine", "<b>x</b>"), Some(Problem::Markup));
        // Characters count, not bytes: 70 two-byte letters fit.
        assert_eq!(problem(4, "Ada", &"è".repeat(70), "Works"), None);
    }

    #[test]
    fn ratings_are_cached_on_disk_and_served_while_fresh() {
        let dir = std::env::temp_dir().join(format!("emporio-odrs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ratings.json"), RATINGS).unwrap();
        // A fresh file means no network at all: this would fail offline otherwise.
        let odrs = Odrs::in_dir(dir.clone());
        assert_eq!(odrs.ratings("tv.kodi.Kodi").unwrap().unwrap().total(), 96);
        assert_eq!(odrs.ratings("org.nobody.Knows").unwrap(), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "talks to odrs.gnome.org"]
    fn live_api() {
        let odrs = Odrs::in_dir(std::env::temp_dir().join("emporio-odrs-live"));
        let kodi = odrs.ratings("tv.kodi.Kodi").unwrap().unwrap();
        println!("kodi: {kodi:?} avg {:?}", kodi.average());
        assert!(kodi.total() > 50);
        let reviews = odrs.reviews("tv.kodi.Kodi", "21.3-Omega").unwrap();
        println!("{} reviews, first: {:?}", reviews.len(), reviews.first());
        assert!(!reviews.is_empty());
        assert!(reviews.iter().all(|r| (1..=5).contains(&r.stars)));
    }
}
