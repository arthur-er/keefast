//! The Companion extension's context menu asking keefast to copy an Entry's username, password or
//! TOTP code (`keefast-copy-field`), driven with real NaCl-encrypted messages from a fake
//! extension through a Workspace: keefast copies only from an Entry the requesting site may
//! have, as filling it would, puts the value on the clipboard itself, and tells the extension
//! only whether it did. Naming no site, as the popup does for an Entry it found by searching on
//! a tab with no site, keefast copies from any Entry the search could find, and remembers nothing.
//!
//! The Vault is KeePassXC's browser fixture: for https://example.com it offers "Example",
//! "Remembered" (already allowed example.com, and denied evil.example.com) and "Shown again";
//! "Other site" is for https://other.test.

mod support;

use std::sync::Arc;

use keefast_core::{AccessDecision, DefaultAccessPolicy, EntryId, Totp, TotpAlgorithm};
use keefast_workspace::{
    AccessAnswer, BrowserHandled, ConnectionId, UnlockSecrets, VaultId, Workspace,
};
use secrecy::ExposeSecret;
use serde_json::Value;
use support::extension::{FakeExtension, Sent};
use support::{BROWSER_KDBX, FakeClipboard, FakeClock, FakeStorage, PASSWORD, personal_vault};

const CONNECTION: ConnectionId = ConnectionId(1);
const EXAMPLE: &str = "https://example.com/login";
const EVIL: &str = "https://evil.example.com/login";
const UNRELATED: &str = "https://unrelated.test/sign-in";

/// RFC 6238's SHA-1 test secret, Base32-encoded, and one of its test times and codes.
const SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const RFC_TIME: u64 = 1_111_111_109;
const RFC_CODE: &str = "081804";

const ALLOW_ONCE: AccessAnswer = AccessAnswer {
    decision: AccessDecision::Allow,
    remember: false,
};

/// What the user already had on the clipboard.
const KEPT: &str = "copied by the user";

fn parse(reply: &str) -> Value {
    serde_json::from_str(reply).unwrap()
}

/// An extension paired as "Home" with the personal Vault, and the clipboard keefast copies to.
struct Browser {
    workspace: Workspace,
    clock: Arc<FakeClock>,
    extension: FakeExtension,
    vault: VaultId,
    id_key: String,
    clipboard: FakeClipboard,
}

impl Browser {
    fn paired() -> Self {
        let storage = Arc::new(FakeStorage::default().with_file(&personal_vault(), BROWSER_KDBX));
        let clock = Arc::new(FakeClock::at_unix_seconds(RFC_TIME));
        let mut workspace = Workspace::with_clock(storage, clock.clone());
        let vault = workspace
            .open_vault(&personal_vault(), &UnlockSecrets::password(PASSWORD))
            .unwrap();
        workspace.set_browser_integration(true);
        let mut extension = FakeExtension::new();
        let keys = workspace
            .handle_browser_request(CONNECTION, &extension.change_public_keys().json)
            .unwrap();
        extension.accept_keys(&parse(&keys));
        workspace.handle_browser_request(CONNECTION, &extension.associate().json);
        let pairing = workspace.pending_pairing().unwrap();
        workspace.approve_pairing(pairing.id, "Home").unwrap();
        let id_key = extension.id_key();
        let mut clipboard = FakeClipboard::default();
        clipboard.copy_elsewhere(KEPT);
        Self {
            workspace,
            clock,
            extension,
            vault,
            id_key,
            clipboard,
        }
    }

    fn entry_id(&self, title: &str) -> EntryId {
        self.workspace
            .vault(self.vault)
            .unwrap()
            .vault()
            .root()
            .all_entries()
            .find(|entry| entry.title() == title)
            .unwrap_or_else(|| panic!("no Entry {title}"))
            .id()
    }

    fn uuid(&self, title: &str) -> String {
        self.entry_id(title).to_hex()
    }

    fn password(&self, title: &str) -> String {
        let entry = self
            .workspace
            .entry(self.vault, self.entry_id(title))
            .unwrap();
        entry.password().expose_secret().to_owned()
    }

