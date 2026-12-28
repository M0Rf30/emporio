//! A safety rating for an app's permissions, in the style of GNOME Software and Bazaar:
//! a handful of findings, each with a severity, and an overall rating from the worst one.

use crate::permissions::{BusName, BusPolicy, FsMode, Permissions};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Worth knowing, not a risk by itself (network, audio).
    Low,
    /// Goes beyond a plain sandbox (legacy windowing, all devices, read access to everything).
    Medium,
    /// Can read or change the user's data, or leave the sandbox.
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rating {
    /// Nothing worse than [`Severity::Low`].
    Safe,
    /// The worst finding is [`Severity::Medium`].
    PotentiallyUnsafe,
    Unsafe,
}

impl Rating {
    pub fn label(self) -> String {
        match self {
            Rating::Safe => crate::fl!("core-rating-safe"),
            Rating::PotentiallyUnsafe => crate::fl!("core-rating-potentially-unsafe"),
            Rating::Unsafe => crate::fl!("core-rating-unsafe"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Talks to `org.freedesktop.Flatpak`: can run commands outside the sandbox.
    SandboxEscape,
    /// `sockets=session-bus` or `system-bus`: unfiltered bus access.
    FullBus,
    AllFiles,
    HomeFolder,
    SystemFiles,
    Folders,
    Devices,
    X11,
    SshAgent,
    GpgAgent,
    Debugging,
    SessionServices,
    SystemServices,
    Audio,
    Smartcards,
    Bluetooth,
    CanBus,
    Network,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub kind: Kind,
    pub severity: Severity,
    pub title: String,
    pub description: String,
    /// The permissions behind it, readable (`Downloads`, `org.gtk.vfs.* (talk)`).
    pub items: Vec<String>,
}

/// One line of the full permission list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub label: String,
    /// The raw permission, or the access mode of a path.
    pub note: Option<String>,
}

/// A heading of the full permission list (`Sockets`, `File system`, ...).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub title: String,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Safety {
    pub rating: Rating,
    /// Worst first.
    pub findings: Vec<Finding>,
    /// Every permission granted, for the expanded view.
    pub groups: Vec<Group>,
    pub overridden: bool,
}

impl Safety {
    /// One sentence under the rating.
    pub fn summary(&self) -> String {
        match (self.rating, self.findings.is_empty()) {
            (Rating::Safe, true) => crate::fl!("core-safety-summary-isolated"),
            (Rating::Safe, false) => crate::fl!("core-safety-summary-limited"),
            (Rating::PotentiallyUnsafe, _) => crate::fl!("core-safety-summary-beyond"),
            (Rating::Unsafe, _) => crate::fl!("core-safety-summary-escape"),
        }
    }
}

/// D-Bus names every desktop app talks to; never worth a finding.
const COMMON_SESSION_NAMES: &[&str] = &[
    "org.freedesktop.portal.",
    "org.freedesktop.Notifications",
    "org.freedesktop.FileManager1",
    "org.freedesktop.ScreenSaver",
    "org.freedesktop.appearance",
    "org.gtk.vfs",
    "org.a11y.Bus",
    "org.mpris.MediaPlayer2.",
    "org.kde.StatusNotifierWatcher",
    "org.kde.StatusNotifierItem-",
    "org.kde.kwin.",
    "com.canonical.AppMenu.Registrar",
    "com.canonical.indicator.",
    "org.gnome.Shell.Screenshot",
];

const COMMON_SYSTEM_NAMES: &[&str] = &[
    "org.freedesktop.NetworkManager",
    "org.freedesktop.UPower",
    "org.freedesktop.GeoClue2",
    "org.freedesktop.Avahi",
];

/// Names that give code execution outside the sandbox when talked to.
const ESCAPE_NAMES: &[&str] = &[
    "org.freedesktop.Flatpak",
    "org.freedesktop.systemd1",
    "org.freedesktop.impl.portal.PermissionStore",
];

/// Common names an app may legitimately own under its own instance name.
const OWNABLE_NAMES: &[&str] = &[
    "org.mpris.MediaPlayer2.",
    "org.kde.StatusNotifierItem-",
    "com.canonical.indicator.",
];

/// Whether the bus name pattern `name` (exact, or `prefix.*`, which also covers `prefix`)
/// matches the bus name `target`.
fn name_covers(name: &str, target: &str) -> bool {
    match name.strip_suffix(".*") {
        Some(base) => {
            target == base
                || target
                    .strip_prefix(base)
                    .is_some_and(|rest| rest.starts_with('.'))
        }
        None => name == target,
    }
}

fn is_escape_name(name: &str) -> bool {
    ESCAPE_NAMES.iter().any(|t| name_covers(name, t))
}

/// A common name the app only talks to: not worth a finding. Owning one is: the app would
/// impersonate the service (except under its own instance name, like MPRIS players).
fn is_benign_name(entry: &BusName, known: &[&str]) -> bool {
    matches_any(&entry.name, known)
        && (entry.policy < BusPolicy::Own || matches_any(&entry.name, OWNABLE_NAMES))
}

fn matches_any(name: &str, known: &[&str]) -> bool {
    known.iter().any(|k| {
        name == *k
            || (name.starts_with(k)
                && (k.ends_with(['.', '-']) || name[k.len()..].starts_with('.')))
    })
}

/// How the app can reach files, from one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    All,
    Home,
    System,
    Folder,
    /// Its own config, runtime sockets, `/tmp`: not worth mentioning.
    Plumbing,
}

