//! Permissions that xdg-desktop-portal keeps in its permission store
//! (`org.freedesktop.impl.portal.PermissionStore`), outside the sandbox metadata: an app that
//! asks for the camera or to run in the background gets a dialog once, and the answer is
//! stored per app under a table and an id. The frontend reads and writes them over D-Bus.

/// One question a portal asks, as it is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortalPermission {
    pub table: &'static str,
    pub id: &'static str,
    allow: &'static [&'static str],
    deny: &'static [&'static str],
}

/// What the store holds for an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortalState {
    /// Nothing stored: the portal asks the next time.
    Unset,
    Allowed,
    Denied,
}

const YES: &[&str] = &["yes"];
const NO: &[&str] = &["no"];

/// The portal permissions the editor offers, in display order.
pub const PERMISSIONS: [PortalPermission; 7] = [
    PortalPermission {
        table: "background",
        id: "background",
        allow: YES,
        deny: NO,
    },
    PortalPermission {
        table: "notifications",
        id: "notification",
        allow: YES,
        deny: NO,
    },
    PortalPermission {
        table: "devices",
        id: "camera",
        allow: YES,
        deny: NO,
    },
    PortalPermission {
        table: "devices",
        id: "microphone",
        allow: YES,
        deny: NO,
    },
    PortalPermission {
        table: "devices",
        id: "speakers",
        allow: YES,
        deny: NO,
    },
    PortalPermission {
        table: "location",
        id: "location",
        // Accuracy, then the time of last use in seconds.
        allow: &["EXACT", "0"],
        deny: &["NONE", "0"],
    },
    PortalPermission {
        table: "screenshot",
        id: "screenshot",
        allow: YES,
        deny: NO,
    },
];

impl PortalPermission {
    /// The name of the permission.
    pub fn label(&self) -> String {
        match self.id {
            "background" => crate::fl!("core-portal-background-label"),
            "notification" => crate::fl!("core-portal-notifications-label"),
            "camera" => crate::fl!("core-portal-camera-label"),
            "microphone" => crate::fl!("core-portal-microphone-label"),
            "speakers" => crate::fl!("core-portal-speakers-label"),
            "location" => crate::fl!("core-portal-location-label"),
            _ => crate::fl!("core-portal-screenshot-label"),
        }
    }

    /// What allowing it does.
    pub fn description(&self) -> String {
        match self.id {
            "background" => crate::fl!("core-portal-background-text"),
            "notification" => crate::fl!("core-portal-notifications-text"),
            "camera" => crate::fl!("core-portal-camera-text"),
            "microphone" => crate::fl!("core-portal-microphone-text"),
            "speakers" => crate::fl!("core-portal-speakers-text"),
            "location" => crate::fl!("core-portal-location-text"),
            _ => crate::fl!("core-portal-screenshot-text"),
        }
    }

    /// The state behind the stored strings of one app (`None`: no entry).
    pub fn state(&self, stored: Option<&[String]>) -> PortalState {
        match stored.and_then(|values| values.first()) {
            // The portal's tri-state `ask` prompts again, like no entry.
            None => PortalState::Unset,
            Some(first) if first == "ask" => PortalState::Unset,
            Some(first) if first == self.deny[0] => PortalState::Denied,
            Some(_) => PortalState::Allowed,
        }
    }

    /// What to store for an answer.
    pub fn value(&self, allowed: bool) -> &'static [&'static str] {
        if allowed { self.allow } else { self.deny }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_round_trip() {
        for p in &PERMISSIONS {
            let stored = |allowed| {
                p.value(allowed)
                    .iter()
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
            };
            assert_eq!(p.state(Some(&stored(true))), PortalState::Allowed);
            assert_eq!(p.state(Some(&stored(false))), PortalState::Denied);
            assert_eq!(p.state(None), PortalState::Unset);
        }
        let ask = ["ask".to_string()];
        assert_eq!(PERMISSIONS[0].state(Some(&ask)), PortalState::Unset);
        // Location keeps any accuracy but NONE as allowed.
        let location = PERMISSIONS.iter().find(|p| p.table == "location").unwrap();
        let city = ["CITY".to_string(), "17".to_string()];
        assert_eq!(location.state(Some(&city)), PortalState::Allowed);
    }
}
