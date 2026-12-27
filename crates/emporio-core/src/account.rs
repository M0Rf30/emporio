//! The Flathub account: sign-in, the stored session, and bookmarks (Flathub calls them
//! favorites).
//!
//! Flathub has no API tokens. A login is the `session` cookie its backend sets: a signed
//! Starlette session, valid for 24 hours. Only a response that changes the session carries a
//! fresh cookie (which is kept and stored again); reading the user or the bookmarks does not, so
//! in practice a session ends 24 hours after the sign-in. Bazaar does the same thing inside an
//! embedded WebKit view; emporio has no web view, so the flow is:
//!
//! 1. [`Account::providers`] lists the login methods (`GET /auth/login`);
//! 2. [`Account::begin`] (`GET /auth/login/{method}`) returns the provider's authorize URL and
//!    the flow's session cookie. The URL is opened in the user's browser;
//! 3. the provider sends the browser to `https://flathub.org/login/{method}?code=…&state=…`
//!    (the only redirect URI registered with the OAuth apps; it cannot be a loopback address
//!    or a custom scheme). That page tries to finish the login with the *browser's* cookies,
//!    which know nothing about this flow, so Flathub rejects it before using the code and the
//!    page says "Login failed";
//! 4. the user copies that address, [`Pending::callback`] checks that it belongs to this flow,
//!    and [`Account::complete`] POSTs the `code` and `state` to `/auth/login/{method}` with the
//!    flow's cookie, which is exactly what the Flathub site would have done. The reply's cookie
//!    is the signed-in session.
//!
//! A flow is good for 15 minutes and one code; after that, or once Flathub refused it, only a
//! new [`Account::begin`] helps.
//!
//! The session is kept in the Secret Service keyring (through `oo7`, which uses the Secret
//! portal inside a Flatpak sandbox), or, with no keyring, in a `0600` file under
//! `$XDG_DATA_HOME/emporio`.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::flatpakref::valid_id;
use crate::{Error, Result};

const SESSION_COOKIE: &str = "session";
/// The host the OAuth apps send the browser back to.
const REDIRECT_HOST: &str = "flathub.org";
const KEYRING_LABEL: &str = "Flathub session (emporio)";

/// One way to sign in, from `/auth/login`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Provider {
    /// The path segment: `github`, `gitlab`, `gnome`, `kde`.
    pub method: String,
    pub name: String,
}

/// The signed-in user, from `/auth/userinfo`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    /// The display name, else the login of the default connected account.
    pub name: String,
    pub login: Option<String>,
    /// URL of the avatar image.
    pub avatar: Option<String>,
}

/// An app the user bookmarked, from `/favorites`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Favorite {
    pub app_id: String,
    /// ISO 8601 as sent, e.g. `2025-01-31T10:00:00`.
    pub created_at: Option<String>,
}

/// A sign-in that was started and waits for the browser to come back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub provider: Provider,
    /// The provider's authorize URL, to open in the browser.
    pub url: String,
    state: String,
    /// The session cookie of the flow; it holds the expected `state`.
    cookie: String,
}

impl Pending {
    /// Reads the address the browser ended up on; one of another sign-in is an error.
    pub fn callback(&self, address: &str) -> Result<Callback> {
        let callback = Callback::parse(address)?;
        if callback.state != self.state {
            return Err(Error::Auth(crate::fl!("core-auth-other-signin")));
        }
        Ok(callback)
    }
}

/// What the provider sent the browser back with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Callback {
    pub code: String,
    pub state: String,
}

impl Callback {
    /// Reads the address the browser ended up on (`https://flathub.org/login/github?code=…&state=…`),
    /// or just its query string. A `?error=` (the user denied access) is reported as an error.
    pub fn parse(input: &str) -> Result<Callback> {
        let input = input.trim();
        let input = input.split('#').next().unwrap_or_default();
        let (head, query) = match input.split_once('?') {
            Some((head, query)) => (head, query),
            None if input.contains('=') => ("", input),
            None => {
                return Err(Error::Auth(crate::fl!("core-auth-paste-address")));
            }
        };
        if let Some((_, rest)) = head.split_once("://") {
            let host = rest.split(['/', ':']).next().unwrap_or_default();
            if host != REDIRECT_HOST && !host.ends_with(&format!(".{REDIRECT_HOST}")) {
                return Err(Error::Auth(crate::fl!(
                    "core-auth-wrong-host",
                    host = REDIRECT_HOST
                )));
            }
        }
        let (mut code, mut state, mut error) = (None, None, None);
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let slot = match percent_decode(key).as_str() {
                "code" => &mut code,
                "state" => &mut state,
                "error" => &mut error,
                _ => continue,
            };
            *slot = Some(percent_decode(value));
        }
        if let Some(error) = error.filter(|e| !e.is_empty()) {
            return Err(Error::Auth(crate::fl!(
                "core-auth-refused",
                error = error.as_str()
            )));
        }
        match (
            code.filter(|c| !c.is_empty()),
            state.filter(|s| !s.is_empty()),
        ) {
            (Some(code), Some(state)) => Ok(Callback { code, state }),
            _ => Err(Error::Auth(crate::fl!("core-auth-no-code"))),
        }
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2].is_ascii_hexdigit() =>
            {
                let hex = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
                out.push(hex(bytes[i + 1]) << 4 | hex(bytes[i + 2]));
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The value of query parameter `key` in `url`.
fn query_param(url: &str, key: &str) -> Option<String> {
    let query = url.split('#').next()?.split_once('?')?.1;
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| percent_decode(v))
}

