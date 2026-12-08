//! xdg-desktop-portal's permission store over D-Bus: the portal permissions of one app
//! (see [`emporio_core::portal`]). Blocking; run on the background executor.

use std::collections::HashMap;

use emporio_core::portal::{PERMISSIONS, PortalState};
use zbus::{Connection, OwnedVariant};

const NAME: &str = "org.freedesktop.impl.portal.PermissionStore";
const PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";
/// A table or entry that was never written.
const NOT_FOUND: &str = "org.freedesktop.portal.Error.NotFound";

fn not_found(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::MethodError(name, _, _) if name.as_str() == NOT_FOUND)
}

/// The state of every [`PERMISSIONS`] entry for `app_id`, in that order.
pub fn read(app_id: &str) -> zbus::Result<Vec<PortalState>> {
    futures::executor::block_on(async {
        let connection = Connection::session().await?;
        let mut states = Vec::with_capacity(PERMISSIONS.len());
        for permission in &PERMISSIONS {
            let reply = connection
                .call_method(
                    Some(NAME),
                    PATH,
                    Some(NAME),
                    "Lookup",
                    &(permission.table, permission.id),
                )
                .await;
            let stored = match reply {
                Ok(message) => {
                    let (mut apps, _data): (HashMap<String, Vec<String>>, OwnedVariant) =
                        message.body().deserialize()?;
                    apps.remove(app_id)
                }
                Err(e) if not_found(&e) => None,
                Err(e) => return Err(e),
            };
            states.push(permission.state(stored.as_deref()));
        }
        Ok(states)
    })
}

/// Stores an answer for `PERMISSIONS[index]`, or deletes it (`None`) so the portal asks again.
pub fn write(app_id: &str, index: usize, allowed: Option<bool>) -> zbus::Result<()> {
    let permission = &PERMISSIONS[index];
    futures::executor::block_on(async {
        let connection = Connection::session().await?;
        let reply = match allowed {
            Some(allowed) => {
                connection
                    .call_method(
                        Some(NAME),
                        PATH,
                        Some(NAME),
                        "SetPermission",
                        &(
                            permission.table,
                            true,
                            permission.id,
                            app_id,
                            permission.value(allowed),
                        ),
                    )
                    .await
            }
            None => {
                connection
                    .call_method(
                        Some(NAME),
                        PATH,
                        Some(NAME),
                        "DeletePermission",
                        &(permission.table, permission.id, app_id),
                    )
                    .await
            }
        };
        match reply {
            Ok(_) => Ok(()),
            // Nothing stored is what deleting asks for.
            Err(e) if allowed.is_none() && not_found(&e) => Ok(()),
            Err(e) => Err(e),
        }
    })
}
