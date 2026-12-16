//! Pairings: stored in the Vault's custom data under KeePassXC's keys, so they travel with the
//! Vault file and work in KeePassXC too.

use keefast_core::{CompositeKey, EditError, Pairing, Timestamp, Vault};
use keepass::{Database, DatabaseKey};

const KEEPASSXC_KDBX4: &[u8] = include_bytes!("../../../fixtures/keepassxc-kdbx4.kdbx");
const KEEPASSXC_KDBX3: &[u8] = include_bytes!("../../../fixtures/keepassxc-kdbx3.kdbx");
const PASSWORD: &str = "fixture-password";
const ID_KEY: &str = "q83vEjRWeJCrze8SNFZ4kKvN7xI0VniQq83vEjRWeJA=";

fn open(bytes: &[u8]) -> Vault {
    Vault::open(bytes, &CompositeKey::password(PASSWORD)).expect("Vault file opens")
}

fn reopen(vault: &Vault) -> Vault {
    open(&vault.save().expect("Vault saves"))
}

fn now() -> Timestamp {
    // 2026-10-07 23:15:22 UTC.
    Timestamp::from_unix_seconds(1_791_414_922)
}

fn independent_xml(vault: &Vault) -> String {
    let bytes = vault.save().unwrap();
    let xml = Database::get_xml(&mut &bytes[..], DatabaseKey::new().with_password(PASSWORD))
        .expect("keepass decrypts");
    String::from_utf8(xml).unwrap()
}

#[test]
fn the_browser_hash_is_keepassxcs_database_hash() {
    let vault = open(KEEPASSXC_KDBX4);

    // SHA-256 of the root Group's UUID in hex, as KeePassXC's BrowserService computes it.
    assert_eq!(
        vault.browser_hash(),
        "e664e0d1a663bc5bf6293d1955671b5b1c87d5d0cef01daf1fdbe87e477ed419"
    );
}

#[test]
fn a_vault_without_pairings_has_none() {
    assert_eq!(open(KEEPASSXC_KDBX3).pairings(), []);
}

#[test]
fn pairings_written_by_keepassxc_are_read() {
    // The corpus script stores one under KeePassXC's key, with a made-up value.
    let names: Vec<String> = open(KEEPASSXC_KDBX4)
        .pairings()
        .into_iter()
        .map(|pairing| pairing.name)
        .collect();
    assert_eq!(names, ["fixture-browser"]);
}

#[test]
fn a_pairing_survives_a_save_under_keepassxcs_custom_data_keys() {
    let mut vault = open(KEEPASSXC_KDBX4);

    vault.add_pairing("Work laptop", ID_KEY, now()).unwrap();

    let reopened = reopen(&vault);
    assert_eq!(
        reopened.pairings()[1..],
        [Pairing {
            name: "Work laptop".into(),
            key: ID_KEY.into(),
            created: Some(now()),
            last_used: None,
            label: None,
        }]
    );
    assert!(reopened.is_paired_with("Work laptop", ID_KEY));
    let xml: String = independent_xml(&vault)
        .chars()
        .filter(|c| !matches!(c, '\n' | '\t'))
        .collect();
    // Each with when it changed, as KDBX 4.1 records it, so a Merge keeps the newest.
    assert!(xml.contains(&format!(
        "<Item><Key>KPXC_BROWSER_Work laptop</Key><Value>{ID_KEY}</Value>\
         <LastModificationTime>"
    )));
    assert!(xml.contains(
        "<Item><Key>_CREATED_Work laptop</Key><Value>2026-10-07T23:15:22Z</Value>\
         <LastModificationTime>"
    ));
}

#[test]
fn a_pairing_with_no_times_has_no_dates() {
    // The corpus script stores it without `_CREATED_`, and untimed, as KDBX 4.0 has it.
    let pairing = &open(KEEPASSXC_KDBX4).pairings()[0];

    assert_eq!((pairing.created, pairing.last_used), (None, None));
}

#[test]
fn when_a_pairing_was_last_used_is_kept_in_the_vault_to_the_hour() {
    let mut vault = open(KEEPASSXC_KDBX4);
    vault.add_pairing("Work laptop", ID_KEY, now()).unwrap();
    let later = |seconds| Timestamp::from_unix_seconds(now().unix_seconds() + seconds);
    let last_used = |vault: &Vault| {
        vault
            .pairings()
            .into_iter()
            .find(|pairing| pairing.name == "Work laptop")
            .unwrap()
            .last_used
    };

    assert!(vault.note_pairing_used("Work laptop", later(60)));
    // Within the hour, the Vault doesn't change for it.
    assert!(!vault.note_pairing_used("Work laptop", later(30 * 60)));
    assert_eq!(last_used(&reopen(&vault)), Some(later(60)));
    assert!(vault.note_pairing_used("Work laptop", later(2 * 60 * 60)));
    assert_eq!(last_used(&reopen(&vault)), Some(later(2 * 60 * 60)));
    assert!(!vault.note_pairing_used("Nobody", later(60)));
    let xml = independent_xml(&vault);
    assert!(xml.contains("keefast_PAIRING_USED_Work laptop"), "{xml}");

    vault
        .revoke_pairing("Work laptop", later(3 * 60 * 60))
        .unwrap();
    assert!(!independent_xml(&vault).contains("keefast_PAIRING_USED_Work laptop"));
}

#[test]
fn a_kdbx3_vault_can_be_paired_too() {
    let mut vault = open(KEEPASSXC_KDBX3);

    vault.add_pairing("Home", ID_KEY, now()).unwrap();

    assert!(reopen(&vault).is_paired_with("Home", ID_KEY));
}

