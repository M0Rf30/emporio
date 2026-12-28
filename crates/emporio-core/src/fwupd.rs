//! Firmware updates through fwupd's D-Bus API (`org.freedesktop.fwupd`, fwupd 2.x).
//!
//! [`Client`] reads the daemon, devices, releases, remotes, history and the host security
//! (HSI) attributes into typed models parsed from fwupd's `a{sv}` dictionaries: unknown keys are
//! ignored and missing ones take their default, so a newer or older daemon still parses. The
//! long jobs (download and install a release, verify, activate, unlock, refresh the metadata)
//! go through the transaction queue as [`Op::FirmwareInstall`](crate::transaction::Op) and
//! friends, so they report [`Event`](crate::transaction::Event)s like a `flatpak` process does.
//!
//! What this module relies on from fwupd:
//!
//! - `GetReleases`, `GetUpgrades` and `GetDowngrades` return the releases **newest first**
//!   (the daemon sorts them by the device's version format), so no version comparison happens
//!   here and the first of `upgrades()` is the one to offer.
//! - `NothingToDo`, `NotSupported` and `NotFound` are how the daemon says "none": they become
//!   empty results, not errors.
//! - A client declares what it can show with `SetFeatureFlags`; without it the daemon hides
//!   device problems and never sends requests (see [`FEATURES`]).
//! - Flag and enum values are those of `libfwupd/fwupd-enums.h` and `fwupd-device-struct.h`.
//!
//! zbus 6 has no blocking API: every call here blocks the calling thread on its async one.
//! Run them on a background executor.

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{Read, Write};
use std::ops::BitOr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_lite::StreamExt;
use futures_lite::future::{block_on, or, poll_once};
use serde::Serialize;
use zbus::message::Type;
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties, MethodFlags};
use zbus::{
    Connection, DynamicType, Fd, MatchRule, MessageStream, OwnedVariant as OwnedValue, Proxy,
    Variant as Value, fdo,
};

use crate::flathub::http_error;
use crate::images::{cache_dir, fnv1a};
use crate::transaction::{Event, Op};
use crate::{Error, Result};

// ---------------------------------------------------------------------------------------------
// Flags

/// A set of bits named by the constants of an fwupd flags enum.
macro_rules! flags {
    ($(#[$meta:meta])* $name:ident { $($(#[$cmeta:meta])* $konst:ident = $shift:literal, $label:literal;)+ }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
        pub struct $name(pub u64);

        impl $name {
            pub const NONE: $name = $name(0);
            $($(#[$cmeta])* pub const $konst: $name = $name(1u64 << $shift);)+

            pub const fn bits(self) -> u64 {
                self.0
            }

            /// Every bit of `other` is set.
            pub const fn contains(self, other: $name) -> bool {
                self.0 & other.0 == other.0
            }

            /// Any bit of `other` is set.
            pub const fn intersects(self, other: $name) -> bool {
                self.0 & other.0 != 0
            }

            /// The names of the set bits, as fwupd spells them.
            pub fn names(self) -> Vec<&'static str> {
                let mut names = Vec::new();
                $(if self.contains($name::$konst) {
                    names.push($label);
                })+
                names
            }
        }

        impl BitOr for $name {
            type Output = $name;

            fn bitor(self, other: $name) -> $name {
                $name(self.0 | other.0)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({:?})", stringify!($name), self.names())
            }
        }
    };
}

flags! {
    /// `FwupdDeviceFlags`.
    DeviceFlags {
        INTERNAL = 0, "internal";
        UPDATABLE = 1, "updatable";
        REQUIRE_AC = 3, "require-ac";
        LOCKED = 4, "locked";
        SUPPORTED = 5, "supported";
        NEEDS_BOOTLOADER = 6, "needs-bootloader";
        NEEDS_REBOOT = 8, "needs-reboot";
        REPORTED = 9, "reported";
        NOTIFIED = 10, "notified";
        IS_BOOTLOADER = 13, "is-bootloader";
        WAIT_FOR_REPLUG = 14, "wait-for-replug";
        NEEDS_SHUTDOWN = 17, "needs-shutdown";
        ANOTHER_WRITE_REQUIRED = 18, "another-write-required";
        NEEDS_ACTIVATION = 20, "needs-activation";
        HISTORICAL = 22, "historical";
        WILL_DISAPPEAR = 24, "will-disappear";
        CAN_VERIFY = 25, "can-verify";
        CAN_VERIFY_IMAGE = 26, "can-verify-image";
        DUAL_IMAGE = 27, "dual-image";
        SELF_RECOVERY = 28, "self-recovery";
        USABLE_DURING_UPDATE = 29, "usable-during-update";
        VERSION_CHECK_REQUIRED = 30, "version-check-required";
        INSTALL_ALL_RELEASES = 31, "install-all-releases";
        UPDATABLE_HIDDEN = 37, "updatable-hidden";
        HAS_MULTIPLE_BRANCHES = 39, "has-multiple-branches";
        BACKUP_BEFORE_INSTALL = 40, "backup-before-install";
        WILDCARD_INSTALL = 42, "wildcard-install";
        ONLY_VERSION_UPGRADE = 43, "only-version-upgrade";
        UNREACHABLE = 44, "unreachable";
        AFFECTS_FDE = 45, "affects-fde";
        END_OF_LIFE = 46, "end-of-life";
        SIGNED_PAYLOAD = 47, "signed-payload";
        UNSIGNED_PAYLOAD = 48, "unsigned-payload";
        EMULATED = 49, "emulated";
        EMULATION_TAG = 50, "emulation-tag";
        ONLY_EXPLICIT_UPDATES = 51, "only-explicit-updates";
        CAN_EMULATION_TAG = 52, "can-emulation-tag";
        INSTALL_SKIP_VERSION_CHECK = 53, "install-skip-version-check";
    }
}

impl DeviceFlags {
    /// Firmware can be written to the device.
    pub const fn updatable(self) -> bool {
        self.contains(DeviceFlags::UPDATABLE)
    }

    /// Updatable once its [`DeviceProblems`] are solved: fwupd replaces `updatable` with this
    /// while a device has one, and offers no releases for it.
    pub const fn updatable_hidden(self) -> bool {
        self.contains(DeviceFlags::UPDATABLE_HIDDEN)
    }

    /// An update, once installed, takes effect after a restart.
    pub const fn needs_reboot(self) -> bool {
        self.contains(DeviceFlags::NEEDS_REBOOT)
    }

    /// An update, once installed, takes effect after a shutdown.
    pub const fn needs_shutdown(self) -> bool {
        self.contains(DeviceFlags::NEEDS_SHUTDOWN)
    }

    /// A pending update waits for [`Op::FirmwareActivate`](crate::transaction::Op).
    pub const fn needs_activation(self) -> bool {
        self.contains(DeviceFlags::NEEDS_ACTIVATION)
    }

    /// The system must run on AC power to update this device.
    pub const fn requires_ac(self) -> bool {
        self.contains(DeviceFlags::REQUIRE_AC)
    }

    /// Part of the machine, not something plugged in.
    pub const fn internal(self) -> bool {
        self.contains(DeviceFlags::INTERNAL)
    }

    /// The installed firmware can be checked against the metadata's checksum.
    pub const fn can_verify(self) -> bool {
        self.contains(DeviceFlags::CAN_VERIFY)
    }

    /// Locked: [`Op::FirmwareUnlock`](crate::transaction::Op) makes it updatable.
    pub const fn locked(self) -> bool {
        self.contains(DeviceFlags::LOCKED)
    }

    /// Running its bootloader, not its firmware.
    pub const fn is_bootloader(self) -> bool {
        self.contains(DeviceFlags::IS_BOOTLOADER)
    }

    /// An update may change what a full-disk-encryption key is sealed to.
    pub const fn affects_fde(self) -> bool {
        self.contains(DeviceFlags::AFFECTS_FDE)
    }

    /// Stays usable while it is being updated.
    pub const fn usable_during_update(self) -> bool {
        self.contains(DeviceFlags::USABLE_DURING_UPDATE)
    }

    pub const fn supported(self) -> bool {
        self.contains(DeviceFlags::SUPPORTED)
    }

    pub const fn end_of_life(self) -> bool {
        self.contains(DeviceFlags::END_OF_LIFE)
    }

    pub const fn unreachable(self) -> bool {
        self.contains(DeviceFlags::UNREACHABLE)
    }

    pub const fn emulated(self) -> bool {
        self.contains(DeviceFlags::EMULATED)
    }

    pub const fn wait_for_replug(self) -> bool {
        self.contains(DeviceFlags::WAIT_FOR_REPLUG)
    }

    pub const fn has_multiple_branches(self) -> bool {
        self.contains(DeviceFlags::HAS_MULTIPLE_BRANCHES)
    }
}

flags! {
    /// `FwupdDeviceProblem`: why a device cannot be updated right now.
    DeviceProblems {
        SYSTEM_POWER_TOO_LOW = 0, "system-power-too-low";
        UNREACHABLE = 1, "unreachable";
        POWER_TOO_LOW = 2, "power-too-low";
        UPDATE_PENDING = 3, "update-pending";
        REQUIRE_AC_POWER = 4, "require-ac-power";
        LID_IS_CLOSED = 5, "lid-is-closed";
        IS_EMULATED = 6, "is-emulated";
        MISSING_LICENSE = 7, "missing-license";
        SYSTEM_INHIBIT = 8, "system-inhibit";
        UPDATE_IN_PROGRESS = 9, "update-in-progress";
        IN_USE = 10, "in-use";
        DISPLAY_REQUIRED = 11, "display-required";
        LOWER_PRIORITY = 12, "lower-priority";
        INSECURE_PLATFORM = 13, "insecure-platform";
        FIRMWARE_LOCKED = 14, "firmware-locked";
    }
}

flags! {
    /// `FwupdReleaseFlags`.
    ReleaseFlags {
        TRUSTED_PAYLOAD = 0, "trusted-payload";
        TRUSTED_METADATA = 1, "trusted-metadata";
        IS_UPGRADE = 2, "is-upgrade";
        IS_DOWNGRADE = 3, "is-downgrade";
        BLOCKED_VERSION = 4, "blocked-version";
        BLOCKED_APPROVAL = 5, "blocked-approval";
        IS_ALTERNATE_BRANCH = 6, "is-alternate-branch";
        IS_COMMUNITY = 7, "is-community";
        TRUSTED_REPORT = 8, "trusted-report";
    }
}

impl ReleaseFlags {
    pub const fn is_upgrade(self) -> bool {
        self.contains(ReleaseFlags::IS_UPGRADE)
    }

    pub const fn is_downgrade(self) -> bool {
        self.contains(ReleaseFlags::IS_DOWNGRADE)
    }

    /// The payload and the metadata are signed by a key fwupd trusts.
    pub const fn trusted(self) -> bool {
        self.contains(ReleaseFlags(
            ReleaseFlags::TRUSTED_PAYLOAD.0 | ReleaseFlags::TRUSTED_METADATA.0,
        ))
    }

    /// Blocked by a version rule or by the remote's approval list.
    pub const fn blocked(self) -> bool {
        self.intersects(ReleaseFlags(
            ReleaseFlags::BLOCKED_VERSION.0 | ReleaseFlags::BLOCKED_APPROVAL.0,
        ))
    }

    /// Supported by the community, not by the hardware vendor.
    pub const fn is_community(self) -> bool {
        self.contains(ReleaseFlags::IS_COMMUNITY)
    }

    pub const fn is_alternate_branch(self) -> bool {
        self.contains(ReleaseFlags::IS_ALTERNATE_BRANCH)
    }
}

flags! {
    /// `FwupdSecurityAttrFlags`.
    SecurityAttrFlags {
        SUCCESS = 0, "success";
        OBSOLETED = 1, "obsoleted";
        MISSING_DATA = 2, "missing-data";
        RUNTIME_UPDATES = 8, "runtime-updates";
        RUNTIME_ATTESTATION = 9, "runtime-attestation";
        RUNTIME_ISSUE = 10, "runtime-issue";
        ACTION_CONTACT_OEM = 11, "action-contact-oem";
        ACTION_CONFIG_FW = 12, "action-config-fw";
        ACTION_CONFIG_OS = 13, "action-config-os";
        CAN_FIX = 14, "can-fix";
        CAN_UNDO = 15, "can-undo";
    }
}

impl SecurityAttrFlags {
    /// The attribute is in the state HSI asks for.
    pub const fn success(self) -> bool {
        self.contains(SecurityAttrFlags::SUCCESS)
    }

    pub const fn runtime_issue(self) -> bool {
        self.contains(SecurityAttrFlags::RUNTIME_ISSUE)
    }

    pub const fn missing_data(self) -> bool {
        self.contains(SecurityAttrFlags::MISSING_DATA)
    }

    pub const fn obsoleted(self) -> bool {
        self.contains(SecurityAttrFlags::OBSOLETED)
    }
}

flags! {
    /// `FwupdRemoteFlags`.
    RemoteFlags {
        ENABLED = 0, "enabled";
        APPROVAL_REQUIRED = 1, "approval-required";
        AUTOMATIC_REPORTS = 2, "automatic-reports";
        AUTOMATIC_SECURITY_REPORTS = 3, "automatic-security-reports";
        NO_PHASED_UPDATES = 6, "no-phased-updates";
        REQUIRES_AUTH = 7, "requires-auth";
    }
}

/// What this client tells the daemon it can show (`FwupdFeatureFlags`): detach and update
/// actions (the messages and images of a release), interactive requests, the full-disk
/// encryption and community warnings, device problems, polkit prompts and non-generic request
/// texts. Without them the daemon hides what the client could not present.
pub const FEATURES: u64 =
    (1 << 1) | (1 << 2) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 8) | (1 << 9);

// ---------------------------------------------------------------------------------------------
// Enums

macro_rules! numbered {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $n:literal;)+ }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            #[default]
            $($(#[$vmeta])* $variant,)+
        }

        impl $name {
            /// The variant of fwupd's numbering; the first one for a value this build does
            /// not know.
            pub fn from_u32(n: u32) -> $name {
                match n {
                    $($n => $name::$variant,)+
                    _ => $name::default(),
                }
            }

            pub fn to_u32(self) -> u32 {
                match self {
                    $($name::$variant => $n,)+
                }
            }
        }
    };
}

numbered! {
    /// `FwupdUpdateState`: how the last update of a device went.
    UpdateState {
        Unknown = 0;
        Pending = 1;
        Success = 2;
        Failed = 3;
        NeedsReboot = 4;
        FailedTransient = 5;
    }
}

numbered! {
    /// `FwupdVersionFormat`: how a device's version is written.
    VersionFormat {
        Unknown = 0;
        Plain = 1;
        Number = 2;
        Pair = 3;
        Triplet = 4;
        Quad = 5;
        Bcd = 6;
        IntelMe = 7;
        IntelMe2 = 8;
        SurfaceLegacy = 9;
        Surface = 10;
        DellBios = 11;
        Hex = 12;
        DellBiosMsb = 13;
        IntelCsme19 = 14;
        CompalBios = 15;
    }
}

numbered! {
    /// `FwupdReleaseUrgency`.
    Urgency {
        Unknown = 0;
        Low = 1;
        Medium = 2;
        High = 3;
        Critical = 4;
    }
}

numbered! {
    /// `FwupdRemoteKind`.
    RemoteKind {
        Unknown = 0;
        /// Metadata fetched from `metadata_uri`.
        Download = 1;
        /// A metadata file on disk.
        Local = 2;
        /// A directory of firmware files.
        Directory = 3;
    }
}

