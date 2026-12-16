//! Copying an Entry's fields, secrets marked to be kept out of clipboard history, and clearing
//! them from the clipboard again, with the clock and the clipboard faked.

mod support;

use std::sync::Arc;
use std::time::Duration;

use keefast_core::{CustomField, EntryFields, EntryId, Totp, TotpAlgorithm};
use keefast_workspace::{
    AppConfig, ConfigStore, CopyError, CopyField, EntryScope, FileConfigStore, UnlockSecrets,
    VaultId, Workspace,
};
use support::{
    FakeClipboard, FakeClock, FakeConfigStore, FakeStorage, KEEPASSXC_KDBX4, PASSWORD,
    personal_vault,
};

struct Harness {
    clock: Arc<FakeClock>,
    clipboard: FakeClipboard,
    workspace: Workspace,
    vault: VaultId,
    github: EntryId,
}

fn harness_with(config: AppConfig) -> Harness {
    let storage = Arc::new(FakeStorage::default().with_file(&personal_vault(), KEEPASSXC_KDBX4));
    let clock = Arc::new(FakeClock::at_unix_seconds(1_800_000_000));
    let mut workspace = Workspace::with_clock(storage, clock.clone())
        .with_config(Arc::new(FakeConfigStore::holding(config)));
    let vault = workspace
        .open_vault(&personal_vault(), &UnlockSecrets::password(PASSWORD))
        .expect("fixture opens");
    let github = workspace
        .visible_entries(EntryScope::Vault(vault))
        .into_iter()
        .find(|listed| listed.entry.title() == "GitHub")
        .unwrap()
        .entry
        .id();
    Harness {
        clock,
        clipboard: FakeClipboard::default(),
        workspace,
        vault,
        github,
    }
}

fn harness() -> Harness {
    harness_with(AppConfig::default())
}

impl Harness {
    fn copy(&mut self, field: CopyField) {
        self.workspace
            .copy_field(&mut self.clipboard, self.vault, self.github, field)
            .expect("the Entry exists");
    }

    fn wait(&mut self, seconds: u64) {
        self.clock.advance(Duration::from_secs(seconds));
        self.workspace.clear_clipboard_if_due(&mut self.clipboard);
    }

    fn github_password(&self) -> String {
        use secrecy::ExposeSecret;
        let entry = self.workspace.entry(self.vault, self.github).unwrap();
        entry.password().expose_secret().to_owned()
    }

    fn github_username(&self) -> String {
        let entry = self.workspace.entry(self.vault, self.github).unwrap();
        entry.username().to_owned()
    }
}

#[test]
fn copying_puts_the_username_or_password_on_the_clipboard() {
    let mut h = harness();

    h.copy(CopyField::Username);
    assert_eq!(h.clipboard.text(), Some(h.github_username().as_str()));

    h.copy(CopyField::Password);
    assert_eq!(h.clipboard.text(), Some(h.github_password().as_str()));
}

#[test]
fn copying_the_url_puts_it_on_the_clipboard() {
    let mut h = harness();
    let url = h
        .workspace
        .entry(h.vault, h.github)
        .unwrap()
        .url()
        .to_owned();
    assert!(!url.is_empty());

    h.copy(CopyField::Url);

    assert_eq!(h.clipboard.text(), Some(url.as_str()));
}

#[test]
fn a_copied_password_is_cleared_after_30_seconds() {
    let mut h = harness();
    h.copy(CopyField::Password);
    assert_eq!(
        h.workspace.clipboard_clears_in(),
        Some(Duration::from_secs(30))
    );

    h.wait(29);
    assert_eq!(h.clipboard.text(), Some(h.github_password().as_str()));
    assert_eq!(
        h.workspace.clipboard_clears_in(),
        Some(Duration::from_secs(1))
    );

    h.wait(1);
    assert_eq!(h.clipboard.text(), None);
    assert_eq!(h.clipboard.clears(), 1);
    assert_eq!(h.clipboard.writes(), [true]);
    assert_eq!(h.workspace.clipboard_clears_in(), None);
}

#[test]
fn a_copied_username_is_cleared_too() {
    let mut h = harness();
    h.copy(CopyField::Username);

    h.wait(30);

    assert_eq!(h.clipboard.text(), None);
    assert_eq!(h.clipboard.clears(), 1);
}

#[test]
fn what_the_user_copied_since_is_left_alone() {
    let mut h = harness();
    h.copy(CopyField::Password);
    h.clipboard.copy_elsewhere("a shopping list");

    h.wait(30);

    assert_eq!(h.clipboard.text(), Some("a shopping list"));
    assert_eq!(h.workspace.clipboard_clears_in(), None);
}