// HTTP

/// One call to the API, before it is sent.
#[derive(Debug, PartialEq)]
struct Call<'a> {
    method: &'static str,
    path: String,
    cookie: Option<&'a str>,
    json: Option<Value>,
}

impl Call<'_> {
    fn request(&self, base: &str) -> Result<ureq::http::Request<String>> {
        let mut request = ureq::http::Request::builder()
            .method(self.method)
            .uri(format!("{base}{}", self.path))
            .header("Accept", "application/json");
        if let Some(cookie) = self.cookie {
            request = request.header("Cookie", format!("{SESSION_COOKIE}={cookie}"));
        }
        if self.json.is_some() {
            request = request.header("Content-Type", "application/json");
        }
        request
            .body(self.json.as_ref().map(Value::to_string).unwrap_or_default())
            .map_err(|e| Error::Http(e.to_string()))
    }
}

/// What a response did to the session cookie.
#[derive(Debug, PartialEq, Eq)]
enum CookieChange {
    /// A new value, valid for this many seconds.
    Set(String, Option<u64>),
    /// The server dropped the session.
    Cleared,
}

/// The `session` cookie of a response's `Set-Cookie` headers.
fn session_cookie<'a>(set_cookie: impl IntoIterator<Item = &'a str>) -> Option<CookieChange> {
    set_cookie.into_iter().find_map(|line| {
        let mut parts = line.split(';').map(str::trim);
        let (name, value) = parts.next()?.split_once('=')?;
        if name != SESSION_COOKIE {
            return None;
        }
        let max_age = parts.find_map(|attr| {
            let (key, value) = attr.split_once('=')?;
            key.eq_ignore_ascii_case("max-age")
                .then(|| value.parse::<i64>().ok())
                .flatten()
        });
        let gone = value.is_empty() || value == "null" || max_age.is_some_and(|age| age <= 0);
        Some(if gone {
            CookieChange::Cleared
        } else {
            CookieChange::Set(value.to_string(), max_age.map(|a| a as u64))
        })
    })
}

struct Reply {
    status: u16,
    cookie: Option<CookieChange>,
    body: String,
}

impl Reply {
    fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The message Flathub gave: `error`, else `detail`, else the status.
    fn message(&self) -> String {
        let json: Option<Value> = serde_json::from_str(&self.body).ok();
        let text = json
            .as_ref()
            .and_then(|j| j.get("error").or_else(|| j.get("detail")))
            .and_then(Value::as_str);
        text.map_or_else(|| format!("HTTP {}", self.status), str::to_string)
    }

    /// Why Flathub refused a sign-in, spelled out for the reasons a user can act on.
    fn refusal(&self) -> String {
        let detail = self.message();
        match detail.as_str() {
            "oauth-account-email-already-used" => crate::fl!("core-auth-email-used"),
            "account_banned" | "account_unavailable" => crate::fl!("core-auth-account-unavailable"),
            "gitlab-terms-not-accepted" => crate::fl!("core-auth-terms"),
            // Flathub's flow (15 minutes) or the provider's code, which also works only once.
            detail if detail.contains("expired") => crate::fl!("core-auth-expired"),
            detail => crate::fl!("core-auth-refused-detail", detail = detail),
        }
    }

    fn json<T: for<'de> Deserialize<'de>>(&self) -> Result<T> {
        serde_json::from_str(&self.body)
            .map_err(|e| Error::Parse(format!("Flathub account reply: {e}")))
    }
}

#[derive(Clone)]
struct Client {
    base: String,
    agent: ureq::Agent,
}

impl Client {
    fn new(base: &str) -> Client {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(concat!("emporio/", env!("CARGO_PKG_VERSION")))
            // Error statuses carry the reason in their body.
            .http_status_as_error(false)
            .build()
            .into();
        Client {
            base: base.trim_end_matches('/').to_string(),
            agent,
        }
    }

    fn send(&self, call: &Call) -> Result<Reply> {
        let mut response = self
            .agent
            .run(call.request(&self.base)?)
            .map_err(crate::flathub::http_error)?;
        let set_cookie: Vec<&str> = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        let cookie = session_cookie(set_cookie);
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(crate::flathub::http_error)?;
        Ok(Reply {
            status,
            cookie,
            body,
        })
    }
}

