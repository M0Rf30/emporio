//! What a remote says about a ref that is not installed: sizes and permissions, asked of the
//! `flatpak` CLI (`remote-info` and `remote-info --show-metadata`). The page of an app from
//! any remote but Flathub, which has its own API, shows these before the app is installed.

use std::process::Stdio;

use crate::keyfile::KeyFile;
use crate::permissions::{self, InstalledMetadata};
use crate::transaction::{failure, flatpak_command, scope_flag, spawn_error};
use crate::{Result, Scope, size};

/// The sizes and `metadata` of the newest commit of a ref in a remote.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemoteInfo {
    /// Bytes to download: the commit's, plus the `[Extra Data]` the app fetches at install
    /// time, which is most of it for apps that wrap a vendor's archive. Without the runtime.
    pub download_size: Option<u64>,
    /// Bytes on disk once installed, without the runtime.
    pub installed_size: Option<u64>,
    /// The permissions the `[Context]` of the ref's metadata declares, and its extension points.
    pub metadata: InstalledMetadata,
}

impl RemoteInfo {
    /// Reads the output of `flatpak remote-info` (the labelled header, in English) and of
    /// `flatpak remote-info --show-metadata`.
    pub fn parse(header: &str, metadata: &str) -> RemoteInfo {
        let size_of = |label: &str| {
            header.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                (name.trim() == label).then(|| size::parse_display(value))?
            })
        };
        let extra: u64 = KeyFile::parse(metadata)
            .get("Extra Data", "size")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        RemoteInfo {
            download_size: size_of("Download Size").map(|bytes| bytes + extra),
            installed_size: size_of("Installed Size"),
            metadata: permissions::from_metadata(metadata),
        }
    }
}

/// Asks the `scope` installation's `remote` about `flatpak_ref` (`app/<id>/<arch>/<branch>`).
/// Takes a network round trip or two, and fails when the remote cannot be reached or does not
/// have the ref.
pub fn fetch(scope: Scope, remote: &str, flatpak_ref: &str) -> Result<RemoteInfo> {
    let args: Vec<String> = ["remote-info", scope_flag(scope), remote, flatpak_ref]
        .map(String::from)
        .into();
    let output = flatpak_command(&args, true)
        .stdin(Stdio::null())
        .output()
        .map_err(spawn_error)?;
    if !output.status.success() {
        return Err(failure(&output.stderr));
    }
    let header = String::from_utf8_lossy(&output.stdout);
    let metadata = crate::transaction::remote_metadata(scope, remote, flatpak_ref)?;
    Ok(RemoteInfo::parse(&header, &metadata))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safety::{self, Rating};

    /// `flatpak remote-info` of a vendor-archive app on a third-party remote.
    const HEADER: &str = "
ArtCraft Studio - Create images and video with AI

            ID: ai.artcraft.app
           Ref: app/ai.artcraft.app/x86_64/stable
          Arch: x86_64
        Branch: stable
       Version: 0.41.1
       License: MIT OR Apache-2.0
    Collection: 
 Download Size: 67.3 kB
Installed Size: 77.3 kB
       Runtime: org.gnome.Platform/x86_64/51
           Sdk: org.gnome.Sdk/x86_64/51

        Commit: 91bbdf4c8ad1f0ef607b8e587e6dbcdbc1596bb2574b9a183c21227604e72163
        Parent: 337b983efb7daecc81ca9ac079b98666361ebb61a015eae9727f197a21e9bdb6
       Subject: Export ai.artcraft.app
          Date: 2026-12-03 12:20:23 +0000
";

    const METADATA: &str = "\
[Application]
name=ai.artcraft.app
runtime=org.gnome.Platform/x86_64/51
sdk=org.gnome.Sdk/x86_64/51
command=artcraft

[Context]
shared=network;ipc;
sockets=x11;wayland;pulseaudio;fallback-x11;
devices=dri;
filesystems=xdg-download;xdg-pictures;xdg-videos;
persistent=Artcraft;

[Extra Data]
name=artcraft.tar.gz
checksum=149f9748ea33553177c021e1ade47a195fad25b881129d4178fe5bd922a94eb4
size=49365185
uri=https://github.com/storytold/artcraft/releases/download/artcraft-v0.41.1/artcraft-0.41.1-linux-x86_64.tar.gz
";

    #[test]
    fn sizes_add_the_extra_data_to_the_download() {
        let info = RemoteInfo::parse(HEADER, METADATA);
        assert_eq!(info.download_size, Some(67_300 + 49_365_185));
        assert_eq!(info.installed_size, Some(77_300));
    }

    #[test]
    fn a_header_without_figures_leaves_the_sizes_out() {
        let info = RemoteInfo::parse("Ref: app/x/x86_64/stable\n", "[Application]\nname=x\n");
        assert_eq!((info.download_size, info.installed_size), (None, None));
        assert!(info.metadata.permissions.is_empty());
    }

    #[test]
    fn permissions_come_from_the_metadata_context() {
        let info = RemoteInfo::parse(HEADER, METADATA);
        let p = &info.metadata.permissions;
        assert!(p.has_shared("network") && p.has_shared("ipc"));
        assert!(p.has_socket("wayland") && p.has_socket("x11") && !p.has_socket("session-bus"));
        assert!(p.has_device("dri") && !p.has_device("all"));
        assert_eq!(p.filesystems.len(), 3);
        assert_eq!(p.persistent, ["Artcraft"]);
        assert!(!p.overridden);
        // Three well-known folders and the network: worth a note, nothing worse.
        let safety = safety::classify("ai.artcraft.app", p);
        assert_eq!(safety.rating, Rating::PotentiallyUnsafe);
    }

    #[test]
    fn full_home_access_is_rated_down() {
        let metadata = "[Context]\nshared=network;\nfilesystems=host;\ndevices=all;\n";
        let info = RemoteInfo::parse("", metadata);
        let safety = safety::classify("org.example.App", &info.metadata.permissions);
        assert_eq!(safety.rating, Rating::Unsafe);
    }
}
