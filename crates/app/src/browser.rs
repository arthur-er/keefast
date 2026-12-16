//! Browser integration in the app: bridges the native hosts' socket to the Workspace, which
//! answers them. The socket is served from when browser integration is first turned on. Turned
//! off, the socket stays served and the Workspace answers every host that keefast is not running,
//! which makes the hosts end.
//!
//! Requests that need the user (Pairing, Access, captured logins) wait in the Workspace; the UI
//! sees them in the workspace snapshot and answers them with commands.

use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;

use keefast_native_host::ipc::{self, Replies, Server, ServerEvent};
use keefast_workspace::{BrowserHandled, ConnectionId, Outgoing, Workspace};

use crate::core::AppCore;

#[derive(Default)]
pub struct BrowserBridge {
    replies: HashMap<ConnectionId, Replies>,
    server: Option<Server>,
    /// Why the app can't serve the native hosts, if it can't: another keefast serves them, or
    /// there is nowhere private to serve them from.
    serve_error: Option<io::Error>,
}

impl BrowserBridge {
    /// Sends replies to the hosts they are for, if those are still connected.
    pub fn send(&self, replies: impl IntoIterator<Item = Outgoing>) {
        for Outgoing {
            connection,
            message,
        } in replies
        {
            if let Some(host) = self.replies.get(&connection) {
                host.send(message);
            }
        }
    }

    pub fn serve_error(&self) -> Option<&io::Error> {
        self.serve_error.as_ref()
    }
}

/// Serves the native hosts, if not already, trying again if it failed to before.
pub fn serve(core: &Arc<AppCore>) {
    let mut bridge = core
        .browser
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if bridge.server.is_some() {
        return;
    }
    bridge.serve_error = None;
    let (events, received) = mpsc::channel();
    let server = ipc::socket_path()
        .and_then(|path| Server::start(path, move |event| events.send(event).is_ok()));
    match server {
        Ok(server) => bridge.server = Some(server),
        Err(error) => {
            eprintln!("keefast: can't serve the browser: {error}");
            bridge.serve_error = Some(error);
            return;
        }
    }
    drop(bridge);
    let core = Arc::clone(core);
    thread::spawn(move || {
        while let Ok(event) = received.recv() {
            on_event(&core, event);
        }
    });
}

fn on_event(core: &Arc<AppCore>, event: ServerEvent) {
    match event {
        ServerEvent::Opened(id, replies) => {
            let mut bridge = core
                .browser
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            bridge.replies.insert(ConnectionId(id), replies);
        }
        ServerEvent::Message(id, message) => {
            let connection = ConnectionId(id);
            let handled = core.update_with_clipboard(|workspace, clipboard| {
                workspace.handle_browser_request_with_clipboard(
                    connection,
                    &String::from_utf8_lossy(&message),
                    clipboard,
                )
            });
            finish_message(core, connection, handled);
        }
        ServerEvent::Closed(id) => {
            core.browser
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .replies
                .remove(&ConnectionId(id));
            core.update(|workspace| workspace.disconnect_browser(ConnectionId(id)));
        }
    }
}

/// Sends a browser request's reply, then autosaves when the request edited a Vault, as a pick in
/// the command palette remembers its Access decision and may add the site to the Entry
/// (`keefast-pick-entry`, `keefast-fill-form`), and starts the clipboard's clear timer when
/// keefast copied for the extension (`keefast-copy-field`, `keefast-copy-generated`). The
/// extension's Lock Vaults locks every Vault as the Tray's Lock all Vaults does (`lock-database`),
/// and its Open keefast brings the window to the front (`keefast-focus-app`), from the Tray if it
/// is hidden there.
fn finish_message(core: &Arc<AppCore>, connection: ConnectionId, handled: BrowserHandled) {
    let bridge = core
        .browser
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    bridge.send(handled.reply.map(|message| Outgoing {
        connection,
        message,
    }));
    drop(bridge);
    if handled.edited {
        core.autosave();
    }
    if handled.copied && core.read(Workspace::clipboard_clears_in).is_some() {
        core.clear_clipboard_when_due();
    }
    if handled.lock_vaults {
        core.lock_with(|workspace, clipboard| workspace.lock_all(clipboard));
    }
    if handled.bring_to_front {
        core.bring_to_front();
    }
}