    /// Sets up RFC 6238's test TOTP on the Entry.
    fn with_totp(&mut self, title: &str) {
        let entry = self.entry_id(title);
        let totp = Totp::new(SECRET, TotpAlgorithm::Sha1, 6, 30).unwrap();
        self.workspace
            .set_totp(self.vault, entry, Some(&totp))
            .unwrap();
    }

    /// Asks for the logins of `url`, as the context menu does before copying, and answers the
    /// Access prompt, if any, with `answer`.
    fn get_logins(&mut self, url: &str, answer: AccessAnswer) {
        let sent = self
            .extension
            .get_logins(url, None, &[("Home", &self.id_key)]);
        if self
            .workspace
            .handle_browser_request(CONNECTION, &sent.json)
            .is_none()
        {
            let pending = self.workspace.pending_access().unwrap();
            self.workspace.answer_access(pending.id, answer);
        }
    }

    /// Picks the Entry in the command palette for the page at `url`.
    fn pick(&mut self, title: &str, url: &str) {
        let sent =
            self.extension
                .pick_entry(&self.uuid(title), url, &[("Home", &self.id_key)], false);
        let reply = self
            .workspace
            .handle_browser_request(CONNECTION, &sent.json)
            .unwrap();
        self.extension.open(&sent, &reply);
    }

    fn copy_request(&self, title: &str, field: &str, url: &str) -> Sent {
        self.extension
            .copy_field(&self.uuid(title), field, url, &[("Home", &self.id_key)])
    }

    fn send(&mut self, sent: &Sent) -> BrowserHandled {
        self.workspace.handle_browser_request_with_clipboard(
            CONNECTION,
            &sent.json,
            &mut self.clipboard,
        )
    }

    /// Asks keefast to copy `field` of the Entry from the page at `url`, and returns the reply's
    /// message, checking keefast said it copied exactly when it did.
    #[track_caller]
    fn copy(&mut self, title: &str, field: &str, url: &str) -> Value {
        let sent = self.copy_request(title, field, url);
        let handled = self.send(&sent);
        let message = self.extension.open(&sent, &handled.reply.unwrap());
        assert_eq!(message["copied"], handled.copied);
        message
    }

    /// Asks keefast to copy `field` of the Entry from the page at `url`, and returns the error
    /// code it refused with.
    #[track_caller]
    fn refused(&mut self, title: &str, field: &str, url: &str) -> Value {
        let sent = self.copy_request(title, field, url);
        let handled = self.send(&sent);
        assert!(!handled.copied);
        parse(&handled.reply.unwrap())["errorCode"].clone()
    }
}

#[test]
fn copies_the_username_password_and_totp_code_of_an_entry_the_site_was_given() {
    let mut browser = Browser::paired();
    browser.with_totp("Remembered");
    browser.get_logins(EXAMPLE, ALLOW_ONCE);

    assert_eq!(
        browser.copy("Remembered", "username", EXAMPLE)["copied"],
        true
    );
    let username = browser
        .workspace
        .entry(browser.vault, browser.entry_id("Remembered"))
        .unwrap()
        .username()
        .to_owned();
    assert_eq!(browser.clipboard.text(), Some(username.as_str()));

    assert_eq!(
        browser.copy("Remembered", "password", EXAMPLE)["copied"],
        true
    );
    assert_eq!(
        browser.clipboard.text(),
        Some(browser.password("Remembered").as_str())
    );

    assert_eq!(browser.copy("Remembered", "totp", EXAMPLE)["copied"], true);
    assert_eq!(browser.clipboard.text(), Some(RFC_CODE));
}

#[test]
fn the_reply_says_only_that_it_copied_never_the_value() {
    let mut browser = Browser::paired();
    browser.get_logins(EXAMPLE, ALLOW_ONCE);
    let password = browser.password("Remembered");

    let sent = browser.copy_request("Remembered", "password", EXAMPLE);
    let handled = browser.send(&sent);
    let reply = handled.reply.unwrap();
    let message = browser.extension.open(&sent, &reply);

    assert!(handled.copied);
    assert!(!reply.contains(&password));
    assert!(!message.to_string().contains(&password));
    let mut fields: Vec<&str> = message
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(fields, ["action", "copied", "nonce", "success", "version"]);
}

