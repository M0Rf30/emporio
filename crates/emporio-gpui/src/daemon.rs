//! The process on the session bus: single instance, the search provider for GNOME Shell,
//! and desktop notifications.
//!
//! The first instance owns [`NAME`] and serves two objects on it:
//! - [`PATH`], `io.github.m0rf30.emporio`: `Activate()`, `OpenRef(uri)`, `Search(query)`;
//! - [`PROVIDER_PATH`], `org.gnome.Shell.SearchProvider2`, answered from the same catalog and
//!   blocklists as the in-app search.
//!
//! Later invocations call `OpenRef`/`Search`/`Activate` on it with their arguments and exit.
//! zbus runs the connection on its own executor thread; method calls that concern the UI are
//! turned into [`Command`]s and sent to the main thread.

use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
    },
};

use emporio_core::{
    Icon,
    appstream::Catalog,
    config::Distribution,
    flatpakref,
    images::ImageCache,
    provider::{self, Meta},
};
use futures::channel::{mpsc, oneshot};
use zbus::{Connection, Variant, connection::Builder, fdo};

/// Well-known bus name, desktop id and window `app_id`.
pub const NAME: &str = "io.github.m0rf30.emporio";
const PATH: &str = "/io/github/m0rf30/emporio";
pub const PROVIDER_PATH: &str = "/io/github/m0rf30/emporio/SearchProvider";

/// Something the main thread must do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Show the window, creating it if needed.
    Activate,
    /// Open the app page for a canonical reference (see [`flatpakref::normalize`]).
    OpenRef(String),
    /// Open the app page of an id.
    OpenApp(String),
    /// Open the window on the search results for a query.
    Search(String),
}

// Command line

/// `emporio [--no-window] [--status] [--search QUERY] [PATH|URI]...`
#[derive(Debug, Default, PartialEq)]
pub struct Cli {
    /// Print what is pending (apps and the OS) as one JSON line for a status bar and exit.
    pub status: bool,
    /// Start without a window and stay running when windows close (the `bazaar-daemon` mode).
    pub no_window: bool,
    pub search: Option<String>,
    /// Canonical references ([`flatpakref::normalize`]).
    pub refs: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum Parsed {
    Run(Cli),
    Help,
    Version,
}

impl Cli {
    /// Relative paths are resolved against `cwd`, since the instance that gets them
    /// runs elsewhere.
    pub fn parse(args: impl IntoIterator<Item = String>, cwd: &Path) -> Result<Parsed, String> {
        let mut cli = Cli::default();
        let mut args = args.into_iter();
        let mut options = true;
        while let Some(arg) = args.next() {
            if options && arg.starts_with('-') && arg != "-" {
                match arg.as_str() {
                    "--" => options = false,
                    "-h" | "--help" => return Ok(Parsed::Help),
                    "--version" => return Ok(Parsed::Version),
                    "--no-window" => cli.no_window = true,
                    "--status" => cli.status = true,
                    "--search" => {
                        cli.search = Some(
                            args.next()
                                .ok_or_else(|| emporio_core::fl!("shell-cli-search-needs-query"))?,
                        )
                    }
                    _ => match arg.strip_prefix("--search=") {
                        Some(query) => cli.search = Some(query.to_string()),
                        None => {
                            return Err(emporio_core::fl!(
                                "shell-cli-unknown-option",
                                option = arg.clone()
                            ));
                        }
                    },
                }
            } else {
                cli.refs
                    .push(flatpakref::normalize(&arg, cwd).map_err(|e| format!("{arg}: {e}"))?);
            }
        }
        Ok(Parsed::Run(cli))
    }

    /// What this invocation asks the running instance (itself or another) to do.
    pub fn commands(&self) -> Vec<Command> {
        let mut commands: Vec<Command> = self.refs.iter().cloned().map(Command::OpenRef).collect();
        commands.extend(self.search.iter().cloned().map(Command::Search));
        if commands.is_empty() && !self.no_window {
            commands.push(Command::Activate);
        }
        commands
    }
}

// Shared state for the bus thread

/// The catalog and policy as the main thread last published them.
pub struct Shared {
    state: Mutex<State>,
}

struct State {
    catalog: Option<Arc<Catalog>>,
    dist: Arc<Distribution>,
    waiters: Vec<oneshot::Sender<()>>,
}

impl Shared {
    fn new() -> Arc<Shared> {
        Arc::new(Shared {
            state: Mutex::new(State {
                catalog: None,
                dist: Arc::default(),
                waiters: Vec::new(),
            }),
        })
    }