/// `rest` of `/home/<user>/rest` or `/var/home/<user>/rest`; `None` for the bare home forms.
fn home_tail(path: &str) -> Option<&str> {
    let user_rest = path
        .strip_prefix("/home/")
        .or_else(|| path.strip_prefix("/var/home/"))?;
    let (user, rest) = user_rest.split_once('/')?;
    (!user.is_empty() && !rest.is_empty()).then_some(rest)
}

fn reach(path: &str) -> Reach {
    const SYSTEM_DIRS: [&str; 8] = [
        "/etc", "/usr", "/var", "/boot", "/sys", "/proc", "/dev", "/root",
    ];
    // Places that run code outside the sandbox: sockets of container and service managers,
    // autostart and systemd units, desktop entries, shell start-up files, Flatpak's own data.
    // Relative to the config folder (`xdg-config/` or `~/.config/`).
    const ESCAPE_CONFIG: [&str; 6] = [
        "systemd",
        "autostart",
        "environment.d",
        "fish",
        "plasma-workspace/env",
        "plasma-workspace/shutdown",
    ];
    // Relative to the data folder (`xdg-data/` or `~/.local/share/`).
    const ESCAPE_DATA: [&str; 7] = [
        "applications",
        "flatpak",
        "gnome-shell",
        "dbus-1",
        "systemd",
        "nautilus/scripts",
        "kservices5",
    ];
    // Other places that run code outside the sandbox, as `home/…` or runtime paths.
    const ESCAPE_DIRS: [&str; 12] = [
        "xdg-run/podman",
        "xdg-run/systemd",
        "xdg-run/dbus-1",
        "home/.ssh",
        "home/.gnupg",
        "home/.local/bin",
        "/run/podman",
        "/run/libvirt",
        "/var/run/podman",
        "/var/run/libvirt",
        "/var/run/docker.sock",
        "/run/docker.sock",
    ];
    const ESCAPE_FILES: [&str; 10] = [
        "home/.bashrc",
        "home/.bash_profile",
        "home/.bash_login",
        "home/.bash_logout",
        "home/.profile",
        "home/.zshrc",
        "home/.zshenv",
        "home/.zprofile",
        "home/.zlogin",
        "home/.xprofile",
    ];
    // `/home/alice/x` and `/var/home/alice/x` are `home/x` under another name.
    let aliased;
    let path = match home_tail(path) {
        Some(rest) => {
            aliased = format!("home/{rest}");
            aliased.as_str()
        }
        None => path,
    };
    let under = |dir: &str| {
        path == dir
            || path
                .strip_prefix(dir)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    // `/home` and `/home/<user>` are the home folder under another name.
    let is_home = |base: &str| {
        path.strip_prefix(base).is_some_and(|rest| {
            rest.is_empty() || (rest.starts_with('/') && !rest[1..].contains('/') && rest.len() > 1)
        })
    };
    // Parents of the above: autostart, units and `PATH` entries live inside them.
    if matches!(
        path,
        "xdg-config"
            | "xdg-data"
            | "xdg-run"
            | "home/.config"
            | "home/.local"
            | "home/.local/share"
    ) {
        return Reach::System;
    }
    let rel = |a: &str, b: &str| path.strip_prefix(a).or_else(|| path.strip_prefix(b));
    let in_dir = |rel: Option<&str>, dirs: &[&str]| {
        rel.is_some_and(|r| {
            dirs.iter()
                .any(|d| r == *d || r.strip_prefix(d).is_some_and(|x| x.starts_with('/')))
        })
    };
    if in_dir(rel("xdg-config/", "home/.config/"), &ESCAPE_CONFIG)
        || in_dir(rel("xdg-data/", "home/.local/share/"), &ESCAPE_DATA)
        || ESCAPE_DIRS.iter().any(|d| under(d))
        || ESCAPE_FILES.contains(&path)
        || path.starts_with("xdg-run/docker")
    {
        return Reach::System;
    }
    match path {
        "host" | "/" => Reach::All,
        "home" => Reach::Home,
        _ if is_home("/home") || is_home("/var/home") => Reach::Home,
        "host-os" | "host-etc" => Reach::System,
        "/tmp" | "/run/udev" => Reach::Plumbing,
        _ if path.starts_with("xdg-run/") || path.starts_with("/run/.") => Reach::Plumbing,
        // Another program's config or data: `xdg-config/gtk-3.0`, `xdg-data/themes`.
        _ if ["xdg-config/", "xdg-data/", "xdg-cache/", "xdg-state/"]
            .iter()
            .any(|p| path.starts_with(p)) =>
        {
            Reach::Plumbing
        }
        _ if SYSTEM_DIRS.iter().any(|d| under(d)) => Reach::System,
        _ => Reach::Folder,
    }
}

fn mode_note(mode: FsMode) -> String {
    match mode {
        FsMode::ReadOnly => crate::fl!("core-mode-read-only"),
        FsMode::ReadWrite => crate::fl!("core-mode-read-write"),
        FsMode::Create => crate::fl!("core-mode-create"),
    }
}

/// `xdg-download` as `Downloads`, `home/Docs` as `~/Docs`; other paths unchanged.
pub fn path_label(path: &str) -> String {
    let named = match path {
        "host" => crate::fl!("core-path-all-files"),
        "host-os" => crate::fl!("core-path-host-os"),
        "host-etc" => crate::fl!("core-path-host-etc"),
        "home" => crate::fl!("core-path-home"),
        "xdg-desktop" => crate::fl!("core-path-desktop"),
        "xdg-documents" => crate::fl!("core-path-documents"),
        "xdg-download" => crate::fl!("core-path-downloads"),
        "xdg-music" => crate::fl!("core-path-music"),
        "xdg-pictures" => crate::fl!("core-path-pictures"),
        "xdg-public-share" => crate::fl!("core-path-public"),
        "xdg-templates" => crate::fl!("core-path-templates"),
        "xdg-videos" => crate::fl!("core-path-videos"),
        "xdg-config" => crate::fl!("core-path-config"),
        "xdg-data" => crate::fl!("core-path-data"),
        "xdg-cache" => crate::fl!("core-path-cache"),
        _ => String::new(),
    };
    if !named.is_empty() {
        named
    } else if let Some(rest) = path.strip_prefix("home/") {
        format!("~/{rest}")
    } else if let Some((dir, rest)) = [
        ("xdg-config/", "~/.config/"),
        ("xdg-data/", "~/.local/share/"),
        ("xdg-cache/", "~/.cache/"),
        ("xdg-state/", "~/.local/state/"),
    ]
    .iter()
    .find_map(|(token, home)| path.strip_prefix(token).map(|rest| (*home, rest)))
    {
        format!("{dir}{rest}")
    } else {
        path.to_string()
    }
}

fn policy_name(policy: BusPolicy) -> &'static str {
    match policy {
        BusPolicy::None => "none",
        BusPolicy::See => "see",
        BusPolicy::Talk => "talk",
        BusPolicy::Own => "own",
    }
}