#[test]
fn what_keefast_copied_is_cleared_after_the_configured_wait() {
    let mut browser = Browser::paired();
    browser.get_logins(EXAMPLE, ALLOW_ONCE);

    browser.copy("Remembered", "password", EXAMPLE);
    let wait = browser
        .workspace
        .clipboard_clears_in()
        .expect("a copied password is cleared");
    browser.clock.advance(wait);
    browser
        .workspace
        .clear_clipboard_if_due(&mut browser.clipboard);

    assert_eq!(browser.clipboard.text(), None);
}

#[test]
fn copies_an_entry_the_user_allowed_the_site_once_on_this_connection() {
    let mut browser = Browser::paired();
    browser.get_logins(EXAMPLE, ALLOW_ONCE);

    // "Example" has no remembered decision: the Allow given a moment ago is for this
    // connection only.
    assert_eq!(browser.copy("Example", "password", EXAMPLE)["copied"], true);
    assert_eq!(
        browser.clipboard.text(),
        Some(browser.password("Example").as_str())
    );
}

#[test]
fn copies_an_entry_the_site_is_allowed_without_asking_for_its_logins_first() {
    let mut browser = Browser::paired();

    // "Remembered" is remembered as allowed for example.com.
    assert_eq!(
        browser.copy("Remembered", "password", EXAMPLE)["copied"],
        true
    );
}

#[test]
fn copies_an_entry_the_default_access_policy_allows_the_site() {
    let mut browser = Browser::paired();
    browser
        .workspace
        .set_default_access_policy(browser.vault, DefaultAccessPolicy::AlwaysAllow)
        .unwrap();

    assert_eq!(browser.copy("Example", "password", EXAMPLE)["copied"], true);
}

#[test]
fn copies_an_entry_picked_for_the_site_in_the_command_palette() {
    let mut browser = Browser::paired();
    browser.with_totp("Other site");
    browser.pick("Other site", UNRELATED);

    assert_eq!(
        browser.copy("Other site", "password", UNRELATED)["copied"],
        true
    );
    assert_eq!(
        browser.clipboard.text(),
        Some(browser.password("Other site").as_str())
    );
    assert_eq!(
        browser.copy("Other site", "totp", UNRELATED)["copied"],
        true
    );
    assert_eq!(browser.clipboard.text(), Some(RFC_CODE));
}

#[test]
fn an_entry_the_site_has_not_been_given_is_not_copied() {
    let mut browser = Browser::paired();

    // Undecided for example.com: copying never asks the user, so it is refused.
    assert_eq!(browser.refused("Example", "password", EXAMPLE), "15");
    // Another site's Entry.
    assert_eq!(browser.refused("Other site", "password", EXAMPLE), "15");
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}

#[test]
fn an_entry_given_to_another_site_is_not_copied_for_this_one() {
    let mut browser = Browser::paired();
    browser.pick("Other site", UNRELATED);
    browser.get_logins(EXAMPLE, ALLOW_ONCE);

    assert_eq!(browser.refused("Other site", "password", EXAMPLE), "15");
    assert_eq!(browser.refused("Example", "password", UNRELATED), "15");
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}

#[test]
fn an_entry_denied_the_site_is_not_copied() {
    let mut browser = Browser::paired();
    browser
        .workspace
        .set_default_access_policy(browser.vault, DefaultAccessPolicy::AlwaysAllow)
        .unwrap();

    // "Remembered" denied evil.example.com, and that Deny beats the policy.
    assert_eq!(browser.refused("Remembered", "password", EVIL), "15");
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}

