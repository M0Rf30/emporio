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
    pub fn label(self) -> &'static str {
        match self {
            Rating::Safe => "Safe",
            Rating::PotentiallyUnsafe => "Potentially unsafe",
            Rating::Unsafe => "Unsafe",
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
    pub title: &'static str,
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
    pub fn summary(&self) -> &'static str {
        match (self.rating, self.findings.is_empty()) {
            (Rating::Safe, true) => {
                "Runs in a sandbox with no access to your files, devices or other apps."
            }
            (Rating::Safe, false) => "Runs in a sandbox with limited access.",
            (Rating::PotentiallyUnsafe, _) => "Has access that goes beyond a regular sandbox.",
            (Rating::Unsafe, _) => {
                "Can reach your files or system services and may leave the sandbox."
            }
        }
    }
}

/// D-Bus names every desktop app talks to; never worth a finding.
const COMMON_SESSION_NAMES: &[&str] = &[
    "org.freedesktop.portal.",
    "org.freedesktop.Notifications",
    "org.freedesktop.FileManager1",
    "org.freedesktop.ScreenSaver",
    "org.freedesktop.secrets",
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

fn reach(path: &str) -> Reach {
    const SYSTEM_DIRS: [&str; 8] = [
        "/etc", "/usr", "/var", "/boot", "/sys", "/proc", "/dev", "/root",
    ];
    match path {
        "host" | "/" => Reach::All,
        "home" => Reach::Home,
        "host-os" | "host-etc" | "xdg-data/flatpak" => Reach::System,
        "/tmp" | "/run/udev" => Reach::Plumbing,
        _ if path.starts_with("xdg-run/") || path.starts_with("/run/.") => Reach::Plumbing,
        // Another program's config or data: `xdg-config/gtk-3.0`, `xdg-data/themes`.
        _ if ["xdg-config/", "xdg-data/", "xdg-cache/", "xdg-state/"]
            .iter()
            .any(|p| path.starts_with(p)) =>
        {
            Reach::Plumbing
        }
        _ if SYSTEM_DIRS
            .iter()
            .any(|d| path == *d || path.strip_prefix(d).is_some_and(|r| r.starts_with('/'))) =>
        {
            Reach::System
        }
        _ => Reach::Folder,
    }
}

fn mode_note(mode: FsMode) -> &'static str {
    match mode {
        FsMode::ReadOnly => "read-only",
        FsMode::ReadWrite => "read and write",
        FsMode::Create => "read and write, created if missing",
    }
}

