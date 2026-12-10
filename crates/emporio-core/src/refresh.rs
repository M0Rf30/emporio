//! When state read earlier is due to be read again: the decisions behind the refresh paths,
//! apart from the UI that runs them.

use std::path::PathBuf;
use std::time::SystemTime;

/// How long Explore's Flathub data is shown to a window opened later before being fetched
/// again (a process kept in the background outlives it by days).
const EXPLORE_MAX_AGE: i64 = 60 * 60;

const DAY: i64 = 24 * 60 * 60;

/// Whether any of `paths` (see [`crate::install::watch_paths`]) was modified at or after
/// `since`. Changes older than a read that already happened (emporio's own jobs touch
/// `.changed` before the read their end triggers) are not news.
pub fn changed_since(paths: &[PathBuf], since: SystemTime) -> bool {
    paths.iter().any(|path| {
        std::fs::metadata(path)
            .and_then(|m| m.modified())
            .is_ok_and(|modified| modified >= since)
    })
}

/// Whether the periodic update check is due: `interval` minutes (0 turns checks off) since
/// the last one started, at Unix time `last`, or no check has run yet.
pub fn update_check_due(now: i64, last: Option<i64>, interval: u32) -> bool {
    interval > 0 && last.is_none_or(|last| now - last >= i64::from(interval) * 60)
}

/// Whether Explore data fetched at Unix time `loaded` is too old to show at `now`: an hour
/// old, or from another UTC day (the app of the day changes at midnight UTC).
pub fn explore_stale(now: i64, loaded: i64) -> bool {
    now - loaded >= EXPLORE_MAX_AGE || now.div_euclid(DAY) != loaded.div_euclid(DAY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn checks_come_due_after_the_interval_and_never_when_off() {
        assert!(update_check_due(0, None, 30));
        assert!(!update_check_due(0, None, 0));
        assert!(!update_check_due(10_000, Some(0), 0));
        assert!(!update_check_due(30 * 60 - 1, Some(0), 30));
        assert!(update_check_due(30 * 60, Some(0), 30));
        // A shorter interval from a reloaded configuration applies to the very next tick.
        assert!(update_check_due(6 * 60 * 60, Some(0), 5));
    }

    #[test]
    fn explore_goes_stale_by_age_and_at_midnight_utc() {
        let noon = 12 * 3600;
        assert!(!explore_stale(noon + 59 * 60, noon));
        assert!(explore_stale(noon + 3600, noon));
        let late = DAY - 60;
        assert!(explore_stale(DAY + 60, late));
        assert!(!explore_stale(late + 30, late));
    }

    #[test]
    fn only_modifications_since_the_read_count() {
        let dir = std::env::temp_dir().join(format!("emporio-refresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let changed = dir.join(".changed");
        let missing = dir.join("missing");
        std::fs::write(&changed, "").unwrap();
        let modified = std::fs::metadata(&changed).unwrap().modified().unwrap();

        let paths = [missing, changed];
        assert!(changed_since(&paths, modified));
        assert!(!changed_since(&paths, modified + Duration::from_secs(1)));
        assert!(!changed_since(&[], modified));
        std::fs::remove_dir_all(&dir).ok();
    }
}