    pub fn publish_catalog(&self, catalog: Arc<Catalog>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.catalog = Some(catalog);
        // A dropped receiver means that request went away; nothing to wake.
        for waiter in state.waiters.drain(..) {
            let _ = waiter.send(());
        }
    }

    pub fn publish_distribution(&self, dist: Arc<Distribution>) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).dist = dist;
    }

    /// The catalog and policy, waiting for the first catalog load when it is still running.
    async fn snapshot(&self) -> (Arc<Catalog>, Arc<Distribution>) {
        loop {
            let ready = {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                match &state.catalog {
                    Some(catalog) => Ok((catalog.clone(), state.dist.clone())),
                    None => {
                        let (tx, rx) = oneshot::channel();
                        state.waiters.push(tx);
                        Err(rx)
                    }
                }
            };
            match ready {
                Ok(snapshot) => return snapshot,
                Err(wake) => {
                    let _ = wake.await;
                }
            }
        }
    }
}

/// What the store needs from the bus.
#[derive(Clone)]
pub struct Handle {
    pub shared: Arc<Shared>,
    pub notifier: Notifier,
    /// Notify about updates found by the very first check (a background start).
    pub notify_initial: bool,
}

/// Threads that run the blocking work of bus calls.
const WORKERS: usize = 4;

type Job = Box<dyn FnOnce() + Send>;

/// The queue of the worker threads, started on first use. A call per keystroke from the shell
/// shares these instead of spawning a thread each.
fn workers() -> &'static std::sync::mpsc::Sender<Job> {
    static QUEUE: OnceLock<std::sync::mpsc::Sender<Job>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for n in 0..WORKERS {
            let rx = rx.clone();
            std::thread::Builder::new()
                .name(format!("emporio-bus-{n}"))
                .spawn(move || {
                    loop {
                        let job = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                        let Ok(job) = job else { break };
                        // A panicking job drops its sender: the caller sees `None`.
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    }
                })
                .expect("a worker thread can be started");
        }
        tx
    })
}

/// Runs blocking work (disk, network) off the bus thread. `None` when the work panicked.
async fn unblock<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = oneshot::channel();
    let job: Job = Box::new(move || {
        let _ = tx.send(work());
    });
    workers().send(job).ok()?;
    rx.await.ok()
}

// The objects

struct Service {
    tx: mpsc::UnboundedSender<Command>,
}

impl Service {
    fn send(&self, command: Command) {
        // The receiver only goes away when the process is quitting.
        let _ = self.tx.unbounded_send(command);
    }
}

#[zbus::interface(name = "io.github.m0rf30.emporio")]
impl Service {
    fn activate(&self) {
        self.send(Command::Activate);
    }

    /// Opens the app page for a `.flatpakref` path or URL, `flatpak+https://` URI or
    /// `appstream:` id.
    fn open_ref(&self, uri: String) -> fdo::Result<()> {
        let canonical = flatpakref::normalize(&uri, Path::new("/"))
            .map_err(|e| fdo::Error::InvalidArgs(e.to_string()))?;
        self.send(Command::OpenRef(canonical));
        Ok(())
    }

    fn search(&self, query: String) {
        self.send(Command::Search(query));
    }
}

struct SearchProvider {
    shared: Arc<Shared>,
    tx: mpsc::UnboundedSender<Command>,
    images: ImageCache,
}

#[zbus::interface(name = "org.gnome.Shell.SearchProvider2")]
impl SearchProvider {
    async fn get_initial_result_set(&self, terms: Vec<String>) -> Vec<String> {
        let (catalog, dist) = self.shared.snapshot().await;
        provider::initial_results(&catalog, &dist.policy, &terms)
    }

