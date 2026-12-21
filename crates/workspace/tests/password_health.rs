//! A Vault's Password health through the Workspace: the Entries outside the Recycle Bin that share
//! a password, have a weak one, have none though they have a username, or expire within 30
//! days, by id only; nothing for a locked Vault.

mod support;

use std::sync::Arc;
use std::time::Duration;

use keefast_core::{Argon2, Cipher, Encryption, EntryFields, EntryId, Kdf, Timestamp};
use keefast_workspace::{NewVault, UnlockSecrets, VaultHealth, VaultId, Workspace};
use secrecy::SecretString;
use support::{FakeClipboard, FakeClock, FakeStorage, personal_vault};

const START: u64 = 1_800_000_000;
const DAY: i64 = 24 * 60 * 60;
const STRONG: &str = "k7Q;w%Tz9vN~xP4!rL";

struct Harness {
    clock: Arc<FakeClock>,
    workspace: Workspace,
    vault: VaultId,
}

/// A new, empty Vault, unlocked.
fn harness() -> Harness {
    let storage = Arc::new(FakeStorage::default());
    let clock = Arc::new(FakeClock::at_unix_seconds(START));
    let mut workspace = Workspace::with_clock(storage, clock.clone());
    let new = NewVault {
        name: "Personal".into(),
        secrets: UnlockSecrets::password("a master password"),
        encryption: Encryption {
            cipher: Cipher::ChaCha20,
            kdf: Kdf::Argon2id(Argon2 {
                memory: 1024 * 1024,
                iterations: 2,
                parallelism: 2,
            }),
        },
    };
    let pending = workspace.begin_create(personal_vault(), new).unwrap();
    let vault = workspace.add_unlocked(pending.create().unwrap()).unwrap();
    Harness {
        clock,
        workspace,
        vault,
    }
}

fn login(title: &str, password: &str) -> EntryFields {
    EntryFields {
        title: title.into(),
        username: "octocat".into(),
        password: SecretString::from(password),
        ..Default::default()
    }
}

impl Harness {
    fn add(&mut self, fields: EntryFields) -> EntryId {
        let root = self
            .workspace
            .vault(self.vault)
            .unwrap()
            .vault()
            .root()
            .id();
        self.workspace
            .create_entry(self.vault, root, &fields)
            .unwrap()
    }

    fn health(&self) -> VaultHealth {
        self.workspace.vault_health(self.vault).unwrap()
    }
}

#[test]
fn entries_sharing_a_password_are_grouped_by_it() {
    let mut h = harness();
    let github = h.add(login("GitHub", STRONG));
    let bank = h.add(login("Bank", "another one: 9vN~xP4!rLk7Q;w%"));
    let gitlab = h.add(login("GitLab", STRONG));
    let forum = h.add(login("Forum", "another one: 9vN~xP4!rLk7Q;w%"));
    h.add(login("Mail", "a third, used once: Tz9vN~xP4!"));
    h.add(login("Notes", ""));
    h.add(login("More notes", ""));

    let health = h.health();
    assert_eq!(health.reused, vec![vec![github, gitlab], vec![bank, forum]]);
    assert_eq!(health.checked, 7);
}

#[test]
fn the_same_password_in_another_case_is_another_password() {
    let mut h = harness();
    h.add(login("GitHub", STRONG));
    h.add(login("GitLab", &STRONG.to_uppercase()));

    assert!(h.health().reused.is_empty());
}

#[test]
fn weak_passwords_are_flagged_by_their_strength() {
    let mut h = harness();
    let forum = h.add(login("Forum", "Password123!"));
    h.add(login("GitHub", STRONG));
    let router = h.add(login("Router", "letmein"));
    let shop = h.add(login("Shop", "letmein"));

    let health = h.health();
    assert_eq!(health.weak, vec![forum, router, shop]);
    assert_eq!(health.reused, vec![vec![router, shop]]);
}

