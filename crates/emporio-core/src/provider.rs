//! Result sets for `org.gnome.Shell.SearchProvider2`: the same catalog search and blocklists
//! as the store's own search field. The D-Bus plumbing lives in the frontend.

use crate::Icon;
use crate::appstream::Catalog;
use crate::config::Policy;

/// Results returned per search; the shell shows a handful.
pub const MAX_RESULTS: usize = 20;

/// App ids matching `terms` (all of them must match), best first, without blocked apps.
pub fn initial_results(catalog: &Catalog, policy: &Policy, terms: &[String]) -> Vec<String> {
    catalog
        .search(&terms.join(" "), usize::MAX)
        .into_iter()
        .filter(|app| !policy.is_blocked(&app.id))
        .take(MAX_RESULTS)
        .map(|app| app.id.clone())
        .collect()
}

/// A narrower search: the results for `terms` that were also among `previous`, in the new
/// ranking.
pub fn subsearch_results(
    catalog: &Catalog,
    policy: &Policy,
    previous: &[String],
    terms: &[String],
) -> Vec<String> {
    catalog
        .search(&terms.join(" "), usize::MAX)
        .into_iter()
        .filter(|app| previous.contains(&app.id) && !policy.is_blocked(&app.id))
        .take(MAX_RESULTS)
        .map(|app| app.id.clone())
        .collect()
}

/// What the shell shows for one result.
#[derive(Clone, Debug, PartialEq)]
pub struct Meta {
    pub id: String,
    pub name: String,
    pub description: String,
    pub icon: Option<Icon>,
}

/// Metadata for `ids`, in order; ids that are not in the catalog are left out.
pub fn result_metas(catalog: &Catalog, ids: &[String]) -> Vec<Meta> {
    ids.iter()
        .filter_map(|id| catalog.get(id))
        .map(|app| Meta {
            id: app.id.clone(),
            name: app.name.clone(),
            description: app.summary.clone(),
            icon: app.icon.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Distribution, Environment};
    use crate::{Installation, Remote, Scope};

    /// A path unique to this call, so parallel tests never share files.
    fn unique(stem: &str) -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "emporio-provider-{}-{n}-{stem}",
            std::process::id()
        ))
    }

    /// A catalog parsed from appstream XML in a temp directory.
    fn catalog(apps: &[(&str, &str, &str)]) -> Catalog {
        let dir = unique("catalog");
        let active = dir.join("appstream/test/x86_64/active");
        std::fs::create_dir_all(&active).unwrap();
        let mut xml = String::from("<components version=\"0.16\">");
        for (id, name, summary) in apps {
            xml.push_str(&format!(
                "<component type=\"desktop-application\"><id>{id}</id><name>{name}</name><summary>{summary}</summary>\
                 <icon type=\"cached\">{id}.png</icon></component>"
            ));
        }
        xml.push_str("</components>");
        std::fs::write(active.join("appstream.xml"), xml).unwrap();
        let installation = Installation {
            scope: Scope::User,
            path: dir.clone(),
        };
        let remote = Remote {
            scope: Scope::User,
            name: "test".into(),
            title: None,
            url: String::new(),
            enabled: true,
            disabled: false,
            priority: crate::DEFAULT_PRIORITY,
        };
        let catalog = Catalog::load(&[(installation, remote)], "x86_64");
        std::fs::remove_dir_all(dir).unwrap();
        catalog
    }

    fn blocking(ids: &[&str]) -> Distribution {
        let text = format!("blocklists:\n  - block: [{}]\n", ids.join(", "));
        let path = unique("blocklist.yaml");
        std::fs::write(&path, text).unwrap();
        let config = Config {
            yaml_blocklist_paths: vec![path.clone()],
            ..Config::default()
        };
        let dist = Distribution {
            policy: Policy::load(&config, &Environment::fixed(&["C"], &[])),
            ..Distribution::default()
        };
        std::fs::remove_file(path).unwrap();
        dist
    }

    fn terms(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_string).collect()
    }

    const APPS: [(&str, &str, &str); 3] = [
        (
            "org.gimp.GIMP",
            "GIMP",
            "Create images and edit photographs",
        ),
        ("org.kde.krita", "Krita", "Digital painting, like GIMP"),
        ("com.google.Chrome", "Google Chrome", "Browse the web"),
    ];

    #[test]
    fn initial_results_rank_and_skip_blocked() {
        let catalog = catalog(&APPS);
        let open = Distribution::default();
        // The id tail and name rank above a mention in a summary.
        assert_eq!(
            initial_results(&catalog, &open.policy, &terms("gimp")),
            ["org.gimp.GIMP", "org.kde.krita"]
        );
        assert!(initial_results(&catalog, &open.policy, &[]).is_empty());
        assert!(initial_results(&catalog, &open.policy, &terms("gimp chrome")).is_empty());

        let blocked = blocking(&["org.gimp.GIMP"]);
        assert_eq!(
            initial_results(&catalog, &blocked.policy, &terms("gimp")),
            ["org.kde.krita"]
        );
    }

    #[test]
    fn subsearch_narrows_the_previous_results() {
        let catalog = catalog(&APPS);
        let open = Distribution::default();
        let previous = initial_results(&catalog, &open.policy, &terms("gimp"));
        assert_eq!(
            subsearch_results(&catalog, &open.policy, &previous, &terms("gimp kri")),
            ["org.kde.krita"]
        );
        // Apps outside the previous set stay out even when they match.
        assert!(
            subsearch_results(
                &catalog,
                &open.policy,
                &["org.kde.krita".to_string()],
                &terms("chrome")
            )
            .is_empty()
        );
        assert!(subsearch_results(&catalog, &open.policy, &[], &terms("gimp")).is_empty());
    }

    #[test]
    fn metas_keep_order_and_skip_unknown_ids() {
        let catalog = catalog(&APPS);
        let ids = [
            "com.google.Chrome".to_string(),
            "no.such.App".to_string(),
            "org.gimp.GIMP".to_string(),
        ];
        let metas = result_metas(&catalog, &ids);
        assert_eq!(
            metas.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["Google Chrome", "GIMP"]
        );
        assert_eq!(metas[1].description, "Create images and edit photographs");
    }
}
