//! Blocklists and EOL overrides, with Bazaar's semantics.
//!
//! An app id is hidden when a TXT blocklist lists it, or when YAML blocklists block it
//! with a priority strictly better (lower number) than the best priority allowing it.
//! Blocklists whose conditions do not hold are ignored. `block`/`allow` ids are literal,
//! `block-regex`/`allow-regex` must match the whole id. Installed apps and updates are
//! never affected; the policy only filters what the store offers.

use std::collections::HashSet;
use std::path::Path;

use regex::Regex;
use serde::Deserialize;

use super::{Config, Environment};
use crate::{Error, Result};

/// Ids read from a TXT blocklist at most.
const MAX_TXT_IDS: usize = 2048;

#[derive(Deserialize, Default)]
struct RawRoot {
    blocklists: Option<Vec<RawRule>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct RawRule {
    priority: Option<i32>,
    conditions: Option<Vec<RawCondition>>,
    allow: Option<Vec<String>>,
    allow_regex: Option<Vec<String>>,
    block: Option<Vec<String>>,
    block_regex: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct RawCondition {
    match_envvar: Option<RawEnvvar>,
    match_locale: Option<RawLocale>,
    post_process: Option<String>,
}

#[derive(Deserialize, Default)]
struct RawEnvvar {
    var: Option<String>,
    regex: Option<String>,
}

#[derive(Deserialize, Default)]
struct RawLocale {
    regex: Option<String>,
}

/// A condition's verdict. Bazaar skips a condition it cannot evaluate (empty, or an invalid
/// regex) instead of failing the blocklist.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Verdict {
    Holds,
    Fails,
    Skipped,
}

/// Anchored at the start of the subject only, like `G_REGEX_ANCHORED`.
fn start_anchored(pattern: &str) -> std::result::Result<Regex, regex::Error> {
    Regex::new(&format!(r"\A(?:{pattern})"))
}

fn verdict(c: &RawCondition, env: &Environment) -> Verdict {
    let invert = match c.post_process.as_deref() {
        None | Some("identity") => false,
        Some("invert") => true,
        Some(other) => {
            log::warn!("blocklist: unknown post-process {other:?}, using identity");
            false
        }
    };
    if c.match_envvar.is_none() && c.match_locale.is_none() {
        log::warn!("blocklist: empty condition ignored");
        return Verdict::Skipped;
    }
    let mut holds = false;
    if let Some(m) = &c.match_envvar {
        match (&m.var, &m.regex) {
            (Some(var), Some(regex)) => {
                let Ok(re) = start_anchored(regex)
                    .inspect_err(|e| log::warn!("blocklist: invalid regex {regex:?}: {e}"))
                else {
                    return Verdict::Skipped;
                };
                holds = env.var(var).is_some_and(|value| re.is_match(&value)) != invert;
            }
            _ => log::warn!("blocklist: match-envvar needs a var and a regex"),
        }
    }
    if !holds && let Some(m) = &c.match_locale {
        match &m.regex {
            Some(regex) => {
                let Ok(re) = start_anchored(regex)
                    .inspect_err(|e| log::warn!("blocklist: invalid regex {regex:?}: {e}"))
                else {
                    return Verdict::Skipped;
                };
                holds = env.locales.iter().any(|l| re.is_match(l)) != invert;
            }
            None => log::warn!("blocklist: match-locale needs a regex"),
        }
    }
    if holds {
        Verdict::Holds
    } else {
        Verdict::Fails
    }
}

/// A set of ids: literals, and regexes that must match the whole id. Each regex is compiled
/// on its own, so one pattern's syntax (an extended-mode `#` comment, flags) cannot leak into
/// the others.
#[derive(Default)]
struct IdSet {
    literals: HashSet<String>,
    regexes: Vec<Regex>,
}

impl IdSet {
    fn is_match(&self, id: &str) -> bool {
        self.literals.contains(id) || self.regexes.iter().any(|re| re.is_match(id))
    }