    async fn get_subsearch_result_set(
        &self,
        previous_results: Vec<String>,
        terms: Vec<String>,
    ) -> Vec<String> {
        let (catalog, dist) = self.shared.snapshot().await;
        provider::subsearch_results(&catalog, &dist.policy, &previous_results, &terms)
    }

    async fn get_result_metas(
        &self,
        identifiers: Vec<String>,
    ) -> Vec<HashMap<String, Variant<'static>>> {
        let (catalog, _) = self.shared.snapshot().await;
        let metas = provider::result_metas(&catalog, &identifiers);
        let images = self.images.clone();
        unblock(move || {
            metas
                .iter()
                .map(|meta| meta_dict(meta, resolve_icon(meta.icon.as_ref(), &images, sandboxed())))
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    fn activate_result(&self, identifier: String, _terms: Vec<String>, _timestamp: u32) {
        let _ = self.tx.unbounded_send(Command::OpenApp(identifier));
    }

    fn launch_search(&self, terms: Vec<String>, _timestamp: u32) {
        let _ = self.tx.unbounded_send(Command::Search(terms.join(" ")));
    }
}

// Search result metadata

/// The icon of a search result as the shell can load it.
#[derive(Debug, PartialEq)]
enum ShellIcon {
    /// Themed icon name.
    Name(&'static str),
    /// Absolute path of an image the shell can open.
    File(String),
    /// The image itself, for a shell that cannot see our files.
    Bytes(Vec<u8>),
}

fn sandboxed() -> bool {
    Path::new("/.flatpak-info").exists()
}

/// Largest icon sent inline.
const MAX_INLINE_ICON: u64 = 512 * 1024;

fn resolve_icon(icon: Option<&Icon>, images: &ImageCache, inline: bool) -> ShellIcon {
    let path = match icon {
        Some(Icon::Local(path)) if path.is_file() => Some(path.clone()),
        Some(Icon::Remote(url)) => images
            .fetch(url)
            .map_err(|e| log::debug!("icon {url}: {e}"))
            .ok(),
        _ => None,
    };
    let Some(path) = path else {
        return ShellIcon::Name("application-x-executable");
    };
    if inline
        && path.metadata().is_ok_and(|m| m.len() <= MAX_INLINE_ICON)
        && let Ok(bytes) = std::fs::read(&path)
    {
        return ShellIcon::Bytes(bytes);
    }
    ShellIcon::File(path.to_string_lossy().into_owned())
}

/// One `a{sv}` of `GetResultMetas`: `id`, `name`, `description`, and either `gicon` (the
/// string form of a GIcon: a themed name or an absolute path) or `icon` (a serialized
/// GIcon: `('bytes', <bytes>)`).
fn meta_dict(meta: &Meta, icon: ShellIcon) -> HashMap<String, Variant<'static>> {
    let mut dict = HashMap::new();
    dict.insert("id".to_string(), Variant::from(meta.id.clone()));
    dict.insert("name".to_string(), Variant::from(meta.name.clone()));
    dict.insert(
        "description".to_string(),
        Variant::from(meta.description.clone()),
    );
    match icon {
        ShellIcon::Name(name) => dict.insert("gicon".to_string(), Variant::from(name.to_string())),
        ShellIcon::File(path) => dict.insert("gicon".to_string(), Variant::from(path)),
        ShellIcon::Bytes(bytes) => dict.insert(
            "icon".to_string(),
            Variant::from(("bytes".to_string(), Variant::from(bytes))),
        ),
    };
    dict
}

// Notifications

/// Sends `org.freedesktop.Notifications.Notify`.
#[derive(Clone)]
pub struct Notifier {
    connection: Connection,
    /// The last notification of each [`Kind`], replaced by the next of that kind instead of
    /// piling up. Kinds never replace each other, and their threads do not share a slot.
    last: Arc<[AtomicU32; 3]>,
}

/// What a notification is about; each kind keeps its own replace-id.
#[derive(Clone, Copy)]
pub enum Kind {
    Apps,
    System,
    Firmware,
}

/// Title and body of the "updates available" notification.
pub fn updates_message(new: usize, total: usize) -> (String, String) {
    let summary = emporio_core::fl!("shell-notify-title");
    let body = if new == total {
        emporio_core::fl!("shell-notify-all-new", count = total)
    } else {
        emporio_core::fl!("shell-notify-some-new", new = new, total = total)
    };
    (summary, body)
}

impl Notifier {
    pub async fn updates(&self, new: usize, total: usize) -> zbus::Result<()> {
        let (summary, body) = updates_message(new, total);
        self.send(Kind::Apps, summary, body).await
    }

    /// Shows a notification, replacing the last one of ours of the same `kind`.
    pub async fn send(&self, kind: Kind, summary: String, body: String) -> zbus::Result<()> {
        let last = &self.last[kind as usize];
        let mut hints: HashMap<&str, Variant<'_>> = HashMap::new();
        hints.insert("desktop-entry", Variant::from(NAME));
        let reply = self
            .connection
            .call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &(
                    "emporio",
                    last.load(Ordering::Relaxed),
                    "system-software-install",
                    summary,
                    body,
                    Vec::<&str>::new(),
                    hints,
                    -1i32,
                ),
            )
            .await?;
        last.store(reply.body().deserialize::<u32>()?, Ordering::Relaxed);
        Ok(())
    }
}

/// Asks the Background portal to let this process run without a window (`reason` is shown to
/// the user). Does not wait for the answer: the portal keeps it, and the process runs on
/// either way.
pub async fn request_background(reason: String) -> zbus::Result<()> {
    let connection = Connection::session().await?;
    let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
    options.insert("reason", Variant::from(reason));
    options.insert("autostart", Variant::from(false));
    connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Background"),
            "RequestBackground",
            &("", options),
        )
        .await?;
    Ok(())
}