#[test]
fn a_sign_in_without_a_password_is_empty_and_a_note_or_a_card_is_not() {
    let mut h = harness();
    let with_username = h.add(login("Forum", ""));
    // A Card's Entry often has its bank's site, and no password.
    h.add(EntryFields {
        title: "Wiki".into(),
        url: "https://wiki.example.com".into(),
        ..Default::default()
    });
    h.add(EntryFields {
        title: "Recovery codes".into(),
        notes: "1234 5678".into(),
        ..Default::default()
    });

    let health = h.health();
    assert_eq!(health.empty, vec![with_username]);
    assert!(health.weak.is_empty() && health.reused.is_empty());
}

#[test]
fn a_password_referring_to_another_entrys_is_left_to_that_entry() {
    let mut h = harness();
    let source = h.add(login("Google", "letmein"));
    let reference = format!("{{REF:P@I:{}}}", "0123456789ABCDEF0123456789ABCDEF");
    h.add(login("YouTube", &reference));
    h.add(login("Gmail", &reference));
    h.add(login("Drive", &reference.to_lowercase()));

    let health = h.health();
    assert!(health.reused.is_empty());
    assert_eq!(health.weak, vec![source]);
    assert!(health.empty.is_empty());
    assert_eq!(health.checked, 4);
}

#[test]
fn entries_expired_or_expiring_within_30_days_are_expiring() {
    let mut h = harness();
    let at = |days: i64| Some(Timestamp::from_unix_seconds(START as i64 + days * DAY));
    let expired = h.add(EntryFields {
        expires: at(-3),
        ..login("Expired", STRONG)
    });
    let soon = h.add(EntryFields {
        expires: at(30),
        ..login("Soon", "another one: 9vN~xP4!rLk7Q;w%")
    });
    h.add(EntryFields {
        expires: at(31),
        ..login("Later", "a third, used once: Tz9vN~xP4!")
    });
    h.add(login("Never", "a fourth: xP4!rLk7Q;w%Tz9"));

    assert_eq!(h.health().expiring, vec![expired, soon]);

    h.clock.advance(Duration::from_secs(DAY as u64));
    assert_eq!(h.health().expiring.len(), 3);
}

#[test]
fn entries_in_the_recycle_bin_are_left_out() {
    let mut h = harness();
    let github = h.add(login("GitHub", "letmein"));
    let deleted = h.add(EntryFields {
        expires: Some(Timestamp::from_unix_seconds(START as i64)),
        ..login("Old GitHub", "letmein")
    });
    let empty = h.add(login("Old forum", ""));
    let before = h.health();
    assert_eq!(before.reused, vec![vec![github, deleted]]);
    assert_eq!(before.empty, vec![empty]);

    h.workspace.delete_entry(h.vault, deleted).unwrap();
    h.workspace.delete_entry(h.vault, empty).unwrap();
    let bin = h.workspace.vault(h.vault).unwrap().vault().recycle_bin();
    assert!(bin.is_some(), "deleting moved them to the Recycle Bin");

    let health = h.health();
    assert_eq!(
        health,
        VaultHealth {
            checked: 1,
            reused: vec![],
            weak: vec![github],
            empty: vec![],
            expiring: vec![],
        }
    );
    let listed: Vec<EntryId> = h
        .workspace
        .health_entries(h.vault)
        .iter()
        .map(|entry| entry.id())
        .collect();
    assert_eq!(listed, vec![github]);
}

#[test]
fn a_locked_vault_has_no_health() {
    let mut h = harness();
    h.add(login("Forum", "letmein"));
    assert!(h.workspace.vault_health(h.vault).is_some());

    // Saved on the way, as autosave does, rather than asking about unsaved changes.
    h.workspace.set_autosave(true);
    let saves = h
        .workspace
        .lock_vault(h.vault, &mut FakeClipboard::default());
    for save in saves {
        h.workspace.finish_save(save.run()).unwrap();
    }

    assert!(h.workspace.locked_vault(h.vault).is_some());
    assert_eq!(h.workspace.vault_health(h.vault), None);
    assert!(h.workspace.health_entries(h.vault).is_empty());
}
