//! Restoring Entries from the Recycle Bin, emptying it, and duplicating Entries: each must
//! survive a save and reopen, read the same in an independent KDBX reader, and hold up in a
//! Merge with another copy of the Vault file.

use keefast_core::{
    AccessDecision, Attachment, CompositeKey, CustomField, EditError, EmptiedRecycleBin, Entry,
    EntryColor, EntryFields, EntryId, Group, GroupId, Timestamp, Vault,
};
use keepass::{Database, DatabaseKey};
use secrecy::{ExposeSecret, SecretString};

const KEEPASSXC_KDBX4: &[u8] = include_bytes!("../../../fixtures/keepassxc-kdbx4.kdbx");
const PASSWORD: &str = "fixture-password";

fn open(bytes: &[u8]) -> Vault {
    Vault::open(bytes, &CompositeKey::password(PASSWORD)).expect("Vault file opens")
}

fn reopen(vault: &Vault) -> Vault {
    open(&vault.save().expect("Vault saves"))
}

fn independent_xml(vault: &Vault) -> String {
    let bytes = vault.save().unwrap();
    let xml = Database::get_xml(&mut &bytes[..], DatabaseKey::new().with_password(PASSWORD))
        .expect("keepass decrypts");
    String::from_utf8(xml).unwrap()
}

fn at(minute: i64) -> Timestamp {
    Timestamp::from_unix_seconds(1_900_000_000 + minute * 60)
}

fn group_named(vault: &Vault, name: &str) -> GroupId {
    fn search(group: &Group, name: &str) -> Option<GroupId> {
        if group.name() == name {
            return Some(group.id());
        }
        group.groups().iter().find_map(|child| search(child, name))
    }
    search(vault.root(), name).unwrap_or_else(|| panic!("no Group {name}"))
}

fn entry_titled<'a>(vault: &'a Vault, title: &str) -> &'a Entry {
    vault
        .root()
        .all_entries()
        .find(|entry| entry.title() == title)
        .unwrap_or_else(|| panic!("no Entry {title}"))
}

fn group_of(vault: &Vault, entry: EntryId) -> GroupId {
    fn search(group: &Group, entry: EntryId) -> Option<GroupId> {
        if group.entries().iter().any(|e| e.id() == entry) {
            return Some(group.id());
        }
        group.groups().iter().find_map(|child| search(child, entry))
    }
    search(vault.root(), entry).expect("the Entry is in the Vault")
}

fn bin(vault: &Vault) -> &Group {
    vault
        .group(vault.recycle_bin().expect("a Recycle Bin"))
        .unwrap()
}

#[test]
fn a_restored_entry_goes_back_to_the_group_it_was_deleted_from() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let github = entry_titled(&vault, "GitHub").id();
    let work = group_named(&vault, "Work");
    vault.delete_entry(github, at(1)).unwrap();
    // Saved and reopened in between, as when the user restores it another day.
    let mut vault = reopen(&vault);
    assert_eq!(vault.is_entry_in_recycle_bin(github), Ok(true));
    assert_eq!(vault.restore_target(github), Ok(work));

    assert_eq!(vault.restore_entry(github, at(2)), Ok(work));

    let vault = reopen(&vault);
    assert_eq!(group_of(&vault, github), work);
    assert_eq!(vault.is_entry_in_recycle_bin(github), Ok(false));
    assert!(bin(&vault).entries().is_empty());
}

#[test]
fn the_group_an_entry_was_deleted_from_is_recorded_as_keepass_records_it() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let github = entry_titled(&vault, "GitHub").id();
    vault.delete_entry(github, at(1)).unwrap();

    let work = group_named(&vault, "Work");
    let xml = independent_xml(&vault);
    assert!(xml.contains("<PreviousParentGroup>"), "{xml}");
    Database::parse(
        &vault.save().unwrap(),
        DatabaseKey::new().with_password(PASSWORD),
    )
    .expect("the keepass crate reads it");
    assert_eq!(reopen(&vault).restore_target(github), Ok(work));
}