/// Turns browser integration on or off, answering the hosts it settles. Turned on, it serves the
/// native hosts.
pub fn set_enabled(core: &Arc<AppCore>, enabled: bool) {
    let replies = core.update(|workspace| workspace.set_browser_integration(enabled));
    core.browser
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .send(replies);
    if enabled {
        serve(core);
    }
}

/// Sends replies to the hosts they are for.
pub fn send(core: &AppCore, replies: impl IntoIterator<Item = Outgoing>) {
    core.browser
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .send(replies);
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use keefast_workspace::{
        BrowserHandled, ConnectionId, SaveStatus, UnlockSecrets, VaultLocation,
    };

    use super::finish_message;
    use crate::core::tests::core;

    fn status_after_browser_edit(autosave: bool, edited: bool) -> SaveStatus {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.kdbx");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/keepassxc-kdbx4.kdbx"
            ),
            &path,
        )
        .unwrap();
        let (core, _) = core();
        let vault = core.update(|workspace| {
            workspace.set_autosave(autosave);
            let vault = workspace
                .open_vault(
                    &VaultLocation::Local(path.clone()),
                    &UnlockSecrets::password("fixture-password"),
                )
                .unwrap();
            // An unsaved edit, as a pick in the command palette leaves.
            workspace
                .pair_browser(
                    vault,
                    "Browser",
                    "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                )
                .unwrap();
            vault
        });
        assert!(core.read(|workspace| workspace.vault(vault).unwrap().has_unsaved_changes()));

        finish_message(
            &core,
            ConnectionId(1),
            BrowserHandled {
                reply: None,
                edited,
                ..BrowserHandled::default()
            },
        );

        let started = Instant::now();
        loop {
            let status = core.read(|workspace| workspace.save_status());
            if status != SaveStatus::Saving || started.elapsed() > Duration::from_secs(60) {
                return status;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_vault_a_browser_request_edited_is_autosaved_when_autosave_is_on() {
        assert_eq!(status_after_browser_edit(true, true), SaveStatus::Saved);
        assert_eq!(status_after_browser_edit(false, true), SaveStatus::Unsaved);
        assert_eq!(status_after_browser_edit(true, false), SaveStatus::Unsaved);
    }

    /// The fixture Vault, unlocked in a new core.
    fn unlocked() -> (
        std::sync::Arc<crate::core::AppCore>,
        std::sync::Arc<crate::core::tests::Recorder>,
        keefast_workspace::VaultId,
        tempfile::TempDir,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.kdbx");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/keepassxc-kdbx4.kdbx"
            ),
            &path,
        )
        .unwrap();
        let (core, recorder) = core();
        let vault = core.update(|workspace| {
            workspace
                .open_vault(
                    &VaultLocation::Local(path.clone()),
                    &UnlockSecrets::password("fixture-password"),
                )
                .unwrap()
        });
        (core, recorder, vault, dir)
    }

    #[test]
    fn lock_vaults_from_the_extension_locks_every_vault() {
        let (core, recorder, vault, _dir) = unlocked();

        finish_message(
            &core,
            ConnectionId(1),
            BrowserHandled {
                lock_vaults: true,
                ..BrowserHandled::default()
            },
        );

        assert!(core.read(|workspace| workspace.vault(vault).is_none()));
        assert!(core.read(|workspace| workspace.locked_vault(vault).is_some()));
        // Locking doesn't bring keefast to the front.
        assert_eq!(*recorder.fronts.lock().unwrap(), 0);
    }

    #[test]
    fn open_keefast_from_the_extension_brings_the_window_to_the_front() {
        let (core, recorder, vault, _dir) = unlocked();

        finish_message(
            &core,
            ConnectionId(1),
            BrowserHandled {
                bring_to_front: true,
                ..BrowserHandled::default()
            },
        );

        assert_eq!(*recorder.fronts.lock().unwrap(), 1);
        // It changes nothing else.
        assert!(core.read(|workspace| workspace.vault(vault).is_some()));

        finish_message(&core, ConnectionId(1), BrowserHandled::default());
        assert_eq!(*recorder.fronts.lock().unwrap(), 1);
    }
}