// Status line

/// What is pending: apps, the operating system and device firmware.
#[derive(Debug, Default, PartialEq)]
pub struct Pending {
    pub apps: usize,
    /// Devices with a firmware update on offer.
    pub firmware: usize,
    /// The name of the OS and the version a download or install would bring.
    pub update: Option<(String, String)>,
    /// `update` is a download that was interrupted and has to be started again.
    pub interrupted: bool,
    /// The name of the OS and the installed version that a restart would start.
    pub restart: Option<(String, String)>,
}

impl Pending {
    /// Reads flatpak, systemd-sysupdate and fwupd directly; a part that is not there counts as
    /// nothing pending. fwupd is only asked what it knows; no metadata is downloaded.
    pub fn read() -> Pending {
        use emporio_core::sysupdate::{self, Client, State, TargetClass};
        let apps = match emporio_core::transaction::updates() {
            Ok(updates) => updates.len(),
            Err(e) => {
                log::debug!("app updates: {e}");
                0
            }
        };
        let mut pending = Pending {
            apps,
            firmware: firmware_updates(),
            ..Pending::default()
        };
        let Ok(Some(client)) = Client::system() else {
            return pending;
        };
        let Some(host) = client
            .targets()
            .ok()
            .and_then(|t| t.into_iter().find(|t| t.class == TargetClass::Host))
        else {
            return pending;
        };
        let os = sysupdate::os_release().unwrap_or_default();
        let name = crate::store::os_name(&os);
        match client.status(&host, os.image_version.as_deref()) {
            Ok(status) => match status.state {
                State::Available(v) | State::Downloaded(v) => pending.update = Some((name, v)),
                State::Interrupted(v) => {
                    pending.update = Some((name, v));
                    pending.interrupted = true;
                }
                State::RestartNeeded(v) => pending.restart = Some((name, v)),
                State::Incomplete(_) | State::UpToDate => {}
            },
            Err(e) => log::debug!("system status: {e}"),
        }
        pending
    }

