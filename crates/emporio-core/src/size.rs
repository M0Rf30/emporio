//! Size of a deployed ref on disk.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// Bytes of the regular files under `root`, without following symlinks. A deploy is made of
/// hard links into the ostree repo, so each inode counts once. Unreadable entries count as 0.
pub fn dir_size(root: &Path) -> u64 {
    let mut total = 0;
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            let kind = meta.file_type();
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() && (meta.nlink() < 2 || seen.insert((meta.dev(), meta.ino())))
            {
                total += meta.len();
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn counts_files_once_and_skips_symlinks() {
        let root = std::env::temp_dir().join(format!("emporio-size-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/one"), [0u8; 100]).unwrap();
        fs::write(root.join("a/b/two"), [0u8; 50]).unwrap();
        fs::hard_link(root.join("a/one"), root.join("a/b/one-again")).unwrap();
        symlink(root.join("a/one"), root.join("link")).unwrap();
        symlink(&root, root.join("a/loop")).unwrap();
        assert_eq!(dir_size(&root), 150);
        assert_eq!(dir_size(&root.join("missing")), 0);
        fs::remove_dir_all(root).unwrap();
    }
}
