//! `.flatpak` single-file bundles.
//!
//! A bundle is one serialized GVariant of OSTree's static-delta superblock type,
//! `(a{sv}tayay<commit>aya(uayttay)a(yaytt))`, with no header of its own. Its first member is a
//! metadata dictionary: `ref`, `origin`, `runtime-repo`, `metadata` (the app's metadata keyfile),
//! `appdata` (gzipped appstream XML), `icon-64` / `icon-128` (PNG bytes), `ostree.endianness`,
//! and next to them the commit's content as inline `deltas/…` parts, which make up nearly
//! all of the file.
//!
//! Only that dictionary is of interest, so it is read in place: the end of the first member is the
//! last framing offset of the file, the dictionary's own framing offsets are at its end, and
//! every entry is a `{sv}` tuple whose key end offset is the last word of the tuple. Entries are
//! read by seeking, so the delta parts (tens of megabytes) are never loaded. Installing is left
//! to `flatpak install --bundle`, which also verifies the content.
//!
//! GVariant layout rules used here (little-endian data): a container's offset size is 1, 2, 4
//! or 8 bytes, the smallest that holds the container's size; the framing offsets of a tuple
//! come in reverse order at its end, those of an array in order; members align to their type
//! (8 for `{sv}` and `v`).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;

use crate::appstream::{Catalog, component_for};
use crate::flatpakref::valid_id;
use crate::images::{cache_dir, fnv1a};
use crate::keyfile::KeyFile;
use crate::{App, Error, Icon, RefKind, Result};

/// Largest dictionary value read (icons and appdata are kilobytes); bigger ones are skipped.
const MAX_VALUE: u64 = 16 << 20;
/// Most dictionary entries accepted.
const MAX_ENTRIES: u64 = 4096;
/// Longest dictionary key read.
const MAX_KEY: u64 = 256;

/// The dictionary entries read; everything else is skipped without being loaded.
const WANTED: [&str; 8] = [
    "ref",
    "origin",
    "runtime-repo",
    "metadata",
    "appdata",
    "icon-64",
    "icon-128",
    "ostree.endianness",
];

/// What a bundle says about the app inside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Bundle {
    pub kind: RefKind,
    pub id: String,
    pub arch: String,
    pub branch: String,
    /// `origin`: the repository the bundle was exported from, when it records one.
    pub origin: Option<String>,
    /// `runtime-repo`: where flatpak fetches the runtime from.
    pub runtime_repo: Option<String>,
    /// The app's `metadata` keyfile, as text.
    pub metadata: String,
    /// An app page for the bundle: appstream data when it carries any, else just the id.
    pub app: App,
}

/// A bundle read and kept as a local file.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub info: Bundle,
    /// The file `flatpak install --bundle` is given.
    pub file: PathBuf,
}

/// Whether `path` looks like a bundle: a `.flatpak` extension, or the start flatpak gives
/// every bundle it writes, a dictionary whose first key is `flatpak`.
pub fn is_bundle(path: &Path) -> bool {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("flatpak"))
    {
        return true;
    }
    let mut start = [0u8; 8];
    File::open(path)
        .and_then(|mut f| f.read_exact(&mut start))
        .is_ok_and(|()| &start == b"flatpak\0")
}

/// Reads a bundle's header and puts its icon in the image cache. Blocking.
pub fn load(path: &Path) -> Result<Loaded> {
    let (mut info, icon) = parse(path)?;
    if let Some(bytes) = icon {
        let dir = cache_dir().join("bundle");
        fs::create_dir_all(&dir)?;
        let file = dir.join(format!("{:016x}-{}.png", fnv1a(&bytes), info.id));
        if !file.is_file() {
            // Never leave a truncated icon under its final name: the name is a hash of the bytes.
            let temp = file.with_extension(format!("png.{}.tmp", std::process::id()));
            fs::write(&temp, &bytes)?;
            fs::rename(&temp, &file)?;
        }
        info.app.icon = Some(Icon::Local(file));
    }
    Ok(Loaded {
        info,
        file: path.to_path_buf(),
    })
}

/// A dictionary value, by the types bundles use.
enum Value {
    Text(String),
    Bytes(Vec<u8>),
    Byte(u8),
}