#[test]
fn a_vault_that_denies_by_default_copies_nothing_picked_in_it() {
    let mut browser = Browser::paired();
    browser.pick("Other site", UNRELATED);
    browser
        .workspace
        .set_default_access_policy(browser.vault, DefaultAccessPolicy::AlwaysDeny)
        .unwrap();

    assert_eq!(browser.refused("Other site", "password", UNRELATED), "15");
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}

#[test]
fn an_entry_whose_access_decision_is_forgotten_is_not_copied() {
    let mut browser = Browser::paired();
    let other = browser.entry_id("Other site");
    browser.pick("Other site", UNRELATED);

    browser
        .workspace
        .forget_access(browser.vault, other, None)
        .unwrap();

    assert_eq!(browser.refused("Other site", "password", UNRELATED), "15");
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}

#[test]
fn an_extension_without_the_vaults_pairing_copies_nothing() {
    let mut browser = Browser::paired();
    let remembered = browser.uuid("Remembered");

    let unpaired = browser
        .extension
        .copy_field(&remembered, "password", EXAMPLE, &[]);
    let handled = browser.send(&unpaired);
    assert_eq!(parse(&handled.reply.unwrap())["errorCode"], "15");

    let wrong_key = browser.extension.copy_field(
        &remembered,
        "password",
        EXAMPLE,
        &[("Home", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")],
    );
    let handled = browser.send(&wrong_key);
    assert_eq!(parse(&handled.reply.unwrap())["errorCode"], "15");
    assert!(!handled.copied);
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}

#[test]
fn a_revoked_pairing_copies_nothing() {
    let mut browser = Browser::paired();
    browser.get_logins(EXAMPLE, ALLOW_ONCE);
    browser.pick("Other site", UNRELATED);

    browser
        .workspace
        .revoke_pairing(browser.vault, "Home")
        .unwrap();

    assert_eq!(browser.refused("Remembered", "password", EXAMPLE), "15");
    assert_eq!(browser.refused("Example", "password", EXAMPLE), "15");
    assert_eq!(browser.refused("Other site", "password", UNRELATED), "15");
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}

#[test]
fn a_locked_keefast_copies_nothing() {
    let mut browser = Browser::paired();
    browser.get_logins(EXAMPLE, ALLOW_ONCE);
    let sent = browser.copy_request("Remembered", "password", EXAMPLE);
    browser.workspace.save_vault(browser.vault).unwrap();
    browser.workspace.lock_all(&mut FakeClipboard::default());

    let handled = browser.send(&sent);

    assert_eq!(parse(&handled.reply.unwrap())["errorCode"], "1");
    assert!(!handled.copied);
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}

#[test]
fn an_empty_field_is_not_copied_and_the_clipboard_keeps_what_it_held() {
    let mut browser = Browser::paired();

    // "Remembered" has no TOTP.
    let message = browser.copy("Remembered", "totp", EXAMPLE);

    assert_eq!(message["copied"], false);
    assert_eq!(browser.clipboard.text(), Some(KEPT));
    assert!(browser.workspace.clipboard_clears_in().is_none());
}

#[test]
fn nothing_is_copied_without_a_clipboard() {
    let mut browser = Browser::paired();

    let sent = browser.copy_request("Remembered", "password", EXAMPLE);
    let reply = browser
        .workspace
        .handle_browser_request(CONNECTION, &sent.json)
        .unwrap();

    assert_eq!(browser.extension.open(&sent, &reply)["copied"], false);
}

#[test]
fn only_a_username_password_or_totp_code_is_copied_and_only_by_uuid() {
    let mut browser = Browser::paired();

    assert_eq!(browser.refused("Remembered", "notes", EXAMPLE), "12");
    assert_eq!(browser.refused("Remembered", "url", EXAMPLE), "12");
    let bad_uuid = browser.extension.copy_field(
        "not-a-uuid",
        "password",
        EXAMPLE,
        &[("Home", &browser.id_key)],
    );
    let handled = browser.send(&bad_uuid);
    assert_eq!(parse(&handled.reply.unwrap())["errorCode"], "18");
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}

#[test]
fn copying_edits_no_vault() {
    let mut browser = Browser::paired();
    browser.workspace.save_vault(browser.vault).unwrap();

    let sent = browser.copy_request("Remembered", "password", EXAMPLE);
    let handled = browser.send(&sent);

    assert!(handled.copied);
    assert!(!handled.edited);
    assert!(
        !browser
            .workspace
            .vault(browser.vault)
            .unwrap()
            .has_unsaved_changes()
    );
}

impl Browser {
    /// Asks keefast to copy `field` of the Entry naming no site, as the popup does from a search
    /// on a new tab page, and returns what keefast did.
    fn copy_without_site(&mut self, title: &str, field: &str) -> BrowserHandled {
        let sent = self.extension.copy_field_without_site(
            &self.uuid(title),
            field,
            &[("Home", &self.id_key)],
        );
        let handled = self.send(&sent);
        if let Some(reply) = &handled.reply
            && parse(reply).get("errorCode").is_none()
        {
            assert_eq!(self.extension.open(&sent, reply)["copied"], handled.copied);
        }
        handled
    }
}

#[test]
fn with_no_site_any_entry_a_search_finds_is_copied_without_asking() {
    let mut browser = Browser::paired();
    browser.with_totp("Other site");

    // Undecided for every site, and never given to one.
    assert!(browser.copy_without_site("Example", "password").copied);
    assert_eq!(
        browser.clipboard.text(),
        Some(browser.password("Example").as_str())
    );
    assert_eq!(browser.clipboard.sensitive(), Some(true));
    assert!(browser.copy_without_site("Other site", "totp").copied);
    assert_eq!(browser.clipboard.text(), Some(RFC_CODE));
    assert!(browser.workspace.pending_access().is_none());
}

#[test]
fn with_no_site_the_reply_holds_no_value_and_no_vault_is_edited() {
    let mut browser = Browser::paired();
    browser.workspace.save_vault(browser.vault).unwrap();
    let password = browser.password("Example");
    let other = browser.entry_id("Other site");

    let handled = browser.copy_without_site("Example", "password");
    browser.copy_without_site("Other site", "password");

    assert!(!handled.reply.unwrap().contains(&password));
    assert!(!handled.edited);
    assert!(
        !browser
            .workspace
            .vault(browser.vault)
            .unwrap()
            .has_unsaved_changes()
    );
    let entry = browser.workspace.entry(browser.vault, other).unwrap();
    assert_eq!(entry.access_decision(&["unrelated.test".to_owned()]), None);
}

#[test]
fn with_no_site_nothing_a_search_would_not_find_is_copied() {
    let mut browser = Browser::paired();

    // Hidden from browsers, in a Group hidden from them, and in the Recycle Bin.
    for title in ["Hidden", "In hidden group", "Deleted"] {
        let handled = browser.copy_without_site(title, "password");
        assert_eq!(parse(&handled.reply.unwrap())["errorCode"], "15", "{title}");
    }
    let unpaired = browser.extension.copy_field_without_site(
        &browser.uuid("Example"),
        "password",
        &[("Home", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")],
    );
    assert_eq!(
        parse(&browser.send(&unpaired).reply.unwrap())["errorCode"],
        "15"
    );
    browser
        .workspace
        .set_default_access_policy(browser.vault, DefaultAccessPolicy::AlwaysDeny)
        .unwrap();
    let denied = browser.copy_without_site("Example", "password");
    assert_eq!(parse(&denied.reply.unwrap())["errorCode"], "15");
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}

#[test]
fn with_no_site_a_locked_keefast_copies_nothing() {
    let mut browser = Browser::paired();
    let sent = browser.extension.copy_field_without_site(
        &browser.uuid("Example"),
        "password",
        &[("Home", &browser.id_key)],
    );
    browser.workspace.save_vault(browser.vault).unwrap();
    browser.workspace.lock_all(&mut FakeClipboard::default());

    let handled = browser.send(&sent);

    assert!(!handled.copied);
    assert_eq!(parse(&handled.reply.unwrap())["errorCode"], "1");
    assert_eq!(browser.clipboard.text(), Some(KEPT));
}