fn bus_item(entry: &BusName) -> String {
    format!("{} ({})", entry.name, policy_name(entry.policy))
}

fn finding(
    kind: Kind,
    severity: Severity,
    title: String,
    description: String,
    items: Vec<String>,
) -> Finding {
    Finding {
        kind,
        severity,
        title,
        description,
        items,
    }
}

/// Reads the permissions of `app_id` as a list of findings and an overall rating.
pub fn classify(app_id: &str, p: &Permissions) -> Safety {
    let mut findings = Vec::new();

    let escape: Vec<String> = p
        .session_bus
        .iter()
        .chain(&p.system_bus)
        .filter(|b| is_escape_name(&b.name) && b.policy >= BusPolicy::Talk)
        .map(bus_item)
        .collect();
    if !escape.is_empty() {
        findings.push(finding(
            Kind::SandboxEscape,
            Severity::High,
            crate::fl!("core-finding-escape-title"),
            crate::fl!("core-finding-escape-text"),
            escape,
        ));
    }
    let buses: Vec<String> = ["session-bus", "system-bus"]
        .into_iter()
        .filter(|s| p.has_socket(s))
        .map(str::to_string)
        .collect();
    if !buses.is_empty() {
        findings.push(finding(
            Kind::FullBus,
            Severity::High,
            crate::fl!("core-finding-bus-title"),
            crate::fl!("core-finding-bus-text"),
            buses.iter().map(|b| token_label("sockets", b)).collect(),
        ));
    }

    filesystem_findings(p, &mut findings);

    if p.has_device("all") {
        findings.push(finding(
            Kind::Devices,
            Severity::Medium,
            crate::fl!("core-finding-all-devices-title"),
            crate::fl!("core-finding-all-devices-text"),
            vec![token_label("devices", "all")],
        ));
    } else {
        let risky: Vec<&str> = ["usb", "input"]
            .into_iter()
            .filter(|d| p.has_device(d))
            .collect();
        let minor: Vec<&str> = ["kvm"].into_iter().filter(|d| p.has_device(d)).collect();
        if !risky.is_empty() {
            findings.push(finding(
                Kind::Devices,
                Severity::Medium,
                crate::fl!("core-finding-devices-title"),
                crate::fl!("core-finding-devices-text"),
                risky
                    .iter()
                    .chain(&minor)
                    .map(|d| token_label("devices", d))
                    .collect(),
            ));
        } else if !minor.is_empty() {
            findings.push(finding(
                Kind::Devices,
                Severity::Low,
                crate::fl!("core-finding-virtualization-title"),
                crate::fl!("core-finding-virtualization-text"),
                minor.iter().map(|d| token_label("devices", d)).collect(),
            ));
        }
    }

    if p.uses_x11() {
        findings.push(finding(
            Kind::X11,
            Severity::Medium,
            crate::fl!("core-finding-x11-title"),
            crate::fl!("core-finding-x11-text"),
            vec![token_label(
                "sockets",
                if p.has_socket("fallback-x11") {
                    "fallback-x11"
                } else {
                    "x11"
                },
            )],
        ));
    }
    if p.has_socket("ssh-auth") {
        findings.push(finding(
            Kind::SshAgent,
            Severity::Medium,
            crate::fl!("core-finding-ssh-title"),
            crate::fl!("core-finding-ssh-text"),
            vec![token_label("sockets", "ssh-auth")],
        ));
    }
    if p.has_socket("gpg-agent") {
        findings.push(finding(
            Kind::GpgAgent,
            Severity::Medium,
            crate::fl!("core-finding-gpg-title"),
            crate::fl!("core-finding-gpg-text"),
            vec![token_label("sockets", "gpg-agent")],
        ));
    }
    if p.has_feature("devel") {
        findings.push(finding(
            Kind::Debugging,
            Severity::Medium,
            crate::fl!("core-finding-debug-title"),
            crate::fl!("core-finding-debug-text"),
            vec![token_label("features", "devel")],
        ));
    }

    let session: Vec<String> = p
        .session_bus
        .iter()
        .filter(|b| !is_escape_name(&b.name))
        .filter(|b| !is_benign_name(b, COMMON_SESSION_NAMES) && !is_own_name(app_id, &b.name))
        .map(bus_item)
        .collect();
    if !session.is_empty() {
        findings.push(finding(
            Kind::SessionServices,
            Severity::Low,
            crate::fl!("core-finding-session-title"),
            crate::fl!("core-finding-session-text"),
            session,
        ));
    }
    let system: Vec<String> = p
        .system_bus
        .iter()
        .filter(|b| !is_escape_name(&b.name))
        .filter(|b| !is_benign_name(b, COMMON_SYSTEM_NAMES) && !is_own_name(app_id, &b.name))
        .map(bus_item)
        .collect();
    if !system.is_empty() {
        findings.push(finding(
            Kind::SystemServices,
            Severity::Medium,
            crate::fl!("core-finding-system-title"),
            crate::fl!("core-finding-system-text"),
            system,
        ));
    }

    if p.has_socket("pulseaudio") {
        findings.push(finding(
            Kind::Audio,
            Severity::Low,
            crate::fl!("core-finding-audio-title"),
            crate::fl!("core-finding-audio-text"),
            vec![token_label("sockets", "pulseaudio")],
        ));
    }
    if p.has_socket("pcsc") {
        findings.push(finding(
            Kind::Smartcards,
            Severity::Low,
            crate::fl!("core-finding-smartcards-title"),
            crate::fl!("core-finding-smartcards-text"),
            vec![token_label("sockets", "pcsc")],
        ));
    }
    if p.has_feature("bluetooth") {
        findings.push(finding(
            Kind::Bluetooth,
            Severity::Low,
            crate::fl!("core-finding-bluetooth-title"),
            crate::fl!("core-finding-bluetooth-text"),
            vec![token_label("features", "bluetooth")],
        ));
    }
    if p.has_feature("canbus") {
        findings.push(finding(
            Kind::CanBus,
            Severity::Low,
            crate::fl!("core-finding-canbus-title"),
            crate::fl!("core-finding-canbus-text"),
            vec![token_label("features", "canbus")],
        ));
    }
    if p.has_shared("network") {
        findings.push(finding(
            Kind::Network,
            Severity::Low,
            crate::fl!("core-finding-network-title"),
            crate::fl!("core-finding-network-text"),
            vec![token_label("shared", "network")],
        ));
    }

    // Worst first; the push order above is the order within a severity.
    findings.sort_by_key(|f| std::cmp::Reverse(f.severity));
    let rating = match findings.first().map(|f| f.severity) {
        Some(Severity::High) => Rating::Unsafe,
        Some(Severity::Medium) => Rating::PotentiallyUnsafe,
        _ => Rating::Safe,
    };
    Safety {
        rating,
        findings,
        groups: groups(p),
        overridden: p.overridden,
    }
}