#[test]
fn copying_again_restarts_the_wait() {
    let mut h = harness();
    h.copy(CopyField::Username);
    h.wait(20);
    h.copy(CopyField::Password);

    h.wait(10);
    assert_eq!(h.clipboard.text(), Some(h.github_password().as_str()));

    h.wait(20);
    assert_eq!(h.clipboard.text(), None);
    assert_eq!(h.clipboard.clears(), 1);
}

#[test]
fn the_wait_is_configurable() {
    let mut h = harness_with(AppConfig {
        clipboard_clear_after: Some(Duration::from_secs(10)),
        ..AppConfig::default()
    });
    h.copy(CopyField::Password);

    h.wait(9);
    assert_eq!(h.clipboard.text(), Some(h.github_password().as_str()));

    h.wait(1);
    assert_eq!(h.clipboard.text(), None);
    assert_eq!(h.clipboard.clears(), 1);
}

#[test]
fn clearing_can_be_turned_off() {
    let mut h = harness_with(AppConfig {
        clipboard_clear_after: None,
        ..AppConfig::default()
    });
    h.copy(CopyField::Password);

    assert_eq!(h.workspace.clipboard_clears_in(), None);
    h.wait(3600);
    assert_eq!(h.clipboard.text(), Some(h.github_password().as_str()));
}

#[test]
fn copying_from_an_entry_that_is_gone_fails_and_leaves_the_clipboard_alone() {
    let mut h = harness();
    h.clipboard.copy_elsewhere("a shopping list");
    // Into the Recycle Bin, then out of it for good.
    h.workspace.delete_entry(h.vault, h.github).unwrap();
    h.workspace.delete_entry(h.vault, h.github).unwrap();

    let result = h
        .workspace
        .copy_field(&mut h.clipboard, h.vault, h.github, CopyField::Password);

    assert_eq!(result, Err(CopyError::NotFound));
    assert_eq!(h.clipboard.text(), Some("a shopping list"));
    assert_eq!(h.workspace.clipboard_clears_in(), None);
}

#[test]
fn an_empty_field_is_not_copied() {
    let mut h = harness();
    let mut fields = EntryFields::from(h.workspace.entry(h.vault, h.github).unwrap());
    fields.username = String::new();
    h.workspace
        .update_entry(h.vault, h.github, &fields)
        .unwrap();
    h.clipboard.copy_elsewhere("a shopping list");

    let result = h
        .workspace
        .copy_field(&mut h.clipboard, h.vault, h.github, CopyField::Username);

    assert_eq!(result, Err(CopyError::Empty));
    assert_eq!(h.clipboard.text(), Some("a shopping list"));
    assert_eq!(h.workspace.clipboard_clears_in(), None);
}

#[test]
fn quitting_clears_a_copied_password_at_once() {
    let mut h = harness();
    h.copy(CopyField::Password);

    h.workspace.clear_clipboard_now(&mut h.clipboard);

    assert_eq!(h.clipboard.text(), None);
    assert_eq!(h.clipboard.clears(), 1);
    assert_eq!(h.workspace.clipboard_clears_in(), None);
}

#[test]
fn quitting_leaves_what_the_user_copied_since_alone() {
    let mut h = harness();
    h.copy(CopyField::Password);
    h.clipboard.copy_elsewhere("a shopping list");

    h.workspace.clear_clipboard_now(&mut h.clipboard);

    assert_eq!(h.clipboard.text(), Some("a shopping list"));
}

#[test]
fn the_clipboard_wait_is_kept_in_the_config_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let wait_in_file = |text: &str| {
        std::fs::write(&path, text).unwrap();
        FileConfigStore::new(path.clone())
            .load()
            .unwrap()
            .clipboard_clear_after
    };

    assert_eq!(
        wait_in_file("clipboard_clear_seconds = 12\n"),
        Some(Duration::from_secs(12))
    );
    assert_eq!(wait_in_file("clipboard_clear_seconds = 0\n"), None);
    assert_eq!(wait_in_file(""), Some(Duration::from_secs(30)));
}

