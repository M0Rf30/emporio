//! Watching configuration files, so edits show up while the app runs.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use notify::{EventKind, RecursiveMode, Watcher as _};

use crate::{Error, Result};

/// Changes closer together than this count as one (editors write files in several steps).
const QUIET: Duration = Duration::from_millis(150);

/// `path` with its directory made absolute and symlink-free (the file itself may not exist).
fn resolve(path: &std::path::Path) -> PathBuf {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => std::path::Path::new("."),
    };
    match (parent.canonicalize(), path.file_name()) {
        (Ok(dir), Some(name)) => dir.join(name),
        _ => path.to_path_buf(),
    }
}

/// Calls a callback, on a background thread, after files change. Dropping it stops watching.
///
/// Parent directories are watched, not the files, so editors that replace a file by renaming
/// a temporary one over it (and files that do not exist yet) are still noticed.
pub struct Watcher {
    _inner: notify::RecommendedWatcher,
}

impl Watcher {
    /// Watches `files`; `on_change` runs once per burst of changes to any of them. Files whose
    /// directory does not exist are skipped, and an error is returned only when nothing at
    /// all can be watched.
    pub fn new(files: &[PathBuf], on_change: impl Fn() + Send + 'static) -> Result<Watcher> {
        Watcher::with_quiet(files, QUIET, on_change)
    }

    /// [`Watcher::new`] with a custom quiet period: how long without changes ends a burst.
    pub fn with_quiet(
        files: &[PathBuf],
        quiet: Duration,
        on_change: impl Fn() + Send + 'static,
    ) -> Result<Watcher> {
        // Events carry absolute, resolved paths; compare against the same form. A file that is
        // a symlink (into a dotfiles repository, say) is edited where it points, so its
        // target is watched too.
        let files: Vec<PathBuf> = files
            .iter()
            .flat_map(|f| {
                let path = resolve(f);
                let target = f.canonicalize().ok().filter(|t| *t != path);
                std::iter::once(path).chain(target)
            })
            .collect();
        let wanted: HashSet<PathBuf> = files.iter().cloned().collect();
        let (tx, rx) = mpsc::channel::<()>();
        let mut inner = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            // Reading a file is an access event: ignoring those keeps reloads from retriggering.
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            if event.paths.iter().any(|p| wanted.contains(p)) {
                tx.send(()).ok();
            }
        })
        .map_err(|e| Error::Io(std::io::Error::other(e)))?;

        let dirs: HashSet<PathBuf> = files
            .iter()
            .filter_map(|f| {
                f.parent().map(|d| {
                    if d.as_os_str().is_empty() {
                        PathBuf::from(".")
                    } else {
                        d.to_path_buf()
                    }
                })
            })
            .collect();
        let mut watched = 0;
        for dir in &dirs {
            match inner.watch(dir, RecursiveMode::NonRecursive) {
                Ok(()) => watched += 1,
                Err(e) => log::warn!("cannot watch {}: {e}", dir.display()),
            }
        }
        if watched == 0 && !dirs.is_empty() {
            return Err(Error::Io(std::io::Error::other(
                "no directory could be watched",
            )));
        }

        // Ends when the watcher (which owns the sender) is dropped.
        std::thread::spawn(move || {
            while rx.recv().is_ok() {
                while rx.recv_timeout(quiet).is_ok() {}
                on_change();
            }
        });
        Ok(Watcher { _inner: inner })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    fn wait_for(count: &AtomicUsize, at_least: usize) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if count.load(Ordering::SeqCst) >= at_least {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn reports_edits_replacements_and_creations_but_not_reads_or_strangers() {
        let dir = std::env::temp_dir().join(format!("emporio-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (watched, later, other) = (
            dir.join("curated.yaml"),
            dir.join("later.yaml"),
            dir.join("other.yaml"),
        );
        std::fs::write(&watched, "rows:\n").unwrap();

        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let _watcher = Watcher::new(&[watched.clone(), later.clone()], move || {
            c.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();

        // Reading and unrelated files stay quiet.
        std::fs::read_to_string(&watched).unwrap();
        std::fs::write(&other, "x").unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(count.load(Ordering::SeqCst), 0);

        std::fs::write(&watched, "rows: []\n").unwrap();
        assert!(wait_for(&count, 1), "in-place edit");

        // Atomic replace, as editors do.
        let tmp = dir.join("curated.yaml.tmp");
        std::fs::write(&tmp, "rows: [] # new\n").unwrap();
        std::fs::rename(&tmp, &watched).unwrap();
        assert!(wait_for(&count, 2), "rename over the file");

        std::fs::write(&later, "rows:\n").unwrap();
        assert!(wait_for(&count, 3), "file created after watching started");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn edits_through_a_symlink_into_another_directory() {
        let root = std::env::temp_dir().join(format!("emporio-watch-link-{}", std::process::id()));
        let (config, dotfiles) = (root.join("config"), root.join("dotfiles"));
        std::fs::create_dir_all(&config).unwrap();
        std::fs::create_dir_all(&dotfiles).unwrap();
        let (link, target) = (config.join("config.yaml"), dotfiles.join("emporio.yaml"));
        std::fs::write(&target, "a: 1\n").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let _watcher = Watcher::new(std::slice::from_ref(&link), move || {
            c.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        std::fs::write(&target, "a: 2\n").unwrap();
        assert!(wait_for(&count, 1), "edit of the symlink's target");
        std::fs::remove_dir_all(&root).ok();
    }
}