impl Value {
    fn text(self) -> Option<String> {
        match self {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    fn bytes(self) -> Option<Vec<u8>> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }
}

fn parse(path: &Path) -> Result<(Bundle, Option<Vec<u8>>)> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut entries = read_dictionary(&mut file, len)?;
    if matches!(entries.remove("ostree.endianness"), Some(Value::Byte(b'B'))) {
        return Err(not_a_bundle(crate::fl!("core-bundle-big-endian")));
    }
    let full_ref = entries
        .remove("ref")
        .and_then(Value::text)
        .ok_or_else(|| not_a_bundle(crate::fl!("core-bundle-no-ref")))?;
    let (kind, id, arch, branch) = split_ref(&full_ref)?;
    let mut text = |key: &str| {
        entries
            .remove(key)
            .and_then(Value::text)
            .filter(|t| !t.is_empty())
    };
    let (origin, runtime_repo, metadata) = (
        text("origin"),
        text("runtime-repo"),
        text("metadata").unwrap_or_default(),
    );
    let remote = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut app = entries
        .remove("appdata")
        .and_then(Value::bytes)
        .and_then(|gz| appdata(&gz, &id, &remote))
        .unwrap_or_default();
    app.id = id.clone();
    if app.name.is_empty() {
        app.name = id.clone();
    }
    app.bundle = Some(full_ref);
    app.runtime = KeyFile::parse(&metadata)
        .get("Application", "runtime")
        .map(str::to_string);
    app.remote = remote;
    let icon = ["icon-128", "icon-64"]
        .iter()
        .find_map(|key| entries.remove(*key).and_then(Value::bytes))
        .filter(|b| !b.is_empty());
    let info = Bundle {
        kind,
        id,
        arch,
        branch,
        origin,
        runtime_repo,
        metadata,
        app,
    };
    Ok((info, icon))
}

/// The app's component in the bundle's gzipped appstream XML.
fn appdata(gz: &[u8], id: &str, remote: &str) -> Option<App> {
    let reader = BufReader::new(GzDecoder::new(gz));
    match Catalog::parse_reader(reader, Path::new(""), remote) {
        Ok(parsed) => component_for(parsed.apps, id),
        Err(e) => {
            log::warn!("bundle appdata: {e}");
            None
        }
    }
}

/// `app/<id>/<arch>/<branch>` or `runtime/…`, with every part validated: they end up on
/// command lines and in paths.
fn split_ref(full: &str) -> Result<(RefKind, String, String, String)> {
    let mut parts = full.split('/');
    let kind = match parts.next() {
        Some("app") => RefKind::App,
        Some("runtime") => RefKind::Runtime,
        _ => return Err(not_a_bundle(crate::fl!("core-bundle-bad-ref", full = full))),
    };
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(id), Some(arch), Some(branch), None)
            if valid_id(id) && valid_id(arch) && valid_id(branch) =>
        {
            Ok((kind, id.into(), arch.into(), branch.into()))
        }
        _ => Err(not_a_bundle(crate::fl!("core-bundle-bad-ref", full = full))),
    }
}

fn not_a_bundle(why: String) -> Error {
    Error::Parse(crate::fl!("core-bundle-prefix", why = why))
}

/// The smallest GVariant offset size (bytes) for a container of `size` bytes.
fn offset_size(size: u64) -> u64 {
    match size {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        0x1_0000..=0xffff_ffff => 4,
        _ => 8,
    }
}

fn read_at(file: &mut File, offset: u64, len: u64) -> Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0; len as usize];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

/// Little-endian unsigned integers of 1 to 8 bytes.
fn le(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .rev()
        .fold(0, |acc, &b| (acc << 8) | u64::from(b))
}

fn read_word(file: &mut File, offset: u64, size: u64) -> Result<u64> {
    read_at(file, offset, size).map(|b| le(&b))
}