#[test]
fn a_copied_totp_code_is_cleared_like_a_password() {
    let mut h = harness();
    let totp = Totp::new("JBSWY3DPEHPK3PXP", TotpAlgorithm::Sha1, 6, 30).unwrap();
    h.workspace
        .set_totp(h.vault, h.github, Some(&totp))
        .unwrap();
    let code = h
        .workspace
        .totp_code(h.vault, h.github)
        .unwrap()
        .unwrap()
        .code()
        .to_owned();

    h.copy(CopyField::TotpCode);
    assert_eq!(h.clipboard.text(), Some(code.as_str()));
    assert_eq!(
        h.workspace.clipboard_clears_in(),
        Some(Duration::from_secs(30))
    );

    h.wait(30);

    assert_eq!(h.clipboard.text(), None);
    assert_eq!(h.clipboard.clears(), 1);
}

#[test]
fn an_entry_without_totp_has_no_code_to_copy() {
    let mut h = harness();

    let result = h
        .workspace
        .copy_field(&mut h.clipboard, h.vault, h.github, CopyField::TotpCode);

    assert_eq!(result, Err(CopyError::Empty));
    assert_eq!(h.clipboard.text(), None);
}

#[test]
fn a_copied_custom_field_is_cleared_like_a_password() {
    let mut h = harness();
    let mut fields = EntryFields::from(h.workspace.entry(h.vault, h.github).unwrap());
    fields.custom_fields = vec![CustomField {
        name: "Recovery code".to_owned(),
        value: "7391-2210".to_owned().into(),
        protected: true,
    }];
    h.workspace
        .update_entry(h.vault, h.github, &fields)
        .unwrap();

    h.copy(CopyField::CustomField(0));
    assert_eq!(h.clipboard.text(), Some("7391-2210"));
    assert_eq!(
        h.workspace.clipboard_clears_in(),
        Some(Duration::from_secs(30))
    );

    h.wait(30);

    assert_eq!(h.clipboard.text(), None);
    assert_eq!(h.clipboard.clears(), 1);
}

#[test]
fn a_custom_field_the_entry_does_not_have_is_not_copied() {
    let mut h = harness();

    let result = h.workspace.copy_field(
        &mut h.clipboard,
        h.vault,
        h.github,
        CopyField::CustomField(9),
    );

    assert_eq!(result, Err(CopyError::Empty));
    assert_eq!(h.clipboard.text(), None);
}

#[test]
fn copying_a_password_asks_the_os_to_keep_it_out_of_clipboard_history() {
    let mut h = harness();

    h.copy(CopyField::Password);

    assert_eq!(h.clipboard.sensitive(), Some(true));
}

#[test]
fn copying_a_totp_code_asks_the_os_to_keep_it_out_of_clipboard_history() {
    let mut h = harness();
    let totp = Totp::new("JBSWY3DPEHPK3PXP", TotpAlgorithm::Sha1, 6, 30).unwrap();
    h.workspace
        .set_totp(h.vault, h.github, Some(&totp))
        .unwrap();

    h.copy(CopyField::TotpCode);

    assert_eq!(h.clipboard.sensitive(), Some(true));
}

#[test]
fn copying_a_username_or_url_lets_clipboard_history_keep_it() {
    let mut h = harness();

    h.copy(CopyField::Username);
    assert_eq!(h.clipboard.sensitive(), Some(false));

    h.copy(CopyField::Url);
    assert_eq!(h.clipboard.sensitive(), Some(false));
}

#[test]
fn protected_custom_fields_and_card_fields_are_kept_out_of_clipboard_history_and_others_are_not() {
    let mut h = harness();
    let mut fields = EntryFields::from(h.workspace.entry(h.vault, h.github).unwrap());
    let custom = |name: &str, value: &str, protected| CustomField {
        name: name.to_owned(),
        value: value.to_owned().into(),
        protected,
    };
    fields.custom_fields = vec![
        custom("Card number", "4111 1111 1111 1111", true),
        custom("Cardholder", "ADA LOVELACE", false),
        custom("Expiry", "08/31", false),
        custom("CVV", "737", true),
        custom("PIN", "8271", true),
        custom("Account note", "primary", false),
    ];
    h.workspace
        .update_entry(h.vault, h.github, &fields)
        .unwrap();

    for (index, expected_sensitive) in [
        (0, true),
        (1, false),
        (2, false),
        (3, true),
        (4, true),
        (5, false),
    ] {
        h.copy(CopyField::CustomField(index));
        assert_eq!(h.clipboard.sensitive(), Some(expected_sensitive));
    }
}

#[test]
fn clearing_empties_the_clipboard_rather_than_copying_an_empty_string() {
    let mut h = harness();
    h.copy(CopyField::Password);

    h.workspace.clear_clipboard_now(&mut h.clipboard);

    assert_eq!(h.clipboard.text(), None);
    assert_eq!(h.clipboard.clears(), 1);
    // The password was the only thing written: no empty string for clipboard history.
    assert_eq!(h.clipboard.writes(), [true]);
}