    /// The line `emporio --status` prints, for a Waybar `custom` module with
    /// `"return-type": "json"`.
    pub fn json(&self) -> String {
        // A pending restart counts too: Waybar hides a custom module whose text is empty.
        let count = self.apps
            + self.firmware
            + usize::from(self.update.is_some())
            + usize::from(self.restart.is_some());
        let alt = if self.restart.is_some() {
            "restart"
        } else if self.apps > 0 {
            "updates"
        } else if self.update.is_some() {
            "system"
        } else if self.firmware > 0 {
            "firmware"
        } else {
            "none"
        };
        let mut lines = Vec::new();
        if self.apps > 0 {
            lines.push(emporio_core::fl!("os-status-apps", count = self.apps));
        }
        if let Some((name, version)) = &self.update {
            lines.push(if self.interrupted {
                emporio_core::fl!(
                    "os-status-interrupted",
                    name = name.as_str(),
                    version = version.as_str()
                )
            } else {
                emporio_core::fl!(
                    "os-status-available",
                    name = name.as_str(),
                    version = version.as_str()
                )
            });
        }
        if self.firmware > 0 {
            lines.push(emporio_core::fl!(
                "fw-status-updates",
                count = self.firmware
            ));
        }
        if let Some((name, version)) = &self.restart {
            lines.push(emporio_core::fl!(
                "os-status-restart",
                name = name.as_str(),
                version = version.as_str()
            ));
        }
        if lines.is_empty() {
            lines.push(emporio_core::fl!("os-status-none"));
        }
        serde_json::json!({
            "text": if count > 0 { count.to_string() } else { String::new() },
            "alt": alt,
            "class": alt,
            "tooltip": lines.join("\n"),
        })
        .to_string()
    }
}

/// How many devices fwupd has an update for; 0 without fwupd or when it does not answer.
fn firmware_updates() -> usize {
    use emporio_core::fwupd::Client;
    let client = match Client::system() {
        Ok(Some(client)) => client,
        Ok(None) => return 0,
        Err(e) => {
            log::debug!("firmware: {e}");
            return 0;
        }
    };
    let devices = match client.devices() {
        Ok(devices) => devices,
        Err(e) => {
            log::debug!("firmware devices: {e}");
            return 0;
        }
    };
    devices
        .iter()
        .filter(|d| d.flags.updatable() && !d.flags.end_of_life())
        .filter(|d| {
            client
                .upgrades(&d.id)
                .is_ok_and(|list| list.iter().any(|r| !r.flags.blocked()))
        })
        .count()
}

// Connecting

/// The bus connection of the instance that owns [`NAME`].
pub struct Daemon {
    pub connection: Connection,
    pub commands: mpsc::UnboundedReceiver<Command>,
    pub shared: Arc<Shared>,
}

pub enum Acquired {
    /// This process is the instance.
    Owner(Daemon),
    /// Another instance owns the name; call it through this connection.
    Taken(Connection),
    /// No session bus.
    Unavailable(zbus::Error),
}

/// Connects to the session bus and tries to own [`NAME`], serving the objects first so no
/// call can arrive at a name without them.
pub fn acquire() -> Acquired {
    futures::executor::block_on(async {
        let (tx, commands) = mpsc::unbounded();
        let shared = Shared::new();
        let built = async {
            Builder::session()
                .serve_at(PATH, Service { tx: tx.clone() })
                .serve_at(
                    PROVIDER_PATH,
                    SearchProvider {
                        shared: shared.clone(),
                        tx,
                        images: ImageCache::new(),
                    },
                )
                .name(NAME)
                // zbus asks to replace the owner by default; a second instance must not.
                .allow_name_replacements(false)
                .replace_existing_names(false)
                .build()
                .await
        };
        match built.await {
            Ok(connection) => Acquired::Owner(Daemon {
                connection,
                commands,
                shared,
            }),
            Err(zbus::Error::NameTaken) => match Connection::session().await {
                Ok(connection) => Acquired::Taken(connection),
                Err(e) => Acquired::Unavailable(e),
            },
            Err(e) => Acquired::Unavailable(e),
        }
    })
}

impl Daemon {
    pub fn notifier(&self) -> Notifier {
        Notifier {
            connection: self.connection.clone(),
            last: Arc::new(std::array::from_fn(|_| AtomicU32::new(0))),
        }
    }
}

/// The D-Bus method and its string argument that make the owner do `command`.
fn request(command: &Command) -> (&'static str, Option<String>) {
    match command {
        Command::Activate => ("Activate", None),
        Command::OpenRef(uri) => ("OpenRef", Some(uri.clone())),
        Command::OpenApp(id) => ("OpenRef", Some(format!("appstream:{id}"))),
        Command::Search(query) => ("Search", Some(query.clone())),
    }
}

