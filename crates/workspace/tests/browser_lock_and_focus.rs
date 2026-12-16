//! The Companion extension's Lock Vaults and Open keefast buttons, driven with real
//! NaCl-encrypted messages from a fake extension through a Workspace: `lock-database` from an
//! extension that proved a Pairing with an open Vault asks the app to lock every Vault, and
//! `keefast-focus-app` asks it to bring its window to the front, even while every Vault is
//! locked, but never more than once in a short while (ADR 0003).

mod support;

use std::sync::Arc;
use std::time::Duration;

use keefast_workspace::{BrowserHandled, ConnectionId, UnlockSecrets, VaultId, Workspace};
use serde_json::{Value, json};
use support::extension::{FakeExtension, Sent};
use support::{BROWSER_KDBX, FakeClipboard, FakeClock, FakeStorage, PASSWORD, personal_vault};

const CONNECTION: ConnectionId = ConnectionId(1);
const OTHER: ConnectionId = ConnectionId(2);

fn parse(reply: &str) -> Value {
    serde_json::from_str(reply).unwrap()
}

/// An extension paired as "Home" with the personal Vault, which it hasn't proven yet on this
/// connection.
struct Browser {
    workspace: Workspace,
    clock: Arc<FakeClock>,
    extension: FakeExtension,
    vault: VaultId,
    id_key: String,
}

impl Browser {
    fn paired() -> Self {
        let storage = Arc::new(FakeStorage::default().with_file(&personal_vault(), BROWSER_KDBX));
        let clock = Arc::new(FakeClock::at_unix_seconds(1_800_000_000));
        let mut workspace = Workspace::with_clock(storage, clock.clone());
        let vault = workspace
            .open_vault(&personal_vault(), &UnlockSecrets::password(PASSWORD))
            .unwrap();
        workspace.set_browser_integration(true);
        let extension = connect(&mut workspace, CONNECTION);
        workspace.handle_browser_request(CONNECTION, &extension.associate().json);
        let pairing = workspace.pending_pairing().unwrap();
        workspace.approve_pairing(pairing.id, "Home").unwrap();
        // Saved, so locking doesn't stop to ask about the Pairing as an unsaved change.
        workspace.save_vault(vault).unwrap();
        let id_key = extension.id_key();
        Self {
            workspace,
            clock,
            extension,
            vault,
            id_key,
        }
    }

    /// Proves the Pairing on this connection, as the extension does before anything else.
    fn prove_pairing(&mut self) {
        let sent = self.extension.test_associate("Home", &self.id_key);
        let reply = self.send(&sent).reply.unwrap();
        self.extension.open(&sent, &reply);
    }

    fn send(&mut self, sent: &Sent) -> BrowserHandled {
        self.send_on(CONNECTION, sent)
    }

    fn send_on(&mut self, connection: ConnectionId, sent: &Sent) -> BrowserHandled {
        self.workspace.handle_browser_request_with_clipboard(
            connection,
            &sent.json,
            &mut FakeClipboard::default(),
        )
    }

    fn lock_every_vault(&mut self) {
        let saves = self.workspace.lock_all(&mut FakeClipboard::default());
        assert!(saves.is_empty());
        assert!(self.workspace.readable_vaults().next().is_none());
    }
}

/// A new extension on `connection`, its session keys exchanged.
fn connect(workspace: &mut Workspace, connection: ConnectionId) -> FakeExtension {
    let mut extension = FakeExtension::new();
    let keys = workspace
        .handle_browser_request(connection, &extension.change_public_keys().json)
        .unwrap();
    extension.accept_keys(&parse(&keys));
    extension
}

/// The fields of a reply's message, sorted.
fn fields(message: &Value) -> Vec<String> {
    let mut fields: Vec<String> = message.as_object().unwrap().keys().cloned().collect();
    fields.sort_unstable();
    fields
}

#[test]
fn an_extension_that_proved_its_pairing_asks_keefast_to_lock() {
    let mut browser = Browser::paired();
    browser.prove_pairing();

    let sent = browser.extension.lock_database();
    let handled = browser.send(&sent);

    assert!(handled.lock_vaults);
    assert!(!handled.bring_to_front);
    let message = browser.extension.open(&sent, &handled.reply.unwrap());
    assert_eq!(message["action"], "lock-database");
    assert_eq!(fields(&message), ["action", "nonce", "success", "version"]);
    // The app locks once the reply is sent: handling the request alone locks nothing.
    assert!(browser.workspace.vault(browser.vault).is_some());
}

#[test]
fn an_extension_that_has_not_proven_a_pairing_cannot_lock() {
    let mut browser = Browser::paired();

    let handled = browser.send(&browser.extension.lock_database());

    assert!(!handled.lock_vaults);
    assert_eq!(parse(&handled.reply.unwrap())["errorCode"], "8");
}