#[test]
fn clearing_now_leaves_a_copy_alone_when_clearing_is_turned_off() {
    let mut h = harness_with(AppConfig {
        clipboard_clear_after: None,
        ..AppConfig::default()
    });
    h.copy(CopyField::Password);

    h.workspace.clear_clipboard_now(&mut h.clipboard);

    assert_eq!(h.clipboard.text(), Some(h.github_password().as_str()));
    assert_eq!(h.clipboard.clears(), 0);
}

#[test]
fn a_copied_pairing_token_is_sensitive_and_cleared_like_a_password() {
    let mut h = harness();

    h.workspace
        .copy_text(&mut h.clipboard, "kfa_pairing-token", true)
        .unwrap();
    assert_eq!(h.clipboard.text(), Some("kfa_pairing-token"));
    assert_eq!(h.clipboard.sensitive(), Some(true));
    assert_eq!(
        h.workspace.clipboard_clears_in(),
        Some(Duration::from_secs(30))
    );

    h.wait(30);
    assert_eq!(h.clipboard.text(), None);
    assert_eq!(h.clipboard.clears(), 1);
}

#[test]
fn empty_text_is_not_copied() {
    let mut h = harness();
    h.clipboard.copy_elsewhere("a shopping list");

    let result = h.workspace.copy_text(&mut h.clipboard, "", true);

    assert_eq!(result, Err(CopyError::Empty));
    assert_eq!(h.clipboard.text(), Some("a shopping list"));
    assert_eq!(h.workspace.clipboard_clears_in(), None);
}

#[test]
fn copying_the_notes_keeps_them_out_of_clipboard_history_and_clears_them() {
    let mut h = harness();
    let mut fields = EntryFields::from(h.workspace.entry(h.vault, h.github).unwrap());
    fields.notes = "Recovery codes: 1234 5678".to_owned();
    h.workspace
        .update_entry(h.vault, h.github, &fields)
        .unwrap();

    h.copy(CopyField::Notes);
    assert_eq!(h.clipboard.text(), Some("Recovery codes: 1234 5678"));
    assert_eq!(h.clipboard.sensitive(), Some(true));

    h.wait(30);
    assert_eq!(h.clipboard.text(), None);
}

#[test]
fn copying_another_url_copies_that_one() {
    let mut h = harness();
    let mut fields = EntryFields::from(h.workspace.entry(h.vault, h.github).unwrap());
    fields.custom_fields = vec![
        CustomField {
            name: "KP2A_URL".to_owned(),
            value: "https://gist.github.com".to_owned().into(),
            protected: false,
        },
        CustomField {
            name: "KP2A_URL_1".to_owned(),
            value: "https://api.github.com".to_owned().into(),
            protected: false,
        },
    ];
    h.workspace
        .update_entry(h.vault, h.github, &fields)
        .unwrap();

    h.copy(CopyField::AdditionalUrl(1));
    assert_eq!(h.clipboard.text(), Some("https://api.github.com"));
    assert_eq!(h.clipboard.sensitive(), Some(false));

    // One kept in a protected field is copied as that field is: out of clipboard history.
    fields.custom_fields[1].protected = true;
    h.workspace
        .update_entry(h.vault, h.github, &fields)
        .unwrap();
    h.copy(CopyField::AdditionalUrl(1));
    assert_eq!(h.clipboard.text(), Some("https://api.github.com"));
    assert_eq!(h.clipboard.sensitive(), Some(true));

    let missing = h.workspace.copy_field(
        &mut h.clipboard,
        h.vault,
        h.github,
        CopyField::AdditionalUrl(2),
    );
    assert_eq!(missing, Err(CopyError::Empty));
}

#[test]
fn the_next_totp_code_is_copied_as_sensitive_as_the_one_now() {
    let mut h = harness();
    let totp = Totp::new("JBSWY3DPEHPK3PXP", TotpAlgorithm::Sha1, 6, 30).unwrap();
    h.workspace
        .set_totp(h.vault, h.github, Some(&totp))
        .unwrap();
    let code = h.workspace.totp_code(h.vault, h.github).unwrap().unwrap();
    assert_ne!(code.next(), code.code());

    h.copy(CopyField::NextTotpCode);

    assert_eq!(h.clipboard.text(), Some(code.next()));
    assert_eq!(h.clipboard.sensitive(), Some(true));
    assert_eq!(
        h.workspace.clipboard_clears_in(),
        Some(Duration::from_secs(30))
    );
}