/// The entries of the metadata dictionary whose key is in [`WANTED`].
fn read_dictionary(file: &mut File, len: u64) -> Result<HashMap<String, Value>> {
    // The top-level tuple's last framing offset is where its first member, the dictionary,
    // ends.
    let top = offset_size(len);
    if len < top {
        return Err(not_a_bundle(crate::fl!("core-bundle-too-short")));
    }
    let dict_end = read_word(file, len - top, top)?;
    let size = offset_size(dict_end);
    if dict_end > len - top || dict_end < size {
        return Err(not_a_bundle(crate::fl!("core-bundle-no-metadata")));
    }
    // An array of variable-size items ends with the end offset of each item.
    let table_start = read_word(file, dict_end - size, size)?;
    let table_len = dict_end.saturating_sub(table_start);
    if table_start >= dict_end
        || table_len % size != 0
        || table_len / size > MAX_ENTRIES
        || table_start < table_len / size
    {
        return Err(not_a_bundle(crate::fl!("core-bundle-bad-dict")));
    }
    let table = read_at(file, table_start, table_len)?;
    let mut entries = HashMap::new();
    let mut previous: u64 = 0;
    for end in table.chunks_exact(size as usize).map(le) {
        let start = previous.next_multiple_of(8);
        previous = end;
        if end > table_start {
            return Err(not_a_bundle(crate::fl!("core-bundle-bad-entry")));
        }
        if let Some((key, value)) = read_entry(file, start, end)? {
            // The first one wins, as in flatpak's `g_variant_lookup`: a later duplicate
            // must not change what is shown of what gets installed.
            entries.entry(key).or_insert(value);
        }
    }
    Ok(entries)
}