#[test]
fn an_unpaired_extension_cannot_lock_even_with_a_wrong_key() {
    let mut browser = Browser::paired();
    let stranger = connect(&mut browser.workspace, OTHER);
    let sent = stranger.test_associate("Home", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=");
    let refused = browser.send_on(OTHER, &sent);
    assert_eq!(parse(&refused.reply.unwrap())["errorCode"], "8");

    let handled = browser.send_on(OTHER, &stranger.lock_database());

    assert!(!handled.lock_vaults);
    assert_eq!(parse(&handled.reply.unwrap())["errorCode"], "8");
}

#[test]
fn a_revoked_pairing_cannot_lock() {
    let mut browser = Browser::paired();
    browser.prove_pairing();
    browser
        .workspace
        .revoke_pairing(browser.vault, "Home")
        .unwrap();

    let handled = browser.send(&browser.extension.lock_database());

    assert!(!handled.lock_vaults);
    assert_eq!(parse(&handled.reply.unwrap())["errorCode"], "8");
}

#[test]
fn lock_database_without_the_sessions_encryption_is_refused() {
    let mut browser = Browser::paired();
    browser.prove_pairing();
    let plain = json!({ "action": "lock-database", "nonce": "", "clientID": "c" }).to_string();

    let handled = browser.workspace.handle_browser_request_with_clipboard(
        CONNECTION,
        &plain,
        &mut FakeClipboard::default(),
    );

    assert!(!handled.lock_vaults);
    assert!(parse(&handled.reply.unwrap())["errorCode"].is_string());
}

#[test]
fn a_locked_keefast_has_nothing_to_lock() {
    let mut browser = Browser::paired();
    browser.prove_pairing();
    browser.lock_every_vault();

    let handled = browser.send(&browser.extension.lock_database());

    assert!(!handled.lock_vaults);
    assert_eq!(parse(&handled.reply.unwrap())["errorCode"], "1");
}

#[test]
fn open_keefast_brings_it_to_the_front_while_every_vault_is_locked() {
    let mut browser = Browser::paired();
    browser.lock_every_vault();

    let sent = browser.extension.focus_app();
    let handled = browser.send(&sent);

    assert!(handled.bring_to_front);
    assert!(!handled.lock_vaults);
    let message = browser.extension.open(&sent, &handled.reply.unwrap());
    assert_eq!(message["action"], "keefast-focus-app");
    assert_eq!(fields(&message), ["action", "nonce", "success", "version"]);
}

#[test]
fn open_keefast_needs_no_pairing_but_changes_nothing() {
    let mut browser = Browser::paired();
    let stranger = connect(&mut browser.workspace, OTHER);

    let handled = browser.send_on(OTHER, &stranger.focus_app());

    assert!(handled.bring_to_front);
    assert!(!handled.lock_vaults && !handled.edited && !handled.copied);
    assert!(browser.workspace.vault(browser.vault).is_some());
    assert_eq!(browser.workspace.pending_pairing(), None);
    assert!(browser.workspace.take_browser_messages().is_empty());
}

#[test]
fn open_keefast_without_the_sessions_encryption_is_refused() {
    let mut browser = Browser::paired();
    browser.lock_every_vault();
    let plain = json!({ "action": "keefast-focus-app", "nonce": "", "clientID": "c" }).to_string();

    let handled = browser.workspace.handle_browser_request_with_clipboard(
        OTHER,
        &plain,
        &mut FakeClipboard::default(),
    );

    assert!(!handled.bring_to_front);
    assert!(parse(&handled.reply.unwrap())["errorCode"].is_string());
}

#[test]
fn open_keefast_asked_again_at_once_is_answered_without_taking_the_focus_again() {
    let mut browser = Browser::paired();
    let stranger = connect(&mut browser.workspace, OTHER);
    assert!(browser.send(&browser.extension.focus_app()).bring_to_front);

    // From any extension: the limit is keefast's, not each connection's.
    let again = stranger.focus_app();
    let handled = browser.send_on(OTHER, &again);
    assert!(!handled.bring_to_front);
    stranger.open(&again, &handled.reply.unwrap());
    browser.clock.advance(Duration::from_secs(1));
    assert!(!browser.send(&browser.extension.focus_app()).bring_to_front);

    browser.clock.advance(Duration::from_secs(1));
    assert!(browser.send(&browser.extension.focus_app()).bring_to_front);
}

#[test]
fn neither_is_answered_while_browser_integration_is_off() {
    let mut browser = Browser::paired();
    browser.prove_pairing();
    browser.workspace.set_browser_integration(false);

    let lock = browser.send(&browser.extension.lock_database());
    let focus = browser.send(&browser.extension.focus_app());

    assert!(!lock.lock_vaults && !focus.bring_to_front);
    assert_eq!(parse(&lock.reply.unwrap())["errorCode"], "5");
    assert_eq!(parse(&focus.reply.unwrap())["errorCode"], "5");
}