// Parsing

fn parse_user(body: &str) -> Result<User> {
    #[derive(Deserialize)]
    struct Info {
        displayname: Option<String>,
        default_account: Option<Default>,
    }
    #[derive(Deserialize)]
    struct Default {
        login: Option<String>,
        avatar: Option<String>,
    }
    let info: Info =
        serde_json::from_str(body).map_err(|e| Error::Parse(format!("userinfo: {e}")))?;
    let (login, avatar) = info
        .default_account
        .map_or((None, None), |a| (a.login, a.avatar));
    let name = info
        .displayname
        .filter(|n| !n.is_empty())
        .or_else(|| login.clone())
        .unwrap_or_else(|| crate::fl!("core-auth-default-name"));
    Ok(User {
        name,
        login,
        avatar: avatar.filter(|a| a.starts_with("https://")),
    })
}

/// The authorize URL a `GET /auth/login/{method}` reply holds, and the `state` in it.
fn parse_redirect(body: &str) -> Result<(String, String)> {
    let json: Value =
        serde_json::from_str(body).map_err(|e| Error::Parse(format!("login redirect: {e}")))?;
    let url = json
        .get("redirect")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Auth(crate::fl!("core-auth-no-provider")))?;
    if !url.starts_with("https://") {
        return Err(Error::Auth(crate::fl!("core-auth-bad-provider")));
    }
    let state =
        query_param(url, "state").ok_or_else(|| Error::Auth(crate::fl!("core-auth-no-state")))?;
    Ok((url.to_string(), state))
}

// Storage

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    session: String,
    /// Unix time after which Flathub no longer accepts `session`.
    expires: Option<i64>,
    /// The user as last seen, so the sidebar is right before the network answers.
    user: Option<User>,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// `$XDG_DATA_HOME/emporio`.
fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("emporio")
}

/// Where the session is kept: the keyring, and a `0600` file when there is none.
struct Vault {
    file: PathBuf,
    keyring: bool,
}

impl Vault {
    fn system() -> Vault {
        Vault {
            file: data_dir().join("flathub-session.json"),
            keyring: true,
        }
    }

    const ATTRIBUTES: [(&'static str, &'static str); 2] = [
        ("application", "io.github.m0rf30.emporio"),
        ("service", "flathub-session"),
    ];

    fn keyring_load() -> Result<Option<Vec<u8>>, String> {
        let found = futures_lite::future::block_on(async {
            let keyring = oo7::Keyring::new().await?;
            keyring.unlock().await?;
            let items = keyring.search_items(&Self::ATTRIBUTES).await?;
            match items.first() {
                Some(item) => {
                    item.unlock().await?;
                    Ok(Some(item.secret().await?.as_bytes().to_vec()))
                }
                None => Ok(None),
            }
        });
        found.map_err(|e: oo7::Error| e.to_string())
    }

    fn keyring_save(data: &[u8]) -> Result<(), String> {
        let saved = futures_lite::future::block_on(async {
            let keyring = oo7::Keyring::new().await?;
            keyring.unlock().await?;
            keyring
                .create_item(KEYRING_LABEL, &Self::ATTRIBUTES, data.to_vec(), true)
                .await
        });
        saved.map_err(|e: oo7::Error| e.to_string())
    }

    fn keyring_delete() -> Result<(), String> {
        let deleted = futures_lite::future::block_on(async {
            let keyring = oo7::Keyring::new().await?;
            keyring.unlock().await?;
            keyring.delete(&Self::ATTRIBUTES).await
        });
        deleted.map_err(|e: oo7::Error| e.to_string())
    }

    fn load(&self) -> Option<Saved> {
        if self.keyring {
            match Self::keyring_load() {
                Ok(Some(data)) => match serde_json::from_slice(&data) {
                    Ok(saved) => return Some(saved),
                    Err(e) => log::warn!("the stored Flathub session is unreadable: {e}"),
                },
                Ok(None) => {}
                Err(e) => log::info!("no keyring to read the Flathub session from: {e}"),
            }
        }
        let data = fs::read(&self.file).ok()?;
        serde_json::from_slice(&data)
            .inspect_err(|e| log::warn!("{}: {e}", self.file.display()))
            .ok()
    }

    fn save(&self, saved: &Saved) -> Result<()> {
        let data = serde_json::to_vec(saved).map_err(|e| Error::Parse(e.to_string()))?;
        if self.keyring {
            match Self::keyring_save(&data) {
                Ok(()) => {
                    // A leftover file from a time without a keyring must not outlive a sign-out.
                    let _ = fs::remove_file(&self.file);
                    return Ok(());
                }
                Err(e) => {
                    log::warn!(
                        "no keyring for the Flathub session, using {}: {e}",
                        self.file.display()
                    );
                    // An older keyring item must not shadow the newer file on the next load.
                    let _ = Self::keyring_delete();
                }
            }
        }
        write_private(&self.file, &data)
    }