#[test]
fn an_entry_whose_group_is_gone_or_in_the_recycle_bin_is_restored_to_the_top_group() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let github = entry_titled(&vault, "GitHub").id();
    let email = entry_titled(&vault, "Email").id();
    let work = group_named(&vault, "Work");
    let personal = group_named(&vault, "Personal");
    let top = vault.root().id();
    vault.delete_entry(github, at(1)).unwrap();
    vault.delete_entry(email, at(1)).unwrap();
    // Work goes for good, Personal to the Recycle Bin.
    vault.delete_group(work, at(2)).unwrap();
    vault.delete_group(work, at(3)).unwrap();
    vault.delete_group(personal, at(3)).unwrap();
    assert!(vault.group(work).is_none());

    assert_eq!(vault.restore_entry(github, at(4)), Ok(top));
    assert_eq!(vault.restore_entry(email, at(4)), Ok(top));
    assert_eq!(group_of(&vault, github), top);
    assert_eq!(group_of(&vault, email), top);
}

#[test]
fn an_entry_inside_a_deleted_group_is_restored_to_the_top_group() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let github = entry_titled(&vault, "GitHub").id();
    let work = group_named(&vault, "Work");
    vault.delete_group(work, at(1)).unwrap();
    assert_eq!(vault.is_entry_in_recycle_bin(github), Ok(true));

    assert_eq!(vault.restore_entry(github, at(2)), Ok(vault.root().id()));
}

#[test]
fn an_entry_outside_the_recycle_bin_is_not_restored() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let github = entry_titled(&vault, "GitHub").id();
    let before = vault.save().unwrap();

    assert_eq!(
        vault.restore_entry(github, at(1)),
        Err(EditError::NotInRecycleBin)
    );
    assert_eq!(vault, open(&before));
}

#[test]
fn emptying_the_recycle_bin_deletes_everything_in_it_for_good_and_keeps_the_recycle_bin() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let github = entry_titled(&vault, "GitHub").id();
    let personal = group_named(&vault, "Personal");
    let email = entry_titled(&vault, "Email").id();
    vault.delete_entry(github, at(1)).unwrap();
    vault.delete_group(personal, at(1)).unwrap();
    let recycle_bin = vault.recycle_bin().unwrap();

    let emptied = vault.empty_recycle_bin(at(2)).unwrap();

    assert_eq!(
        emptied,
        EmptiedRecycleBin {
            entries: 2,
            groups: 1
        }
    );
    let vault = reopen(&vault);
    assert_eq!(vault.recycle_bin(), Some(recycle_bin));
    assert!(bin(&vault).entries().is_empty() && bin(&vault).groups().is_empty());
    assert!(vault.entry(github).is_none() && vault.entry(email).is_none());
    assert!(vault.group(personal).is_none());
    let xml = independent_xml(&vault);
    assert_eq!(xml.matches("<DeletedObject>").count(), 3, "{xml}");
}

#[test]
fn an_empty_recycle_bin_or_none_is_left_as_it_is() {
    let mut vault = open(KEEPASSXC_KDBX4);
    assert_eq!(vault.recycle_bin(), None);
    let before = vault.save().unwrap();
    assert_eq!(
        vault.empty_recycle_bin(at(1)),
        Ok(EmptiedRecycleBin::default())
    );
    assert_eq!(vault, open(&before));
}

#[test]
fn a_merge_with_a_copy_from_before_the_recycle_bin_was_emptied_does_not_bring_its_entries_back() {
    let mut ours = open(KEEPASSXC_KDBX4);
    let github = entry_titled(&ours, "GitHub").id();
    ours.delete_entry(github, at(1)).unwrap();
    let mut theirs = ours.clone();

    ours.empty_recycle_bin(at(2)).unwrap();
    ours.merge(&theirs);
    theirs.merge(&ours);

    assert!(ours.entry(github).is_none());
    assert!(theirs.entry(github).is_none());
}

#[test]
fn emptying_the_recycle_bin_drops_attachments_only_its_entries_had() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let top = vault.root().id();
    let fields = EntryFields {
        title: "Recovery codes".into(),
        attachments: vec![Attachment::new("codes.bin", noise(64 * 1024))],
        ..EntryFields::default()
    };
    let codes = vault.create_entry(top, &fields, at(0)).unwrap();
    vault.delete_entry(codes, at(1)).unwrap();
    let with = vault.save().unwrap().len();

    vault.empty_recycle_bin(at(2)).unwrap();

    // The attachment's contents, which don't compress, are no longer in the Vault file.
    let without = vault.save().unwrap().len();
    assert!(with - without > 60 * 1024, "{with} → {without}");
}