/// A name the app owns under its own id (`org.mozilla.firefox.*`).
fn is_own_name(app_id: &str, name: &str) -> bool {
    let base = name.strip_suffix(".*").unwrap_or(name);
    !app_id.is_empty()
        && (base == app_id
            || base
                .strip_prefix(app_id)
                .is_some_and(|rest| rest.starts_with('.')))
}

fn filesystem_findings(p: &Permissions, out: &mut Vec<Finding>) {
    // Read access to everything already says all there is about reading.
    let read_all = p.filesystems.iter().any(|f| reach(&f.path) == Reach::All);
    let access = |reach_kind: Reach| -> Vec<(&str, FsMode)> {
        p.filesystems
            .iter()
            .filter(|f| reach(&f.path) == reach_kind)
            .filter(|f| reach_kind == Reach::All || !read_all || f.mode != FsMode::ReadOnly)
            .map(|f| (f.path.as_str(), f.mode))
            .collect()
    };
    let writable = |items: &[(&str, FsMode)]| items.iter().any(|(_, m)| *m != FsMode::ReadOnly);
    let items = |list: &[(&str, FsMode)]| -> Vec<String> {
        list.iter()
            .map(|(path, mode)| format!("{} ({})", path_label(path), mode_note(*mode)))
            .collect()
    };

    let all = access(Reach::All);
    if !all.is_empty() {
        if writable(&all) {
            out.push(finding(
                Kind::AllFiles,
                Severity::High,
                crate::fl!("core-finding-all-files-rw-title"),
                crate::fl!("core-finding-all-files-rw-text"),
                items(&all),
            ));
            // Everything below is already covered.
            return;
        } else {
            out.push(finding(
                Kind::AllFiles,
                Severity::Medium,
                crate::fl!("core-finding-all-files-ro-title"),
                crate::fl!("core-finding-all-files-ro-text"),
                items(&all),
            ));
        }
    }
    let home = access(Reach::Home);
    if !home.is_empty() {
        if writable(&home) {
            out.push(finding(
                Kind::HomeFolder,
                Severity::High,
                crate::fl!("core-finding-home-rw-title"),
                crate::fl!("core-finding-home-rw-text"),
                items(&home),
            ));
        } else {
            out.push(finding(
                Kind::HomeFolder,
                Severity::Medium,
                crate::fl!("core-finding-home-ro-title"),
                crate::fl!("core-finding-home-ro-text"),
                items(&home),
            ));
        }
    }
    let system = access(Reach::System);
    if !system.is_empty() {
        let severity = if writable(&system) {
            Severity::High
        } else {
            Severity::Medium
        };
        let description = if severity == Severity::High {
            crate::fl!("core-finding-system-files-rw-text")
        } else {
            crate::fl!("core-finding-system-files-ro-text")
        };
        out.push(finding(
            Kind::SystemFiles,
            severity,
            crate::fl!("core-finding-system-files-title"),
            description,
            items(&system),
        ));
    }
    // Folders are listed unless all of home is open already.
    let mut folders = access(Reach::Folder);
    if !home.is_empty() {
        // Only what lies under home is covered; `/mnt/data` is not.
        folders.retain(|(path, _)| {
            path.starts_with('/') && !path.starts_with("/home/") && !path.starts_with("/var/home/")
        });
    }
    if !folders.is_empty() {
        out.push(finding(
            Kind::Folders,
            Severity::Low,
            crate::fl!("core-finding-folders-title"),
            crate::fl!("core-finding-folders-text"),
            items(&folders),
        ));
    }
}

