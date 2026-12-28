//! Restarting and shutting down through logind (`org.freedesktop.login1`) on the system bus.
//! Needs nothing else: firmware asks for it on systems without systemd-sysupdate too.

use futures_lite::future::block_on;
use zbus::Connection;

use crate::sysupdate::{call_interactive, describe, proxy};

const LOGIN: &str = "org.freedesktop.login1";
const LOGIN_PATH: &str = "/org/freedesktop/login1";
const LOGIN_MANAGER: &str = "org.freedesktop.login1.Manager";

/// What ends the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Reboot,
    /// For firmware that is only applied by a cold start.
    PowerOff,
}

/// Asks logind to do `action`, letting it ask for authentication; blocks. The error is in
/// words for the user.
pub fn power(action: Power) -> Result<(), String> {
    block_on(async { request(&Connection::system().await?, action).await })
        .map_err(|e| describe(&e))
}

async fn request(conn: &Connection, action: Power) -> zbus::Result<()> {
    let manager = proxy(conn, LOGIN, LOGIN_PATH, LOGIN_MANAGER).await?;
    let method = match action {
        Power::Reboot => "Reboot",
        Power::PowerOff => "PowerOff",
    };
    call_interactive(&manager, method, &true).await
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use zbus::connection::Builder;

    use super::*;

    struct MockLogin(Arc<Mutex<Vec<String>>>);

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl MockLogin {
        fn reboot(&self, interactive: bool) {
            self.0
                .lock()
                .unwrap()
                .push(format!("Reboot({interactive})"));
        }

        fn power_off(&self, interactive: bool) {
            self.0
                .lock()
                .unwrap()
                .push(format!("PowerOff({interactive})"));
        }
    }

    #[test]
    fn restart_and_shutdown_go_to_logind() {
        let (server_end, client_end) = std::os::unix::net::UnixStream::pair().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let guid = zbus::Guid::generate();
        let (_server, client) = block_on(async {
            futures_lite::future::zip(
                async {
                    Builder::unix_stream(server_end)
                        .server(guid)
                        .p2p()
                        .serve_at(LOGIN_PATH, MockLogin(calls.clone()))
                        .build()
                        .await
                        .unwrap()
                },
                async {
                    Builder::unix_stream(client_end)
                        .p2p()
                        .build()
                        .await
                        .unwrap()
                },
            )
            .await
        });
        block_on(request(&client, Power::Reboot)).unwrap();
        block_on(request(&client, Power::PowerOff)).unwrap();
        assert_eq!(*calls.lock().unwrap(), ["Reboot(true)", "PowerOff(true)"]);
    }
}