    fn is_empty(&self) -> bool {
        self.literals.is_empty() && self.regexes.is_empty()
    }
}

/// One blocklist's id sets.
struct Matchers {
    allow: IdSet,
    block: IdSet,
}

/// Compiles `pattern` as a whole-id match. The closing parenthesis goes on its own line in
/// the second attempt, so a trailing extended-mode comment does not swallow it.
fn full_regex(pattern: &str) -> std::result::Result<Regex, regex::Error> {
    Regex::new(pattern)?;
    Regex::new(&format!(r"\A(?:{pattern})\z"))
        .or_else(|_| Regex::new(&format!("\\A(?:{pattern}\n)\\z")))
}

fn full_match(literals: Option<&[String]>, regexes: Option<&[String]>) -> IdSet {
    let mut set = IdSet {
        literals: literals.unwrap_or_default().iter().cloned().collect(),
        regexes: Vec::new(),
    };
    for pattern in regexes.unwrap_or_default() {
        match full_regex(pattern) {
            Ok(re) => set.regexes.push(re),
            Err(e) => log::warn!("blocklist: invalid regular expression {pattern:?}: {e}"),
        }
    }
    set
}

struct Rule {
    priority: i32,
    matchers: Matchers,
}

/// What the store may show: the composition of every configured blocklist.
#[derive(Default)]
pub struct Policy {
    rules: Vec<Rule>,
    txt: HashSet<String>,
    eol_overrides: HashSet<String>,
}

impl std::fmt::Debug for Policy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Policy")
            .field("rules", &self.rules.len())
            .field("txt", &self.txt.len())
            .field("eol_overrides", &self.eol_overrides.len())
            .finish()
    }
}

impl Policy {
    /// Reads every blocklist file named by `config`; unreadable or malformed files are logged
    /// and skipped. [`Policy::try_load`] is the fail-closed variant.
    pub fn load(config: &Config, env: &Environment) -> Policy {
        let (policy, errors) = Policy::load_collecting(config, env);
        for e in errors {
            log::warn!("{e}");
        }
        policy
    }

    /// Like [`Policy::load`], but an error in any blocklist file named by `config` fails the
    /// load: a blocklist that cannot be read must not mean "allow everything".
    pub fn try_load(config: &Config, env: &Environment) -> Result<Policy> {
        match Policy::load_collecting(config, env) {
            (policy, errors) if errors.is_empty() => Ok(policy),
            (_, errors) => Err(Error::Parse(errors.join("; "))),
        }
    }

    fn load_collecting(config: &Config, env: &Environment) -> (Policy, Vec<String>) {
        let mut policy = Policy::default();
        let mut errors = Vec::new();
        for path in &config.yaml_blocklist_paths {
            if let Err(e) = policy.add_yaml_file(path, env) {
                errors.push(format!("blocklist {}: {e}", path.display()));
            }
        }
        for path in &config.txt_blocklist_paths {
            match std::fs::read_to_string(path) {
                Ok(text) => policy.add_txt(&text),
                Err(e) => errors.push(format!("blocklist {}: {e}", path.display())),
            }
        }
        policy.override_eol(config.override_eol_markings.iter().cloned());
        (policy, errors)
    }

    pub fn add_yaml_file(&mut self, path: &Path, env: &Environment) -> Result<()> {
        self.add_yaml(&std::fs::read_to_string(path)?, env)
    }

    /// Adds a YAML blocklist file's content.
    pub fn add_yaml(&mut self, text: &str, env: &Environment) -> Result<()> {
        let root: Option<RawRoot> =
            serde_saphyr::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
        for raw in root.unwrap_or_default().blocklists.unwrap_or_default() {
            if raw.allow.is_none()
                && raw.allow_regex.is_none()
                && raw.block.is_none()
                && raw.block_regex.is_none()
            {
                log::warn!("blocklist: empty blocklist ignored");
                continue;
            }
            // Every condition must hold; a skipped one does not count.
            if raw
                .conditions
                .iter()
                .flatten()
                .any(|c| verdict(c, env) == Verdict::Fails)
            {
                continue;
            }
            let matchers = Matchers {
                allow: full_match(raw.allow.as_deref(), raw.allow_regex.as_deref()),
                block: full_match(raw.block.as_deref(), raw.block_regex.as_deref()),
            };
            if !matchers.allow.is_empty() || !matchers.block.is_empty() {
                self.rules.push(Rule {
                    priority: raw.priority.unwrap_or(0),
                    matchers,
                });
            }
        }
        Ok(())
    }

    /// Adds a newline-separated blocklist: `#` comment lines and blank lines are skipped,
    /// ids are literal (no regex).
    pub fn add_txt(&mut self, text: &str) {
        let ids = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'));
        let mut ids = ids.peekable();
        self.txt
            .extend(ids.by_ref().take(MAX_TXT_IDS).map(str::to_string));
        if ids.peek().is_some() {
            log::warn!("blocklist: only the first {MAX_TXT_IDS} ids of a TXT blocklist are used");
        }
    }

    /// Hides the end-of-life warning for these app ids.
    pub fn override_eol(&mut self, ids: impl IntoIterator<Item = String>) {
        self.eol_overrides.extend(ids);
    }