/// A readable name for one `sockets`, `devices`, `shared` or `features` token.
fn token_label(group: &str, token: &str) -> String {
    match (group, token) {
        ("shared", "network") => crate::fl!("core-token-shared-network"),
        ("shared", "ipc") => crate::fl!("core-token-shared-ipc"),
        ("sockets", "x11") => crate::fl!("core-token-sockets-x11"),
        ("sockets", "fallback-x11") => crate::fl!("core-token-sockets-fallback-x11"),
        ("sockets", "wayland") => crate::fl!("core-token-sockets-wayland"),
        ("sockets", "inherit-wayland-socket") => {
            crate::fl!("core-token-sockets-inherit-wayland-socket")
        }
        ("sockets", "pulseaudio") => crate::fl!("core-token-sockets-pulseaudio"),
        ("sockets", "session-bus") => crate::fl!("core-token-sockets-session-bus"),
        ("sockets", "system-bus") => crate::fl!("core-token-sockets-system-bus"),
        ("sockets", "ssh-auth") => crate::fl!("core-token-sockets-ssh-auth"),
        ("sockets", "gpg-agent") => crate::fl!("core-token-sockets-gpg-agent"),
        ("sockets", "pcsc") => crate::fl!("core-token-sockets-pcsc"),
        ("sockets", "cups") => crate::fl!("core-token-sockets-cups"),
        ("sockets", "pipewire") => crate::fl!("core-token-sockets-pipewire"),
        ("devices", "all") => crate::fl!("core-token-devices-all"),
        ("devices", "dri") => crate::fl!("core-token-devices-dri"),
        ("devices", "kvm") => crate::fl!("core-token-devices-kvm"),
        ("devices", "shm") => crate::fl!("core-token-devices-shm"),
        ("devices", "usb") => crate::fl!("core-token-devices-usb"),
        ("devices", "input") => crate::fl!("core-token-devices-input"),
        ("features", "devel") => crate::fl!("core-token-features-devel"),
        ("features", "multiarch") => crate::fl!("core-token-features-multiarch"),
        ("features", "bluetooth") => crate::fl!("core-token-features-bluetooth"),
        ("features", "canbus") => crate::fl!("core-token-features-canbus"),
        ("features", "per-app-dev-shm") => crate::fl!("core-token-features-per-app-dev-shm"),
        _ => token.to_string(),
    }
}