/// `xdg-download` as `Downloads`, `home/Docs` as `~/Docs`; other paths unchanged.
pub fn path_label(path: &str) -> String {
    let named = match path {
        "host" => "All files",
        "host-os" => "Host operating system",
        "host-etc" => "Host /etc",
        "home" => "Home folder",
        "xdg-desktop" => "Desktop",
        "xdg-documents" => "Documents",
        "xdg-download" => "Downloads",
        "xdg-music" => "Music",
        "xdg-pictures" => "Pictures",
        "xdg-public-share" => "Public",
        "xdg-templates" => "Templates",
        "xdg-videos" => "Videos",
        "xdg-config" => "Config folder",
        "xdg-data" => "Data folder",
        "xdg-cache" => "Cache folder",
        _ => "",
    };
    if !named.is_empty() {
        named.to_string()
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
    title: &str,
    description: &str,
    items: Vec<String>,
) -> Finding {
    Finding {
        kind,
        severity,
        title: title.to_string(),
        description: description.to_string(),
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
        .filter(|b| b.name == "org.freedesktop.Flatpak" && b.policy >= BusPolicy::Talk)
        .map(bus_item)
        .collect();
    if !escape.is_empty() {
        findings.push(finding(
            Kind::SandboxEscape,
            Severity::High,
            "Can leave the sandbox",
            "Can run any command on your system through the Flatpak service, so the sandbox does not protect you from it.",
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
            "Unrestricted access to system services",
            "Can talk to every service on the session or system bus, without the filtering sandboxed apps get.",
            buses.iter().map(|b| token_label("sockets", b)).collect(),
        ));
    }

    filesystem_findings(p, &mut findings);

    if p.has_device("all") {
        findings.push(finding(
            Kind::Devices,
            Severity::Medium,
            "Can access all devices",
            "Can use every device on your system, including webcams, microphones and storage.",
            vec!["All devices".into()],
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
                "Can access devices",
                "Can use some devices directly, such as USB hardware or raw input.",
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
                "Can use virtualization",
                "Can run virtual machines with hardware acceleration.",
                minor.iter().map(|d| token_label("devices", d)).collect(),
            ));
        }
    }

    if p.uses_x11() {
        findings.push(finding(
            Kind::X11,
            Severity::Medium,
            "Uses the legacy windowing system",
            "Can see and control other windows and read the keyboard while it is open.",
            vec![token_label(
                "sockets",
                if p.has_socket("x11") {
                    "x11"
                } else {
                    "fallback-x11"
                },
            )],
        ));
    }
    if p.has_socket("ssh-auth") {
        findings.push(finding(
            Kind::SshAgent,
            Severity::Medium,
            "Can use your SSH keys",
            "Can sign in to servers with the keys in your SSH agent.",
            vec![token_label("sockets", "ssh-auth")],
        ));
    }
    if p.has_socket("gpg-agent") {
        findings.push(finding(
            Kind::GpgAgent,
            Severity::Medium,
            "Can use your GPG keys",
            "Can sign and decrypt with the keys in your GPG agent.",
            vec![token_label("sockets", "gpg-agent")],
        ));
    }
    if p.has_feature("devel") {
        findings.push(finding(
            Kind::Debugging,
            Severity::Medium,
            "Can use debugging system calls",
            "Allowed the system calls of tools such as perf, strace and gdb, which weaken the sandbox.",
            vec![token_label("features", "devel")],
        ));
    }

    let session: Vec<String> = p
        .session_bus
        .iter()
        .filter(|b| b.name != "org.freedesktop.Flatpak")
        .filter(|b| !matches_any(&b.name, COMMON_SESSION_NAMES) && !is_own_name(app_id, &b.name))
        .map(bus_item)
        .collect();
    if !session.is_empty() {
        findings.push(finding(
            Kind::SessionServices,
            Severity::Low,
            "Can talk to session services",
            "Can talk to other programs in your session.",
            session,
        ));
    }
    let system: Vec<String> = p
        .system_bus
        .iter()
        .filter(|b| b.name != "org.freedesktop.Flatpak")
        .filter(|b| !matches_any(&b.name, COMMON_SYSTEM_NAMES) && !is_own_name(app_id, &b.name))
        .map(bus_item)
        .collect();
    if !system.is_empty() {
        findings.push(finding(
            Kind::SystemServices,
            Severity::Medium,
            "Can talk to system services",
            "Can talk to services that run with system privileges.",
            system,
        ));
    }

    if p.has_socket("pulseaudio") {
        findings.push(finding(
            Kind::Audio,
            Severity::Low,
            "Can play and record audio",
            "Can use your speakers and microphone.",
            vec![token_label("sockets", "pulseaudio")],
        ));
    }
    if p.has_socket("pcsc") {
        findings.push(finding(
            Kind::Smartcards,
            Severity::Low,
            "Can use smartcards",
            "Can talk to smartcard readers.",
            vec![token_label("sockets", "pcsc")],
        ));
    }
    if p.has_feature("bluetooth") {
        findings.push(finding(
            Kind::Bluetooth,
            Severity::Low,
            "Can use Bluetooth",
            "Can talk to Bluetooth devices.",
            vec![token_label("features", "bluetooth")],
        ));
    }
    if p.has_feature("canbus") {
        findings.push(finding(
            Kind::CanBus,
            Severity::Low,
            "Can use the CAN bus",
            "Can talk to vehicle and industrial networks.",
            vec![token_label("features", "canbus")],
        ));
    }
    if p.has_shared("network") {
        findings.push(finding(
            Kind::Network,
            Severity::Low,
            "Can access the internet",
            "Can send and receive data over the network.",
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
    let access = |reach_kind: Reach| -> Vec<(&str, FsMode)> {
        p.filesystems
            .iter()
            .filter(|f| reach(&f.path) == reach_kind)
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
                "Can read and change all your files",
                "Has access to every file on your system, as you do.",
                items(&all),
            ));
        } else {
            out.push(finding(
                Kind::AllFiles,
                Severity::Medium,
                "Can read all your files",
                "Can read every file on your system, but not change them.",
                items(&all),
            ));
        }
        // Everything below is already covered.
        return;
    }
    let home = access(Reach::Home);
    if !home.is_empty() {
        if writable(&home) {
            out.push(finding(
                Kind::HomeFolder,
                Severity::High,
                "Can read and change your personal files",
                "Has access to everything in your home folder.",
                items(&home),
            ));
        } else {
            out.push(finding(
                Kind::HomeFolder,
                Severity::Medium,
                "Can read your personal files",
                "Can read everything in your home folder, but not change it.",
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
            "Can change system files or the Flatpak installation."
        } else {
            "Can read system files and the Flatpak installation."
        };
        out.push(finding(
            Kind::SystemFiles,
            severity,
            "Can access system files",
            description,
            items(&system),
        ));
    }
    // Folders are listed unless all of home is open already.
    let folders = access(Reach::Folder);
    if !folders.is_empty() && home.is_empty() {
        out.push(finding(
            Kind::Folders,
            Severity::Low,
            "Can access specific folders",
            "Can read or change files in the folders listed.",
            items(&folders),
        ));
    }
}

/// A readable name for one `sockets`, `devices`, `shared` or `features` token.
fn token_label(group: &str, token: &str) -> String {
    let named = match (group, token) {
        ("shared", "network") => "Network",
        ("shared", "ipc") => "Inter-process communication",
        ("sockets", "x11") => "X11 windowing system",
        ("sockets", "fallback-x11") => "X11, when Wayland is unavailable",
        ("sockets", "wayland") => "Wayland windowing system",
        ("sockets", "inherit-wayland-socket") => "Wayland, from the parent app",
        ("sockets", "pulseaudio") => "Audio",
        ("sockets", "session-bus") => "Whole session bus",
        ("sockets", "system-bus") => "Whole system bus",
        ("sockets", "ssh-auth") => "SSH agent",
        ("sockets", "gpg-agent") => "GPG agent",
        ("sockets", "pcsc") => "Smartcards",
        ("sockets", "cups") => "Printing",
        ("sockets", "pipewire") => "PipeWire",
        ("devices", "all") => "All devices",
        ("devices", "dri") => "Graphics acceleration",
        ("devices", "kvm") => "Virtualization (KVM)",
        ("devices", "shm") => "Shared memory",
        ("devices", "usb") => "USB devices",
        ("devices", "input") => "Input devices",
        ("features", "devel") => "Development tools (ptrace, perf)",
        ("features", "multiarch") => "32-bit libraries",
        ("features", "bluetooth") => "Bluetooth",
        ("features", "canbus") => "CAN bus",
        ("features", "per-app-dev-shm") => "Private shared memory",
        _ => return token.to_string(),
    };
    named.to_string()
}

fn groups(p: &Permissions) -> Vec<Group> {
    let tokens = |title: &'static str, group: &str, list: &[String]| Group {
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
    let bus = |title: &'static str, list: &[BusName]| Group {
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
        tokens("Shared", "shared", &p.shared),
        tokens("Sockets", "sockets", &p.sockets),
        tokens("Devices", "devices", &p.devices),
        Group {
            title: "File system",
            entries: p
                .filesystems
                .iter()
                .map(|f| Entry {
                    label: path_label(&f.path),
                    note: Some(mode_note(f.mode).to_string()),
                })
                .collect(),
        },
        bus("Session bus", &p.session_bus),
        bus("System bus", &p.system_bus),
        tokens("Features", "features", &p.features),
        Group {
            title: "Persistent folders",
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
}