#[test]
fn pairing_needs_a_matching_name_and_key() {
    let mut vault = open(KEEPASSXC_KDBX4);
    vault.add_pairing("Home", ID_KEY, now()).unwrap();

    assert!(!vault.is_paired_with("Work", ID_KEY));
    assert!(!vault.is_paired_with("Home", "c29tZSBvdGhlciBrZXk="));
}

#[test]
fn pairing_names_are_trimmed_unique_and_not_empty() {
    let mut vault = open(KEEPASSXC_KDBX4);
    vault.add_pairing("  Home ", ID_KEY, now()).unwrap();

    assert_eq!(
        vault.add_pairing("Home", "b3RoZXI=", now()),
        Err(EditError::PairingNameTaken)
    );
    assert_eq!(
        vault.add_pairing("   ", "b3RoZXI=", now()),
        Err(EditError::PairingNameEmpty)
    );
    assert_eq!(vault.pairings().len(), 2);
    assert_eq!(vault.pairings()[1].name, "Home");
}

#[test]
fn several_pairings_are_kept_in_order() {
    let mut vault = open(KEEPASSXC_KDBX4);
    vault.add_pairing("Home", ID_KEY, now()).unwrap();
    vault.add_pairing("Work", "b3RoZXI=", now()).unwrap();

    let names: Vec<String> = reopen(&vault)
        .pairings()
        .into_iter()
        .map(|pairing| pairing.name)
        .collect();
    assert_eq!(names, ["fixture-browser", "Home", "Work"]);
}

#[test]
fn revoking_a_pairing_removes_it_and_when_it_was_made() {
    let mut vault = open(KEEPASSXC_KDBX4);
    vault.add_pairing("Home", ID_KEY, now()).unwrap();
    vault.add_pairing("Work", "b3RoZXI=", now()).unwrap();

    vault.revoke_pairing("Home", now()).unwrap();

    let reopened = reopen(&vault);
    assert!(!reopened.is_paired_with("Home", ID_KEY));
    assert!(reopened.is_paired_with("Work", "b3RoZXI="));
    let xml = independent_xml(&vault);
    assert!(!xml.contains("KPXC_BROWSER_Home"), "{xml}");
    assert!(!xml.contains("_CREATED_Home"), "{xml}");
    assert!(xml.contains("_CREATED_Work"), "{xml}");
}

#[test]
fn a_pairing_made_by_keepassxc_can_be_revoked() {
    let mut vault = open(KEEPASSXC_KDBX4);

    vault.revoke_pairing("fixture-browser", now()).unwrap();

    assert_eq!(reopen(&vault).pairings(), []);
}

#[test]
fn a_revoked_name_can_be_paired_again() {
    let mut vault = open(KEEPASSXC_KDBX4);
    vault.add_pairing("Home", ID_KEY, now()).unwrap();
    vault.revoke_pairing("Home", now()).unwrap();

    vault.add_pairing("Home", "b3RoZXI=", now()).unwrap();

    assert!(vault.is_paired_with("Home", "b3RoZXI="));
}

#[test]
fn revoking_an_unknown_pairing_is_refused() {
    let mut vault = open(KEEPASSXC_KDBX4);

    assert_eq!(
        vault.revoke_pairing("Nobody", now()),
        Err(EditError::PairingNotFound)
    );
    assert_eq!(vault.pairings().len(), 1);
}

#[test]
fn a_renamed_pairing_keeps_its_key_and_last_use_and_its_browser_keeps_working() {
    let mut vault = open(KEEPASSXC_KDBX4);
    vault.add_pairing("Work laptop", ID_KEY, now()).unwrap();
    let later = Timestamp::from_unix_seconds(now().unix_seconds() + 7200);
    assert!(vault.note_pairing_used("Work laptop", later));

    vault
        .rename_pairing("Work laptop", "  Office  ", later)
        .unwrap();

    let reopened = reopen(&vault);
    let pairing = reopened
        .pairings()
        .into_iter()
        .find(|pairing| pairing.name == "Work laptop")
        .unwrap();
    assert_eq!(pairing.shown_name(), "Office");
    assert_eq!(pairing.key, ID_KEY);
    assert_eq!(pairing.created, Some(now()));
    assert_eq!(pairing.last_used, Some(later));
    // The extension still says who it is by the name it was paired with.
    assert!(reopened.is_paired_with("Work laptop", ID_KEY));
}

#[test]
fn a_pairing_cant_be_renamed_to_another_ones_name_or_to_nothing() {
    let mut vault = open(KEEPASSXC_KDBX4);
    vault.add_pairing("Laptop", ID_KEY, now()).unwrap();
    vault.add_pairing("Phone", "other-key", now()).unwrap();
    vault.rename_pairing("Phone", "Tablet", now()).unwrap();

    for taken in ["Phone", "Tablet", " Tablet "] {
        assert_eq!(
            vault.rename_pairing("Laptop", taken, now()),
            Err(EditError::PairingNameTaken),
            "{taken}"
        );
    }
    assert_eq!(
        vault.rename_pairing("Laptop", "  ", now()),
        Err(EditError::PairingNameEmpty)
    );
    assert_eq!(
        vault.rename_pairing("Gone", "Anything", now()),
        Err(EditError::PairingNotFound)
    );
    // Nor can a new Pairing take a name a rename gave.
    assert_eq!(
        vault.add_pairing("Tablet", "third-key", now()),
        Err(EditError::PairingNameTaken)
    );
    // Back to the name it was made with: no rename left.
    vault.rename_pairing("Phone", "Phone", now()).unwrap();
    let phone = vault
        .pairings()
        .into_iter()
        .find(|p| p.name == "Phone")
        .unwrap();
    assert_eq!(phone.label, None);
}