    /// Whether the store must not offer `id`.
    pub fn is_blocked(&self, id: &str) -> bool {
        if self.txt.contains(id) {
            return true;
        }
        let (mut allowed, mut blocked) = (i32::MAX, i32::MAX);
        for rule in &self.rules {
            if rule.priority < allowed && rule.matchers.allow.is_match(id) {
                allowed = rule.priority;
            }
            if rule.priority < blocked && rule.matchers.block.is_match(id) {
                blocked = rule.priority;
            }
        }
        allowed > blocked
    }

    /// Whether the app page must not warn that `id` is end-of-life.
    pub fn eol_overridden(&self, id: &str) -> bool {
        self.eol_overrides.contains(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Environment {
        Environment::fixed(
            &["ar_SA.UTF-8", "ar_SA", "ar", "C"],
            &[
                ("XDG_CURRENT_DESKTOP", "KDE"),
                ("PATH", "/usr/bin:/usr/local/bin:/bin"),
            ],
        )
    }

    fn policy(yaml: &str, env: &Environment) -> Policy {
        let mut p = Policy::default();
        p.add_yaml(yaml, env).unwrap();
        p
    }

    /// The first example of Bazaar's docs (indentation included).
    const DOC_EXAMPLE: &str = "
  blocklists:
    - priority: 0
      block-regex:
        # block all ids matching this regex unconditionally
        - com\\.place\\..*
    - priority: -1 # lower number = more priority
      conditions:
        - match-locale:
            # only apply this rule if we have the Arabic locale
            regex: ar
      allow:
        - com.place.App3
        - com.place.App5
      allow-regex:
        - com\\.place\\..*\\.ar
    - priority: -1
      conditions:
        - match-locale:
            regex: en.*
          # invert the result of this condition; so all locales which don't match
          # the regex
          post-process: invert
        - match-envvar:
            var: PATH
            regex: .*/usr/local/bin.*
      block:
        - com.other.App1
      allow:
        - com.place.App1
        - com.place.App2
";

    #[test]
    fn docs_example_with_arabic_locale() {
        let p = policy(DOC_EXAMPLE, &env());
        // Blocked by the regex at priority 0, except where the Arabic rule (-1) allows.
        assert!(p.is_blocked("com.place.Other"));
        assert!(!p.is_blocked("com.place.App3") && !p.is_blocked("com.place.App5"));
        assert!(!p.is_blocked("com.place.Thing.ar") && p.is_blocked("com.place.Thing.fr"));
        // The third blocklist applies too (locale is not English, PATH has /usr/local/bin).
        assert!(p.is_blocked("com.other.App1"));
        assert!(!p.is_blocked("com.place.App1") && !p.is_blocked("com.place.App2"));
        assert!(!p.is_blocked("org.unrelated.App"));
    }

    #[test]
    fn docs_example_with_english_locale_drops_conditional_blocklists() {
        let en = Environment::fixed(
            &["en_US.UTF-8", "en_US", "en", "C"],
            &[("PATH", "/usr/local/bin")],
        );
        let p = policy(DOC_EXAMPLE, &en);
        // Arabic allow rule is out and the inverted en.* condition fails.
        assert!(p.is_blocked("com.place.App3") && p.is_blocked("com.place.App1"));
        assert!(!p.is_blocked("com.other.App1"));
    }

    #[test]
    fn lower_priority_number_wins_and_allow_wins_ties() {
        let p = policy(
            "blocklists:\n  - priority: 1\n    block: [a.B]\n  - priority: 2\n    allow: [a.B]\n",
            &env(),
        );
        assert!(p.is_blocked("a.B"));
        let p = policy(
            "blocklists:\n  - priority: 2\n    block: [a.B]\n  - priority: 1\n    allow: [a.B]\n",
            &env(),
        );
        assert!(!p.is_blocked("a.B"));
        let p = policy("blocklists:\n  - block: [a.B]\n  - allow: [a.B]\n", &env());
        assert!(!p.is_blocked("a.B"), "equal priorities allow");
        let p = policy(
            "blocklists:\n  - priority: -5\n    block: [a.B]\n  - priority: 3\n    allow: [a.B]\n",
            &env(),
        );
        assert!(p.is_blocked("a.B"), "negative priorities are the strongest");
    }

    #[test]
    fn literals_are_not_regexes_and_regexes_match_the_whole_id() {
        let p = policy(
            "blocklists:\n  - block: [com.example.App]\n    block-regex: ['org\\.kde\\..*']\n",
            &env(),
        );
        assert!(p.is_blocked("com.example.App"));
        assert!(
            !p.is_blocked("comXexampleXApp"),
            "dots in plain ids are literal"
        );
        assert!(!p.is_blocked("com.example.App2"));
        assert!(
            p.is_blocked("org.kde.kate")
                && !p.is_blocked("xorg.kde.kate")
                && !p.is_blocked("org.kde")
        );
    }

    #[test]
    fn invalid_regexes_are_skipped_not_fatal() {
        let p = policy(
            "blocklists:\n  - block-regex: ['(unclosed', 'good\\..*']\n",
            &env(),
        );
        assert!(p.is_blocked("good.App") && !p.is_blocked("(unclosed"));
    }

    #[test]
    fn envvar_conditions_and_invert() {
        let kde = "blocklists:\n  - block: [org.kde.kate]\n    conditions:\n      - match-envvar:\n          var: XDG_CURRENT_DESKTOP\n          regex: KDE\n";
        assert!(policy(kde, &env()).is_blocked("org.kde.kate"));
        assert!(
            !policy(
                kde,
                &Environment::fixed(&["C"], &[("XDG_CURRENT_DESKTOP", "GNOME")])
            )
            .is_blocked("org.kde.kate")
        );
        assert!(
            !policy(kde, &Environment::fixed(&["C"], &[])).is_blocked("org.kde.kate"),
            "unset variable never matches"
        );
        let inverted = kde.to_string() + "        post-process: invert\n";
        assert!(!policy(&inverted, &env()).is_blocked("org.kde.kate"));
        assert!(
            policy(&inverted, &Environment::fixed(&["C"], &[])).is_blocked("org.kde.kate"),
            "invert makes an unset variable hold"
        );
        // Matching is anchored at the start only: `KD` is a prefix of `KDE`, `DE` is not.
        assert!(policy(&kde.replace("regex: KDE", "regex: KD"), &env()).is_blocked("org.kde.kate"));
        assert!(
            !policy(&kde.replace("regex: KDE", "regex: DE"), &env()).is_blocked("org.kde.kate")
        );
    }

    #[test]
    fn locale_conditions_check_every_language_name() {
        let rule = |regex: &str, extra: &str| {
            format!(
                "blocklists:\n  - block: [a.B]\n    conditions:\n      - match-locale:\n          regex: {regex}\n{extra}"
            )
        };
        assert!(policy(&rule("ar", ""), &env()).is_blocked("a.B"));
        assert!(
            policy(&rule("C", ""), &env()).is_blocked("a.B"),
            "C is among the language names"
        );
        assert!(!policy(&rule("de", ""), &env()).is_blocked("a.B"));
        assert!(policy(&rule("de", "        post-process: invert\n"), &env()).is_blocked("a.B"));
    }

    #[test]
    fn all_conditions_must_hold_and_unusable_ones_are_skipped() {
        let both = "blocklists:\n  - block: [a.B]\n    conditions:\n      - match-envvar: {var: XDG_CURRENT_DESKTOP, regex: KDE}\n      - match-locale: {regex: de}\n";
        assert!(!policy(both, &env()).is_blocked("a.B"));
        let skipped = "blocklists:\n  - block: [a.B]\n    conditions:\n      - match-envvar: {var: PATH, regex: '(bad'}\n      - {}\n";
        assert!(policy(skipped, &env()).is_blocked("a.B"));
        let missing =
            "blocklists:\n  - block: [a.B]\n    conditions:\n      - match-envvar: {var: PATH}\n";
        assert!(
            !policy(missing, &env()).is_blocked("a.B"),
            "an envvar condition without regex fails"
        );
    }

    #[test]
    fn docs_faq_steam_example() {
        let yaml = "
blocklists:
  - priority: 1
    block:
      - io.github.kolunmi.Bazaar
      - com.valvesoftware.Steam
  - block:
      - org.kde.kate
      - org.kde.kwrite
    allow:
      - com.valvesoftware.Steam
    conditions:
      - match-envvar:
          var: XDG_CURRENT_DESKTOP
          regex: KDE
";
        assert!(
            !policy(yaml, &env()).is_blocked("com.valvesoftware.Steam"),
            "KDE allows Steam at priority 0"
        );
        let other = Environment::fixed(&["C"], &[("XDG_CURRENT_DESKTOP", "XFCE")]);
        assert!(policy(yaml, &other).is_blocked("com.valvesoftware.Steam"));
        assert!(!policy(yaml, &other).is_blocked("org.kde.kate"));
        assert!(policy(yaml, &env()).is_blocked("org.kde.kate"));
    }

    #[test]
    fn empty_blocklists_and_documents() {
        assert!(!policy("", &env()).is_blocked("a.B"));
        assert!(!policy("blocklists:\n  - priority: 1\n", &env()).is_blocked("a.B"));
        assert!(Policy::default().add_yaml("blocklists: [", &env()).is_err());
    }

    #[test]
    fn txt_blocklists() {
        let mut p = Policy::default();
        p.add_txt("# comments are supported\ncom.jetbrains.CLion\r\ncom.valvesoftware.Steam\n\n# empty lines are allowed\n\nio.neovim.nvim\nnet.lutris.Lutris");
        for id in [
            "com.jetbrains.CLion",
            "com.valvesoftware.Steam",
            "io.neovim.nvim",
            "net.lutris.Lutris",
        ] {
            assert!(p.is_blocked(id), "{id}");
        }
        assert!(!p.is_blocked("# comments are supported") && !p.is_blocked("com.jetbrains"));
        // Literal text, never a regex.
        p.add_txt("com\\.place\\..*\n");
        assert!(!p.is_blocked("com.place.App") && p.is_blocked("com\\.place\\..*"));
    }

    #[test]
    fn txt_beats_yaml_allow() {
        let mut p = policy("blocklists:\n  - priority: -1\n    allow: [a.B]\n", &env());
        p.add_txt("a.B\n");
        assert!(p.is_blocked("a.B"));
    }

    #[test]
    fn txt_blocklists_are_capped() {
        let mut p = Policy::default();
        let text: String = (0..MAX_TXT_IDS + 10)
            .map(|i| format!("a.App{i}\n"))
            .collect();
        p.add_txt(&text);
        assert!(
            p.is_blocked("a.App0")
                && p.is_blocked(&format!("a.App{}", MAX_TXT_IDS - 1))
                && !p.is_blocked(&format!("a.App{MAX_TXT_IDS}"))
        );
    }

    #[test]
    fn eol_overrides() {
        let mut p = Policy::default();
        p.override_eol([
            "com.obsproject.Studio".to_string(),
            "net.lutris.Lutris".to_string(),
        ]);
        assert!(p.eol_overridden("com.obsproject.Studio") && !p.eol_overridden("org.gimp.GIMP"));
        assert!(
            !p.is_blocked("com.obsproject.Studio"),
            "overriding EOL does not block"
        );
    }

    #[test]
    fn loads_files_named_by_the_config() {
        let dir = std::env::temp_dir().join(format!("emporio-blocklist-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.yaml"), "blocklists:\n  - block: [y.Y]\n").unwrap();
        std::fs::write(dir.join("b.txt"), "t.T\n").unwrap();
        std::fs::write(dir.join("config.yaml"), "yaml-blocklist-paths: [b.yaml, missing.yaml]\ntxt-blocklist-paths: [b.txt]\noverride-eol-markings: [e.E]\n").unwrap();
        let config = Config::load(&dir.join("config.yaml")).unwrap();
        let p = Policy::load(&config, &env());
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            p.is_blocked("y.Y")
                && p.is_blocked("t.T")
                && !p.is_blocked("e.E")
                && p.eol_overridden("e.E")
        );
    }

    #[test]
    fn extended_mode_comment_does_not_panic_or_leak() {
        let p = policy(
            "blocklists:\n  - block-regex:\n      - \"(?x) org\\\\.Foo # comment\"\n      - 'com\\.Bar'\n",
            &env(),
        );
        assert!(p.is_blocked("org.Foo"));
        assert!(!p.is_blocked("org.Foox"));
        assert!(p.is_blocked("com.Bar"));
    }

    #[test]
    fn unreadable_blocklist_fails_closed_in_try_load() {
        let config = Config {
            txt_blocklist_paths: vec!["/nonexistent/emporio-blocklist.txt".into()],
            ..Config::default()
        };
        assert!(Policy::try_load(&config, &env()).is_err());
        assert!(Policy::try_load(&Config::default(), &env()).is_ok());
    }

    #[test]
    fn txt_truncation_is_detected_with_duplicates() {
        let mut p = Policy::default();
        let mut text = String::from("dup.A\n");
        for i in 0..MAX_TXT_IDS + 5 {
            text.push_str(&format!("id.n{i}\n"));
        }
        p.add_txt(&text);
        assert!(p.is_blocked("dup.A") && !p.is_blocked(&format!("id.n{}", MAX_TXT_IDS + 4)));
    }
}