fn groups(p: &Permissions) -> Vec<Group> {
    let tokens = |title: String, group: &str, list: &[String]| Group {
        title,
        entries: list
            .iter()
            .map(|t| {
                let label = token_label(group, t);
                Entry {
                    note: (label != *t).then(|| t.clone()),
                    label,
                }
            })
            .collect(),
    };
    let bus = |title: String, list: &[BusName]| Group {
        title,
        entries: list
            .iter()
            .map(|b| Entry {
                label: b.name.clone(),
                note: Some(policy_name(b.policy).to_string()),
            })
            .collect(),
    };
    let mut groups = vec![
        tokens(crate::fl!("core-group-shared"), "shared", &p.shared),
        tokens(crate::fl!("core-group-sockets"), "sockets", &p.sockets),
        tokens(crate::fl!("core-group-devices"), "devices", &p.devices),
        Group {
            title: crate::fl!("core-group-filesystem"),
            entries: p
                .filesystems
                .iter()
                .map(|f| Entry {
                    label: path_label(&f.path),
                    note: Some(mode_note(f.mode)),
                })
                .collect(),
        },
        bus(crate::fl!("core-group-session-bus"), &p.session_bus),
        bus(crate::fl!("core-group-system-bus"), &p.system_bus),
        tokens(crate::fl!("core-group-features"), "features", &p.features),
        Group {
            title: crate::fl!("core-group-persistent"),
            entries: p
                .persistent
                .iter()
                .map(|path| Entry {
                    label: path_label(&format!("home/{}", path.trim_start_matches('/'))),
                    note: None,
                })
                .collect(),
        },
    ];
    groups.retain(|g| !g.entries.is_empty());
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyfile::KeyFile;
    use crate::permissions::Context;

    fn perms(text: &str) -> Permissions {
        Context::from_keyfile(&KeyFile::parse(text)).permissions()
    }

    fn kinds(s: &Safety) -> Vec<Kind> {
        s.findings.iter().map(|f| f.kind).collect()
    }

    #[test]
    fn plain_sandbox_is_safe_with_no_findings() {
        let s = classify(
            "org.x.App",
            &perms("[Context]\nsockets=wayland;fallback-x11;\ndevices=dri;\nshared=ipc;\n"),
        );
        assert_eq!(s.rating, Rating::Safe);
        assert!(s.findings.is_empty());
        assert!(s.summary().starts_with("Runs in a sandbox with no access"));
    }

    #[test]
    fn network_and_audio_stay_safe() {
        let s = classify(
            "org.x.App",
            &perms("[Context]\nshared=network;ipc;\nsockets=pulseaudio;wayland;\n"),
        );
        assert_eq!(s.rating, Rating::Safe);
        assert_eq!(kinds(&s), [Kind::Audio, Kind::Network]);
        assert!(s.findings.iter().all(|f| f.severity == Severity::Low));
    }

    #[test]
    fn built_wayland_app_with_x11_fallback_is_not_flagged_for_x11() {
        // `flatpak build-finish --socket=wayland --socket=fallback-x11` also writes `x11`.
        let s = classify(
            "org.x.App",
            &perms(
                "[Context]\nshared=network;ipc;\nsockets=x11;wayland;pulseaudio;fallback-x11;\n",
            ),
        );
        assert_eq!(s.rating, Rating::Safe);
        assert!(!kinds(&s).contains(&Kind::X11));
    }

    #[test]
    fn x11_and_all_devices_are_potentially_unsafe() {
        let s = classify(
            "org.x.App",
            &perms("[Context]\nsockets=x11;\ndevices=all;\nfilesystems=xdg-download;\n"),
        );
        assert_eq!(s.rating, Rating::PotentiallyUnsafe);
        assert_eq!(kinds(&s), [Kind::Devices, Kind::X11, Kind::Folders]);
    }

    #[test]
    fn full_host_access_and_flatpak_talk_are_unsafe() {
        let builder = "[Context]\nshared=network;\nfeatures=devel;\nfilesystems=/var/lib/flatpak;host;xdg-data/flatpak;\n\
                       [Session Bus Policy]\norg.freedesktop.Flatpak=talk\n";
        let s = classify("org.flatpak.Builder", &perms(builder));
        assert_eq!(s.rating, Rating::Unsafe);
        assert_eq!(
            kinds(&s),
            [
                Kind::SandboxEscape,
                Kind::AllFiles,
                Kind::Debugging,
                Kind::Network
            ]
        );
        // `host` covers the other filesystem entries.
        assert_eq!(s.findings[1].items, ["All files (read and write)"]);
    }

    #[test]
    fn read_only_host_is_medium_and_home_depends_on_mode() {
        let ro = classify("a", &perms("[Context]\nfilesystems=host:ro;\n"));
        assert_eq!(
            (ro.rating, ro.findings[0].severity),
            (Rating::PotentiallyUnsafe, Severity::Medium)
        );
        let home_ro = classify("a", &perms("[Context]\nfilesystems=home:ro;xdg-music;\n"));
        assert_eq!(kinds(&home_ro), [Kind::HomeFolder]);
        assert_eq!(home_ro.rating, Rating::PotentiallyUnsafe);
        let home_rw = classify("a", &perms("[Context]\nfilesystems=~;\n"));
        assert_eq!(home_rw.rating, Rating::Unsafe);
    }

    #[test]
    fn read_only_host_does_not_hide_writable_access() {
        let kinds_of = |list: &str| {
            kinds(&classify(
                "a",
                &perms(&format!("[Context]\nfilesystems={list}\n")),
            ))
        };
        assert!(kinds_of("host:ro;home;").contains(&Kind::HomeFolder));
        assert!(kinds_of("host:ro;xdg-config/autostart;").contains(&Kind::SystemFiles));
        assert_eq!(kinds_of("host:ro;home:ro;"), [Kind::AllFiles]);
    }

    #[test]
    fn plumbing_paths_are_not_findings_but_stay_in_the_list() {
        let s = classify(
            "org.x.App",
            &perms(
                "[Context]\nfilesystems=xdg-config/gtk-3.0:ro;xdg-run/gvfs;/tmp;/run/udev:ro;xdg-data/themes:ro;\n",
            ),
        );
        assert_eq!(s.rating, Rating::Safe);
        assert!(s.findings.is_empty());
        let fs = s.groups.iter().find(|g| g.title == "File system").unwrap();
        assert_eq!(fs.entries.len(), 5);
    }

    #[test]
    fn bus_names_common_and_own_are_ignored() {
        let s = classify(
            "org.mozilla.firefox",
            &perms(
                "[Session Bus Policy]\norg.gtk.vfs.*=talk\norg.a11y.Bus=talk\norg.mozilla.firefox.*=own\n\
                 org.mpris.MediaPlayer2.firefox.*=own\norg.freedesktop.portal.Desktop=talk\norg.weird.Service=talk\n\
                 [System Bus Policy]\norg.freedesktop.NetworkManager=talk\norg.freedesktop.UDisks2=talk\n",
            ),
        );
        assert_eq!(kinds(&s), [Kind::SystemServices, Kind::SessionServices]);
        assert_eq!(s.findings[1].items, ["org.weird.Service (talk)"]);
        assert_eq!(s.findings[0].items, ["org.freedesktop.UDisks2 (talk)"]);
        assert_eq!(s.rating, Rating::PotentiallyUnsafe);
    }

    #[test]
    fn whole_buses_and_agents() {
        let s = classify(
            "a",
            &perms("[Context]\nsockets=session-bus;ssh-auth;gpg-agent;\n"),
        );
        assert_eq!(kinds(&s), [Kind::FullBus, Kind::SshAgent, Kind::GpgAgent]);
        assert_eq!(s.rating, Rating::Unsafe);
    }

    #[test]
    fn override_removal_improves_the_rating() {
        let mut ctx = Context::from_keyfile(&KeyFile::parse(
            "[Context]\nfilesystems=host;\nsockets=x11;\n",
        ));
        assert_eq!(classify("a", &ctx.permissions()).rating, Rating::Unsafe);
        ctx.merge(&Context::from_keyfile(&KeyFile::parse(
            "[Context]\nfilesystems=!host;\n",
        )));
        assert_eq!(
            classify("a", &ctx.permissions()).rating,
            Rating::PotentiallyUnsafe
        );
    }

    #[test]
    fn groups_label_tokens_and_keep_unknown_ones() {
        let s = classify(
            "a",
            &perms("[Context]\nsockets=wayland;frobnicate;\nfilesystems=xdg-download:ro;~/.ssh;\n"),
        );
        let sockets = s.groups.iter().find(|g| g.title == "Sockets").unwrap();
        assert_eq!(
            sockets.entries[0],
            Entry {
                label: "frobnicate".into(),
                note: None
            }
        );
        assert_eq!(
            sockets.entries[1],
            Entry {
                label: "Wayland windowing system".into(),
                note: Some("wayland".into())
            }
        );
        let fs = s.groups.iter().find(|g| g.title == "File system").unwrap();
        assert_eq!(fs.entries[0].label, "~/.ssh");
        assert_eq!(
            fs.entries[1],
            Entry {
                label: "Downloads".into(),
                note: Some("read-only".into())
            }
        );
        assert_eq!(path_label("xdg-config/gtk-3.0"), "~/.config/gtk-3.0");
        assert_eq!(path_label("xdg-data/flatpak"), "~/.local/share/flatpak");
        assert_eq!(path_label("xdg-config"), "Config folder");
    }

    #[test]
    fn escape_paths_and_home_aliases_are_rated() {
        for path in [
            "xdg-run/podman/podman.sock",
            "xdg-run/docker.sock",
            "xdg-config/autostart",
            "xdg-data/applications",
            "home/.ssh",
            "home/.bashrc",
            "xdg-config",
        ] {
            let s = classify(
                "org.x.App",
                &perms(&format!("[Context]\nfilesystems={path};\n")),
            );
            assert_eq!(s.rating, Rating::Unsafe, "{path}");
        }
        for path in ["/home", "/home/alice", "/var/home/alice"] {
            let s = classify(
                "org.x.App",
                &perms(&format!("[Context]\nfilesystems={path};\n")),
            );
            assert_eq!(kinds(&s), [Kind::HomeFolder], "{path}");
        }
        let s = classify(
            "org.x.App",
            &perms("[Context]\nfilesystems=/home/alice/Docs;\n"),
        );
        assert_eq!(kinds(&s), [Kind::Folders]);
    }

    #[test]
    fn absolute_home_spellings_and_more_escapes_are_system() {
        for path in [
            "/home/alice/.ssh",
            "/var/home/alice/.config/autostart",
            "/home/alice/.bashrc",
            "/home/alice/.config",
            "/home/alice/.local/share",
            "/home/alice/.local/bin",
            "home/.config",
            "home/.local",
            "home/.gnupg",
            "xdg-data/gnome-shell/extensions",
            "xdg-data/dbus-1",
            "xdg-data/nautilus/scripts",
            "xdg-config/fish",
            "xdg-config/plasma-workspace/env",
            "home/.config/fish/config.fish",
            "home/.local/share/gnome-shell",
            "home/.zshenv",
            "home/.zlogin",
            "home/.bash_login",
            "/run/docker.sock",
            "/var/run/docker.sock",
            "/run/podman",
            "/run/libvirt",
        ] {
            assert_eq!(reach(path), Reach::System, "{path}");
        }
        assert_eq!(reach("/home/alice/.config/gtk-3.0"), Reach::Folder);
        assert_eq!(reach("xdg-config/gtk-3.0"), Reach::Plumbing);
    }

    #[test]
    fn folders_outside_home_survive_open_home() {
        let s = classify(
            "org.x.App",
            &perms(
                "[Context]\nfilesystems=home;/mnt/data;/media/x;xdg-download;/home/alice/Docs;\n",
            ),
        );
        assert_eq!(kinds(&s), [Kind::HomeFolder, Kind::Folders]);
        let folders = s.findings.iter().find(|f| f.kind == Kind::Folders).unwrap();
        assert_eq!(folders.items.len(), 2);
    }

    #[test]
    fn wildcard_and_systemd_names_escape_and_owning_common_names_is_flagged() {
        for name in [
            "org.freedesktop.*",
            "org.freedesktop.Flatpak.*",
            "org.freedesktop.systemd1",
        ] {
            let s = classify(
                "org.x.App",
                &perms(&format!("[Session Bus Policy]\n{name}=talk\n")),
            );
            assert_eq!(kinds(&s), [Kind::SandboxEscape], "{name}");
        }
        let s = classify(
            "org.x.App",
            &perms(
                "[Session Bus Policy]\norg.freedesktop.portal.*=own\norg.freedesktop.secrets=talk\n",
            ),
        );
        assert_eq!(s.findings[0].items.len(), 2);
    }
}