/// One `{sv}` entry spanning `start..end`; `None` for keys and types that are not wanted.
fn read_entry(file: &mut File, start: u64, end: u64) -> Result<Option<(String, Value)>> {
    let bad = || not_a_bundle(crate::fl!("core-bundle-bad-entry"));
    let size = end.checked_sub(start).ok_or_else(bad)?;
    let osz = offset_size(size);
    if size < osz {
        return Err(bad());
    }
    // The key's end offset is the tuple's only framing offset; the value comes last.
    let key_end = read_word(file, end - osz, osz)?;
    if key_end == 0 || key_end > size - osz {
        return Err(bad());
    }
    if key_end - 1 > MAX_KEY {
        return Ok(None);
    }
    let key = read_at(file, start, key_end - 1)?;
    let Some(key) = std::str::from_utf8(&key)
        .ok()
        .filter(|k| WANTED.contains(k))
        .map(str::to_string)
    else {
        return Ok(None);
    };
    // A variant is its data, a NUL, then its type string.
    let value_start = start + key_end.next_multiple_of(8);
    let value_end = end - osz;
    if value_start > value_end || value_end - value_start > MAX_VALUE {
        return Ok(None);
    }
    let mut bytes = read_at(file, value_start, value_end - value_start)?;
    let Some(split) = bytes.iter().rposition(|&b| b == 0) else {
        return Err(bad());
    };
    let signature = bytes.split_off(split + 1);
    bytes.pop();
    let value = match signature.as_slice() {
        b"s" => match bytes.pop() {
            Some(0) => String::from_utf8(bytes).ok().map(Value::Text),
            _ => None,
        },
        b"ay" => Some(Value::Bytes(bytes)),
        b"y" => bytes.first().copied().map(Value::Byte),
        _ => None,
    };
    Ok(value.map(|v| (key, v)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn pad(buf: &mut Vec<u8>, to: usize) {
        while !buf.len().is_multiple_of(to) {
            buf.push(0);
        }
    }

    /// Appends the framing offsets of a container: the smallest size that fits the whole.
    fn frame(mut body: Vec<u8>, offsets: &[u64]) -> Vec<u8> {
        let osz = [1u64, 2, 4]
            .into_iter()
            .find(|&n| (body.len() as u64) + n * (offsets.len() as u64) < (1u64 << (8 * n)))
            .unwrap_or(8);
        for off in offsets {
            body.extend_from_slice(&off.to_le_bytes()[..osz as usize]);
        }
        body
    }

    /// `{sv}`: key, NUL, the variant (data, NUL, signature) at an 8-byte boundary, then the
    /// key's end offset.
    fn entry(key: &str, signature: &str, data: &[u8]) -> Vec<u8> {
        let mut e = key.as_bytes().to_vec();
        e.push(0);
        let key_end = e.len() as u64;
        pad(&mut e, 8);
        e.extend_from_slice(data);
        e.push(0);
        e.extend_from_slice(signature.as_bytes());
        frame(e, &[key_end])
    }

    fn text(key: &str, value: &str) -> Vec<u8> {
        let mut data = value.as_bytes().to_vec();
        data.push(0);
        entry(key, "s", &data)
    }

    /// A superblock around `entries`: the dictionary, then the other members as filler.
    fn bundle(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut dict = Vec::new();
        let mut ends = Vec::new();
        for e in entries {
            pad(&mut dict, 8);
            dict.extend_from_slice(e);
            ends.push(dict.len() as u64);
        }
        let mut file = frame(dict, &ends);
        let dict_end = file.len() as u64;
        pad(&mut file, 8);
        file.extend_from_slice(&[0; 8]); // timestamp
        let after_t = file.len() as u64;
        file.extend_from_slice(&[7; 32]); // `to` checksum; `from` is empty
        let after_to = file.len() as u64;
        file.extend_from_slice(b"commit");
        let after_commit = file.len() as u64;
        // Offsets: dictionary, from, to, commit, parent, entries (reversed on disk).
        let offsets = [
            dict_end,
            after_t,
            after_to,
            after_commit,
            after_commit,
            after_commit,
        ];
        let rev: Vec<u64> = offsets.iter().rev().copied().collect();
        frame(file, &rev)
    }

    const APPDATA: &str = "<components version=\"0.16\"><component type=\"desktop-application\">\
        <id>org.x.App</id><name>X</name><summary>Does x</summary>\
        <description><p>About X.</p></description></component></components>";

    fn gzip(text: &str) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(text.as_bytes()).unwrap();
        gz.finish().unwrap()
    }

    fn scratch(name: &str, bytes: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "emporio-bundle-{name}-{}.flatpak",
            std::process::id()
        ));
        fs::write(&path, bytes).unwrap();
        path
    }

    /// Entries of different sizes (so different offset widths), a skipped bulky part, and
    /// the keys flatpak writes.
    #[test]
    fn reads_the_metadata_dictionary() {
        let metadata = "[Application]\nname=org.x.App\nruntime=org.gnome.Platform/x86_64/47\n";
        let icon: Vec<u8> = (0..300).map(|i| i as u8).collect();
        let bytes = bundle(&[
            entry("flatpak", "u", &[1, 0, 0x89, 0xe5]),
            text("ref", "app/org.x.App/x86_64/stable"),
            text("metadata", metadata),
            entry("appdata", "ay", &gzip(APPDATA)),
            entry("icon-64", "ay", &[1, 2, 3]),
            entry("icon-128", "ay", &icon),
            text(
                "runtime-repo",
                "https://flathub.org/repo/flathub.flatpakrepo",
            ),
            text("collection-id", ""),
            entry("ostree.endianness", "y", b"l"),
            entry("deltas/AB/0", "ay", &vec![9; 70_000]),
        ]);
        let path = scratch("synthetic", &bytes);
        assert!(is_bundle(&path));
        let (info, icon_bytes) = parse(&path).unwrap();
        fs::remove_file(&path).unwrap();

        assert_eq!(info.kind, RefKind::App);
        assert_eq!(
            (info.id.as_str(), info.arch.as_str(), info.branch.as_str()),
            ("org.x.App", "x86_64", "stable")
        );
        assert_eq!(info.origin, None);
        assert_eq!(
            info.runtime_repo.as_deref(),
            Some("https://flathub.org/repo/flathub.flatpakrepo")
        );
        assert_eq!(info.metadata, metadata);
        assert_eq!(
            (info.app.name.as_str(), info.app.summary.as_str()),
            ("X", "Does x")
        );
        assert_eq!(
            info.app.runtime.as_deref(),
            Some("org.gnome.Platform/x86_64/47")
        );
        assert_eq!(
            info.app.bundle.as_deref(),
            Some("app/org.x.App/x86_64/stable")
        );
        // The larger icon wins.
        assert_eq!(icon_bytes.as_deref(), Some(icon.as_slice()));
    }

    #[test]
    fn a_bundle_without_appdata_still_has_an_id() {
        let bytes = bundle(&[
            text("ref", "runtime/org.x.Platform/aarch64/1"),
            text("origin", "https://x.example/repo"),
        ]);
        let path = scratch("bare", &bytes);
        let (info, icon) = parse(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(info.kind, RefKind::Runtime);
        assert_eq!(info.app.name, "org.x.Platform");
        assert_eq!(info.origin.as_deref(), Some("https://x.example/repo"));
        assert!(icon.is_none());
    }

    #[test]
    fn a_repeated_key_does_not_replace_the_first() {
        let real = "[Context]\nfilesystems=host;\n";
        let bytes = bundle(&[
            text("ref", "app/org.x.App/x86_64/stable"),
            text("metadata", real),
            text("ref", "app/org.y.Other/x86_64/stable"),
            text("metadata", "[Context]\n"),
        ]);
        let path = scratch("duplicate", &bytes);
        let (info, _) = parse(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(info.id, "org.x.App");
        assert_eq!(info.metadata, real);
    }

    #[test]
    fn rejects_files_that_are_not_bundles() {
        let hostile_ref = bundle(&[text("ref", "app/../x/y/z")]);
        let no_ref = bundle(&[text("origin", "https://x.example/repo")]);
        let big_endian = bundle(&[
            text("ref", "app/org.x.App/x86_64/stable"),
            entry("ostree.endianness", "y", b"B"),
        ]);
        let mut cut = bundle(&[text("ref", "app/org.x.App/x86_64/stable")]);
        cut.truncate(cut.len() - 5);
        for (name, bytes) in [
            ("empty", Vec::new()),
            ("text", b"[Flatpak Ref]\nName=org.x.App\n".to_vec()),
            ("zeros", vec![0; 64]),
            ("ones", vec![0xff; 64]),
            ("hostile-ref", hostile_ref),
            ("no-ref", no_ref),
            ("big-endian", big_endian),
            ("truncated", cut),
        ] {
            let path = scratch(name, &bytes);
            let result = parse(&path);
            fs::remove_file(&path).unwrap();
            assert!(result.is_err(), "{name} was accepted");
        }
    }

    #[test]
    fn recognizes_bundles_by_extension_or_first_key() {
        let dir = std::env::temp_dir();
        let named = dir.join(format!("emporio-bundle-ext-{}.FLATPAK", std::process::id()));
        fs::write(&named, b"x").unwrap();
        let sniffed = scratch("sniff", &bundle(&[entry("flatpak", "u", &[1, 0, 0, 0])]));
        let other = dir.join(format!("emporio-bundle-other-{}.bin", std::process::id()));
        fs::write(&other, b"[Flatpak Ref]\n").unwrap();
        assert!(is_bundle(&named));
        let renamed = sniffed.with_extension("bin");
        fs::rename(&sniffed, &renamed).unwrap();
        assert!(is_bundle(&renamed));
        assert!(!is_bundle(&other));
        for f in [named, renamed, other] {
            fs::remove_file(f).unwrap();
        }
    }

    /// Parses the bundle the user downloaded; run with `--ignored --nocapture`.
    #[test]
    #[ignore = "reads ~/Scaricati/orf-flatpak-x86_64/orf-0.1.2-x86_64.flatpak"]
    fn real_bundle() {
        let path = PathBuf::from(std::env::var("HOME").unwrap())
            .join("Scaricati/orf-flatpak-x86_64/orf-0.1.2-x86_64.flatpak");
        assert!(is_bundle(&path));
        let start = std::time::Instant::now();
        let (info, icon) = parse(&path).unwrap();
        println!("parsed in {:?}", start.elapsed());
        println!(
            "id={} name={} arch={} branch={} origin={:?} runtime={:?} runtime-repo={:?}",
            info.id,
            info.app.name,
            info.arch,
            info.branch,
            info.origin,
            info.app.runtime,
            info.runtime_repo
        );
        println!(
            "summary={:?} releases={}",
            info.app.summary,
            info.app.releases.len()
        );
        assert_eq!(info.id, "io.github.m0rf30.Orf");
        assert_eq!(
            (info.arch.as_str(), info.branch.as_str()),
            ("x86_64", "stable")
        );
        assert_eq!(info.app.name, "orf");
        assert_eq!(info.app.summary, "A Soulseek client");
        assert!(!info.app.description.is_empty());
        assert!(info.metadata.contains("[Application]"));
        assert!(icon.is_some_and(|png| png.starts_with(b"\x89PNG")));
        assert_eq!(
            info.runtime_repo.as_deref(),
            Some("https://flathub.org/repo/flathub.flatpakrepo")
        );
    }
}