/// Bytes that don't compress.
fn noise(len: usize) -> Vec<u8> {
    let mut state: u32 = 2_463_534_242;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect()
}

#[test]
fn a_duplicate_is_a_new_entry_beside_the_original_with_its_fields_but_not_its_history() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let top = vault.root().id();
    let fields = EntryFields {
        title: "Bank".into(),
        username: "alice".into(),
        password: SecretString::from("hunter2"),
        url: "https://bank.example".into(),
        notes: "PIN in the safe".into(),
        custom_fields: vec![CustomField {
            name: "Recovery".into(),
            value: SecretString::from("secret answer"),
            protected: true,
        }],
        tags: vec!["money".into(), "2fa".into()],
        color: Some(EntryColor::Green),
        attachments: vec![Attachment::new("codes.txt", b"one two".to_vec())],
        ..EntryFields::default()
    };
    let bank = vault.create_entry(top, &fields, at(0)).unwrap();
    let mut edited = fields.clone();
    edited.password = SecretString::from("correct horse");
    vault.update_entry(bank, &edited, at(1)).unwrap();
    let other = vault
        .create_entry(
            top,
            &EntryFields {
                title: "After".into(),
                ..EntryFields::default()
            },
            at(1),
        )
        .unwrap();

    let copy = vault.duplicate_entry(bank, at(5)).unwrap();

    let vault = reopen(&vault);
    assert_ne!(copy, bank);
    let original = vault.entry(bank).unwrap();
    let duplicate = vault.entry(copy).unwrap();
    assert_eq!(duplicate.title(), "Bank - Copy");
    assert_eq!(duplicate.username(), "alice");
    assert_eq!(duplicate.password().expose_secret(), "correct horse");
    assert_eq!(duplicate.url(), original.url());
    assert_eq!(duplicate.notes(), original.notes());
    assert_eq!(duplicate.custom_fields(), original.custom_fields());
    assert!(duplicate.custom_fields()[0].protected);
    assert_eq!(duplicate.tags(), original.tags());
    assert_eq!(duplicate.color(), Some(EntryColor::Green));
    assert_eq!(duplicate.attachments(), original.attachments());
    assert!(duplicate.history().is_empty());
    assert_eq!(original.history().len(), 1, "the original keeps its own");
    assert_eq!(duplicate.created(), Some(at(5)));
    assert_eq!(duplicate.last_modified(), Some(at(5)));
    let order: Vec<EntryId> = vault
        .group(top)
        .unwrap()
        .entries()
        .iter()
        .map(Entry::id)
        .filter(|id| [bank, copy, other].contains(id))
        .collect();
    assert_eq!(
        order,
        [bank, copy, other],
        "the copy is right after the original"
    );
    let xml = independent_xml(&vault);
    assert!(xml.contains("Bank - Copy"));
}

#[test]
fn a_duplicate_keeps_totp_but_not_the_originals_access_decisions() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let github = entry_titled(&vault, "GitHub").id();
    vault
        .set_totp(
            github,
            Some(
                &keefast_core::Totp::from_uri("otpauth://totp/GitHub?secret=JBSWY3DPEHPK3PXP")
                    .unwrap(),
            ),
            at(0),
        )
        .unwrap();
    vault
        .remember_access(github, &["github.com".into()], AccessDecision::Allow, at(1))
        .unwrap();
    assert_eq!(
        vault.access_decision(vault.entry(github).unwrap(), &["github.com".into()]),
        Some(AccessDecision::Allow)
    );

    let copy = vault.duplicate_entry(github, at(2)).unwrap();

    let vault = reopen(&vault);
    let duplicate = vault.entry(copy).unwrap();
    assert!(matches!(duplicate.totp(), Some(Ok(_))));
    assert_eq!(
        vault.access_decision(duplicate, &["github.com".into()]),
        None,
        "the site asks again for the copy"
    );
    assert_eq!(
        vault.access_decision(vault.entry(github).unwrap(), &["github.com".into()]),
        Some(AccessDecision::Allow)
    );
}

#[test]
fn an_entry_in_the_recycle_bin_is_not_duplicated() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let github = entry_titled(&vault, "GitHub").id();
    vault.delete_entry(github, at(1)).unwrap();

    assert_eq!(
        vault.duplicate_entry(github, at(2)),
        Err(EditError::EntryInRecycleBin)
    );
}
