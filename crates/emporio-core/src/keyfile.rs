//! A minimal GKeyFile (`repo/config`, `metadata`, override files) reader and writer.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

/// Groups in file order; each group's keys in file order. Comments and blank lines dropped.
/// A group or key named again is merged as GKeyFile (which flatpak reads these files with)
/// does, so both are unique: same-named groups join, and the last value of a key wins.
#[derive(Clone, Debug, Default)]
pub struct KeyFile {
    pub groups: Vec<(String, Vec<(String, String)>)>,
}

impl KeyFile {
    /// Lenient parse: lines that are neither a group header nor `key=value` are ignored, and
    /// keys before the first group are dropped.
    pub fn parse(text: &str) -> KeyFile {
        let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
        // Indexed, as a file from the network may repeat them many times over.
        let mut group_at: HashMap<&str, usize> = HashMap::new();
        let mut key_at: HashMap<(usize, &str), usize> = HashMap::new();
        let mut current = None;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                current = Some(*group_at.entry(name).or_insert_with(|| {
                    groups.push((name.to_string(), Vec::new()));
                    groups.len() - 1
                }));
            } else if let Some((key, value)) = line.split_once('=')
                && let Some(group) = current
            {
                let (key, value) = (key.trim_end(), value.trim_start().to_string());
                let keys = &mut groups[group].1;
                match key_at.entry((group, key)) {
                    Entry::Occupied(at) => keys[*at.get()].1 = value,
                    Entry::Vacant(at) => {
                        at.insert(keys.len());
                        keys.push((key.to_string(), value));
                    }
                }
            }
        }
        KeyFile { groups }
    }

    /// The value of `key` in the group named `group`.
    pub fn get(&self, group: &str, key: &str) -> Option<&str> {
        let (_, keys) = self.groups.iter().find(|(name, _)| name == group)?;
        keys.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// The file as text; groups without keys are left out.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for (name, keys) in self.groups.iter().filter(|(_, keys)| !keys.is_empty()) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!("[{name}]\n"));
            for (key, value) in keys {
                out.push_str(&format!("{key}={value}\n"));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "\
[core]
repo_version=1
# a comment

[remote \"flathub\"]
url = https://dl.flathub.org/repo/
xa.title=Flathub
xa.disable=true
";

    #[test]
    fn groups_keys_and_comments() {
        let kf = KeyFile::parse(CONFIG);
        let names: Vec<_> = kf.groups.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["core", "remote \"flathub\""]);
        assert_eq!(kf.groups[0].1.len(), 1);
        assert_eq!(
            kf.get("remote \"flathub\"", "url"),
            Some("https://dl.flathub.org/repo/")
        );
        assert_eq!(kf.get("remote \"flathub\"", "xa.disable"), Some("true"));
        assert_eq!(kf.get("core", "url"), None);
        assert_eq!(kf.get("nope", "url"), None);
    }

    #[test]
    fn repeated_groups_and_keys_merge_as_gkeyfile_does() {
        let kf = KeyFile::parse("[a]\nx=1\ny=1\n[b]\nx=9\n[a]\nx=2\nz=3\nz=4\n");
        assert_eq!(kf.get("a", "x"), Some("2"));
        assert_eq!(kf.get("a", "y"), Some("1"));
        assert_eq!(kf.get("a", "z"), Some("4"));
        assert_eq!(kf.serialize(), "[a]\nx=2\ny=1\nz=4\n\n[b]\nx=9\n");
    }

    #[test]
    fn values_keep_inner_equals() {
        let kf = KeyFile::parse("[Application]\ncommand=a=b\n");
        assert_eq!(kf.get("Application", "command"), Some("a=b"));
    }
}
