//! Disk cache for remote icons and screenshots: `$XDG_CACHE_HOME/emporio/images`.

use std::fs::{self, File};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::Result;
use crate::flathub::{agent, http_error};

/// `$XDG_CACHE_HOME/emporio`.
pub(crate) fn cache_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("emporio")
}

#[derive(Clone)]
pub struct ImageCache {
    dir: PathBuf,
    agent: ureq::Agent,
}

impl Default for ImageCache {
    fn default() -> ImageCache {
        ImageCache::new()
    }
}

/// Stable 64-bit FNV-1a, so file names survive restarts and toolchain upgrades.
pub(crate) fn fnv1a(data: impl AsRef<[u8]>) -> u64 {
    data.as_ref()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
        })
}

/// `<fnv hex>.<ext>`; the extension comes from the URL path when it looks like one.
fn file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let ext = path
        .rsplit('/')
        .next()
        .and_then(|segment| segment.rsplit_once('.'))
        .map(|(_, ext)| ext)
        .filter(|ext| {
            (1..=5).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        });
    match ext {
        Some(ext) => format!("{:016x}.{}", fnv1a(url), ext.to_ascii_lowercase()),
        None => format!("{:016x}", fnv1a(url)),
    }
}

impl ImageCache {
    pub fn new() -> ImageCache {
        ImageCache {
            dir: cache_dir().join("images"),
            agent: agent(Duration::from_secs(60)),
        }
    }

    /// The cached file for `url`, downloading it first if missing. Blocking.
    pub fn fetch(&self, url: &str) -> Result<PathBuf> {
        let path = self.dir.join(file_name(url));
        if path.is_file() {
            return Ok(path);
        }
        fs::create_dir_all(&self.dir)?;
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let tmp = path.with_extension(format!(
            "tmp{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let download = || -> Result<()> {
            let mut body = self.agent.get(url).call().map_err(http_error)?.into_body();
            io::copy(&mut body.as_reader(), &mut File::create(&tmp)?)?;
            Ok(fs::rename(&tmp, &path)?)
        };
        download().inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })?;
        Ok(path)
    }

    /// The cached file for `url` if present; never touches the network.
    pub fn cached(&self, url: &str) -> Option<PathBuf> {
        Some(self.dir.join(file_name(url))).filter(|path| path.is_file())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv_known_vectors() {
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a("foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn names_keep_the_extension() {
        assert_eq!(file_name("a"), "af63dc4c8601ec8c");
        let name = file_name("https://dl.flathub.org/media/x/image-1_orig.PNG?v=2");
        assert!(name.ends_with(".png") && name.len() == 16 + 4, "{name}");
        assert_eq!(
            file_name("https://example.org/a.png"),
            format!("{:016x}.png", fnv1a("https://example.org/a.png"))
        );
        assert!(!file_name("https://example.org/dir.d/file").contains('.'));
    }

    #[test]
    fn cached_never_downloads() {
        let cache = ImageCache {
            dir: std::env::temp_dir().join("emporio-nonexistent-images"),
            ..ImageCache::new()
        };
        assert_eq!(cache.cached("https://example.org/a.png"), None);
    }
}