    fn clear(&self) {
        if self.keyring
            && let Err(e) = Self::keyring_delete()
        {
            log::debug!("clearing the keyring entry: {e}");
        }
        let _ = fs::remove_file(&self.file);
    }
}

/// Writes `data` to `path` so that it is never readable by others, replacing it atomically.
fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let tmp = path.with_extension(format!(
        "tmp{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    written.inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })?;
    Ok(())
}

// The account

/// What [`Account::restore`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Restored {
    /// Nothing is stored.
    SignedOut,
    /// A session was stored but its 24 hours are over; it was deleted.
    Expired,
    /// A stored session and the user it belonged to. Not checked with Flathub yet: see
    /// [`Account::verify`].
    SignedIn(User),
}

/// The Flathub session of this process. Every call blocks.
pub struct Account {
    client: Client,
    vault: Vault,
    saved: Mutex<Option<Saved>>,
}

impl Default for Account {
    fn default() -> Account {
        Account::new()
    }
}

impl Account {
    pub fn new() -> Account {
        Account {
            client: Client::new(crate::flathub::BASE),
            vault: Vault::system(),
            saved: Mutex::new(None),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Saved>> {
        self.saved.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn signed_in(&self) -> bool {
        self.lock().is_some()
    }

    /// Reads the stored session. Asks the keyring, which may unlock it first.
    pub fn restore(&self) -> Restored {
        let Some(saved) = self.vault.load() else {
            return Restored::SignedOut;
        };
        if saved.expires.is_some_and(|at| at <= now()) {
            self.vault.clear();
            return Restored::Expired;
        }
        let Some(user) = saved.user.clone() else {
            // Written by an interrupted sign-in; verify() fills the user in.
            *self.lock() = Some(saved);
            return Restored::SignedIn(User {
                name: crate::fl!("core-auth-default-name"),
                login: None,
                avatar: None,
            });
        };
        *self.lock() = Some(saved);
        Restored::SignedIn(user)
    }

    /// Asks Flathub who the session belongs to. `Ok(None)` means Flathub does not know the
    /// session any more; it is forgotten. A network error keeps it.
    pub fn verify(&self) -> Result<Option<User>> {
        match self.authed("GET", "/auth/userinfo".into(), None) {
            Ok(reply) if reply.status == 204 => {
                self.forget();
                Ok(None)
            }
            Ok(reply) => {
                if !reply.ok() {
                    return Err(Error::Http(crate::fl!(
                        "core-http-flathub",
                        detail = reply.message()
                    )));
                }
                let user = parse_user(&reply.body)?;
                self.update(|saved| saved.user = Some(user.clone()));
                Ok(Some(user))
            }
            Err(Error::Unauthorized) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Drops the session everywhere, without telling Flathub.
    fn forget(&self) {
        *self.lock() = None;
        self.vault.clear();
    }

    /// Applies `change` to the session and stores it again.
    fn update(&self, change: impl FnOnce(&mut Saved)) {
        let saved = {
            let mut guard = self.lock();
            let Some(saved) = guard.as_mut() else { return };
            change(saved);
            saved.clone()
        };
        if let Err(e) = self.vault.save(&saved) {
            log::warn!("could not store the Flathub session: {e}");
        }
    }

    /// A call with the session cookie. A cookie in the reply replaces the stored one; a 401
    /// forgets the session.
    fn authed(&self, method: &'static str, path: String, json: Option<Value>) -> Result<Reply> {
        let cookie = self
            .lock()
            .as_ref()
            .map(|s| s.session.clone())
            .ok_or(Error::Unauthorized)?;
        let reply = self.client.send(&Call {
            method,
            path,
            cookie: Some(&cookie),
            json,
        })?;
        match &reply.cookie {
            Some(CookieChange::Set(value, max_age)) => {
                let expires = max_age.map(|age| now() + age as i64);
                if value != &cookie {
                    self.update(|saved| {
                        saved.session = value.clone();
                        saved.expires = expires.or(saved.expires);
                    });
                }
            }
            Some(CookieChange::Cleared) => {
                self.forget();
                return Err(Error::Unauthorized);
            }
            None => {}
        }
        if reply.status == 401 {
            self.forget();
            return Err(Error::Unauthorized);
        }
        Ok(reply)
    }

    fn authed_ok(&self, method: &'static str, path: String) -> Result<Reply> {
        let reply = self.authed(method, path, None)?;
        if reply.ok() {
            Ok(reply)
        } else {
            Err(Error::Http(crate::fl!(
                "core-http-flathub",
                detail = reply.message()
            )))
        }
    }

    // Sign-in

    /// The ways to sign in.
    pub fn providers(&self) -> Result<Vec<Provider>> {
        let reply = self.client.send(&Call {
            method: "GET",
            path: "/auth/login".into(),
            cookie: None,
            json: None,
        })?;
        if !reply.ok() {
            return Err(Error::Http(crate::fl!(
                "core-http-flathub",
                detail = reply.message()
            )));
        }
        reply.json()
    }

    /// Starts a sign-in with `provider`: Flathub prepares the flow and names the address to
    /// open in the browser.
    pub fn begin(&self, provider: &Provider) -> Result<Pending> {
        if !valid_id(&provider.method) {
            return Err(Error::Auth(crate::fl!(
                "core-auth-unknown-method",
                method = provider.method.as_str()
            )));
        }
        let reply = self.client.send(&Call {
            method: "GET",
            path: format!("/auth/login/{}", provider.method),
            cookie: None,
            json: None,
        })?;
        if !reply.ok() {
            return Err(Error::Auth(crate::fl!(
                "core-auth-start-failed",
                detail = reply.message()
            )));
        }
        let Some(CookieChange::Set(cookie, _)) = reply.cookie else {
            return Err(Error::Auth(crate::fl!("core-auth-no-session-start")));
        };
        let (url, state) = parse_redirect(&reply.body)?;
        Ok(Pending {
            provider: provider.clone(),
            url,
            state,
            cookie,
        })
    }

    /// Finishes the sign-in with what the browser came back with (see [`Pending::callback`]),
    /// stores the session and returns the user. [`Error::Auth`] means this sign-in is over and
    /// takes a new [`Account::begin`]; after any other error Flathub was not reached and the
    /// same callback may be tried again.
    pub fn complete(&self, pending: &Pending, callback: &Callback) -> Result<User> {
        let call = Call {
            method: "POST",
            path: format!("/auth/login/{}", pending.provider.method),
            cookie: Some(&pending.cookie),
            json: Some(serde_json::json!({ "code": callback.code, "state": callback.state })),
        };
        let reply = self.client.send(&call)?;
        if !reply.ok() {
            return Err(Error::Auth(reply.refusal()));
        }
        let Some(CookieChange::Set(session, max_age)) = reply.cookie else {
            return Err(Error::Auth(crate::fl!("core-auth-no-session")));
        };
        let expires = max_age.map(|age| now() + age as i64);
        *self.lock() = Some(Saved {
            session,
            expires,
            user: None,
        });
        match self.verify() {
            Ok(Some(user)) => Ok(user),
            Ok(None) | Err(Error::Unauthorized) => {
                Err(Error::Auth(crate::fl!("core-auth-not-accepted")))
            }
            Err(e) => {
                self.forget();
                // The code is spent.
                Err(Error::Auth(e.to_string()))
            }
        }
    }

    /// Ends the session at Flathub and forgets it here. The local copy goes even if Flathub
    /// cannot be reached.
    pub fn sign_out(&self) -> Result<()> {
        let result = self.authed("POST", "/auth/logout".into(), None).map(drop);
        self.forget();
        match result {
            Err(Error::Unauthorized) => Ok(()),
            other => other,
        }
    }

    // Bookmarks

    pub fn favorites(&self) -> Result<Vec<Favorite>> {
        self.authed_ok("GET", "/favorites".into())?.json()
    }

    /// Bookmarks or un-bookmarks `app_id` (`POST …/add`, `DELETE …/remove`).
    pub fn set_favorite(&self, app_id: &str, bookmarked: bool) -> Result<()> {
        if !valid_id(app_id) {
            return Err(Error::Parse(crate::fl!(
                "core-invalid-app-id",
                app_id = app_id
            )));
        }
        let (method, verb) = if bookmarked {
            ("POST", "add")
        } else {
            ("DELETE", "remove")
        };
        self.authed_ok(method, format!("/favorites/{app_id}/{verb}"))
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn callback_from_the_browser_address() {
        let cb =
            Callback::parse("  https://flathub.org/login/github?code=ab%2Fc&state=QF+q  ").unwrap();
        assert_eq!(
            cb,
            Callback {
                code: "ab/c".into(),
                state: "QF q".into()
            }
        );
        // A locale prefix, a fragment and another parameter order.
        let cb = Callback::parse("https://flathub.org/en/login/gitlab?state=s1&code=c1#x").unwrap();
        assert_eq!(
            cb,
            Callback {
                code: "c1".into(),
                state: "s1".into()
            }
        );
        // The bare query.
        assert_eq!(Callback::parse("code=c&state=s").unwrap().code, "c");
        assert_eq!(Callback::parse("?code=c&state=s").unwrap().state, "s");
    }

    #[test]
    fn callback_rejects_what_is_not_a_login() {
        let message = |input: &str| Callback::parse(input).unwrap_err().to_string();
        assert!(
            message("https://evil.example/login/github?code=c&state=s")
                .contains("not on flathub.org")
        );
        assert!(
            message("https://flathub.org.evil.example/login/github?code=c&state=s")
                .contains("not on flathub.org")
        );
        assert!(message("https://flathub.org/login/github?code=c").contains("no sign-in code"));
        assert!(
            message("https://flathub.org/login/github?error=access_denied&state=s")
                .contains("access_denied")
        );
        assert!(message("github").contains("whole address"));
        assert!(Callback::parse("https://www.flathub.org/login/github?code=c&state=s").is_ok());
    }

    #[test]
    fn set_cookie_is_read() {
        let set = |lines: &[&str]| session_cookie(lines.iter().copied());
        assert_eq!(
            set(&[
                "other=1; path=/",
                "session=abc.def; path=/; Max-Age=86400; httponly; samesite=lax; secure"
            ]),
            Some(CookieChange::Set("abc.def".into(), Some(86400)))
        );
        assert_eq!(
            set(&["session=abc"]),
            Some(CookieChange::Set("abc".into(), None))
        );
        // How Starlette drops a session, and a zero lifetime.
        assert_eq!(
            set(&["session=null; path=/; expires=Thu, 01 Jan 1970 00:00:00 GMT; Max-Age=0"]),
            Some(CookieChange::Cleared)
        );
        assert_eq!(
            set(&["session=; Max-Age=86400"]),
            Some(CookieChange::Cleared)
        );
        assert_eq!(set(&["other=1"]), None);
    }

    #[test]
    fn requests_carry_the_session_and_json() {
        let call = Call {
            method: "POST",
            path: "/auth/login/github".into(),
            cookie: Some("tok.en"),
            json: Some(serde_json::json!({"code": "c", "state": "s"})),
        };
        let request = call.request("https://flathub.org/api/v2").unwrap();
        assert_eq!(request.method(), "POST");
        assert_eq!(
            request.uri(),
            "https://flathub.org/api/v2/auth/login/github"
        );
        assert_eq!(request.headers()["cookie"], "session=tok.en");
        assert_eq!(request.headers()["content-type"], "application/json");
        let body: Value = serde_json::from_str(request.body()).unwrap();
        assert_eq!(body, serde_json::json!({"code": "c", "state": "s"}));

        let get = Call {
            method: "GET",
            path: "/auth/login".into(),
            cookie: None,
            json: None,
        }
        .request("https://flathub.org/api/v2")
        .unwrap();
        assert!(
            get.headers().get("cookie").is_none() && get.headers().get("content-type").is_none()
        );
        assert!(get.body().is_empty());
    }

    #[test]
    fn userinfo_prefers_the_display_name() {
        let user = parse_user(r#"{"displayname":"Mx Person","default_account":{"login":"mx","avatar":"https://avatars.githubusercontent.com/u/1"},"invite_code":"x"}"#).unwrap();
        assert_eq!(
            user,
            User {
                name: "Mx Person".into(),
                login: Some("mx".into()),
                avatar: Some("https://avatars.githubusercontent.com/u/1".into())
            }
        );
        let user = parse_user(r#"{"displayname":null,"default_account":{"login":"mx","avatar":"http://insecure/a.png"}}"#).unwrap();
        assert_eq!((user.name.as_str(), user.avatar), ("mx", None));
        assert_eq!(parse_user("{}").unwrap().name, "Flathub user");
        assert!(parse_user("not json").is_err());
    }

    #[test]
    fn redirect_carries_the_state() {
        let body = r#"{"state":"ok","redirect":"https://github.com/login/oauth/authorize?response_type=code&client_id=1&redirect_uri=https%3A%2F%2Fflathub.org%2Flogin%2Fgithub&state=QFq%2Bx"}"#;
        let (url, state) = parse_redirect(body).unwrap();
        assert!(url.starts_with("https://github.com/login/oauth/authorize?"));
        assert_eq!(state, "QFq+x");
        assert!(parse_redirect(r#"{"state":"ok","redirect":"javascript:alert(1)"}"#).is_err());
        assert!(parse_redirect(r#"{"state":"error","error":"x"}"#).is_err());
    }

    #[test]
    fn favorites_parse() {
        let reply = Reply { status: 200, cookie: None, body: r#"[{"app_id":"org.gimp.GIMP","created_at":"2025-01-31T10:00:00"},{"app_id":"org.mozilla.firefox"}]"#.into() };
        let favorites: Vec<Favorite> = reply.json().unwrap();
        assert_eq!(favorites.len(), 2);
        assert_eq!(favorites[0].app_id, "org.gimp.GIMP");
        assert_eq!(favorites[1].created_at, None);
        let denied = Reply {
            status: 401,
            cookie: None,
            body: r#"{"detail":"not_logged_in"}"#.into(),
        };
        assert_eq!(denied.message(), "not_logged_in");
    }

    #[test]
    fn private_file_is_replaced_atomically_and_unreadable_by_others() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("emporio-account-{}", std::process::id()));
        let vault = Vault {
            file: dir.join("nested/flathub-session.json"),
            keyring: false,
        };
        assert!(vault.load().is_none());
        let saved = Saved {
            session: "s1".into(),
            expires: Some(5),
            user: Some(User {
                name: "N".into(),
                login: None,
                avatar: None,
            }),
        };
        vault.save(&saved).unwrap();
        vault
            .save(&Saved {
                session: "s2".into(),
                ..saved.clone()
            })
            .unwrap();
        assert_eq!(
            fs::metadata(&vault.file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let loaded = vault.load().unwrap();
        assert_eq!(
            (loaded.session.as_str(), loaded.expires, loaded.user),
            ("s2", Some(5), saved.user)
        );
        vault.clear();
        assert!(vault.load().is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A request seen by [`serve`]: request line, `Cookie` header, body.
    type Seen = (String, Option<String>, String);

    /// Answers each connection with the next canned reply; returns what the client sent.
    fn serve(replies: Vec<String>) -> (String, std::thread::JoinHandle<Vec<Seen>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let request = line.trim().to_string();
                let (mut cookie, mut length) = (None, 0);
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    let header = line.trim();
                    if header.is_empty() {
                        break;
                    }
                    let lower = header.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                    if lower.starts_with("cookie:") {
                        cookie = Some(header["cookie:".len()..].trim().to_string());
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                seen.push((request, cookie, String::from_utf8(body).unwrap()));
                stream.write_all(reply.as_bytes()).unwrap();
            }
            seen
        });
        (base, handle)
    }

    fn http(status: &str, set_cookie: Option<&str>, body: &str) -> String {
        let cookie = set_cookie
            .map(|c| format!("Set-Cookie: {c}\r\n"))
            .unwrap_or_default();
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{cookie}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn account(base: &str, dir: &Path) -> Account {
        Account {
            client: Client::new(base),
            vault: Vault {
                file: dir.join("session.json"),
                keyring: false,
            },
            saved: Mutex::new(None),
        }
    }

    /// The whole flow against a local stand-in for the Flathub API: the flow cookie goes
    /// back with the code, the new session is stored, a renewed cookie replaces it, a reply
    /// without one keeps it, and a sign-out forgets it.
    #[test]
    fn sign_in_favorites_and_sign_out() {
        let dir = std::env::temp_dir().join(format!("emporio-account-flow-{}", std::process::id()));
        let redirect = r#"{"state":"ok","redirect":"https://github.com/login/oauth/authorize?state=ST1&client_id=1"}"#;
        let user = r#"{"displayname":"Mx","default_account":{"login":"mx"},"invite_code":"i"}"#;
        let (base, server) = serve(vec![
            http(
                "200 OK",
                Some("session=flow1; Max-Age=86400; path=/"),
                redirect,
            ),
            http(
                "200 OK",
                Some("session=sess1; Max-Age=86400; path=/"),
                r#"{"status":"ok","result":"logged_in"}"#,
            ),
            http("200 OK", Some("session=sess2; Max-Age=86400; path=/"), user),
            http(
                "200 OK",
                None,
                r#"[{"app_id":"org.gimp.GIMP","created_at":"2025-01-31T10:00:00"}]"#,
            ),
            http("200 OK", Some("session=sess4; Max-Age=86400; path=/"), ""),
            http("200 OK", Some("session=sess5; Max-Age=86400; path=/"), ""),
            http("200 OK", Some("session=null; Max-Age=0; path=/"), "{}"),
        ]);
        let account = account(&base, &dir);
        let provider = Provider {
            method: "github".into(),
            name: "GitHub".into(),
        };

        let pending = account.begin(&provider).unwrap();
        assert_eq!(pending.state, "ST1");
        assert!(!account.signed_in());
        assert!(matches!(
            pending.callback("https://flathub.org/login/github?code=c&state=OTHER"),
            Err(Error::Auth(_))
        ));
        let callback = pending
            .callback("https://flathub.org/it/login/github?code=c0de&state=ST1")
            .unwrap();
        let user = account.complete(&pending, &callback).unwrap();
        assert_eq!(user.name, "Mx");
        assert!(account.signed_in());
        assert_eq!(account.favorites().unwrap()[0].app_id, "org.gimp.GIMP");
        account.set_favorite("org.gimp.GIMP", true).unwrap();
        account.set_favorite("org.gimp.GIMP", false).unwrap();
        account.sign_out().unwrap();
        assert!(!account.signed_in());
        assert!(!dir.join("session.json").exists());

        let seen = server.join().unwrap();
        let line = |i: usize| (seen[i].0.as_str(), seen[i].1.as_deref());
        assert_eq!(line(0), ("GET /auth/login/github HTTP/1.1", None));
        assert_eq!(
            line(1),
            ("POST /auth/login/github HTTP/1.1", Some("session=flow1"))
        );
        assert_eq!(seen[1].2, r#"{"code":"c0de","state":"ST1"}"#);
        // Each request after the sign-in sends the last cookie a reply set.
        assert_eq!(
            line(2),
            ("GET /auth/userinfo HTTP/1.1", Some("session=sess1"))
        );
        assert_eq!(line(3), ("GET /favorites HTTP/1.1", Some("session=sess2")));
        assert_eq!(
            line(4),
            (
                "POST /favorites/org.gimp.GIMP/add HTTP/1.1",
                Some("session=sess2")
            )
        );
        assert_eq!(
            line(5),
            (
                "DELETE /favorites/org.gimp.GIMP/remove HTTP/1.1",
                Some("session=sess4")
            )
        );
        assert_eq!(
            line(6),
            ("POST /auth/logout HTTP/1.1", Some("session=sess5"))
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The store offers a new sign-in after `Error::Auth` and the same address again after
    /// anything else.
    #[test]
    fn a_refused_sign_in_is_over_and_an_unreachable_flathub_is_not() {
        let dir =
            std::env::temp_dir().join(format!("emporio-account-refused-{}", std::process::id()));
        let pending = Pending {
            provider: Provider {
                method: "github".into(),
                name: "GitHub".into(),
            },
            url: "https://github.com/login/oauth/authorize?state=ST1".into(),
            state: "ST1".into(),
            cookie: "flow1".into(),
        };
        let callback = pending.callback("code=c0de&state=ST1").unwrap();
        // What flathub.org answers; it drops the flow's cookie with the refusal.
        let drop_flow = Some("session=null; path=/; expires=Thu, 01 Jan 1970 00:00:00 GMT");
        let (base, server) = serve(vec![
            http(
                "500 Internal Server Error",
                drop_flow,
                r#"{"state":"error","error":"github login flow had an error: 'The code passed is incorrect or expired.'"}"#,
            ),
            http(
                "400 Bad Request",
                drop_flow,
                r#"{"state":"error","error":"Login token has expired, please try again"}"#,
            ),
            http(
                "409 Conflict",
                drop_flow,
                r#"{"state":"error","error":"oauth-account-email-already-used"}"#,
            ),
            http(
                "400 Bad Request",
                drop_flow,
                r#"{"state":"error","error":"something new"}"#,
            ),
        ]);
        let reachable = account(&base, &dir);
        for expected in [
            "already used",
            "already used",
            "e-mail address",
            "something new",
        ] {
            match reachable.complete(&pending, &callback) {
                Err(Error::Auth(message)) => {
                    assert!(message.contains(expected), "{message}")
                }
                other => panic!("{other:?}"),
            }
            assert!(!reachable.signed_in());
        }
        server.join().unwrap();
        let unreachable = account("http://127.0.0.1:9", &dir);
        assert!(matches!(
            unreachable.complete(&pending, &callback),
            Err(Error::Http(_))
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rejected_session_is_forgotten() {
        let dir = std::env::temp_dir().join(format!("emporio-account-401-{}", std::process::id()));
        let (base, server) = serve(vec![
            http("401 Unauthorized", None, r#"{"detail":"not_logged_in"}"#),
            http("204 No Content", None, ""),
        ]);
        let account = account(&base, &dir);
        let saved = Saved {
            session: "old".into(),
            expires: None,
            user: None,
        };
        write_private(
            &dir.join("session.json"),
            &serde_json::to_vec(&saved).unwrap(),
        )
        .unwrap();
        assert!(matches!(account.restore(), Restored::SignedIn(_)));
        assert!(matches!(account.favorites(), Err(Error::Unauthorized)));
        assert!(!account.signed_in() && !dir.join("session.json").exists());
        // Without a session nothing is sent at all.
        assert!(matches!(account.favorites(), Err(Error::Unauthorized)));
        // 204 from userinfo is "not logged in" too.
        *account.lock() = Some(saved);
        assert_eq!(account.verify().unwrap(), None);
        assert!(!account.signed_in());
        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn expired_sessions_are_dropped_on_restore() {
        let dir = std::env::temp_dir().join(format!("emporio-account-exp-{}", std::process::id()));
        let account = account("http://127.0.0.1:9", &dir);
        let file = dir.join("session.json");
        let mut saved = Saved {
            session: "old".into(),
            expires: Some(now() - 10),
            user: None,
        };
        write_private(&file, &serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(account.restore(), Restored::Expired);
        assert!(!file.exists() && !account.signed_in());
        assert_eq!(account.restore(), Restored::SignedOut);
        saved.expires = Some(now() + 600);
        saved.user = Some(User {
            name: "Mx".into(),
            login: None,
            avatar: None,
        });
        write_private(&file, &serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(account.restore(), Restored::SignedIn(saved.user.unwrap()));
        let _ = fs::remove_dir_all(&dir);
    }
}