numbered! {
    /// `FwupdSecurityAttrLevel`: the HSI level an attribute belongs to.
    HsiLevel {
        None = 0;
        Critical = 1;
        Important = 2;
        Theoretical = 3;
        SystemProtection = 4;
        SystemAttestation = 5;
    }
}

numbered! {
    /// `FwupdSecurityAttrResult`: what the check found.
    HsiResult {
        Unknown = 0;
        Enabled = 1;
        NotEnabled = 2;
        Valid = 3;
        NotValid = 4;
        Locked = 5;
        NotLocked = 6;
        Encrypted = 7;
        NotEncrypted = 8;
        Tainted = 9;
        NotTainted = 10;
        Found = 11;
        NotFound = 12;
        Supported = 13;
        NotSupported = 14;
    }
}

impl HsiResult {
    /// The result is the good one of its pair (`Enabled`, `Locked`, `NotTainted`, ...).
    pub fn is_good(self) -> bool {
        matches!(
            self,
            HsiResult::Enabled
                | HsiResult::Valid
                | HsiResult::Locked
                | HsiResult::Encrypted
                | HsiResult::NotTainted
                | HsiResult::Found
                | HsiResult::Supported
        )
    }
}

// ---------------------------------------------------------------------------------------------
// Parsing a{sv}

/// An `a{sv}` as fwupd sends it, read leniently: a missing key or one of another type gives the
/// default.
pub(crate) struct Props(HashMap<String, Value<'static>>);

fn unwrap_variant<'a, 'v>(mut v: &'a Value<'v>) -> &'a Value<'v> {
    while let Value::Variant(inner) = v {
        v = inner;
    }
    v
}

impl Props {
    pub(crate) fn new(dict: HashMap<String, OwnedValue>) -> Props {
        Props(dict.into_iter().map(|(k, v)| (k, v.into())).collect())
    }

    fn get(&self, key: &str) -> Option<&Value<'static>> {
        self.0.get(key).map(unwrap_variant)
    }

    pub(crate) fn string(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::Str(s)) => s.as_str().to_owned(),
            _ => String::new(),
        }
    }

    fn opt_string(&self, key: &str) -> Option<String> {
        Some(self.string(key)).filter(|s| !s.is_empty())
    }

    /// An `as`, or an `s` as one value.
    fn strings(&self, key: &str) -> Vec<String> {
        match self.get(key) {
            Some(Value::Str(s)) if !s.is_empty() => vec![s.as_str().to_owned()],
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|v| match unwrap_variant(v) {
                    Value::Str(s) => Some(s.as_str().to_owned()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// A string holding several values: `"a,b"`.
    fn split(&self, key: &str, separator: char) -> Vec<String> {
        self.string(key)
            .split(separator)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Any non-negative integer type.
    pub(crate) fn number(&self, key: &str) -> u64 {
        match self.get(key) {
            Some(Value::U8(n)) => u64::from(*n),
            Some(Value::U16(n)) => u64::from(*n),
            Some(Value::U32(n)) => u64::from(*n),
            Some(Value::U64(n)) => *n,
            Some(Value::I16(n)) => u64::try_from(*n).unwrap_or(0),
            Some(Value::I32(n)) => u64::try_from(*n).unwrap_or(0),
            Some(Value::I64(n)) => u64::try_from(*n).unwrap_or(0),
            _ => 0,
        }
    }

    fn u32(&self, key: &str) -> u32 {
        u32::try_from(self.number(key)).unwrap_or(u32::MAX)
    }

    fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    fn flag(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    /// An array of dictionaries (`aa{sv}` inside a variant, as `Release` is).
    fn dicts(&self, key: &str) -> Vec<Props> {
        let Some(Value::Array(array)) = self.get(key) else {
            return Vec::new();
        };
        array
            .iter()
            .filter_map(|v| match unwrap_variant(v) {
                Value::Dict(dict) => Some(Props(
                    dict.iter()
                        .filter_map(|(k, v)| match unwrap_variant(k) {
                            Value::Str(k) => Some((k.as_str().to_owned(), v.try_clone().ok()?)),
                            _ => None,
                        })
                        .collect(),
                )),
                _ => None,
            })
            .collect()
    }
}

/// `Checksum` is an array of hex digests, some with an `sha256:` prefix: `(algorithm, hex)`
/// with the algorithm guessed from the length when no prefix names it.
pub fn parse_checksum(text: &str) -> Option<(Hash, String)> {
    let text = text.trim();
    let (named, hex) = match text.split_once(':') {
        Some((algo, hex)) => (Hash::from_name(algo), hex),
        None => (None, text),
    };
    if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let by_length = match hex.len() {
        40 => Some(Hash::Sha1),
        64 => Some(Hash::Sha256),
        128 => Some(Hash::Sha512),
        _ => None,
    };
    let hash = named.or(by_length)?;
    Some((hash, hex.to_ascii_lowercase()))
}

/// A digest algorithm of a release's checksums, weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Hash {
    Sha1,
    Sha256,
    Sha512,
}

impl Hash {
    fn from_name(name: &str) -> Option<Hash> {
        match name.to_ascii_lowercase().as_str() {
            "sha1" => Some(Hash::Sha1),
            "sha256" => Some(Hash::Sha256),
            "sha512" => Some(Hash::Sha512),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Models

/// `org.freedesktop.fwupd`'s own properties.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Daemon {
    pub version: String,
    /// The machine's vendor and product, from the SMBIOS.
    pub vendor: String,
    pub product: String,
    /// The system battery in percent; 101 when there is none.
    pub battery_level: u32,
    pub battery_threshold: u32,
    /// Only firmware signed by a trusted key installs.
    pub only_trusted: bool,
    /// A plugin outside the distribution's own was loaded.
    pub tainted: bool,
}

impl Daemon {
    pub(crate) fn from_props(p: &Props) -> Daemon {
        Daemon {
            version: p.string("DaemonVersion"),
            vendor: p.string("HostVendor"),
            product: p.string("HostProduct"),
            battery_level: p.u32("BatteryLevel"),
            battery_threshold: p.u32("BatteryThreshold"),
            only_trusted: p.flag("OnlyTrusted").unwrap_or(true),
            tainted: p.flag("Tainted").unwrap_or(false),
        }
    }

    /// The system battery is below what updating needs.
    pub fn battery_low(&self) -> bool {
        self.battery_level < self.battery_threshold
    }
}

/// A battery level of 101 means "not known".
pub const BATTERY_UNKNOWN: u32 = 101;

/// A device fwupd manages (`GetDevices`), or one of the history.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    /// `DeviceId`: what every call takes.
    pub id: String,
    pub parent_id: String,
    /// `CompositeId`: the same for a device and its children, to treat them as one.
    pub composite_id: String,
    pub name: String,
    pub summary: String,
    pub vendor: String,
    /// `PCI:0x8086`, `USB:0x046D`, ...
    pub vendor_ids: Vec<String>,
    pub version: String,
    pub version_lowest: String,
    pub version_bootloader: String,
    pub version_format: VersionFormat,
    pub plugin: String,
    pub protocols: Vec<String>,
    pub guids: Vec<String>,
    pub instance_ids: Vec<String>,
    /// Icon names of the icon theme.
    pub icons: Vec<String>,
    pub flags: DeviceFlags,
    pub problems: DeviceProblems,
    pub update_state: UpdateState,
    pub update_error: String,
    pub update_message: String,
    pub update_image: String,
    /// Unix seconds.
    pub created: u64,
    pub modified: u64,
    /// In percent; [`BATTERY_UNKNOWN`] when the device has no battery.
    pub battery_level: u32,
    pub battery_threshold: u32,
    /// Seconds an update takes, 0 when unknown.
    pub install_duration: u32,
    pub serial: String,
    pub branch: String,
    pub checksums: Vec<String>,
    pub issues: Vec<String>,
}

impl Device {
    pub(crate) fn from_props(p: &Props) -> Device {
        Device {
            id: p.string("DeviceId"),
            parent_id: p.string("ParentDeviceId"),
            composite_id: p.string("CompositeId"),
            name: p.string("Name"),
            summary: p.string("Summary"),
            vendor: p.string("Vendor"),
            vendor_ids: p.split("VendorId", '|'),
            version: p.string("Version"),
            version_lowest: p.string("VersionLowest"),
            version_bootloader: p.string("VersionBootloader"),
            version_format: VersionFormat::from_u32(p.u32("VersionFormat")),
            plugin: p.string("Plugin"),
            protocols: p.split("Protocol", '|'),
            guids: p.strings("Guid"),
            instance_ids: p.strings("InstanceIds"),
            icons: p.strings("Icon"),
            flags: DeviceFlags(p.number("Flags")),
            problems: DeviceProblems(p.number("Problems")),
            update_state: UpdateState::from_u32(p.u32("UpdateState")),
            update_error: p.string("UpdateError"),
            update_message: p.string("UpdateMessage"),
            update_image: p.string("UpdateImage"),
            created: p.number("Created"),
            modified: p.number("Modified"),
            battery_level: if p.has("BatteryLevel") {
                p.u32("BatteryLevel")
            } else {
                BATTERY_UNKNOWN
            },
            battery_threshold: p.u32("BatteryThreshold"),
            install_duration: p.u32("InstallDuration"),
            serial: p.string("Serial"),
            branch: p.string("Branch"),
            checksums: p.split("Checksum", ','),
            issues: p.strings("Issues"),
        }
    }

    /// The device's own battery is known and below what updating needs.
    pub fn battery_low(&self) -> bool {
        self.battery_level <= 100 && self.battery_level < self.battery_threshold
    }

    /// Whether this device is a child of another (a dock's port, a hub's device).
    pub fn is_child(&self) -> bool {
        !self.parent_id.is_empty()
    }
}

/// A firmware release of a device (`GetReleases`, `GetUpgrades`, `GetDowngrades`,
/// `GetDetails`, history).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Release {
    pub remote_id: String,
    pub appstream_id: String,
    pub name: String,
    pub version: String,
    pub summary: String,
    /// Appstream markup (`<p>`, `<ul>`, `<li>`), as given.
    pub description: String,
    pub vendor: String,
    pub license: String,
    /// Payload size in bytes.
    pub size: u64,
    /// Unix seconds.
    pub created: u64,
    /// Where the payload downloads from, preferred first; a path or `file://` URI for a
    /// directory remote.
    pub locations: Vec<String>,
    pub uri: String,
    pub homepage: String,
    pub details_url: String,
    pub source_url: String,
    pub checksums: Vec<String>,
    pub flags: ReleaseFlags,
    pub urgency: Urgency,
    /// CVE and other issue ids the release fixes.
    pub issues: Vec<String>,
    pub categories: Vec<String>,
    pub install_duration: u32,
    /// Text to show before installing (a warning, instructions).
    pub update_message: String,
    pub update_image: String,
    pub branch: String,
    pub protocol: String,
    pub tags: Vec<String>,
}

impl Release {
    pub(crate) fn from_props(p: &Props) -> Release {
        let flags = if p.has("TrustFlags") {
            p.number("TrustFlags")
        } else {
            p.number("Flags")
        };
        Release {
            remote_id: p.string("RemoteId"),
            appstream_id: p.string("AppstreamId"),
            name: p.string("Name"),
            version: p.string("Version"),
            summary: p.string("Summary"),
            description: p.string("Description"),
            vendor: p.string("Vendor"),
            license: p.string("License"),
            size: p.number("Size"),
            created: p.number("Created"),
            locations: p.strings("Locations"),
            uri: p.string("Uri"),
            homepage: p.string("Homepage"),
            details_url: p.string("DetailsUrl"),
            source_url: p.string("SourceUrl"),
            checksums: p.split("Checksum", ','),
            flags: ReleaseFlags(flags),
            urgency: Urgency::from_u32(p.u32("Urgency")),
            issues: p.strings("Issues"),
            categories: p.strings("Categories"),
            install_duration: p.u32("InstallDuration"),
            update_message: p.string("UpdateMessage"),
            update_image: p.string("UpdateImage"),
            branch: p.string("Branch"),
            protocol: p.string("Protocol"),
            tags: p.strings("Tags"),
        }
    }

    /// What [`Op::FirmwareInstall`](crate::transaction::Op) needs to fetch and check the payload.
    pub fn to_firmware_release(&self) -> FirmwareRelease {
        let mut locations = self.locations.clone();
        if locations.is_empty() && !self.uri.is_empty() {
            locations.push(self.uri.clone());
        }
        FirmwareRelease {
            version: self.version.clone(),
            locations,
            checksums: self.checksums.clone(),
            size: self.size,
            flags: self.flags,
        }
    }
}

/// The part of a [`Release`] an installation job carries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FirmwareRelease {
    pub version: String,
    pub locations: Vec<String>,
    pub checksums: Vec<String>,
    pub size: u64,
    pub flags: ReleaseFlags,
}

/// A source of firmware metadata (`GetRemotes`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Remote {
    pub id: String,
    pub title: String,
    pub kind: RemoteKind,
    pub enabled: bool,
    /// The metadata (`firmware.xml.zst`) of a download remote.
    pub metadata_uri: String,
    /// Its detached signature: the daemon's, else `<metadata_uri>.jcat` as libfwupd derives it.
    pub metadata_uri_sig: String,
    /// SHA-256 of the signature the daemon last accepted; empty when it has none.
    pub checksum_sig: String,
    /// Where fwupd keeps the metadata.
    pub filename_cache: String,
    /// Unix seconds of the last refresh; `None` when never.
    pub mtime: Option<u64>,
    /// Seconds between refreshes; 0 when the remote has none.
    pub refresh_interval: u64,
    /// Terms the user must accept before enabling it, as Appstream markup.
    pub agreement: String,
    pub report_uri: String,
    pub priority: i32,
    pub flags: RemoteFlags,
}

impl Remote {
    pub(crate) fn from_props(p: &Props) -> Remote {
        let flags = RemoteFlags(p.number("Flags"));
        let metadata_uri = if p.has("MetadataUri") {
            p.string("MetadataUri")
        } else {
            p.string("Uri")
        };
        let metadata_uri_sig = match p.opt_string("MetadataUriSig") {
            Some(sig) => sig,
            None if metadata_uri.is_empty() => String::new(),
            None => format!("{metadata_uri}.jcat"),
        };
        let mtime = if p.has("ModificationTime") {
            Some(p.number("ModificationTime")).filter(|t| *t != u64::MAX)
        } else {
            Some(p.number("Mtime")).filter(|t| *t != 0 && *t != u64::MAX)
        };
        Remote {
            id: p.string("RemoteId"),
            title: p.string("Title"),
            kind: RemoteKind::from_u32(p.u32("Type")),
            enabled: p
                .flag("Enabled")
                .unwrap_or_else(|| flags.contains(RemoteFlags::ENABLED)),
            metadata_uri,
            metadata_uri_sig,
            // The daemon sends it as `Checksum`; libfwupd's own serialization calls it
            // `ChecksumSig`.
            checksum_sig: p
                .opt_string("ChecksumSig")
                .unwrap_or_else(|| p.string("Checksum")),
            filename_cache: p.string("FilenameCache"),
            mtime,
            refresh_interval: p.number("RefreshInterval"),
            agreement: p.string("Agreement"),
            report_uri: p.string("ReportUri"),
            priority: match p.get("Priority") {
                Some(Value::I32(n)) => *n,
                _ => i32::try_from(p.number("Priority")).unwrap_or(0),
            },
            flags,
        }
    }

    /// A remote whose metadata is downloaded.
    pub fn is_download(&self) -> bool {
        self.kind == RemoteKind::Download && !self.metadata_uri.is_empty()
    }

    /// Whether the metadata is older than the refresh interval (always when never refreshed
    /// or when the remote has no interval).
    pub fn is_stale(&self, now: u64) -> bool {
        match self.mtime {
            Some(t) if self.refresh_interval > 0 => now.saturating_sub(t) >= self.refresh_interval,
            _ => true,
        }
    }
}

/// One host security attribute (`GetHostSecurityAttrs`, `GetHostSecurityEvents`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SecurityAttr {
    /// `org.fwupd.hsi.Cet.Active`, ...
    pub appstream_id: String,
    pub name: String,
    pub title: String,
    pub summary: String,
    pub description: String,
    pub plugin: String,
    pub level: HsiLevel,
    pub result: HsiResult,
    /// What the result was before a change, for events.
    pub result_fallback: HsiResult,
    /// The result that passes.
    pub result_success: HsiResult,
    pub flags: SecurityAttrFlags,
    pub uri: String,
    pub bios_setting_id: String,
    pub guids: Vec<String>,
    pub created: u64,
}

impl SecurityAttr {
    pub(crate) fn from_props(p: &Props) -> SecurityAttr {
        let name = p.string("Name");
        SecurityAttr {
            appstream_id: p.string("AppstreamId"),
            title: p.opt_string("Title").unwrap_or_else(|| name.clone()),
            name,
            summary: p.string("Summary"),
            description: p.string("Description"),
            plugin: p.string("Plugin"),
            level: HsiLevel::from_u32(p.u32("HsiLevel")),
            result: HsiResult::from_u32(p.u32("HsiResult")),
            result_fallback: HsiResult::from_u32(p.u32("HsiResultFallback")),
            result_success: HsiResult::from_u32(p.u32("HsiResultSuccess")),
            flags: SecurityAttrFlags(p.number("Flags")),
            uri: p.string("Uri"),
            bios_setting_id: p.string("BiosSettingId"),
            guids: p.strings("Guid"),
            created: p.number("Created"),
        }
    }

    /// The attribute is in the state HSI asks for.
    pub fn passed(&self) -> bool {
        self.flags.success()
    }
}

/// The host security attributes and the id that sums them up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostSecurity {
    /// `HostSecurityId`: `HSI:1! (v2.1.10)`; see [`hsi_summary`].
    pub id: String,
    pub attrs: Vec<SecurityAttr>,
}