/// Sends `commands` to the instance that owns the name and waits for each reply.
pub fn forward(connection: &Connection, commands: &[Command]) -> zbus::Result<()> {
    futures::executor::block_on(async {
        for command in commands {
            let (method, argument) = request(command);
            match argument {
                None => {
                    connection
                        .call_method(Some(NAME), PATH, Some(NAME), method, &())
                        .await?
                }
                Some(argument) => {
                    connection
                        .call_method(Some(NAME), PATH, Some(NAME), method, &(argument,))
                        .await?
                }
            };
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Parsed, String> {
        Cli::parse(args.iter().map(|s| s.to_string()), Path::new("/home/u"))
    }

    #[test]
    fn blocking_work_returns_its_result_and_survives_a_panic() {
        use futures::executor::block_on;
        assert_eq!(block_on(unblock(|| 7)), Some(7));
        assert_eq!(block_on(unblock(|| -> u32 { panic!("a bad icon") })), None);
        // Every worker still serves after panics.
        for n in 0..WORKERS * 3 {
            assert_eq!(block_on(unblock(move || n)), Some(n));
        }
    }

    fn cli(args: &[&str]) -> Cli {
        match parse(args).unwrap() {
            Parsed::Run(cli) => cli,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn no_arguments_activate() {
        assert_eq!(cli(&[]).commands(), [Command::Activate]);
    }

    #[test]
    fn background_start_asks_for_nothing() {
        assert!(cli(&["--no-window"]).commands().is_empty());
        assert!(cli(&["--no-window"]).no_window);
    }

    #[test]
    fn references_are_normalized_before_they_are_forwarded() {
        let c = cli(&[
            "gimp.flatpakref",
            "flatpak+https://dl.flathub.org/repo/appstream/org.gimp.GIMP.flatpakref",
            "appstream://org.x.App",
        ]);
        assert_eq!(
            c.commands(),
            [
                Command::OpenRef("/home/u/gimp.flatpakref".into()),
                Command::OpenRef(
                    "https://dl.flathub.org/repo/appstream/org.gimp.GIMP.flatpakref".into()
                ),
                Command::OpenRef("appstream:org.x.App".into()),
            ]
        );
    }

    #[test]
    fn search_and_background_flags() {
        assert_eq!(
            cli(&["--search", "gimp"]).commands(),
            [Command::Search("gimp".into())]
        );
        assert_eq!(
            cli(&["--no-window", "--search=a b"]).commands(),
            [Command::Search("a b".into())]
        );
        assert_eq!(
            cli(&["--search", "x", "a.flatpakref"]).commands(),
            [
                Command::OpenRef("/home/u/a.flatpakref".into()),
                Command::Search("x".into())
            ]
        );
    }

    #[test]
    fn status_line_is_one_json_object() {
        let parse = |s: String| serde_json::from_str::<serde_json::Value>(&s).unwrap();
        assert_eq!(
            parse(Pending::default().json()),
            serde_json::json!({"alt": "none", "class": "none", "text": "", "tooltip": "Everything is up to date."})
        );
        let both = Pending {
            apps: 3,
            firmware: 0,
            update: Some(("MorfeOS".into(), "2".into())),
            ..Pending::default()
        }
        .json();
        assert_eq!(
            parse(both),
            serde_json::json!({"alt": "updates", "class": "updates", "text": "4", "tooltip": "3 app updates\nMorfeOS 2 is available"})
        );
        let firmware = parse(
            Pending {
                firmware: 2,
                ..Pending::default()
            }
            .json(),
        );
        assert_eq!(firmware["alt"], "firmware");
        assert_eq!(firmware["class"], "firmware");
        assert_eq!(firmware["text"], "2");
        assert_eq!(firmware["tooltip"], "2 firmware updates");
        let restart = Pending {
            restart: Some(("MorfeOS".into(), "1".into())),
            ..Pending::default()
        }
        .json();
        let restart = parse(restart);
        assert_eq!(restart["alt"], "restart");
        assert_eq!(restart["text"], "1");
        // An interrupted download is an update waiting to be started again.
        let interrupted = parse(
            Pending {
                update: Some(("MorfeOS".into(), "3".into())),
                interrupted: true,
                ..Pending::default()
            }
            .json(),
        );
        assert_eq!(interrupted["alt"], "system");
        assert_eq!(interrupted["text"], "1");
        assert_eq!(interrupted["tooltip"], "MorfeOS 3: download interrupted");
    }

    #[test]
    fn bad_arguments() {
        assert_eq!(parse(&["--help"]), Ok(Parsed::Help));
        assert_eq!(parse(&["--version"]), Ok(Parsed::Version));
        assert!(parse(&["--frobnicate"]).is_err());
        assert!(parse(&["--search"]).is_err());
        assert!(parse(&["ftp://x/y"]).is_err());
        // After `--`, dashes are part of a path.
        assert_eq!(
            cli(&["--", "-odd.flatpakref"]).refs,
            ["/home/u/-odd.flatpakref"]
        );
    }

    #[test]
    fn commands_map_to_service_calls() {
        assert_eq!(request(&Command::Activate), ("Activate", None));
        assert_eq!(
            request(&Command::OpenRef("/a.flatpakref".into())),
            ("OpenRef", Some("/a.flatpakref".into()))
        );
        assert_eq!(
            request(&Command::OpenApp("org.x.App".into())),
            ("OpenRef", Some("appstream:org.x.App".into()))
        );
        assert_eq!(
            request(&Command::Search("gimp".into())),
            ("Search", Some("gimp".into()))
        );
    }

    fn meta() -> Meta {
        Meta {
            id: "org.gimp.GIMP".into(),
            name: "GIMP".into(),
            description: "Edit images".into(),
            icon: None,
        }
    }

    #[test]
    fn meta_with_a_file_icon_uses_gicon() {
        let dict = meta_dict(&meta(), ShellIcon::File("/icons/gimp.png".into()));
        assert_eq!(dict["id"], Variant::from("org.gimp.GIMP"));
        assert_eq!(dict["name"], Variant::from("GIMP"));
        assert_eq!(dict["description"], Variant::from("Edit images"));
        assert_eq!(dict["gicon"], Variant::from("/icons/gimp.png"));
        assert!(!dict.contains_key("icon"));
    }

    #[test]
    fn meta_with_icon_bytes_serializes_a_gicon() {
        let dict = meta_dict(&meta(), ShellIcon::Bytes(vec![1, 2, 3]));
        assert_eq!(
            dict["icon"],
            Variant::from(("bytes".to_string(), Variant::from(vec![1u8, 2, 3])))
        );
        assert!(!dict.contains_key("gicon"));
        // The shape the shell expects: a struct of (string, variant).
        assert_eq!(dict["icon"].value_signature().to_string(), "(sv)");
    }

    #[test]
    fn icons_resolve_to_files_bytes_or_a_themed_fallback() {
        let images = ImageCache::new();
        let path = std::env::temp_dir().join(format!("emporio-icon-{}.png", std::process::id()));
        std::fs::write(&path, [7u8, 8]).unwrap();
        let local = Icon::Local(path.clone());
        assert_eq!(
            resolve_icon(Some(&local), &images, false),
            ShellIcon::File(path.to_string_lossy().into_owned())
        );
        assert_eq!(
            resolve_icon(Some(&local), &images, true),
            ShellIcon::Bytes(vec![7, 8])
        );
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            resolve_icon(Some(&local), &images, false),
            ShellIcon::Name("application-x-executable")
        );
        assert_eq!(
            resolve_icon(None, &images, true),
            ShellIcon::Name("application-x-executable")
        );
    }

    #[test]
    fn notification_text() {
        assert_eq!(updates_message(1, 1).1, "One application can be updated.");
        assert_eq!(updates_message(3, 3).1, "3 applications can be updated.");
        assert_eq!(
            updates_message(1, 4).1,
            "One update is new, 4 in total can be updated."
        );
        assert_eq!(
            updates_message(2, 4).1,
            "2 updates are new, 4 in total can be updated."
        );
    }
}
