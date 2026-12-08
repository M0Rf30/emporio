//! A minimal GKeyFile (`repo/config`, `metadata`, override files) reader and writer.

/// Groups in file order; each group's keys in file order. Comments and blank lines dropped.
#[derive(Clone, Debug, Default)]
pub struct KeyFile {
    pub groups: Vec<(String, Vec<(String, String)>)>,
}

impl KeyFile {
    /// Lenient parse: lines that are neither a group header nor `key=value` are ignored, and
    /// keys before the first group are dropped.
    pub fn parse(text: &str) -> KeyFile {
        let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                groups.push((name.to_string(), Vec::new()));
            } else if let Some((key, value)) = line.split_once('=')
                && let Some((_, keys)) = groups.last_mut()
            {
                keys.push((key.trim_end().to_string(), value.trim_start().to_string()));
            }
        }
        KeyFile { groups }
    }

    /// The last value of `key` in the first group named `group`.
    pub fn get(&self, group: &str, key: &str) -> Option<&str> {
        let (_, keys) = self.groups.iter().find(|(name, _)| name == group)?;
        keys.iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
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
    fn values_keep_inner_equals() {
        let kf = KeyFile::parse("[Application]\ncommand=a=b\n");
        assert_eq!(kf.get("Application", "command"), Some("a=b"));
    }
}