impl HostSecurity {
    pub fn summary(&self) -> Option<HsiSummary> {
        hsi_summary(&self.id)
    }
}

/// A device with the releases fwupd recorded for its updates (`GetHistory`); the outcome is
/// [`Device::update_state`] and [`Device::update_error`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistoryEntry {
    pub device: Device,
    pub releases: Vec<Release>,
}

impl HistoryEntry {
    pub(crate) fn from_props(p: &Props) -> HistoryEntry {
        HistoryEntry {
            device: Device::from_props(p),
            releases: p.dicts("Release").iter().map(Release::from_props).collect(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Pure helpers

/// What `HostSecurityId` says: `HSI:<level><suffixes> (v<fwupd version>)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HsiSummary {
    /// 0 to 5; the level of the highest HSI tier the machine meets.
    pub level: u8,
    /// `+`: the firmware gets runtime updates.
    pub runtime_updates: bool,
    /// `*`: the firmware is attested at runtime.
    pub runtime_attestation: bool,
    /// `!`: a runtime issue was found.
    pub runtime_issue: bool,
    pub fwupd_version: Option<String>,
}

/// Parses `HSI:1! (v2.1.10)`; `None` for anything else (`HSI:INVALID`, an empty id).
pub fn hsi_summary(id: &str) -> Option<HsiSummary> {
    let rest = id.trim().strip_prefix("HSI:")?;
    let (head, version) = match rest.split_once(" (v") {
        Some((head, tail)) => (head, Some(tail.strip_suffix(')')?.to_string())),
        None => (rest, None),
    };
    let digits = head.bytes().take_while(u8::is_ascii_digit).count();
    let level: u8 = head[..digits].parse().ok().filter(|l| *l <= 5)?;
    let mut summary = HsiSummary {
        level,
        fwupd_version: version.filter(|v| !v.is_empty()),
        ..HsiSummary::default()
    };
    for c in head[digits..].chars() {
        match c {
            '+' => summary.runtime_updates = true,
            '*' => summary.runtime_attestation = true,
            '!' => summary.runtime_issue = true,
            _ => return None,
        }
    }
    Some(summary)
}

/// The reasons a device cannot be updated now, in words.
pub fn device_problems_text(problems: DeviceProblems) -> Vec<String> {
    let table: [(DeviceProblems, fn() -> String); 15] = [
        (DeviceProblems::SYSTEM_POWER_TOO_LOW, || {
            crate::fl!("core-firmware-problem-system-power-too-low")
        }),
        (DeviceProblems::UNREACHABLE, || {
            crate::fl!("core-firmware-problem-unreachable")
        }),
        (DeviceProblems::POWER_TOO_LOW, || {
            crate::fl!("core-firmware-problem-power-too-low")
        }),
        (DeviceProblems::UPDATE_PENDING, || {
            crate::fl!("core-firmware-problem-update-pending")
        }),
        (DeviceProblems::REQUIRE_AC_POWER, || {
            crate::fl!("core-firmware-problem-require-ac-power")
        }),
        (DeviceProblems::LID_IS_CLOSED, || {
            crate::fl!("core-firmware-problem-lid-is-closed")
        }),
        (DeviceProblems::IS_EMULATED, || {
            crate::fl!("core-firmware-problem-is-emulated")
        }),
        (DeviceProblems::MISSING_LICENSE, || {
            crate::fl!("core-firmware-problem-missing-license")
        }),
        (DeviceProblems::SYSTEM_INHIBIT, || {
            crate::fl!("core-firmware-problem-system-inhibit")
        }),
        (DeviceProblems::UPDATE_IN_PROGRESS, || {
            crate::fl!("core-firmware-problem-update-in-progress")
        }),
        (DeviceProblems::IN_USE, || {
            crate::fl!("core-firmware-problem-in-use")
        }),
        (DeviceProblems::DISPLAY_REQUIRED, || {
            crate::fl!("core-firmware-problem-display-required")
        }),
        (DeviceProblems::LOWER_PRIORITY, || {
            crate::fl!("core-firmware-problem-lower-priority")
        }),
        (DeviceProblems::INSECURE_PLATFORM, || {
            crate::fl!("core-firmware-problem-insecure-platform")
        }),
        (DeviceProblems::FIRMWARE_LOCKED, || {
            crate::fl!("core-firmware-problem-firmware-locked")
        }),
    ];
    table
        .iter()
        .filter(|(flag, _)| problems.contains(*flag))
        .map(|(_, text)| text())
        .collect()
}

/// What the daemon is doing (`FwupdStatus`), as a label for a job step; `None` for idle and
/// the states that are no step of ours.
pub fn status_label(status: u32) -> Option<String> {
    Some(match status {
        2 => crate::fl!("core-firmware-status-loading"),
        3 => crate::fl!("core-firmware-status-decompressing"),
        4 => crate::fl!("core-firmware-status-restarting"),
        5 => crate::fl!("core-firmware-status-writing"),
        6 => crate::fl!("core-firmware-status-verifying"),
        7 => crate::fl!("core-firmware-status-scheduling"),
        9 => crate::fl!("core-firmware-status-reading"),
        10 => crate::fl!("core-firmware-status-erasing"),
        11 => crate::fl!("core-firmware-status-waiting-auth"),
        12 => crate::fl!("core-firmware-status-busy"),
        14 => crate::fl!("core-firmware-status-waiting-user"),
        _ => return None,
    })
}

/// The text of a request the daemon sends without one, by its appstream id
/// (`org.freedesktop.fwupd.request.do-not-power-off`, ...).
pub fn request_text(appstream_id: &str) -> Option<String> {
    Some(
        match appstream_id.strip_prefix("org.freedesktop.fwupd.request.")? {
            "do-not-power-off" => crate::fl!("core-firmware-request-do-not-power-off"),
            "replug-install" => crate::fl!("core-firmware-request-replug-install"),
            "replug-power" => crate::fl!("core-firmware-request-replug-power"),
            "remove-replug" => crate::fl!("core-firmware-request-remove-replug"),
            "remove-usb-cable" => crate::fl!("core-firmware-request-remove-usb-cable"),
            "insert-usb-cable" => crate::fl!("core-firmware-request-insert-usb-cable"),
            "press-unlock" => crate::fl!("core-firmware-request-press-unlock"),
            "activate" => crate::fl!("core-firmware-request-activate"),
            _ => return None,
        },
    )
}

// ---------------------------------------------------------------------------------------------
// Errors

/// The well-known name of fwupd.
pub const SERVICE: &str = "org.freedesktop.fwupd";
const PATH: &str = "/";
const INTERFACE: &str = "org.freedesktop.fwupd";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const ERROR_PREFIX: &str = "org.freedesktop.fwupd.";

/// How long to wait for the bus to say whether fwupd exists.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

const CANCELLED: &str = "Cancelled";

/// The error name of a failed call without fwupd's prefix: `NothingToDo`, `AuthFailed`, ...
fn error_name(e: &zbus::Error) -> Option<&str> {
    match e {
        zbus::Error::MethodError(name, ..) => name.as_str().strip_prefix(ERROR_PREFIX),
        _ => None,
    }
}

/// The daemon's way to say "no such thing, nothing to do": an empty answer, not a failure.
fn is_nothing(e: &zbus::Error) -> bool {
    matches!(
        error_name(e),
        Some("NothingToDo" | "NotSupported" | "NotFound")
    )
}

/// `GDBus.Error:org.freedesktop.fwupd.Internal: message` → `message`.
fn clean(detail: &str) -> String {
    match detail.strip_prefix("GDBus.Error:") {
        Some(rest) => rest.split_once(": ").map_or(rest, |(_, m)| m).to_owned(),
        None => detail.to_owned(),
    }
}

/// A zbus failure in words for the user.
fn describe(e: &zbus::Error) -> String {
    if matches!(error_name(e), Some("AuthFailed")) {
        return crate::fl!("core-firmware-not-authorized");
    }
    match e {
        zbus::Error::FDO(f)
            if matches!(
                **f,
                fdo::Error::AccessDenied(_) | fdo::Error::InteractiveAuthorizationRequired(_)
            ) =>
        {
            crate::fl!("core-firmware-not-authorized")
        }
        zbus::Error::MethodError(_, Some(detail), _) if !detail.is_empty() => clean(detail),
        zbus::Error::FDO(f) => match &**f {
            fdo::Error::Failed(detail) if !detail.is_empty() => clean(detail),
            other => other.to_string(),
        },
        other => other.to_string(),
    }
}

fn fw(e: zbus::Error) -> Error {
    Error::Firmware(describe(&e))
}

/// An error as the one line a failed job reports.
fn error_text(e: Error) -> String {
    match e {
        Error::Firmware(message) => message,
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Client

/// A connection to the system bus, to talk to fwupd.
#[derive(Clone, Debug)]
pub struct Client {
    conn: Connection,
    /// The daemon instance (its unique bus name) that was sent [`FEATURES`]. The daemon keeps
    /// them per sender and forgets them when it exits, so a new owner needs them again.
    features: Arc<Mutex<Option<String>>>,
}

/// Whether [`FEATURES`] must be sent: nothing was sent yet, or the daemon is no longer the
/// instance that got them.
fn flags_missing(sent_to: Option<&str>, current: Option<&str>) -> bool {
    current.is_none() || sent_to != current
}

async fn with_timeout<T>(limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    or(async { Some(work.await) }, async {
        async_io::Timer::after(limit).await;
        None
    })
    .await
}

async fn proxy(conn: &Connection, interface: &'static str) -> zbus::Result<Proxy<'static>> {
    ProxyBuilder::<Proxy>::new(conn)
        .destination(SERVICE)
        .path(PATH)
        .interface(interface)
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

/// A call that may need the user to authenticate (polkit), so it carries the flag that lets
/// the daemon wait for the prompt. It has no timeout: an installation takes minutes.
async fn call_interactive<B, R>(
    proxy: &Proxy<'_>,
    method: &'static str,
    body: &B,
) -> zbus::Result<R>
where
    B: Serialize + DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    proxy
        .call_with_flags(method, MethodFlags::ALLOW_INTERACTIVE_AUTH, body)
        .await?
        .ok_or_else(|| zbus::Error::Failure(format!("{method} sent no reply")))
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Client {
    /// Connects to the system bus. `None` when fwupd is neither running nor activatable, i.e.
    /// this system has no firmware daemon. Gives up after a few seconds.
    pub fn system() -> Result<Option<Client>> {
        let probe = with_timeout(PROBE_TIMEOUT, async {
            let conn = Connection::system().await?;
            let bus = fdo::DBusProxy::new(&conn).await?;
            let name = zbus::names::BusName::try_from(SERVICE)?;
            let present = bus.name_has_owner(name).await?
                || bus
                    .list_activatable_names()
                    .await?
                    .iter()
                    .any(|n| n.as_str() == SERVICE);
            Ok::<_, zbus::Error>(present.then_some(conn))
        });
        match block_on(probe) {
            Some(found) => Ok(found.map_err(fw)?.map(Client::new)),
            None => Err(Error::Firmware(crate::fl!("core-firmware-timeout"))),
        }
    }

    /// A client over any connection, for tests that serve fwupd themselves.
    pub fn new(conn: Connection) -> Client {
        Client {
            conn,
            features: Arc::new(Mutex::new(None)),
        }
    }

    /// Tells the daemon what this client can show, once per daemon instance.
    async fn ready(&self) {
        let current = self.name_owner().await;
        if !flags_missing(self.features.lock().unwrap().as_deref(), current.as_deref()) {
            return;
        }
        let Ok(p) = proxy(&self.conn, INTERFACE).await else {
            return;
        };
        // An older daemon without the call, or a refusal, just shows less; it is tried again
        // on the next request rather than remembered as done.
        if p.call::<_, _, ()>("SetFeatureFlags", &FEATURES)
            .await
            .is_err()
        {
            return;
        }
        // The call may have activated the daemon, so the owner is read after it.
        *self.features.lock().unwrap() = self.name_owner().await;
    }

    /// Who the daemon is right now: its unique bus name, which changes when it exits and is
    /// activated again. A direct connection has one fixed peer. `None` when nobody owns it.
    async fn name_owner(&self) -> Option<String> {
        if !self.conn.is_bus() {
            return Some(String::new());
        }
        let bus = fdo::DBusProxy::new(&self.conn).await.ok()?;
        let name = zbus::names::BusName::try_from(SERVICE).ok()?;
        bus.get_name_owner(name).await.ok().map(|o| o.to_string())
    }

    async fn daemon_proxy(&self) -> zbus::Result<Proxy<'static>> {
        self.ready().await;
        proxy(&self.conn, INTERFACE).await
    }

    fn block<T>(&self, call: impl Future<Output = zbus::Result<T>>) -> Result<T> {
        block_on(call).map_err(fw)
    }

    /// The dictionaries a `aa{sv}` method returns; an "empty" error answers with none.
    async fn list<B: Serialize + DynamicType>(
        &self,
        method: &'static str,
        body: &B,
    ) -> zbus::Result<Vec<Props>> {
        let p = self.daemon_proxy().await?;
        match p
            .call::<_, _, Vec<HashMap<String, OwnedValue>>>(method, body)
            .await
        {
            Ok(list) => Ok(list.into_iter().map(Props::new).collect()),
            Err(e) if is_nothing(&e) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// The daemon's version, machine, battery and trust.
    pub fn daemon(&self) -> Result<Daemon> {
        self.block(async {
            self.ready().await;
            let p = proxy(&self.conn, PROPERTIES).await?;
            let all: HashMap<String, OwnedValue> = p.call("GetAll", &INTERFACE).await?;
            Ok(Daemon::from_props(&Props::new(all)))
        })
    }

    /// Every device fwupd knows, updatable or not.
    pub fn devices(&self) -> Result<Vec<Device>> {
        let list = self.block(self.list("GetDevices", &()))?;
        Ok(list.iter().map(Device::from_props).collect())
    }

    /// The releases of a device that the loaded metadata lists, newest first.
    pub fn releases(&self, device_id: &str) -> Result<Vec<Release>> {
        let list = self.block(self.list("GetReleases", &device_id))?;
        Ok(list.iter().map(Release::from_props).collect())
    }

    /// The releases newer than the installed firmware, newest first.
    pub fn upgrades(&self, device_id: &str) -> Result<Vec<Release>> {
        let list = self.block(self.list("GetUpgrades", &device_id))?;
        Ok(list.iter().map(Release::from_props).collect())
    }

    /// The releases older than the installed firmware, newest first.
    pub fn downgrades(&self, device_id: &str) -> Result<Vec<Release>> {
        let list = self.block(self.list("GetDowngrades", &device_id))?;
        Ok(list.iter().map(Release::from_props).collect())
    }

    pub fn remotes(&self) -> Result<Vec<Remote>> {
        let list = self.block(self.list("GetRemotes", &()))?;
        Ok(list.iter().map(Remote::from_props).collect())
    }

    /// The updates fwupd has applied, with their outcome.
    pub fn history(&self) -> Result<Vec<HistoryEntry>> {
        let list = self.block(self.list("GetHistory", &()))?;
        Ok(list.iter().map(HistoryEntry::from_props).collect())
    }

    /// The outcome of the last update of a device; `None` when there is none.
    pub fn results(&self, device_id: &str) -> Result<Option<Device>> {
        self.block(async {
            let p = self.daemon_proxy().await?;
            match p
                .call::<_, _, HashMap<String, OwnedValue>>("GetResults", &device_id)
                .await
            {
                Ok(dict) => Ok(Some(Device::from_props(&Props::new(dict)))),
                Err(e) if is_nothing(&e) => Ok(None),
                Err(e) => Err(e),
            }
        })
    }

    /// The host security (HSI) attributes and the id that sums them up. Empty on a system
    /// whose firmware does not report them.
    pub fn host_security(&self) -> Result<HostSecurity> {
        let attrs = self.block(self.list("GetHostSecurityAttrs", &()))?;
        let id = self.block(async {
            let p = self.daemon_proxy().await?;
            p.get_property::<String>("HostSecurityId").await
        });
        Ok(HostSecurity {
            // A daemon without HSI has no such property.
            id: id.unwrap_or_default(),
            attrs: attrs.iter().map(SecurityAttr::from_props).collect(),
        })
    }

    /// The latest `limit` changes of the host security attributes, newest first.
    pub fn security_events(&self, limit: u32) -> Result<Vec<SecurityAttr>> {
        let list = self.block(self.list("GetHostSecurityEvents", &limit))?;
        Ok(list.iter().map(SecurityAttr::from_props).collect())
    }

    /// What the daemon makes of a `.cab` file: the devices it applies to and its releases,
    /// for installing from a file. Errors when the file is no firmware archive.
    pub fn details(&self, file: &Path) -> Result<Vec<(Device, Vec<Release>)>> {
        let file = File::open(file)?;
        let list = self.block(self.list("GetDetails", &Fd::from(&file)))?;
        Ok(list
            .iter()
            // A component for hardware that is not here comes back without a device.
            .filter(|p| !p.string("DeviceId").is_empty())
            .map(|p| {
                let releases = p.dicts("Release").iter().map(Release::from_props).collect();
                (Device::from_props(p), releases)
            })
            .collect())
    }

    /// Downloads the metadata of `remote` with its signature and hands both to the daemon
    /// (`UpdateMetadata`). Skipped, with `false`, when the cache is younger than the remote's
    /// refresh interval, unless `force`; also for a remote that is not downloaded.
    pub fn refresh_metadata(&self, remote: &Remote, force: bool) -> Result<bool> {
        self.refresh_remote(remote, force, &AtomicBool::new(false), || true)
    }

    /// [`Client::refresh_metadata`] for every enabled download remote; returns how many were
    /// refreshed. Tries them all and returns the first failure.
    pub fn refresh_all(&self, force: bool) -> Result<u32> {
        self.refresh_remotes(force, &AtomicBool::new(false))
    }

    fn refresh_remotes(&self, force: bool, cancelled: &AtomicBool) -> Result<u32> {
        let mut refreshed = 0;
        let mut first_error = None;
        for remote in self.remotes()? {
            if !remote.enabled || !remote.is_download() {
                continue;
            }
            if cancelled.load(Ordering::SeqCst) {
                break;
            }
            match self.refresh_remote(&remote, force, cancelled, || true) {
                Ok(true) => refreshed += 1,
                Ok(false) => {}
                Err(e) => {
                    log::warn!("refreshing firmware remote {}: {e}", remote.id);
                    first_error.get_or_insert(e);
                }
            }
        }
        first_error.map_or(Ok(refreshed), Err)
    }

    fn refresh_remote(
        &self,
        remote: &Remote,
        force: bool,
        cancelled: &AtomicBool,
        commit: impl FnOnce() -> bool,
    ) -> Result<bool> {
        if !remote.is_download() || (!force && !remote.is_stale(now())) {
            return Ok(false);
        }
        // Private to this call: a concurrent refresh of the same remote must not share it.
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = cache_dir().join("fwupd").join(format!(
            "{}-{}-{}",
            sanitize(&remote.id),
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let data = dir.join(file_name(&remote.metadata_uri, "metadata"));
        let sig = dir.join(file_name(&remote.metadata_uri_sig, "metadata.jcat"));
        let result = (|| -> Result<bool> {
            // The signature first: when it is the one the daemon already has, the metadata is
            // unchanged and the daemon would refuse it as not newer, so stop here as libfwupd
            // does.
            if !download(
                &remote.metadata_uri_sig,
                &sig,
                cancelled,
                METADATA_LIMIT,
                None,
                |_, _| {},
            )? {
                return Ok(false);
            }
            if !remote.checksum_sig.is_empty() && sha256_file(&sig)? == remote.checksum_sig {
                log::debug!("firmware remote {}: metadata unchanged", remote.id);
                return Ok(false);
            }
            if !download(
                &remote.metadata_uri,
                &data,
                cancelled,
                METADATA_LIMIT,
                None,
                |_, _| {},
            )? {
                return Ok(false);
            }
            if !commit() {
                return Ok(false);
            }
            let (data, sig) = (File::open(&data)?, File::open(&sig)?);
            self.block(async {
                let p = self.daemon_proxy().await?;
                call_interactive::<_, ()>(
                    &p,
                    "UpdateMetadata",
                    &(remote.id.as_str(), Fd::from(&data), Fd::from(&sig)),
                )
                .await
            })?;
            Ok(true)
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    /// `ModifyRemote(id, "Enabled", ...)`.
    fn set_remote_enabled(&self, remote_id: &str, enabled: bool) -> zbus::Result<()> {
        block_on(async {
            let p = self.daemon_proxy().await?;
            call_interactive(
                &p,
                "ModifyRemote",
                &(remote_id, "Enabled", if enabled { "true" } else { "false" }),
            )
            .await
        })
    }

    /// Subscribes to the signals that say the devices, their updates or the metadata changed
    /// (`Changed`, `DeviceAdded`, `DeviceRemoved`, `DeviceChanged`). Unlike a job's signals
    /// they are matched without a sender, so the daemon may exit when idle and be activated
    /// again without the subscription going stale.
    pub fn watch(&self) -> Result<Watch> {
        let stream = self.block(async {
            let rule = MatchRule::builder()
                .msg_type(Type::Signal)
                .path(PATH)
                .interface(INTERFACE)
                .build()?;
            MessageStream::for_match_rule(rule, &self.conn, None).await
        })?;
        Ok(Watch { stream })
    }

    /// The daemon's signals: property changes and device requests.
    async fn signals(&self) -> zbus::Result<MessageStream> {
        let mut rule = MatchRule::builder().msg_type(Type::Signal).path(PATH);
        if self.conn.is_bus() {
            // Signals carry the sender's unique name: wake the daemon (it is activated on
            // demand) and match that, so no other process can feed us progress.
            let p = proxy(&self.conn, PROPERTIES).await?;
            let _: OwnedValue = p.call("Get", &(INTERFACE, "DaemonVersion")).await?;
            let bus = fdo::DBusProxy::new(&self.conn).await?;
            let owner = bus
                .get_name_owner(zbus::names::BusName::try_from(SERVICE)?)
                .await?;
            rule = rule.sender(owner.to_string());
        }
        MessageStream::for_match_rule(rule.build()?, &self.conn, None).await
    }
}

/// A subscription to the daemon's change signals; see [`Client::watch`].
pub struct Watch {
    stream: MessageStream,
}

impl Watch {
    /// Blocks until the daemon reports a change; `false` when the subscription ended (the
    /// bus connection is gone).
    pub fn changed(&mut self) -> bool {
        block_on(async {
            while let Some(message) = self.stream.next().await {
                let Ok(message) = message else { continue };
                let header = message.header();
                if matches!(
                    header.member().map(|m| m.as_str()),
                    Some("Changed" | "DeviceAdded" | "DeviceRemoved" | "DeviceChanged")
                ) {
                    return true;
                }
            }
            false
        })
    }
}

/// The lowercase hex SHA-256 of a (small) file.
fn sha256_file(path: &Path) -> Result<String> {
    use sha2::Digest;
    Ok(crate::hex(&sha2::Sha256::digest(std::fs::read(path)?)))
}

/// A file name for a cached download: the last component of the URL's path, or `fallback`.
fn file_name(url: &str, fallback: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or_default();
    match sanitize(name) {
        n if n.is_empty() => fallback.to_owned(),
        n => n,
    }
}

/// Keeps the characters safe in a file name.
fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_start_matches('.')
        .to_owned()
}

// ---------------------------------------------------------------------------------------------
// Downloads

fn download_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        // A stalled stream must fail instead of blocking the worker thread for good.
        .timeout_per_read(Some(Duration::from_secs(30)))
        .user_agent(concat!("emporio/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// The most a remote's metadata file may weigh.
const METADATA_LIMIT: u64 = 256 << 20;
/// The most a payload without a stated size may weigh.
const PAYLOAD_LIMIT: u64 = 4 << 30;

/// The most a release payload of the stated `size` may weigh: a little slack over it.
fn payload_limit(size: u64) -> u64 {
    if size == 0 {
        PAYLOAD_LIMIT
    } else {
        size.saturating_add(size / 10).saturating_add(1 << 20)
    }
}

/// The digest to check a download against: the strongest the release lists.
struct Check {
    state: CheckState,
    expected: String,
}

enum CheckState {
    Sha1(sha1::Sha1),
    Sha256(sha2::Sha256),
    Sha512(sha2::Sha512),
}

impl Check {
    fn for_checksums(checksums: &[String]) -> Option<Check> {
        use sha2::Digest;
        let (hash, expected) = checksums
            .iter()
            .filter_map(|c| parse_checksum(c))
            .max_by_key(|(hash, _)| *hash)?;
        let state = match hash {
            Hash::Sha1 => CheckState::Sha1(sha1::Sha1::new()),
            Hash::Sha256 => CheckState::Sha256(sha2::Sha256::new()),
            Hash::Sha512 => CheckState::Sha512(sha2::Sha512::new()),
        };
        Some(Check { state, expected })
    }

    fn update(&mut self, data: &[u8]) {
        use sha2::Digest;
        match &mut self.state {
            CheckState::Sha1(h) => h.update(data),
            CheckState::Sha256(h) => h.update(data),
            CheckState::Sha512(h) => h.update(data),
        }
    }

    fn matches(self) -> bool {
        use sha2::Digest;
        let actual = match self.state {
            CheckState::Sha1(h) => crate::hex(&h.finalize()),
            CheckState::Sha256(h) => crate::hex(&h.finalize()),
            CheckState::Sha512(h) => crate::hex(&h.finalize()),
        };
        actual == self.expected
    }
}

/// Downloads `url` to `dest` (through `<dest>.part`), feeding `check` and calling
/// `progress(received, total)`; more than `limit` bytes is an error. Returns `false` when `cancelled` turned true: nothing is left
/// behind then.
fn download(
    url: &str,
    dest: &Path,
    cancelled: &AtomicBool,
    limit: u64,
    mut check: Option<&mut Check>,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<bool> {
    if cancelled.load(Ordering::SeqCst) {
        return Ok(false);
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = dest.with_extension("part");
    let result = (|| -> Result<bool> {
        let response = download_agent().get(url).call().map_err(http_error)?;
        let total = response.body().content_length();
        if total.is_some_and(|t| t > limit) {
            return Err(Error::Firmware(crate::fl!("core-firmware-too-large")));
        }
        let mut body = response.into_body();
        let mut reader = body.as_reader();
        let mut out = File::create(&partial)?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut received = 0u64;
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Ok(false);
            }
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            if let Some(check) = check.as_deref_mut() {
                check.update(&buf[..n]);
            }
            received += n as u64;
            if received > limit {
                return Err(Error::Firmware(crate::fl!("core-firmware-too-large")));
            }
            progress(received, total);
        }
        out.flush()?;
        std::fs::rename(&partial, dest)?;
        Ok(true)
    })();
    if !matches!(result, Ok(true)) {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

// ---------------------------------------------------------------------------------------------
// Jobs

/// Runs a firmware operation to the end, reporting on `events`. `cancelled` is polled to stop
/// before the work starts; `commit` is called right before the daemon is asked to change a
/// device, and says `false` when the job was cancelled first. After it returned `true` the job
/// can no longer be cancelled: fwupd cannot stop a write.
pub(crate) fn run(
    client: &Client,
    op: &Op,
    events: &Sender<Event>,
    cancelled: &AtomicBool,
    commit: &dyn Fn() -> bool,
) -> std::result::Result<(), String> {
    let say = |event: Event| {
        // Nobody listening anymore does not stop the job: it runs on in the daemon.
        let _ = events.send(event);
    };
    let step = |label: String| {
        say(Event::Step {
            index: 1,
            total: 1,
            label,
        })
    };
    // A job cancelled before its first call does nothing.
    let guard = || -> std::result::Result<(), String> {
        if cancelled.load(Ordering::SeqCst) {
            Err(CANCELLED.to_string())
        } else {
            Ok(())
        }
    };
    let on_device = |method: &'static str, device_id: &str| -> std::result::Result<(), String> {
        block_on(async {
            let p = client.daemon_proxy().await?;
            call_interactive::<_, ()>(&p, method, &device_id).await
        })
        .map_err(|e| describe(&e))
    };
    match op {
        Op::FirmwareInstall {
            device_id,
            release,
            file,
            allow_older,
            allow_reinstall,
            ..
        } => install(
            client,
            events,
            cancelled,
            commit,
            device_id,
            release.as_ref(),
            file.as_deref(),
            *allow_older,
            *allow_reinstall,
        ),
        Op::FirmwareVerify { device_id, store } => {
            step(crate::fl!("core-firmware-verifying"));
            guard()?;
            let method = if *store { "VerifyUpdate" } else { "Verify" };
            block_on(call_watching(
                client,
                events,
                1,
                commit,
                method,
                &device_id.as_str(),
            ))
        }
        Op::FirmwareActivate { device_id } => {
            step(crate::fl!("core-firmware-activating"));
            guard()?;
            block_on(call_watching(
                client,
                events,
                1,
                commit,
                "Activate",
                &device_id.as_str(),
            ))
        }
        Op::FirmwareUnlock { device_id } => {
            step(crate::fl!("core-firmware-unlocking"));
            guard()?;
            if !commit() {
                return Err(CANCELLED.to_string());
            }
            on_device("Unlock", device_id)
        }
        Op::FirmwareClearResults { device_id } => {
            step(crate::fl!("core-firmware-clearing"));
            guard()?;
            on_device("ClearResults", device_id)
        }
        Op::FirmwareRemoteEnable { remote_id, enabled } => {
            step(crate::fl!("core-firmware-remote"));
            guard()?;
            client
                .set_remote_enabled(remote_id, *enabled)
                .map_err(|e| describe(&e))
        }
        Op::FirmwareRefresh { force } => {
            step(crate::fl!("core-firmware-refreshing"));
            guard()?;
            let refreshed = client
                .refresh_remotes(*force, cancelled)
                .map_err(error_text)?;
            guard()?;
            say(Event::Log(crate::fl!(
                "core-firmware-refreshed",
                count = refreshed
            )));
            Ok(())
        }
        _ => unreachable!("only firmware operations are run through fwupd"),
    }
}

/// Calls `method` on the daemon, which changes a device and takes a while, forwarding what the
/// daemon reports meanwhile: its status as steps (`index` of `index`), its percentage as
/// progress, and the requests it makes of the user. `commit` runs after the signals are
/// subscribed to and right before the call.
async fn call_watching<B: Serialize + DynamicType>(
    client: &Client,
    events: &Sender<Event>,
    total: u32,
    commit: &dyn Fn() -> bool,
    method: &'static str,
    body: &B,
) -> std::result::Result<(), String> {
    enum Tick {
        Done(zbus::Result<()>),
        Signal(Option<zbus::Result<zbus::Message>>),
    }
    let p = client.daemon_proxy().await.map_err(|e| describe(&e))?;
    // Subscribe before the call: the daemon starts reporting as soon as it has the request.
    let mut signals = client.signals().await.map_err(|e| describe(&e))?;
    if !commit() {
        return Err(CANCELLED.to_string());
    }
    let mut call = Box::pin(call_interactive::<_, ()>(&p, method, body));
    loop {
        let tick = or(async { Tick::Done(call.as_mut().await) }, async {
            Tick::Signal(signals.next().await)
        })
        .await;
        match tick {
            Tick::Done(result) => {
                // What the daemon said before its reply may still be queued, such as what
                // to do with the device after the update.
                while let Some(Some(message)) = poll_once(signals.next()).await {
                    if let Ok(message) = message {
                        forward(&message, events, total);
                    }
                }
                return result.map_err(|e| describe(&e));
            }
            Tick::Signal(None) => return Err(crate::fl!("core-firmware-lost")),
            Tick::Signal(Some(Ok(message))) => forward(&message, events, total),
            Tick::Signal(Some(Err(_))) => {}
        }
    }
}

/// `FwupdRequestKind` of something to do once the update is over.
const REQUEST_POST: u32 = 1;

/// One signal of the daemon as events.
fn forward(message: &zbus::Message, events: &Sender<Event>, total: u32) {
    let header = message.header();
    let (Some(interface), Some(member)) = (header.interface(), header.member()) else {
        return;
    };
    match (interface.as_str(), member.as_str()) {
        (PROPERTIES, "PropertiesChanged") => {
            let Ok((interface, changed, _)) =
                message
                    .body()
                    .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
            else {
                return;
            };
            if interface != INTERFACE {
                return;
            }
            let changed = Props::new(changed);
            if changed.has("Status")
                && let Some(label) = status_label(changed.u32("Status"))
            {
                let _ = events.send(Event::Step {
                    index: total,
                    total,
                    label,
                });
            }
            if changed.has("Percentage") {
                let _ = events.send(Event::Progress {
                    percent: changed.number("Percentage").min(100) as u8,
                    speed: None,
                });
            }
        }
        (INTERFACE, "DeviceRequest") => {
            let Ok(dict) = message.body().deserialize::<HashMap<String, OwnedValue>>() else {
                return;
            };
            let request = Props::new(dict);
            let id = request.string("AppstreamId");
            let message = request
                .opt_string("UpdateMessage")
                .or_else(|| request_text(&id))
                .unwrap_or_default();
            let _ = events.send(Event::Request {
                id,
                message,
                image: request.opt_string("UpdateImage"),
                after: request.u32("Kind") == REQUEST_POST,
            });
        }
        _ => {}
    }
}

/// Refuses an update the machine's power cannot carry through.
fn check_power(client: &Client, device_id: &str) -> std::result::Result<(), String> {
    let devices = client.devices().map_err(error_text)?;
    let Some(device) = devices.iter().find(|d| d.id == device_id) else {
        // A wildcard or a device that just went away: the daemon decides.
        return Ok(());
    };
    if device.flags.requires_ac() {
        let daemon = client.daemon().map_err(error_text)?;
        if daemon.battery_low() {
            return Err(crate::fl!(
                "core-firmware-battery-low",
                level = daemon.battery_level,
                threshold = daemon.battery_threshold
            ));
        }
    }
    if device.battery_low() {
        return Err(crate::fl!(
            "core-firmware-device-battery-low",
            level = device.battery_level,
            threshold = device.battery_threshold
        ));
    }
    Ok(())
}

/// Where the firmware to install comes from.
enum Source {
    /// A file already on disk, not ours to delete.
    Local(PathBuf),
    /// A release payload to download.
    Download { url: String },
}

fn source(
    release: Option<&FirmwareRelease>,
    file: Option<&Path>,
) -> std::result::Result<Source, String> {
    if let Some(file) = file {
        return Ok(Source::Local(file.to_path_buf()));
    }
    let release = release.ok_or_else(|| crate::fl!("core-firmware-no-source"))?;
    let web = |l: &&String| l.starts_with("https://") || l.starts_with("http://");
    let location = release
        .locations
        .iter()
        .find(web)
        .or_else(|| release.locations.first())
        .ok_or_else(|| crate::fl!("core-firmware-no-source"))?;
    if web(&location) {
        return Ok(Source::Download {
            url: location.clone(),
        });
    }
    // A directory remote keeps its payloads on disk.
    let path = location.strip_prefix("file://").unwrap_or(location);
    if path.starts_with('/') {
        Ok(Source::Local(PathBuf::from(path)))
    } else {
        Err(crate::fl!("core-firmware-no-source"))
    }
}

#[allow(clippy::too_many_arguments)]
fn install(
    client: &Client,
    events: &Sender<Event>,
    cancelled: &AtomicBool,
    commit: &dyn Fn() -> bool,
    device_id: &str,
    release: Option<&FirmwareRelease>,
    file: Option<&Path>,
    allow_older: bool,
    allow_reinstall: bool,
) -> std::result::Result<(), String> {
    let say = |event: Event| {
        let _ = events.send(event);
    };
    if cancelled.load(Ordering::SeqCst) {
        return Err(CANCELLED.to_string());
    }
    let source = source(release, file)?;
    check_power(client, device_id)?;
    let total = if matches!(source, Source::Download { .. }) {
        2
    } else {
        1
    };
    let mut downloaded = None;
    let path = match &source {
        Source::Local(path) => path.clone(),
        Source::Download { url } => {
            // A payload nobody can verify is not installed.
            let Some(mut check) = release.and_then(|r| Check::for_checksums(&r.checksums)) else {
                return Err(crate::fl!("core-firmware-checksum-missing"));
            };
            say(Event::Step {
                index: 1,
                total,
                label: crate::fl!("core-firmware-downloading"),
            });
            let dest = cache_dir().join("firmware").join(format!(
                "{:016x}-{}",
                fnv1a(url),
                file_name(url, "firmware.cab")
            ));
            let limit = payload_limit(release.map_or(0, |r| r.size));
            let mut last = None;
            let finished = download(
                url,
                &dest,
                cancelled,
                limit,
                Some(&mut check),
                |received, length| {
                    if let Some(length) = length.filter(|l| *l > 0) {
                        let percent = (received.saturating_mul(100) / length).min(100) as u8;
                        if last != Some(percent) {
                            last = Some(percent);
                            say(Event::Progress {
                                percent,
                                speed: None,
                            });
                        }
                    }
                },
            )
            .map_err(error_text)?;
            if !finished {
                return Err(CANCELLED.to_string());
            }
            downloaded = Some(dest.clone());
            if !check.matches() {
                let _ = std::fs::remove_file(&dest);
                return Err(crate::fl!("core-firmware-checksum-mismatch"));
            }
            dest
        }
    };
    say(Event::Step {
        index: total,
        total,
        label: crate::fl!("core-firmware-installing"),
    });
    let result = File::open(&path)
        .map_err(|e| e.to_string())
        .and_then(|file| {
            let mut options: HashMap<&str, Value<'_>> = HashMap::new();
            options.insert("reason", Value::from("user-action"));
            if allow_older {
                options.insert("allow-older", Value::from(true));
            }
            if allow_reinstall {
                options.insert("allow-reinstall", Value::from(true));
            }
            block_on(call_watching(
                client,
                events,
                total,
                commit,
                "Install",
                &(device_id, Fd::from(&file), &options),
            ))
        });
    if let Some(downloaded) = downloaded {
        let _ = std::fs::remove_file(downloaded);
    }
    result
}

// ---------------------------------------------------------------------------------------------
// Tests

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Mutex;
    use std::sync::atomic::AtomicU32;
    use std::sync::mpsc::{Receiver, TryRecvError, channel};
    use std::thread;

    use sha2::Digest;
    use zbus::connection::Builder;

    use super::*;
    use crate::transaction::{self, Running};

    // -----------------------------------------------------------------------------------------
    // Parsing, with the keys and types fwupd 2.1 sends

    fn v(value: impl Into<Value<'static>>) -> OwnedValue {
        OwnedValue::try_from(value.into()).unwrap()
    }

    fn strs(items: &[&str]) -> OwnedValue {
        v(items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
    }

    fn dict(entries: Vec<(&str, OwnedValue)>) -> HashMap<String, OwnedValue> {
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect()
    }

    fn props(entries: Vec<(&str, OwnedValue)>) -> Props {
        Props::new(dict(entries))
    }

    fn release_dict(version: &str, location: &str, checksum: &str) -> HashMap<String, OwnedValue> {
        dict(vec![
            ("AppstreamId", v("com.dell.uefi9e15a399.firmware")),
            ("RemoteId", v("lvfs")),
            ("Name", v("System Firmware")),
            ("Version", v(version.to_owned())),
            ("Summary", v("Fixes the suspend bug")),
            ("Description", v("<p>Fixes:</p><ul><li>suspend</li></ul>")),
            ("Vendor", v("Dell Inc.")),
            ("License", v("LicenseRef-proprietary")),
            ("Size", v(16_777_216u64)),
            ("Created", v(1_796_000_000u64)),
            ("Locations", strs(&[location])),
            ("Checksum", v(checksum.to_owned())),
            (
                "TrustFlags",
                v((ReleaseFlags::TRUSTED_PAYLOAD
                    | ReleaseFlags::TRUSTED_METADATA
                    | ReleaseFlags::IS_UPGRADE)
                    .bits()),
            ),
            ("Urgency", v(2u32)),
            ("InstallDuration", v(120u32)),
            ("Issues", strs(&["CVE-2026-1234"])),
            ("Homepage", v("https://www.dell.com")),
            ("SomethingNew", v("ignored")),
        ])
    }

    /// The System Firmware device of a Dell laptop, as `GetDevices` answers.
    fn system_firmware() -> HashMap<String, OwnedValue> {
        dict(vec![
            ("DeviceId", v("9e15a3990c8ca81f180eef4d731b9aaee5b6ec6c")),
            ("Guid", strs(&["8090f0af-74b9-4137-b238-a4e40c686a38"])),
            ("Icon", strs(&["computer"])),
            ("Name", v("System Firmware")),
            ("Vendor", v("Dell Inc.")),
            ("VendorId", v("DMI:Dell Inc.")),
            ("Flags", v(35_184_942_514_443u64)),
            ("RequestFlags", v(1u64)),
            ("Created", v(1_796_912_650u64)),
            (
                "Summary",
                v("UEFI System Resource Table device (updated via NVRAM)"),
            ),
            ("Plugin", v("uefi_capsule")),
            ("Protocol", v("org.uefi.capsule|org.other")),
            ("Version", v("73984")),
            ("VersionLowest", v("73728")),
            ("VersionFormat", v(12u32)),
            ("InstallDuration", v(30u32)),
            ("UpdateState", v(3u32)),
            ("UpdateError", v("The capsule was rejected")),
            (
                "Checksum",
                v("ab841aa3738c3db11ceb41a99c5e86789ecde68dcfa20932b7cfa0ef67823c27"),
            ),
            ("Wat", v(7u8)),
        ])
    }

    #[test]
    fn a_device_is_read_from_the_daemons_dictionary() {
        let device = Device::from_props(&Props::new(system_firmware()));
        assert_eq!(device.id, "9e15a3990c8ca81f180eef4d731b9aaee5b6ec6c");
        assert_eq!(device.name, "System Firmware");
        assert_eq!(device.vendor_ids, ["DMI:Dell Inc."]);
        assert_eq!(device.protocols, ["org.uefi.capsule", "org.other"]);
        assert_eq!(device.guids, ["8090f0af-74b9-4137-b238-a4e40c686a38"]);
        assert_eq!(device.icons, ["computer"]);
        assert_eq!(device.version, "73984");
        assert_eq!(device.version_format, VersionFormat::Hex);
        assert_eq!(device.update_state, UpdateState::Failed);
        assert_eq!(device.update_error, "The capsule was rejected");
        assert_eq!(device.install_duration, 30);
        assert_eq!(device.created, 1_796_912_650);
        // 35184942514443 = internal, updatable, requires AC, needs a reboot, can verify, usable
        // during the update, affects the disk encryption.
        let flags = device.flags;
        assert!(flags.updatable() && flags.requires_ac() && flags.needs_reboot());
        assert!(flags.internal() && flags.can_verify() && flags.affects_fde());
        assert!(!flags.locked() && !flags.needs_shutdown() && !flags.needs_activation());
        // No BatteryLevel: not known, not low.
        assert_eq!(device.battery_level, BATTERY_UNKNOWN);
        assert!(!device.battery_low());
        assert!(!device.is_child());
    }

    #[test]
    fn missing_keys_give_defaults() {
        let device = Device::from_props(&props(vec![]));
        assert_eq!(
            device,
            Device {
                battery_level: BATTERY_UNKNOWN,
                ..Device::default()
            }
        );
        assert_eq!(Release::from_props(&props(vec![])), Release::default());
        assert_eq!(
            Daemon::from_props(&props(vec![])),
            Daemon {
                only_trusted: true,
                ..Daemon::default()
            }
        );
        // A key of another type is as good as missing.
        assert_eq!(Device::from_props(&props(vec![("Name", v(5u32))])).name, "");
    }

    #[test]
    fn a_device_battery_below_its_threshold_is_low() {
        let device = |level: u32, threshold: u32| {
            Device::from_props(&props(vec![
                ("BatteryLevel", v(level)),
                ("BatteryThreshold", v(threshold)),
            ]))
        };
        assert!(device(5, 10).battery_low());
        assert!(!device(10, 10).battery_low());
        assert!(!device(100, 10).battery_low());
        assert!(!device(BATTERY_UNKNOWN, 10).battery_low());
    }

    #[test]
    fn a_release_is_read_with_its_flags() {
        let release = Release::from_props(&Props::new(release_dict(
            "75.0",
            "https://fwupd.org/downloads/abc-System_Firmware.cab",
            "2a8c5c2d1ec0a8b4b2cd0ad1d0e9e0b8c9e1b9a0,\
             ab841aa3738c3db11ceb41a99c5e86789ecde68dcfa20932b7cfa0ef67823c27",
        )));
        assert_eq!(release.version, "75.0");
        assert_eq!(release.remote_id, "lvfs");
        assert_eq!(release.size, 16_777_216);
        assert_eq!(
            release.locations,
            ["https://fwupd.org/downloads/abc-System_Firmware.cab"]
        );
        assert_eq!(release.issues, ["CVE-2026-1234"]);
        assert_eq!(release.urgency, Urgency::Medium);
        assert_eq!(release.install_duration, 120);
        assert!(release.flags.trusted() && release.flags.is_upgrade());
        assert!(!release.flags.is_downgrade() && !release.flags.blocked());
        let job = release.to_firmware_release();
        assert_eq!(job.locations, release.locations);
        // One string for every digest: each must be usable on its own.
        assert_eq!(
            job.checksums,
            [
                "2a8c5c2d1ec0a8b4b2cd0ad1d0e9e0b8c9e1b9a0",
                "ab841aa3738c3db11ceb41a99c5e86789ecde68dcfa20932b7cfa0ef67823c27"
            ]
        );
        assert_eq!(job.version, "75.0");
    }

    #[test]
    fn a_device_of_the_history_carries_its_releases() {
        let mut entry = system_firmware();
        entry.insert(
            "Release".into(),
            v(vec![release_dict("75.0", "https://x/y.cab", "ab")]),
        );
        let entry = HistoryEntry::from_props(&Props::new(entry));
        assert_eq!(entry.device.name, "System Firmware");
        assert_eq!(entry.releases.len(), 1);
        assert_eq!(entry.releases[0].version, "75.0");
        assert_eq!(entry.releases[0].license, "LicenseRef-proprietary");
    }

    /// `lvfs`, as `GetRemotes` answers on a machine that never refreshed it.
    fn lvfs() -> HashMap<String, OwnedValue> {
        dict(vec![
            ("RemoteId", v("lvfs")),
            ("Flags", v(1u64)),
            ("Title", v("Linux Vendor Firmware Service")),
            ("Uri", v("https://cdn.fwupd.org/downloads/firmware.xml.zst")),
            ("ReportUri", v("https://fwupd.org/lvfs/firmware/report")),
            ("Type", v(1u32)),
            ("ModificationTime", v(u64::MAX)),
            ("RefreshInterval", v(86_400u64)),
            ("Priority", v(0i32)),
            ("Enabled", v(true)),
            (
                "FilenameCache",
                v("/var/lib/fwupd/metadata/lvfs/firmware.xml.zst"),
            ),
        ])
    }

    #[test]
    fn a_remote_derives_its_signature_and_staleness() {
        let remote = Remote::from_props(&Props::new(lvfs()));
        assert_eq!(remote.id, "lvfs");
        assert_eq!(remote.kind, RemoteKind::Download);
        assert!(remote.enabled && remote.is_download());
        assert_eq!(
            remote.metadata_uri_sig,
            "https://cdn.fwupd.org/downloads/firmware.xml.zst.jcat"
        );
        // u64::MAX means never refreshed.
        assert_eq!(remote.mtime, None);
        assert!(remote.is_stale(1_800_000_000));

        let fresh = Remote {
            mtime: Some(1_800_000_000),
            ..remote.clone()
        };
        assert!(!fresh.is_stale(1_800_000_000 + 86_399));
        assert!(fresh.is_stale(1_800_000_000 + 86_400));
        // A remote with no interval is refreshed whenever asked.
        let no_interval = Remote {
            refresh_interval: 0,
            ..fresh
        };
        assert!(no_interval.is_stale(1_800_000_001));
    }

    #[test]
    fn a_local_remote_is_not_downloaded() {
        let remote = Remote::from_props(&props(vec![
            ("RemoteId", v("vendor-directory")),
            ("Type", v(3u32)),
            ("Flags", v(1u64)),
        ]));
        assert_eq!(remote.kind, RemoteKind::Directory);
        // Enabled comes from the flags when the key is missing.
        assert!(remote.enabled);
        assert!(!remote.is_download());
    }

    #[test]
    fn a_security_attribute_is_read() {
        let attr = SecurityAttr::from_props(&props(vec![
            ("AppstreamId", v("org.fwupd.hsi.Cet.Active")),
            ("Name", v("CET OS Support")),
            ("Summary", v("Control-flow Enforcement Technology")),
            ("Plugin", v("cpu")),
            ("Flags", v(1025u64)),
            ("HsiResult", v(13u32)),
            ("HsiResultSuccess", v(13u32)),
            ("HsiLevel", v(3u32)),
            ("Guid", strs(&["c3f97ae6-7da2-54cc-ad26-3225f9517203"])),
        ]));
        assert_eq!(attr.appstream_id, "org.fwupd.hsi.Cet.Active");
        // Without a Title, the name serves.
        assert_eq!(attr.title, "CET OS Support");
        assert!(attr.passed() && attr.flags.runtime_issue());
        assert_eq!(attr.result, HsiResult::Supported);
        assert!(attr.result.is_good());
        assert_eq!(attr.result_success, attr.result);
        assert_eq!(attr.level, HsiLevel::Theoretical);
    }

    #[test]
    fn the_flags_match_fwupds_numbering() {
        assert_eq!(DeviceFlags::UPDATABLE.bits(), 1 << 1);
        assert_eq!(DeviceFlags::REQUIRE_AC.bits(), 1 << 3);
        assert_eq!(DeviceFlags::NEEDS_REBOOT.bits(), 1 << 8);
        assert_eq!(DeviceFlags::NEEDS_ACTIVATION.bits(), 1 << 20);
        assert_eq!(DeviceFlags::AFFECTS_FDE.bits(), 1 << 45);
        assert_eq!(ReleaseFlags::TRUSTED_METADATA.bits(), 1 << 1);
        assert_eq!(SecurityAttrFlags::RUNTIME_ISSUE.bits(), 1 << 10);
        assert_eq!(RemoteFlags::ENABLED.bits(), 1);
        let flags = DeviceFlags::UPDATABLE | DeviceFlags::NEEDS_REBOOT;
        assert!(flags.contains(DeviceFlags::UPDATABLE));
        assert!(!flags.contains(DeviceFlags::UPDATABLE | DeviceFlags::LOCKED));
        assert!(flags.intersects(DeviceFlags::UPDATABLE | DeviceFlags::LOCKED));
        assert_eq!(flags.names(), ["updatable", "needs-reboot"]);
    }

    #[test]
    fn the_host_security_id_is_parsed() {
        assert_eq!(
            hsi_summary("HSI:1! (v2.1.10)"),
            Some(HsiSummary {
                level: 1,
                runtime_issue: true,
                fwupd_version: Some("2.1.10".into()),
                ..HsiSummary::default()
            })
        );
        assert_eq!(
            hsi_summary("HSI:3+* (v2.0.0)"),
            Some(HsiSummary {
                level: 3,
                runtime_updates: true,
                runtime_attestation: true,
                fwupd_version: Some("2.0.0".into()),
                ..HsiSummary::default()
            })
        );
        assert_eq!(
            hsi_summary("HSI:0"),
            Some(HsiSummary::default()),
            "no version is fine"
        );
        for bad in [
            "",
            "HSI:",
            "HSI:INVALID",
            "HSI:9",
            "HSI:1x",
            "HSI:1 (v2",
            "1",
        ] {
            assert_eq!(hsi_summary(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn device_problems_are_told_in_words() {
        assert!(device_problems_text(DeviceProblems::NONE).is_empty());
        let text = device_problems_text(
            DeviceProblems::LID_IS_CLOSED
                | DeviceProblems::REQUIRE_AC_POWER
                | DeviceProblems(1 << 40),
        );
        // In fwupd's order; a problem of a newer fwupd says nothing.
        assert_eq!(
            text,
            [
                crate::fl!("core-firmware-problem-require-ac-power"),
                crate::fl!("core-firmware-problem-lid-is-closed"),
            ]
        );
    }

    #[test]
    fn checksums_name_their_algorithm_or_show_it_by_length() {
        let sha1 = "2a8c5c2d1ec0a8b4b2cd0ad1d0e9e0b8c9e1b9a0";
        let sha256 = "ab841aa3738c3db11ceb41a99c5e86789ecde68dcfa20932b7cfa0ef67823c27";
        assert_eq!(parse_checksum(sha1), Some((Hash::Sha1, sha1.into())));
        assert_eq!(parse_checksum(sha256), Some((Hash::Sha256, sha256.into())));
        assert_eq!(
            parse_checksum(&format!("SHA256:{}", sha256.to_uppercase())),
            Some((Hash::Sha256, sha256.into()))
        );
        assert_eq!(parse_checksum("abc"), None);
        assert_eq!(parse_checksum("sha256:xyz"), None);
        assert_eq!(parse_checksum(""), None);
    }

    #[test]
    fn the_strongest_checksum_is_the_one_checked() {
        let data = b"firmware";
        let sha1 = crate::hex(&sha1::Sha1::digest(data));
        let sha256 = crate::hex(&sha2::Sha256::digest(data));
        let check = |checksums: &[&str], body: &[u8]| {
            let checksums: Vec<String> = checksums.iter().map(|c| (*c).to_owned()).collect();
            Check::for_checksums(&checksums).map(|mut c| {
                c.update(body);
                c.matches()
            })
        };
        assert_eq!(check(&[&sha1, &sha256], data), Some(true));
        assert_eq!(check(&[&sha1], data), Some(true));
        assert_eq!(check(&[&sha256], b"other"), Some(false));
        // A good sha1 does not excuse a bad sha256.
        assert_eq!(check(&[&sha1, &"0".repeat(64)], data), Some(false));
        assert_eq!(check(&[], data), None);
    }

    #[test]
    fn dbus_prefixes_are_cleaned_from_errors() {
        assert_eq!(
            clean("GDBus.Error:org.freedesktop.fwupd.Internal: failed to write: no space"),
            "failed to write: no space"
        );
        assert_eq!(clean("plain message"), "plain message");
    }

    #[test]
    fn cached_file_names_are_safe() {
        assert_eq!(
            file_name("https://x/a/b/firmware.xml.zst?x=1", "m"),
            "firmware.xml.zst"
        );
        assert_eq!(file_name("https://x/a/", "fallback.cab"), "fallback.cab");
        assert_eq!(file_name("https://x/..", "fallback.cab"), "fallback.cab");
        assert_eq!(sanitize("../a b/c"), "_a_b_c");
    }

    #[test]
    fn statuses_and_requests_have_texts() {
        assert_eq!(status_label(1), None);
        assert_eq!(
            status_label(5),
            Some(crate::fl!("core-firmware-status-writing"))
        );
        assert_eq!(status_label(99), None);
        assert_eq!(
            request_text("org.freedesktop.fwupd.request.do-not-power-off"),
            Some(crate::fl!("core-firmware-request-do-not-power-off"))
        );
        assert_eq!(request_text("org.freedesktop.fwupd.request.nope"), None);
        assert_eq!(request_text("other"), None);
    }

    // -----------------------------------------------------------------------------------------
    // A local web server

    struct Http {
        base: String,
        stop: Arc<AtomicBool>,
    }

    impl Drop for Http {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    /// Serves `routes` on 127.0.0.1. With `slow`, a body trickles out, until the client leaves.
    fn http(routes: Vec<(&'static str, Vec<u8>)>, slow: bool) -> Http {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let routes = Arc::new(routes);
        let halt = stop.clone();
        thread::spawn(move || {
            while !halt.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let (routes, halt) = (routes.clone(), halt.clone());
                        thread::spawn(move || serve(stream, &routes, slow, &halt));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Http { base, stop }
    }

    fn serve(stream: TcpStream, routes: &[(&'static str, Vec<u8>)], slow: bool, stop: &AtomicBool) {
        stream.set_nonblocking(false).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request = String::new();
        if reader.read_line(&mut request).is_err() {
            return;
        }
        loop {
            let mut header = String::new();
            match reader.read_line(&mut header) {
                Ok(0) | Err(_) => return,
                Ok(_) if header.trim().is_empty() => break,
                Ok(_) => {}
            }
        }
        let path = request.split_whitespace().nth(1).unwrap_or_default();
        let mut out = stream;
        let Some((_, body)) = routes.iter().find(|(p, _)| *p == path) else {
            let _ = out.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        };
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        if out.write_all(head.as_bytes()).is_err() {
            return;
        }
        if !slow {
            let _ = out.write_all(body);
            return;
        }
        for chunk in body.chunks(1000) {
            if stop.load(Ordering::SeqCst) || out.write_all(chunk).is_err() {
                return;
            }
            let _ = out.flush();
            thread::sleep(Duration::from_millis(10));
        }
    }

    // -----------------------------------------------------------------------------------------
    // A mock of fwupd served over a peer-to-peer connection

    /// What the test tells the mock's running `Install` to do next.
    enum Script {
        Status(u32),
        Percentage(u32),
        Request(&'static str, Option<&'static str>),
        /// A request of kind POST.
        AfterRequest(&'static str),
        Finish(std::result::Result<(), &'static str>),
    }

    #[derive(Default)]
    struct Calls {
        /// `Method(arguments)` in the order they arrived.
        log: Mutex<Vec<String>>,
    }

    impl Calls {
        fn push(&self, call: impl Into<String>) {
            self.log.lock().unwrap().push(call.into());
        }

        fn snapshot(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }

        /// The calls other than the feature flags every client sends first.
        fn work(&self) -> Vec<String> {
            self.snapshot()
                .into_iter()
                .filter(|c| !c.starts_with("SetFeatureFlags"))
                .collect()
        }
    }

    #[derive(Debug, zbus::DBusError)]
    #[zbus(prefix = "org.freedesktop.fwupd")]
    enum MockError {
        #[zbus(error)]
        ZBus(zbus::Error),
        NothingToDo(String),
        NotSupported(String),
        NotFound(String),
        Internal(String),
    }

    type Dicts = Vec<HashMap<String, OwnedValue>>;

    const AC_DEVICE: &str = "9e15a3990c8ca81f180eef4d731b9aaee5b6ec6c";
    const WEBCAM: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
    const MOUSE: &str = "1234567890abcdef1234567890abcdef12345678";

    struct MockFwupd {
        calls: Arc<Calls>,
        commands: Arc<Mutex<Receiver<Script>>>,
        battery: Arc<AtomicU32>,
        /// Where the mock's remote and releases download from.
        base: String,
    }

    fn read_fd(fd: zbus::OwnedFd) -> Vec<u8> {
        let mut data = Vec::new();
        File::from(std::os::fd::OwnedFd::from(fd))
            .read_to_end(&mut data)
            .unwrap();
        data
    }

    async fn emit<B: Serialize + DynamicType>(
        conn: &Connection,
        interface: &str,
        member: &str,
        body: &B,
    ) {
        conn.emit_signal(None::<&str>, PATH, interface, member, body)
            .await
            .unwrap();
    }

    async fn changed(conn: &Connection, key: &str, value: u32) {
        let changed: HashMap<&str, Value<'_>> = HashMap::from([(key, Value::U32(value))]);
        emit(
            conn,
            PROPERTIES,
            "PropertiesChanged",
            &(INTERFACE, changed, Vec::<String>::new()),
        )
        .await;
    }

    impl MockFwupd {
        fn release(&self, version: &str) -> HashMap<String, OwnedValue> {
            release_dict(
                version,
                &format!("{}/system-firmware-{version}.cab", self.base),
                &"0".repeat(64),
            )
        }
    }

    #[zbus::interface(name = "org.freedesktop.fwupd")]
    impl MockFwupd {
        fn set_feature_flags(&self, flags: u64) {
            self.calls.push(format!("SetFeatureFlags({flags})"));
        }

        fn get_devices(&self) -> Dicts {
            let mut webcam = dict(vec![
                ("DeviceId", v(WEBCAM)),
                ("Name", v("Integrated Webcam")),
                ("Flags", v(DeviceFlags::UPDATABLE.bits())),
            ]);
            webcam.insert("Version".into(), v("1.2.3"));
            let mouse = dict(vec![
                ("DeviceId", v(MOUSE)),
                ("Name", v("Wireless Mouse")),
                ("Flags", v(DeviceFlags::UPDATABLE.bits())),
                ("BatteryLevel", v(5u32)),
                ("BatteryThreshold", v(10u32)),
            ]);
            vec![system_firmware(), webcam, mouse]
        }

        fn get_releases(&self, device_id: String) -> std::result::Result<Dicts, MockError> {
            match device_id.as_str() {
                AC_DEVICE => Ok(vec![self.release("75.0"), self.release("73.2")]),
                WEBCAM => Err(MockError::NotSupported("no components in silo".into())),
                _ => Err(MockError::NothingToDo("no releases".into())),
            }
        }

        fn get_upgrades(&self, device_id: String) -> std::result::Result<Dicts, MockError> {
            match device_id.as_str() {
                AC_DEVICE => Ok(vec![self.release("75.0")]),
                _ => Err(MockError::NothingToDo("no upgrades".into())),
            }
        }

        fn get_downgrades(&self, _device_id: String) -> std::result::Result<Dicts, MockError> {
            Err(MockError::NotFound("no downgrades".into()))
        }

        fn get_remotes(&self) -> Dicts {
            let mut lvfs = lvfs();
            lvfs.insert("Uri".into(), v(format!("{}/firmware.xml.zst", self.base)));
            let vendor = dict(vec![
                ("RemoteId", v("vendor-directory")),
                ("Type", v(3u32)),
                ("Enabled", v(true)),
            ]);
            let off = dict(vec![
                ("RemoteId", v("lvfs-testing")),
                ("Type", v(1u32)),
                ("Enabled", v(false)),
                ("Uri", v(format!("{}/testing.xml.zst", self.base))),
            ]);
            vec![lvfs, vendor, off]
        }

        fn get_history(&self) -> std::result::Result<Dicts, MockError> {
            Err(MockError::NothingToDo("No history".into()))
        }

        fn get_results(
            &self,
            device_id: String,
        ) -> std::result::Result<HashMap<String, OwnedValue>, MockError> {
            if device_id == AC_DEVICE {
                Ok(system_firmware())
            } else {
                Err(MockError::NothingToDo("no results".into()))
            }
        }

        fn get_host_security_attrs(&self) -> Dicts {
            vec![
                dict(vec![
                    ("AppstreamId", v("org.fwupd.hsi.Cet.Active")),
                    ("Name", v("CET OS Support")),
                    ("Flags", v(1025u64)),
                    ("HsiResult", v(13u32)),
                ]),
                dict(vec![
                    ("AppstreamId", v("org.fwupd.hsi.Tpm.Version20")),
                    ("Name", v("TPM v2.0")),
                    ("Flags", v(1u64)),
                    ("HsiResult", v(3u32)),
                ]),
            ]
        }

        fn get_host_security_events(&self, limit: u32) -> Dicts {
            self.calls.push(format!("GetHostSecurityEvents({limit})"));
            vec![dict(vec![
                ("AppstreamId", v("org.fwupd.hsi.Cet.Active")),
                ("HsiResult", v(14u32)),
                ("HsiResultFallback", v(13u32)),
            ])]
        }

        fn get_details(&self, fd: zbus::OwnedFd) -> Dicts {
            let data = read_fd(fd);
            self.calls.push(format!("GetDetails({} bytes)", data.len()));
            if data == b"absent" {
                return vec![dict(vec![("Release", v(vec![self.release("75.0")]))])];
            }
            let mut device = system_firmware();
            device.insert("Release".into(), v(vec![self.release("75.0")]));
            vec![device]
        }

        fn update_metadata(&self, remote: String, data: zbus::OwnedFd, sig: zbus::OwnedFd) {
            let (data, sig) = (read_fd(data), read_fd(sig));
            self.calls.push(format!(
                "UpdateMetadata({remote},{},{})",
                String::from_utf8_lossy(&data),
                String::from_utf8_lossy(&sig)
            ));
        }

        fn modify_remote(&self, remote: String, key: String, value: String) {
            self.calls
                .push(format!("ModifyRemote({remote},{key},{value})"));
        }

        fn activate(&self, device_id: String) {
            self.calls.push(format!("Activate({device_id})"));
        }

        fn unlock(&self, device_id: String) {
            self.calls.push(format!("Unlock({device_id})"));
        }

        fn verify(&self, device_id: String) {
            self.calls.push(format!("Verify({device_id})"));
        }

        fn verify_update(&self, device_id: String) {
            self.calls.push(format!("VerifyUpdate({device_id})"));
        }

        fn clear_results(&self, device_id: String) {
            self.calls.push(format!("ClearResults({device_id})"));
        }

        /// Takes as long as the test's script says.
        async fn install(
            &self,
            device_id: String,
            fd: zbus::OwnedFd,
            options: HashMap<String, OwnedValue>,
            #[zbus(connection)] conn: &Connection,
        ) -> std::result::Result<(), MockError> {
            let mut keys: Vec<_> = options.keys().cloned().collect();
            keys.sort();
            let data = read_fd(fd);
            self.calls.push(format!(
                "Install({device_id},{},{})",
                String::from_utf8_lossy(&data),
                keys.join("+")
            ));
            loop {
                let command = self.commands.lock().unwrap().try_recv();
                match command {
                    Ok(Script::Status(status)) => changed(conn, "Status", status).await,
                    Ok(Script::Percentage(p)) => changed(conn, "Percentage", p).await,
                    Ok(Script::Request(id, message)) => {
                        let mut request: HashMap<&str, Value<'_>> = HashMap::from([
                            ("AppstreamId", Value::from(id)),
                            ("DeviceId", Value::from(device_id.as_str())),
                            ("Kind", Value::U32(2)),
                        ]);
                        if let Some(message) = message {
                            request.insert("UpdateMessage", Value::from(message));
                        }
                        emit(conn, INTERFACE, "DeviceRequest", &request).await;
                    }
                    Ok(Script::AfterRequest(message)) => {
                        let request: HashMap<&str, Value<'_>> = HashMap::from([
                            ("AppstreamId", Value::from("org.fwupd.request.after")),
                            ("Kind", Value::U32(REQUEST_POST)),
                            ("UpdateMessage", Value::from(message)),
                        ]);
                        emit(conn, INTERFACE, "DeviceRequest", &request).await;
                    }
                    Ok(Script::Finish(result)) => {
                        return result.map_err(|m| MockError::Internal(m.into()));
                    }
                    Err(TryRecvError::Empty) => {
                        async_io::Timer::after(Duration::from_millis(5)).await;
                    }
                    Err(TryRecvError::Disconnected) => return Ok(()),
                }
            }
        }

        #[zbus(property)]
        fn daemon_version(&self) -> String {
            "2.1.10".into()
        }

        #[zbus(property)]
        fn host_vendor(&self) -> String {
            "Dell Inc.".into()
        }

        #[zbus(property)]
        fn host_product(&self) -> String {
            "Precision 3581".into()
        }

        #[zbus(property)]
        fn host_security_id(&self) -> String {
            "HSI:1! (v2.1.10)".into()
        }

        #[zbus(property)]
        fn battery_level(&self) -> u32 {
            self.battery.load(Ordering::SeqCst)
        }

        #[zbus(property)]
        fn battery_threshold(&self) -> u32 {
            10
        }

        #[zbus(property)]
        fn only_trusted(&self) -> bool {
            true
        }

        #[zbus(property)]
        fn tainted(&self) -> bool {
            false
        }

        #[zbus(property)]
        fn status(&self) -> u32 {
            1
        }

        #[zbus(property)]
        fn percentage(&self) -> u32 {
            0
        }
    }

    struct Mock {
        client: Client,
        calls: Arc<Calls>,
        script: Sender<Script>,
        battery: Arc<AtomicU32>,
        http: Http,
        // Keeps the serving side of the connection alive.
        _server: Connection,
    }

    fn mock(http: Http) -> Mock {
        let (server_end, client_end) = std::os::unix::net::UnixStream::pair().unwrap();
        let calls = Arc::new(Calls::default());
        let battery = Arc::new(AtomicU32::new(80));
        let (script, commands) = channel();
        let guid = zbus::Guid::generate();
        let fwupd = MockFwupd {
            calls: calls.clone(),
            commands: Arc::new(Mutex::new(commands)),
            battery: battery.clone(),
            base: http.base.clone(),
        };
        let (server, client) = block_on(async {
            futures_lite::future::zip(
                async {
                    Builder::unix_stream(server_end)
                        .server(guid)
                        .p2p()
                        .serve_at(PATH, fwupd)
                        .build()
                        .await
                        .unwrap()
                },
                async {
                    Builder::unix_stream(client_end)
                        .p2p()
                        .build()
                        .await
                        .unwrap()
                },
            )
            .await
        });
        Mock {
            client: Client::new(client),
            calls,
            script,
            battery,
            http,
            _server: server,
        }
    }

    /// A mock whose web server has a firmware payload and the metadata.
    fn mock_with(payload: &[u8]) -> Mock {
        mock(http(
            vec![
                ("/firmware.cab", payload.to_vec()),
                ("/firmware.xml.zst", b"metadata".to_vec()),
                ("/firmware.xml.zst.jcat", b"signature".to_vec()),
                ("/mock-remote.xml.zst", b"remote-data".to_vec()),
                ("/mock-remote.xml.zst.jcat", b"remote-sig".to_vec()),
            ],
            false,
        ))
    }

    /// Events until `done` accepts one, which is returned last.
    fn until(running: &mut Running, done: impl Fn(&Event) -> bool) -> Vec<Event> {
        let mut seen = Vec::new();
        for event in running.by_ref() {
            let stop = done(&event);
            seen.push(event);
            if stop {
                return seen;
            }
        }
        panic!("ended without the expected event: {seen:?}");
    }

    fn step(index: u32, total: u32, label: String) -> Event {
        Event::Step {
            index,
            total,
            label,
        }
    }

    fn finished(event: &Event) -> bool {
        matches!(event, Event::Finished(_))
    }

    fn progress(percent: u8) -> impl Fn(&Event) -> bool {
        move |e| matches!(e, Event::Progress { percent: p, .. } if *p == percent)
    }

    fn firmware_file(name: &str, body: &[u8]) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("emporio-fwupd-{}-{name}.cab", std::process::id()));
        std::fs::write(&path, body).unwrap();
        path
    }

    fn install_op(release: Option<FirmwareRelease>, file: Option<PathBuf>, device: &str) -> Op {
        Op::FirmwareInstall {
            device_id: device.into(),
            device_name: "System Firmware".into(),
            release,
            file,
            allow_older: false,
            allow_reinstall: false,
        }
    }

    fn release_of(mock: &Mock, body: &[u8]) -> FirmwareRelease {
        FirmwareRelease {
            version: "75.0".into(),
            locations: vec![format!("{}/firmware.cab", mock.http.base)],
            checksums: vec![crate::hex(&sha2::Sha256::digest(body))],
            size: body.len() as u64,
            flags: ReleaseFlags::TRUSTED_PAYLOAD,
        }
    }

    #[test]
    fn the_mock_answers_reads() {
        let mock = mock_with(b"x");
        let client = &mock.client;

        let daemon = client.daemon().unwrap();
        assert_eq!(daemon.version, "2.1.10");
        assert_eq!(daemon.product, "Precision 3581");
        assert_eq!((daemon.battery_level, daemon.battery_threshold), (80, 10));
        assert!(daemon.only_trusted && !daemon.tainted && !daemon.battery_low());

        let devices = client.devices().unwrap();
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].name, "System Firmware");
        assert!(devices[0].flags.updatable());
        assert_eq!(devices[2].battery_level, 5);

        let releases = client.releases(AC_DEVICE).unwrap();
        assert_eq!(
            releases
                .iter()
                .map(|r| r.version.as_str())
                .collect::<Vec<_>>(),
            ["75.0", "73.2"]
        );
        assert_eq!(client.upgrades(AC_DEVICE).unwrap().len(), 1);
        // "Nothing to do", "not supported" and "not found" are an empty answer.
        assert!(client.releases(WEBCAM).unwrap().is_empty());
        assert!(client.releases(MOUSE).unwrap().is_empty());
        assert!(client.upgrades(MOUSE).unwrap().is_empty());
        assert!(client.downgrades(AC_DEVICE).unwrap().is_empty());
        assert!(client.history().unwrap().is_empty());
        assert!(client.results(MOUSE).unwrap().is_none());
        assert_eq!(
            client.results(AC_DEVICE).unwrap().unwrap().name,
            "System Firmware"
        );

        let remotes = client.remotes().unwrap();
        assert_eq!(remotes.len(), 3);
        assert_eq!(remotes[0].id, "lvfs");
        assert_eq!(
            remotes[0].metadata_uri,
            format!("{}/firmware.xml.zst", mock.http.base)
        );
        assert!(!remotes[2].enabled);

        let security = client.host_security().unwrap();
        assert_eq!(security.id, "HSI:1! (v2.1.10)");
        assert_eq!(security.summary().unwrap().level, 1);
        assert_eq!(security.attrs.len(), 2);
        assert!(security.attrs[0].passed());
        let events = client.security_events(10).unwrap();
        assert_eq!(events[0].result, HsiResult::NotSupported);
        assert_eq!(events[0].result_fallback, HsiResult::Supported);
        assert!(
            mock.calls
                .work()
                .contains(&"GetHostSecurityEvents(10)".to_string())
        );
        // The daemon is told what the client can show, once.
        assert_eq!(
            mock.calls
                .snapshot()
                .iter()
                .filter(|c| **c == format!("SetFeatureFlags({FEATURES})"))
                .count(),
            1
        );
    }

    #[test]
    fn feature_flags_are_resent_to_a_new_daemon_instance() {
        assert!(flags_missing(None, Some(":1.5")));
        assert!(!flags_missing(Some(":1.5"), Some(":1.5")));
        assert!(flags_missing(Some(":1.5"), Some(":1.9")));
        assert!(flags_missing(Some(":1.5"), None));
        assert!(flags_missing(None, None));
    }

    #[test]
    fn a_cab_file_is_read_through_its_fd() {
        let mock = mock_with(b"x");
        let file = firmware_file("details", b"MSCF-archive");
        let found = mock.client.details(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0.name, "System Firmware");
        assert_eq!(found[0].1.len(), 1);
        assert_eq!(found[0].1[0].version, "75.0");
        assert!(
            mock.calls
                .work()
                .contains(&"GetDetails(12 bytes)".to_string())
        );
        assert!(
            mock.client
                .details(Path::new("/nonexistent/fw.cab"))
                .is_err()
        );
    }

    // -----------------------------------------------------------------------------------------
    // Jobs

    #[test]
    fn an_install_downloads_checks_and_installs() {
        let body = b"firmware-payload".repeat(40_000);
        let mock = mock_with(&body);
        let op = Op::FirmwareInstall {
            device_id: AC_DEVICE.into(),
            device_name: "System Firmware".into(),
            release: Some(release_of(&mock, &body)),
            file: None,
            allow_older: true,
            allow_reinstall: false,
        };
        let mut running = transaction::spawn_firmware(mock.client.clone(), &op);

        let seen = until(&mut running, progress(100));
        assert_eq!(
            seen.first(),
            Some(&step(1, 2, crate::fl!("core-firmware-downloading")))
        );
        // The percentage never goes back.
        let percents: Vec<u8> = seen
            .iter()
            .filter_map(|e| match e {
                Event::Progress { percent, .. } => Some(*percent),
                _ => None,
            })
            .collect();
        assert!(percents.windows(2).all(|w| w[0] < w[1]), "{percents:?}");

        let seen = until(&mut running, |e| matches!(e, Event::Step { index: 2, .. }));
        assert_eq!(
            seen.last(),
            Some(&step(2, 2, crate::fl!("core-firmware-installing")))
        );
        mock.script.send(Script::Status(5)).unwrap();
        mock.script.send(Script::Percentage(25)).unwrap();
        let seen = until(&mut running, progress(25));
        assert!(seen.contains(&step(2, 2, crate::fl!("core-firmware-status-writing"))));
        // Writing has started: no more cancelling.
        assert!(!running.cancellable());
        assert!(!running.canceller().cancel());
        assert!(!running.canceller().cancellable());

        mock.script.send(Script::Percentage(100)).unwrap();
        until(&mut running, progress(100));
        mock.script.send(Script::Finish(Ok(()))).unwrap();
        let seen = until(&mut running, finished);
        assert_eq!(seen.last(), Some(&Event::Finished(Ok(()))));

        // The payload that arrived is the one that was served, with the options asked for.
        let install = mock
            .calls
            .work()
            .into_iter()
            .find(|c| c.starts_with("Install("))
            .unwrap();
        assert_eq!(
            install,
            format!(
                "Install({AC_DEVICE},{},allow-older+reason)",
                String::from_utf8(body).unwrap()
            )
        );
    }

    #[test]
    fn a_local_file_installs_in_one_step() {
        let mock = mock_with(b"x");
        let file = firmware_file("local", b"local-payload");
        let mut op = install_op(None, Some(file.clone()), WEBCAM);
        if let Op::FirmwareInstall {
            allow_reinstall, ..
        } = &mut op
        {
            *allow_reinstall = true;
        }
        let mut running = transaction::spawn_firmware(mock.client.clone(), &op);
        let seen = until(&mut running, |e| matches!(e, Event::Step { .. }));
        assert_eq!(
            seen.last(),
            Some(&step(1, 1, crate::fl!("core-firmware-installing")))
        );
        // A status the daemon reports comes as a step of the same job.
        mock.script.send(Script::Status(6)).unwrap();
        until(&mut running, |e| {
            *e == step(1, 1, crate::fl!("core-firmware-status-verifying"))
        });
        mock.script.send(Script::Finish(Ok(()))).unwrap();
        until(&mut running, finished);
        std::fs::remove_file(&file).unwrap();
        assert!(mock.calls.work().contains(&format!(
            "Install({WEBCAM},local-payload,allow-reinstall+reason)"
        )));
    }

    #[test]
    fn a_device_request_reaches_the_user() {
        let mock = mock_with(b"x");
        let file = firmware_file("request", b"p");
        let mut running = transaction::spawn_firmware(
            mock.client.clone(),
            &install_op(None, Some(file.clone()), WEBCAM),
        );
        until(&mut running, |e| matches!(e, Event::Step { .. }));
        mock.script
            .send(Script::Request(
                "org.freedesktop.fwupd.request.remove-replug",
                Some("Unplug and replug the camera."),
            ))
            .unwrap();
        let seen = until(&mut running, |e| matches!(e, Event::Request { .. }));
        assert_eq!(
            seen.last(),
            Some(&Event::Request {
                id: "org.freedesktop.fwupd.request.remove-replug".into(),
                message: "Unplug and replug the camera.".into(),
                image: None,
                after: false,
            })
        );
        // Without a message of its own, the request has the text of its kind.
        mock.script
            .send(Script::Request(
                "org.freedesktop.fwupd.request.do-not-power-off",
                None,
            ))
            .unwrap();
        let seen = until(&mut running, |e| matches!(e, Event::Request { .. }));
        assert_eq!(
            seen.last(),
            Some(&Event::Request {
                id: "org.freedesktop.fwupd.request.do-not-power-off".into(),
                message: crate::fl!("core-firmware-request-do-not-power-off"),
                image: None,
                after: false,
            })
        );
        mock.script.send(Script::Finish(Ok(()))).unwrap();
        until(&mut running, finished);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_request_sent_just_before_the_reply_is_not_lost() {
        let mock = mock_with(b"x");
        let file = firmware_file("after", b"p");
        // Both are on the wire before the client looks again.
        mock.script
            .send(Script::AfterRequest("Unplug and replug the camera."))
            .unwrap();
        mock.script.send(Script::Finish(Ok(()))).unwrap();
        let events: Vec<Event> = transaction::spawn_firmware(
            mock.client.clone(),
            &install_op(None, Some(file.clone()), WEBCAM),
        )
        .collect();
        assert!(events.contains(&Event::Request {
            id: "org.fwupd.request.after".into(),
            message: "Unplug and replug the camera.".into(),
            image: None,
            after: true,
        }));
        assert_eq!(events.last(), Some(&Event::Finished(Ok(()))));
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_file_for_absent_hardware_matches_no_device() {
        let mock = mock_with(b"x");
        let file = firmware_file("absent", b"absent");
        assert!(mock.client.details(&file).unwrap().is_empty());
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_failed_install_reports_the_daemons_message() {
        let mock = mock_with(b"x");
        let file = firmware_file("failing", b"p");
        let mut running = transaction::spawn_firmware(
            mock.client.clone(),
            &install_op(None, Some(file.clone()), WEBCAM),
        );
        until(&mut running, |e| matches!(e, Event::Step { .. }));
        mock.script.send(Script::Status(5)).unwrap();
        mock.script
            .send(Script::Finish(Err(
                "failed to write firmware: no space left",
            )))
            .unwrap();
        let seen = until(&mut running, finished);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            seen.last(),
            Some(&Event::Finished(Err(
                "failed to write firmware: no space left".into()
            )))
        );
    }

    #[test]
    fn cancelling_a_download_never_reaches_the_daemon() {
        // A body that trickles out for as long as it takes to cancel.
        let slow = http(vec![("/firmware.cab", vec![7u8; 5_000_000])], true);
        let mock = mock(slow);
        let release = FirmwareRelease {
            locations: vec![format!("{}/firmware.cab", mock.http.base)],
            checksums: vec![crate::hex(&sha2::Sha256::digest(b"slow"))],
            size: 5_000_000,
            ..FirmwareRelease::default()
        };
        let mut running = transaction::spawn_firmware(
            mock.client.clone(),
            &install_op(Some(release), None, WEBCAM),
        );
        let seen = until(&mut running, |e| matches!(e, Event::Step { .. }));
        assert_eq!(
            seen.last(),
            Some(&step(1, 2, crate::fl!("core-firmware-downloading")))
        );
        let canceller = running.canceller();
        assert!(canceller.cancellable());
        assert!(canceller.cancel());
        // Cancelled twice is fine, and it stays cancelled.
        assert!(canceller.cancel());
        let seen = until(&mut running, finished);
        assert_eq!(seen.last(), Some(&Event::Finished(Err("Cancelled".into()))));
        // The worker was cancelled before it asked the daemon for anything.
        thread::sleep(Duration::from_millis(100));
        assert!(
            mock.calls.work().iter().all(|c| !c.starts_with("Install(")),
            "{:?}",
            mock.calls.work()
        );
    }

    #[test]
    fn a_payload_that_fails_its_checksum_is_refused() {
        let mock = mock_with(b"tampered");
        let release = FirmwareRelease {
            checksums: vec![crate::hex(&sha2::Sha256::digest(b"genuine"))],
            ..release_of(&mock, b"tampered")
        };
        let mut running = transaction::spawn_firmware(
            mock.client.clone(),
            &install_op(Some(release), None, WEBCAM),
        );
        let seen = until(&mut running, finished);
        assert_eq!(
            seen.last(),
            Some(&Event::Finished(Err(crate::fl!(
                "core-firmware-checksum-mismatch"
            ))))
        );
        assert!(mock.calls.work().iter().all(|c| !c.starts_with("Install(")));
    }

    #[test]
    fn a_payload_without_a_usable_checksum_is_refused() {
        let mock = mock_with(b"payload");
        let release = FirmwareRelease {
            checksums: vec![],
            ..release_of(&mock, b"payload")
        };
        let mut running = transaction::spawn_firmware(
            mock.client.clone(),
            &install_op(Some(release), None, WEBCAM),
        );
        let seen = until(&mut running, finished);
        assert_eq!(
            seen.last(),
            Some(&Event::Finished(Err(crate::fl!(
                "core-firmware-checksum-missing"
            ))))
        );
        assert!(mock.calls.work().iter().all(|c| !c.starts_with("Install(")));
    }

    #[test]
    fn a_payload_larger_than_stated_is_refused() {
        let mock = mock_with(&[1u8; 3_000_000]);
        let release = FirmwareRelease {
            size: 1000,
            ..release_of(&mock, &[1u8; 3_000_000])
        };
        let mut running = transaction::spawn_firmware(
            mock.client.clone(),
            &install_op(Some(release), None, WEBCAM),
        );
        let seen = until(&mut running, finished);
        assert_eq!(
            seen.last(),
            Some(&Event::Finished(Err(crate::fl!("core-firmware-too-large"))))
        );
        assert!(mock.calls.work().iter().all(|c| !c.starts_with("Install(")));
    }

    #[test]
    fn payload_limit_leaves_slack() {
        assert_eq!(payload_limit(0), PAYLOAD_LIMIT);
        assert_eq!(payload_limit(1000), 1000 + 100 + (1 << 20));
        assert_eq!(payload_limit(u64::MAX), u64::MAX);
    }

    #[test]
    fn a_missing_source_is_an_error() {
        let mock = mock_with(b"x");
        let mut running =
            transaction::spawn_firmware(mock.client.clone(), &install_op(None, None, WEBCAM));
        let seen = until(&mut running, finished);
        assert_eq!(
            seen.last(),
            Some(&Event::Finished(Err(crate::fl!("core-firmware-no-source"))))
        );
    }

    #[test]
    fn a_low_battery_refuses_an_update_that_needs_ac() {
        let mock = mock_with(b"x");
        mock.battery.store(5, Ordering::SeqCst);
        let file = firmware_file("battery", b"p");
        let mut running = transaction::spawn_firmware(
            mock.client.clone(),
            &install_op(None, Some(file.clone()), AC_DEVICE),
        );
        let seen = until(&mut running, finished);
        assert_eq!(
            seen.last(),
            Some(&Event::Finished(Err(crate::fl!(
                "core-firmware-battery-low",
                level = 5,
                threshold = 10
            ))))
        );
        assert!(mock.calls.work().iter().all(|c| !c.starts_with("Install(")));

        // A device that does not need AC is not held back by the laptop's battery...
        let mut running = transaction::spawn_firmware(
            mock.client.clone(),
            &install_op(None, Some(file.clone()), WEBCAM),
        );
        until(&mut running, |e| matches!(e, Event::Step { .. }));
        mock.script.send(Script::Finish(Ok(()))).unwrap();
        let seen = until(&mut running, finished);
        assert_eq!(seen.last(), Some(&Event::Finished(Ok(()))));

        // ...but by its own.
        let mut running = transaction::spawn_firmware(
            mock.client.clone(),
            &install_op(None, Some(file.clone()), MOUSE),
        );
        let seen = until(&mut running, finished);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            seen.last(),
            Some(&Event::Finished(Err(crate::fl!(
                "core-firmware-device-battery-low",
                level = 5,
                threshold = 10
            ))))
        );
    }

    #[test]
    fn simple_operations_call_the_daemon() {
        let mock = mock_with(b"x");
        let run = |op: Op| {
            let mut running = transaction::spawn_firmware(mock.client.clone(), &op);
            let seen = until(&mut running, finished);
            assert_eq!(seen.last(), Some(&Event::Finished(Ok(()))), "{op:?}");
        };
        run(Op::FirmwareClearResults {
            device_id: WEBCAM.into(),
        });
        run(Op::FirmwareUnlock {
            device_id: WEBCAM.into(),
        });
        run(Op::FirmwareActivate {
            device_id: WEBCAM.into(),
        });
        run(Op::FirmwareVerify {
            device_id: WEBCAM.into(),
            store: false,
        });
        run(Op::FirmwareVerify {
            device_id: WEBCAM.into(),
            store: true,
        });
        run(Op::FirmwareRemoteEnable {
            remote_id: "lvfs-testing".into(),
            enabled: true,
        });
        assert_eq!(
            mock.calls.work(),
            [
                format!("ClearResults({WEBCAM})"),
                format!("Unlock({WEBCAM})"),
                format!("Activate({WEBCAM})"),
                format!("Verify({WEBCAM})"),
                format!("VerifyUpdate({WEBCAM})"),
                "ModifyRemote(lvfs-testing,Enabled,true)".to_string(),
            ]
        );
    }

    #[test]
    fn metadata_goes_to_the_daemon_as_two_fds() {
        let mock = mock_with(b"x");
        let remote = Remote {
            id: "mock-remote".into(),
            kind: RemoteKind::Download,
            enabled: true,
            metadata_uri: format!("{}/mock-remote.xml.zst", mock.http.base),
            metadata_uri_sig: format!("{}/mock-remote.xml.zst.jcat", mock.http.base),
            mtime: Some(now()),
            refresh_interval: 86_400,
            ..Remote::default()
        };
        // Fresh: skipped.
        assert!(!mock.client.refresh_metadata(&remote, false).unwrap());
        assert!(mock.calls.work().is_empty());
        // Forced, or old: refreshed, with the data and then the signature.
        assert!(mock.client.refresh_metadata(&remote, true).unwrap());
        let old = Remote {
            mtime: Some(now() - 2 * 86_400),
            ..remote.clone()
        };
        assert!(mock.client.refresh_metadata(&old, false).unwrap());
        assert_eq!(
            mock.calls.work(),
            ["UpdateMetadata(mock-remote,remote-data,remote-sig)"; 2]
        );
        // The daemon already has this signature: the metadata is unchanged and is not
        // handed over, even when forced (the daemon would refuse it as not newer).
        let unchanged = Remote {
            checksum_sig: crate::hex(&sha2::Sha256::digest(b"remote-sig")),
            ..old.clone()
        };
        assert!(!mock.client.refresh_metadata(&unchanged, true).unwrap());
        assert_eq!(mock.calls.work().len(), 2);
        // A remote that is not downloaded has nothing to refresh.
        let local = Remote {
            kind: RemoteKind::Local,
            ..remote
        };
        assert!(!mock.client.refresh_metadata(&local, true).unwrap());
    }

    #[test]
    fn refreshing_everything_skips_what_is_off_or_not_downloaded() {
        let mock = mock_with(b"x");
        // lvfs is enabled and never refreshed; the directory remote is no download and
        // lvfs-testing is off.
        assert_eq!(mock.client.refresh_all(false).unwrap(), 1);
        assert_eq!(
            mock.calls.work(),
            ["UpdateMetadata(lvfs,metadata,signature)"]
        );

        let mut running =
            transaction::spawn_firmware(mock.client.clone(), &Op::FirmwareRefresh { force: true });
        let seen = until(&mut running, finished);
        assert_eq!(
            seen.first(),
            Some(&step(1, 1, crate::fl!("core-firmware-refreshing")))
        );
        assert_eq!(seen.last(), Some(&Event::Finished(Ok(()))));
        assert_eq!(mock.calls.work().len(), 2);
    }
}
