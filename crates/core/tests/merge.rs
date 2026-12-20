//! Merging two versions of a Vault edited on different devices, with KeePass's rules: newest
//! modification wins, the loser goes to history, deletions and moves are honoured, and Merging
//! again changes nothing.

use keefast_core::{
    Attachment, CompositeKey, DefaultAccessPolicy, Encryption, Entry, EntryFields, EntryId, Group,
    GroupId, MergeSummary, OpenError, Timestamp, Vault,
};
use keepass::{Database, DatabaseKey};
use secrecy::{ExposeSecret, SecretString};

const KEEPASSXC_KDBX4: &[u8] = include_bytes!("../../../fixtures/keepassxc-kdbx4.kdbx");
const KEEPASS2_KDBX4: &[u8] = include_bytes!("../../../fixtures/keepass2-kdbx4.kdbx");
const PASSWORD: &str = "fixture-password";

fn open(bytes: &[u8]) -> Vault {
    Vault::open(bytes, &CompositeKey::password(PASSWORD)).expect("Vault file opens")
}

/// Two copies of the same Vault, as two devices syncing one Vault file have.
fn two_copies() -> (Vault, Vault) {
    let vault = open(KEEPASSXC_KDBX4);
    (vault.clone(), vault)
}

/// Times well after everything in the fixture, in order.
fn at(minute: i64) -> Timestamp {
    Timestamp::from_unix_seconds(1_900_000_000 + minute * 60)
}

fn entry_id(vault: &Vault, title: &str) -> EntryId {
    vault
        .root()
        .all_entries()
        .find(|entry| entry.title() == title)
        .unwrap_or_else(|| panic!("no Entry {title}"))
        .id()
}

fn group_id(vault: &Vault, name: &str) -> GroupId {
    fn search(group: &Group, name: &str) -> Option<GroupId> {
        if group.name() == name {
            return Some(group.id());
        }
        group.groups().iter().find_map(|child| search(child, name))
    }
    search(vault.root(), name).unwrap_or_else(|| panic!("no Group {name}"))
}

fn has_group(vault: &Vault, id: GroupId) -> bool {
    vault.group(id).is_some()
}

/// The Group holding the Entry.
fn group_of(vault: &Vault, entry: EntryId) -> GroupId {
    fn search(group: &Group, entry: EntryId) -> Option<GroupId> {
        if group.entries().iter().any(|e| e.id() == entry) {
            return Some(group.id());
        }
        group.groups().iter().find_map(|child| search(child, entry))
    }
    search(vault.root(), entry).expect("the Entry is in the Vault")
}

/// The Group holding the Group.
fn parent_of(vault: &Vault, child: GroupId) -> GroupId {
    fn search(group: &Group, child: GroupId) -> Option<GroupId> {
        if group.groups().iter().any(|g| g.id() == child) {
            return Some(group.id());
        }
        group.groups().iter().find_map(|g| search(g, child))
    }
    search(vault.root(), child).expect("the Group is in the Vault")
}

fn set_password(vault: &mut Vault, entry: EntryId, password: &str, now: Timestamp) {
    let mut fields = EntryFields::from(vault.entry(entry).unwrap());
    fields.password = SecretString::from(password);
    vault.update_entry(entry, &fields, now).unwrap();
}

fn password(vault: &Vault, entry: EntryId) -> String {
    vault
        .entry(entry)
        .unwrap()
        .password()
        .expose_secret()
        .to_owned()
}

fn history_passwords(vault: &Vault, entry: EntryId) -> Vec<String> {
    vault
        .entry(entry)
        .unwrap()
        .history()
        .iter()
        .map(|version| version.password().expose_secret().to_owned())
        .collect()
}

/// The passwords of an Entry's earlier versions and its current one, oldest first, as its
/// history holds them once it changes: versions saved in the same second count once, the
/// later kept.
fn versions_once(vault: &Vault, entry: EntryId) -> Vec<String> {
    let entry = vault.entry(entry).unwrap();
    let versions: Vec<&Entry> = entry.history().iter().chain([entry]).collect();
    versions
        .iter()
        .enumerate()
        .filter(|(index, version)| {
            versions[index + 1..]
                .iter()
                .all(|later| later.last_modified() != version.last_modified())
        })
        .map(|(_, version)| version.password().expose_secret().to_owned())
        .collect()
}

/// Deletes for good, emptying the Recycle Bin too if the Vault has one.
fn delete_entry_for_good(vault: &mut Vault, entry: EntryId, now: Timestamp) {
    while vault.entry(entry).is_some() {
        vault.delete_entry(entry, now).unwrap();
    }
}

fn delete_group_for_good(vault: &mut Vault, group: GroupId, now: Timestamp) {
    while vault.group(group).is_some() {
        vault.delete_group(group, now).unwrap();
    }
}

/// Merges each copy into the other, as both devices would, and checks they agree.
fn merge_both_ways(ours: &mut Vault, theirs: &mut Vault) -> MergeSummary {
    let original_ours = ours.clone();
    let summary = ours.merge(theirs);
    theirs.merge(&original_ours);
    assert_same_content(ours, theirs);
    summary
}

/// The same Entries in the same Groups with the same fields and history.
fn assert_same_content(a: &Vault, b: &Vault) {
    fn describe(vault: &Vault) -> Vec<String> {
        let mut lines = Vec::new();
        fn walk(group: &Group, path: &str, lines: &mut Vec<String>) {
            let path = format!("{path}/{}", group.name());
            lines.push(path.clone());
            for entry in group.entries() {
                lines.push(format!("{path}: {}", describe_entry(entry)));
            }
            for child in group.groups() {
                walk(child, &path, lines);
            }
        }
        fn describe_entry(entry: &Entry) -> String {
            let history: Vec<String> = entry
                .history()
                .iter()
                .map(|version| version.password().expose_secret().to_owned())
                .collect();
            format!(
                "{} {} {:?} history {history:?}",
                entry.title(),
                entry.password().expose_secret(),
                entry.last_modified()
            )
        }
        walk(vault.root(), "", &mut lines);
        lines.sort();
        lines
    }
    assert_eq!(describe(a), describe(b));
}

#[test]
fn edits_on_both_sides_keep_the_newest_and_put_the_other_in_history() {
    let (mut ours, mut theirs) = two_copies();
    let github = entry_id(&ours, "GitHub");
    let mut expected = versions_once(&ours, github);
    set_password(&mut ours, github, "ours", at(1));
    set_password(&mut theirs, github, "theirs", at(2));

    let summary = merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(password(&ours, github), "theirs");
    expected.push("ours".into());
    assert_eq!(
        history_passwords(&ours, github),
        expected,
        "the versions both started from are in history once"
    );
    assert_eq!(summary.entries_updated, 1);
    assert!(summary.changed());
}

#[test]
fn versions_saved_in_the_same_second_count_once_as_in_keepassxc() {
    let (mut ours, mut theirs) = two_copies();
    let github = entry_id(&ours, "GitHub");
    // KeePassXC saved this Entry's current version in the same second as its last.
    let expected = versions_once(&ours, github);
    assert!(expected.len() <= history_passwords(&ours, github).len());
    set_password(&mut theirs, github, "theirs", at(1));

    ours.merge(&theirs);

    assert_eq!(history_passwords(&ours, github), expected);
}

#[test]
fn an_older_edit_elsewhere_goes_to_history_and_the_newer_one_stays() {
    let (mut ours, mut theirs) = two_copies();
    let github = entry_id(&ours, "GitHub");
    set_password(&mut theirs, github, "theirs", at(1));
    set_password(&mut ours, github, "ours", at(2));

    let summary = ours.merge(&theirs);

    assert_eq!(password(&ours, github), "ours");
    assert!(history_passwords(&ours, github).contains(&"theirs".to_owned()));
    assert_eq!(summary.entries_updated, 0);
    assert!(summary.changed(), "the history gained a version");
}

#[test]
fn histories_are_united_without_duplicates() {
    let (mut ours, mut theirs) = two_copies();
    let github = entry_id(&ours, "GitHub");
    let mut expected = versions_once(&ours, github);
    set_password(&mut ours, github, "ours-1", at(1));
    set_password(&mut ours, github, "ours-2", at(3));
    set_password(&mut theirs, github, "theirs-1", at(2));
    set_password(&mut theirs, github, "theirs-2", at(4));

    merge_both_ways(&mut ours, &mut theirs);

    expected.extend(["ours-1", "theirs-1", "ours-2"].map(String::from));
    assert_eq!(history_passwords(&ours, github), expected, "oldest first");
    assert_eq!(password(&ours, github), "theirs-2");
}

#[test]
fn entries_and_groups_added_elsewhere_are_added() {
    let (mut ours, theirs) = two_copies();
    let mut theirs = theirs;
    let root = theirs.root().id();
    let group = theirs.create_group(root, "Shared", at(1)).unwrap();
    let entry = theirs
        .create_entry(
            group,
            &EntryFields {
                title: "Wi-Fi".into(),
                password: SecretString::from("hunter2"),
                ..Default::default()
            },
            at(1),
        )
        .unwrap();
    let ours_entry = ours
        .create_entry(
            root,
            &EntryFields {
                title: "Bank".into(),
                ..Default::default()
            },
            at(2),
        )
        .unwrap();

    let summary = merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(group_of(&ours, entry), group);
    assert_eq!(password(&ours, entry), "hunter2");
    assert!(theirs.entry(ours_entry).is_some());
    assert_eq!(summary.entries_added, 1);
    assert_eq!(summary.groups_added, 1);
}

#[test]
fn an_edit_made_after_a_delete_elsewhere_keeps_the_entry() {
    let (mut ours, mut theirs) = two_copies();
    let email = entry_id(&ours, "Email");
    let personal = group_of(&ours, email);
    delete_entry_for_good(&mut ours, email, at(1));
    set_password(&mut theirs, email, "edited", at(2));

    let summary = merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(password(&ours, email), "edited");
    assert_eq!(group_of(&ours, email), personal);
    assert_eq!(summary.entries_deleted, 0);
}

#[test]
fn a_delete_made_after_an_edit_elsewhere_deletes_the_entry() {
    let (mut ours, mut theirs) = two_copies();
    let email = entry_id(&ours, "Email");
    set_password(&mut theirs, email, "edited", at(1));
    delete_entry_for_good(&mut ours, email, at(2));

    let theirs_summary = theirs.merge(&ours);
    merge_both_ways(&mut ours, &mut theirs);

    assert!(ours.entry(email).is_none());
    assert!(theirs.entry(email).is_none());
    assert_eq!(theirs_summary.entries_deleted, 1);
}

#[test]
fn a_delete_elsewhere_of_an_unchanged_entry_is_merged_quietly_into_a_vault_without_it() {
    let (mut ours, mut theirs) = two_copies();
    let email = entry_id(&ours, "Email");
    delete_entry_for_good(&mut ours, email, at(1));
    delete_entry_for_good(&mut theirs, email, at(2));

    let summary = ours.merge(&theirs);

    assert!(ours.entry(email).is_none());
    assert_eq!(summary.entries_added, 0);
    assert_eq!(summary.entries_deleted, 0);
}

#[test]
fn moving_to_the_recycle_bin_elsewhere_moves_the_entry_there() {
    let (mut ours, mut theirs) = two_copies();
    let email = entry_id(&ours, "Email");
    theirs.delete_entry(email, at(1)).unwrap();
    let bin = theirs
        .recycle_bin()
        .expect("the fixture has the Recycle Bin enabled");

    let summary = merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(group_of(&ours, email), bin);
    assert_eq!(ours.recycle_bin(), Some(bin));
    assert_eq!(summary.entries_moved, 1);
}

#[test]
fn moves_on_both_sides_keep_the_latest_move() {
    let (mut ours, mut theirs) = two_copies();
    let email = entry_id(&ours, "Email");
    let work = group_id(&ours, "Work");
    let servers = group_id(&ours, "Servers");
    ours.move_entry(email, work, at(1)).unwrap();
    theirs.move_entry(email, servers, at(2)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(group_of(&ours, email), servers);
}

#[test]
fn group_moves_on_both_sides_keep_the_latest_move() {
    let (mut ours, mut theirs) = two_copies();
    let servers = group_id(&ours, "Servers");
    let personal = group_id(&ours, "Personal");
    let root = ours.root().id();
    theirs.move_group(servers, root, at(1)).unwrap();
    ours.move_group(servers, personal, at(2)).unwrap();

    let summary = merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(parent_of(&ours, servers), personal);
    assert_eq!(summary.groups_moved, 0, "ours moved it last");
}

#[test]
fn a_move_and_an_edit_elsewhere_both_survive() {
    let (mut ours, mut theirs) = two_copies();
    let email = entry_id(&ours, "Email");
    let work = group_id(&ours, "Work");
    ours.move_entry(email, work, at(1)).unwrap();
    set_password(&mut theirs, email, "edited", at(2));

    merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(group_of(&ours, email), work);
    assert_eq!(password(&ours, email), "edited");
}

#[test]
fn a_group_deleted_elsewhere_stays_while_it_holds_an_entry_edited_after() {
    let (mut ours, mut theirs) = two_copies();
    let personal = group_id(&ours, "Personal");
    let email = entry_id(&ours, "Email");
    delete_group_for_good(&mut ours, personal, at(1));
    set_password(&mut theirs, email, "edited", at(2));

    let summary = merge_both_ways(&mut ours, &mut theirs);

    assert!(has_group(&ours, personal));
    assert_eq!(group_of(&ours, email), personal);
    assert_eq!(password(&ours, email), "edited");
    assert_eq!(summary.groups_deleted, 0);
}

#[test]
fn a_group_deleted_elsewhere_is_deleted_with_what_it_holds() {
    let (mut ours, mut theirs) = two_copies();
    let work = group_id(&ours, "Work");
    let servers = group_id(&ours, "Servers");
    let github = entry_id(&ours, "GitHub");
    delete_group_for_good(&mut theirs, work, at(1));

    let summary = ours.merge(&theirs);

    assert!(!has_group(&ours, work));
    assert!(!has_group(&ours, servers));
    assert!(ours.entry(github).is_none());
    assert_eq!(summary.groups_deleted, 2);
    assert_eq!(summary.entries_deleted, 2);
}

#[test]
fn a_renamed_group_takes_the_newest_name() {
    let (mut ours, mut theirs) = two_copies();
    let work = group_id(&ours, "Work");
    ours.rename_group(work, "Job", at(1)).unwrap();
    theirs.rename_group(work, "Office", at(2)).unwrap();

    let summary = merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(ours.group(work).unwrap().name(), "Office");
    assert_eq!(summary.groups_updated, 1);
}

#[test]
fn merging_again_changes_nothing() {
    let (mut ours, mut theirs) = two_copies();
    let github = entry_id(&ours, "GitHub");
    let email = entry_id(&ours, "Email");
    let work = group_id(&ours, "Work");
    set_password(&mut ours, github, "ours", at(1));
    set_password(&mut theirs, github, "theirs", at(2));
    theirs.move_entry(email, work, at(3)).unwrap();
    let servers = group_id(&ours, "Servers");
    delete_group_for_good(&mut ours, servers, at(4));

    merge_both_ways(&mut ours, &mut theirs);
    let merged = ours.clone();
    let again = ours.merge(&theirs);

    assert!(!again.changed(), "{again:?}");
    assert_eq!(again, MergeSummary::default());
    assert!(ours == merged);
    assert!(!theirs.merge(&merged).changed());
}

#[test]
fn merging_an_unchanged_copy_changes_nothing() {
    let (mut ours, theirs) = two_copies();
    let before = ours.clone();

    let summary = ours.merge(&theirs);

    assert!(!summary.changed());
    assert!(ours == before);
}

#[test]
fn browser_pairings_made_on_either_side_are_kept() {
    let (mut ours, mut theirs) = two_copies();
    ours.add_pairing("Laptop", "laptop-key", at(1)).unwrap();
    theirs.add_pairing("Desktop", "desktop-key", at(2)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    let names = |vault: &Vault| {
        let mut names: Vec<String> = vault.pairings().into_iter().map(|p| p.name).collect();
        names.sort();
        names
    };
    assert!(names(&ours).contains(&"Laptop".to_owned()));
    assert!(names(&ours).contains(&"Desktop".to_owned()));
    assert_eq!(names(&ours), names(&theirs));
}

#[test]
fn attachments_and_custom_icons_come_along_and_the_merge_reads_in_keepass() {
    // Two unrelated Vaults Merge like versions whose Entries were all added on one side.
    let mut ours = open(KEEPASS2_KDBX4);
    let theirs = open(KEEPASSXC_KDBX4);
    let github = entry_id(&theirs, "GitHub");

    let summary = ours.merge(&theirs);
    let bytes = ours.save().unwrap();

    assert!(summary.entries_added >= 4, "{summary:?}");
    let reopened = open(&bytes);
    assert_eq!(password(&reopened, github), password(&theirs, github));
    let database = Database::open(&mut &bytes[..], DatabaseKey::new().with_password(PASSWORD))
        .expect("keepass reads the merged Vault file");
    let codes = database
        .iter_all_entries()
        .filter_map(|entry| {
            let attachment = entry.attachment_by_name("recovery-codes.txt")?;
            Some(attachment.data.get().to_vec())
        })
        .collect::<Vec<_>>();
    assert!(
        codes.contains(&b"recovery-code-1\nrecovery-code-2\n".to_vec()),
        "the attachment came along"
    );
    assert!(database.iter_all_custom_icons().count() >= 2);
}

#[test]
fn a_version_saved_elsewhere_opens_with_the_vaults_key() {
    let (ours, mut theirs) = two_copies();
    let github = entry_id(&ours, "GitHub");
    set_password(&mut theirs, github, "theirs", at(1));

    let reopened = ours.open_version(&theirs.save().unwrap()).unwrap();

    assert_eq!(password(&reopened, github), "theirs");
}

#[test]
fn a_damaged_version_is_refused() {
    let ours = open(KEEPASSXC_KDBX4);

    assert!(matches!(
        ours.open_version(b"not a vault file"),
        Err(OpenError::Corrupt(_) | OpenError::Unsupported(_))
    ));
}

#[test]
fn the_browser_group_chosen_last_wins_on_both_sides() {
    let (mut ours, mut theirs) = two_copies();
    let work = group_id(&ours, "Work");
    let personal = group_id(&ours, "Personal");
    ours.set_browser_group(work, at(1)).unwrap();
    theirs.set_browser_group(personal, at(2)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(ours.browser_group(), Some(personal));
    assert_eq!(theirs.browser_group(), Some(personal));
}

#[test]
fn the_default_access_policy_set_last_wins_on_both_sides() {
    let (mut ours, mut theirs) = two_copies();
    ours.set_default_access_policy(DefaultAccessPolicy::AlwaysDeny, at(2));
    theirs.set_default_access_policy(DefaultAccessPolicy::AlwaysAllow, at(1));

    merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(
        ours.default_access_policy(),
        DefaultAccessPolicy::AlwaysDeny
    );
    assert_eq!(
        theirs.default_access_policy(),
        DefaultAccessPolicy::AlwaysDeny
    );
}

#[test]
fn the_vault_name_and_recycle_bin_set_last_win_on_both_sides() {
    let (mut ours, mut theirs) = two_copies();
    ours.rename("Ours", at(1));
    theirs.rename("Theirs", at(2));
    ours.set_recycle_bin_enabled(false, at(2));
    theirs.set_recycle_bin_enabled(true, at(1));

    merge_both_ways(&mut ours, &mut theirs);

    for vault in [&ours, &theirs] {
        assert_eq!(vault.name(), "Theirs");
        assert!(!vault.recycle_bin_enabled());
    }
}

#[test]
fn a_pairing_revoked_on_one_side_stays_revoked_on_both() {
    let (mut ours, mut theirs) = two_copies();
    ours.add_pairing("Home", "aG9tZQ==", at(1)).unwrap();
    theirs.merge(&ours);
    // KeePassXC's Pairing, written without a time, and one keefast made.
    ours.revoke_pairing("fixture-browser", at(2)).unwrap();
    ours.revoke_pairing("Home", at(2)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(ours.pairings(), []);
    assert_eq!(theirs.pairings(), []);
}

#[test]
fn a_browser_paired_again_after_its_revocation_stays_paired() {
    let (mut ours, mut theirs) = two_copies();
    ours.add_pairing("Home", "aG9tZQ==", at(1)).unwrap();
    ours.revoke_pairing("Home", at(2)).unwrap();
    theirs.merge(&ours);
    theirs.add_pairing("Home", "aG9tZQ==", at(3)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    assert!(ours.is_paired_with("Home", "aG9tZQ=="));
    assert!(theirs.is_paired_with("Home", "aG9tZQ=="));
}

/// A KDBX 3.1 Vault file with an Entry, "Old laptop", whose second attachment refers to
/// contents the file doesn't have, as files KeePass 2 damaged can, and with contents in its
/// pool that nothing refers to.
fn kdbx3_with_a_dangling_attachment() -> Vec<u8> {
    use aes::Aes256;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use cipher::block_padding::Pkcs7;
    use cipher::{BlockCipherEncrypt, BlockModeEncrypt, KeyInit, KeyIvInit};
    use sha2::{Digest, Sha256};

    let sha256 = |parts: &[&[u8]]| -> [u8; 32] {
        let mut digest = Sha256::new();
        for part in parts {
            digest.update(part);
        }
        digest.finalize().into()
    };
    let base64 = |bytes: &[u8]| BASE64.encode(bytes);
    let xml = format!(
        r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>
<KeePassFile><Meta><Generator>KeePass</Generator><Binaries>
<Binary ID="4">{kept}</Binary><Binary ID="5">{unused}</Binary>
</Binaries></Meta><Root><Group><UUID>{root}</UUID><Name>Old</Name>
<Times><LastModificationTime>2020-01-01T00:00:00Z</LastModificationTime></Times>
<Entry><UUID>{entry}</UUID>
<Times><LastModificationTime>2020-01-01T00:00:00Z</LastModificationTime></Times>
<String><Key>Title</Key><Value>Old laptop</Value></String>
<Binary><Key>kept.txt</Key><Value Ref="4"/></Binary>
<Binary><Key>gone.txt</Key><Value Ref="9"/></Binary>
</Entry></Group></Root></KeePassFile>"#,
        kept = base64(b"kept"),
        unused = base64(b"nothing refers to this"),
        root = base64(&[0x11; 16]),
        entry = base64(&[0x22; 16]),
    );

    let (master_seed, transform_seed, iv, start_bytes) = ([1; 32], [2; 32], [3; 16], [4; 32]);
    let rounds: u64 = 10;
    let mut header = vec![0x03, 0xd9, 0xa2, 0x9a, 0x67, 0xfb, 0x4b, 0xb5, 1, 0, 3, 0];
    let mut field = |id: u8, value: &[u8]| {
        header.push(id);
        header.extend_from_slice(&(value.len() as u16).to_le_bytes());
        header.extend_from_slice(value);
    };
    field(
        2,
        &0x31c1f2e6_bf71_4350_be58_05216afc5aff_u128.to_be_bytes(),
    );
    field(3, &0u32.to_le_bytes());
    field(4, &master_seed);
    field(5, &transform_seed);
    field(6, &rounds.to_le_bytes());
    field(7, &iv);
    field(8, &[5; 32]);
    field(9, &start_bytes);
    field(10, &0u32.to_le_bytes());
    field(0, b"\r\n\r\n");

    let composite = sha256(&[&sha256(&[PASSWORD.as_bytes()])]);
    let aes = Aes256::new_from_slice(&transform_seed).unwrap();
    let mut halves = [composite[..16].to_vec(), composite[16..].to_vec()];
    for half in &mut halves {
        let mut block = cipher::Block::<Aes256>::try_from(&half[..]).unwrap();
        for _ in 0..rounds {
            aes.encrypt_block(&mut block);
        }
        half.copy_from_slice(&block);
    }
    let transformed = sha256(&[&halves[0], &halves[1]]);
    let key = sha256(&[&master_seed, &transformed]);

    let mut payload = start_bytes.to_vec();
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&sha256(&[xml.as_bytes()]));
    payload.extend_from_slice(&(xml.len() as u32).to_le_bytes());
    payload.extend_from_slice(xml.as_bytes());
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&[0; 32]);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let encrypted = cbc::Encryptor::<Aes256>::new_from_slices(&key, &iv)
        .unwrap()
        .encrypt_padded_vec::<Pkcs7>(&payload);
    header.extend_from_slice(&encrypted);
    header
}

/// An attachment's name and contents.
type File = (String, Vec<u8>);

/// Every Entry's attachments, by title.
fn attachments_by_title(vault: &Vault) -> Vec<(String, Vec<File>)> {
    let mut all: Vec<_> = vault
        .root()
        .all_entries()
        .map(|entry| {
            let files = entry
                .attachments()
                .iter()
                .map(|attachment| (attachment.name.clone(), attachment.data().to_vec()))
                .collect();
            (entry.title().to_owned(), files)
        })
        .collect();
    all.sort();
    all
}

/// A Vault whose attachment pool holds more than the KDBX 3.1 file's.
fn vault_with_attachments() -> Vault {
    let mut vault = open(KEEPASSXC_KDBX4);
    let github = entry_id(&vault, "GitHub");
    let mut fields = EntryFields::from(vault.entry(github).unwrap());
    for (name, data) in [
        ("one.txt", "one"),
        ("two.txt", "two"),
        ("three.txt", "three"),
    ] {
        Attachment::new(name, data.as_bytes().to_vec()).add_to(&mut fields.attachments);
    }
    vault.update_entry(github, &fields, at(1)).unwrap();
    vault
}

/// How many attachments' contents a Vault file's pool holds, as an independent reader sees it.
fn pool_size(vault: &Vault) -> usize {
    let bytes = vault.save().unwrap();
    Database::open(&mut &bytes[..], DatabaseKey::new().with_password(PASSWORD))
        .expect("keepass reads the merged Vault file")
        .iter_all_attachments()
        .count()
}

#[test]
fn a_dangling_attachment_reference_merged_in_is_dropped_rather_than_pointing_at_another_attachment()
{
    let old = open(&kdbx3_with_a_dangling_attachment());
    let mut ours = vault_with_attachments();
    let before = attachments_by_title(&ours);

    ours.merge(&old);

    let laptop = vec![("kept.txt".to_owned(), b"kept".to_vec())];
    let mut expected = before;
    expected.push(("Old laptop".to_owned(), laptop));
    expected.sort();
    assert_eq!(attachments_by_title(&ours), expected);
    assert_eq!(attachments_by_title(&open(&ours.save().unwrap())), expected);
    assert!(!ours.merge(&old).changed(), "Merging again changes nothing");
}

#[test]
fn a_vaults_own_dangling_reference_is_dropped_before_a_merge_fills_the_pool() {
    let mut old = open(&kdbx3_with_a_dangling_attachment());
    let theirs = vault_with_attachments();

    old.merge(&theirs);

    let mut expected = attachments_by_title(&theirs);
    expected.push((
        "Old laptop".to_owned(),
        vec![("kept.txt".to_owned(), b"kept".to_vec())],
    ));
    expected.sort();
    assert_eq!(attachments_by_title(&old), expected);
}

#[test]
fn attachments_nothing_refers_to_are_dropped_after_a_merge() {
    let mut old = open(&kdbx3_with_a_dangling_attachment());
    let theirs = old.clone();

    old.merge(&theirs);

    assert_eq!(pool_size(&old), 1, "only kept.txt's contents are left");
}

/// Two copies of a Vault that has no Recycle Bin yet, holding the Entries "Email" and "Bank"
/// and the Group "Old" at its top.
fn two_copies_without_a_recycle_bin() -> (Vault, Vault) {
    let mut vault = Vault::create(
        "Personal",
        &CompositeKey::password(PASSWORD),
        &Encryption::default(),
        at(0),
    )
    .unwrap();
    let root = vault.root().id();
    for title in ["Email", "Bank"] {
        let fields = EntryFields {
            title: title.into(),
            password: SecretString::from(format!("{title} password")),
            ..Default::default()
        };
        vault.create_entry(root, &fields, at(0)).unwrap();
    }
    vault.create_group(root, "Old", at(0)).unwrap();
    assert_eq!(vault.recycle_bin(), None);
    (vault.clone(), vault)
}

/// The Groups named `name`, anywhere in the Vault.
fn groups_named(vault: &Vault, name: &str) -> Vec<GroupId> {
    fn walk(group: &Group, name: &str, found: &mut Vec<GroupId>) {
        if group.name() == name {
            found.push(group.id());
        }
        for child in group.groups() {
            walk(child, name, found);
        }
    }
    let mut found = Vec::new();
    walk(vault.root(), name, &mut found);
    found
}

fn entries_titled(vault: &Vault, title: &str) -> usize {
    vault
        .root()
        .all_entries()
        .filter(|entry| entry.title() == title)
        .count()
}

/// The Vault has `bin` as its only Recycle Bin, and no other Group by that name.
fn assert_one_recycle_bin(vault: &Vault, bin: GroupId) {
    assert_eq!(vault.recycle_bin(), Some(bin));
    assert_eq!(groups_named(vault, "Recycle Bin"), [bin]);
}

#[test]
fn copies_that_each_made_a_recycle_bin_merge_into_one_holding_both_copies_deletions() {
    let (mut ours, mut theirs) = two_copies_without_a_recycle_bin();
    let email = entry_id(&ours, "Email");
    let bank = entry_id(&ours, "Bank");
    let old = group_id(&ours, "Old");
    ours.delete_entry(email, at(1)).unwrap();
    theirs.delete_entry(bank, at(2)).unwrap();
    theirs.delete_group(old, at(2)).unwrap();
    // The copy that made its Recycle Bin last, as KeePass times the Recycle Bin setting.
    let bin = theirs.recycle_bin().unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    for vault in [&ours, &theirs] {
        assert_one_recycle_bin(vault, bin);
        assert_eq!(group_of(vault, email), bin);
        assert_eq!(group_of(vault, bank), bin);
        assert_eq!(parent_of(vault, old), bin);
    }
}

#[test]
fn entries_moved_into_the_recycle_bin_kept_keep_their_times_and_history() {
    let (mut ours, mut theirs) = two_copies_without_a_recycle_bin();
    let email = entry_id(&ours, "Email");
    let bank = entry_id(&ours, "Bank");
    set_password(&mut ours, email, "changed", at(1));
    ours.delete_entry(email, at(2)).unwrap();
    theirs.delete_entry(bank, at(3)).unwrap();
    let before = ours.entry(email).unwrap().clone();

    merge_both_ways(&mut ours, &mut theirs);

    for vault in [&ours, &theirs] {
        let entry = vault.entry(email).unwrap();
        assert_eq!(entry.last_modified(), before.last_modified());
        assert_eq!(history_passwords(vault, email), ["Email password"]);
        assert_eq!(password(vault, email), "changed");
    }
}

#[test]
fn copies_that_made_their_recycle_bins_in_the_same_second_keep_the_same_one() {
    let (mut ours, mut theirs) = two_copies_without_a_recycle_bin();
    let email = entry_id(&ours, "Email");
    let bank = entry_id(&ours, "Bank");
    ours.delete_entry(email, at(1)).unwrap();
    theirs.delete_entry(bank, at(1)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    let bin = ours.recycle_bin().unwrap();
    assert_one_recycle_bin(&ours, bin);
    assert_one_recycle_bin(&theirs, bin);
    assert_eq!(group_of(&theirs, email), bin);
    assert_eq!(group_of(&theirs, bank), bin);
}

#[test]
fn an_entry_deleted_on_both_copies_is_in_the_recycle_bin_once() {
    let (mut ours, mut theirs) = two_copies_without_a_recycle_bin();
    let email = entry_id(&ours, "Email");
    ours.delete_entry(email, at(1)).unwrap();
    theirs.delete_entry(email, at(2)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    for vault in [&ours, &theirs] {
        let bin = vault.recycle_bin().unwrap();
        assert_one_recycle_bin(vault, bin);
        assert_eq!(group_of(vault, email), bin);
        assert_eq!(entries_titled(vault, "Email"), 1);
    }
}

#[test]
fn an_entry_deleted_on_one_copy_and_edited_on_the_other_is_in_the_recycle_bin_with_the_edit() {
    let (mut ours, mut theirs) = two_copies_without_a_recycle_bin();
    let email = entry_id(&ours, "Email");
    let bank = entry_id(&ours, "Bank");
    ours.delete_entry(email, at(1)).unwrap();
    set_password(&mut theirs, email, "edited", at(2));
    theirs.delete_entry(bank, at(3)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    for vault in [&ours, &theirs] {
        let bin = vault.recycle_bin().unwrap();
        assert_one_recycle_bin(vault, bin);
        assert_eq!(group_of(vault, email), bin);
        assert_eq!(entries_titled(vault, "Email"), 1);
        assert_eq!(password(vault, email), "edited");
        assert_eq!(history_passwords(vault, email), ["Email password"]);
    }
}

#[test]
fn merging_copies_that_each_made_a_recycle_bin_again_changes_nothing() {
    let (mut ours, mut theirs) = two_copies_without_a_recycle_bin();
    ours.delete_entry(entry_id(&ours, "Email"), at(1)).unwrap();
    theirs
        .delete_entry(entry_id(&theirs, "Bank"), at(2))
        .unwrap();
    theirs
        .delete_group(group_id(&theirs, "Old"), at(2))
        .unwrap();

    merge_both_ways(&mut ours, &mut theirs);
    let merged = ours.clone();

    let again = ours.merge(&theirs);
    assert!(!again.changed(), "{again:?}");
    assert!(ours == merged);
    let again = theirs.merge(&merged);
    assert!(!again.changed(), "{again:?}");
}

#[test]
fn a_copy_that_kept_deleting_into_its_own_recycle_bin_merges_into_the_one_kept() {
    let (mut ours, mut theirs) = two_copies_without_a_recycle_bin();
    let email = entry_id(&ours, "Email");
    let bank = entry_id(&ours, "Bank");
    let old = group_id(&ours, "Old");
    ours.delete_entry(email, at(1)).unwrap();
    theirs.delete_entry(bank, at(2)).unwrap();
    let bin = theirs.recycle_bin().unwrap();
    let mut merged = theirs.clone();
    merged.merge(&ours);
    // Ours hasn't seen the Merge, and deletes into the Recycle Bin it made.
    ours.delete_group(old, at(3)).unwrap();

    merge_both_ways(&mut ours, &mut merged);

    for vault in [&ours, &merged] {
        assert_one_recycle_bin(vault, bin);
        assert_eq!(group_of(vault, email), bin);
        assert_eq!(group_of(vault, bank), bin);
        assert_eq!(parent_of(vault, old), bin);
    }
}

#[test]
fn a_vault_setting_changed_with_a_clock_behind_wins_against_the_value_it_replaced() {
    let (mut ours, mut theirs) = two_copies();
    ours.set_vault_custom_data("keefast_SETTING", "granted", at(10));
    theirs.merge(&ours);
    // The next change comes from a clock behind the one that made the first.
    ours.set_vault_custom_data("keefast_SETTING", "revoked", at(2));

    merge_both_ways(&mut ours, &mut theirs);

    for vault in [&ours, &theirs] {
        let value = vault
            .custom_data()
            .find(|(key, _)| key == "keefast_SETTING")
            .map(|(_, value)| value);
        assert_eq!(value.as_deref(), Some("revoked"));
    }
}

#[test]
fn a_vault_setting_emptied_with_a_clock_behind_stays_empty_after_the_merge() {
    let (mut ours, mut theirs) = two_copies();
    ours.set_vault_custom_data("keefast_SETTING", "granted", at(10));
    theirs.merge(&ours);
    ours.set_vault_custom_data("keefast_SETTING", "", at(2));

    merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(setting(&ours).as_deref(), Some(""));
    assert_eq!(setting(&theirs).as_deref(), Some(""));
}

fn setting(vault: &Vault) -> Option<String> {
    vault
        .custom_data()
        .find(|(key, _)| key == "keefast_SETTING")
        .map(|(_, value)| value)
}

#[test]
fn a_vault_setting_changed_with_a_clock_ahead_is_timed_by_that_clock() {
    let (mut ours, mut theirs) = two_copies();
    ours.set_vault_custom_data("keefast_SETTING", "first", at(2));
    theirs.merge(&ours);
    // Values ordered against the clocks, so that a tie would pick the other one.
    ours.set_vault_custom_data("keefast_SETTING", "set at ten", at(10));
    theirs.set_vault_custom_data("keefast_SETTING", "set at five", at(5));

    merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(setting(&ours).as_deref(), Some("set at ten"));
    assert_eq!(setting(&theirs).as_deref(), Some("set at ten"));
}

#[test]
fn two_changes_made_behind_the_same_value_settle_on_the_emptied_one() {
    let (mut laptop, _) = two_copies();
    laptop.set_vault_custom_data("keefast_SETTING", "granted", at(8));
    let mut host = laptop.clone();
    // Both clocks are behind the one that set it, so both changes are timed a second after.
    laptop.set_vault_custom_data("keefast_SETTING", "", at(2));
    host.set_vault_custom_data("keefast_SETTING", "granted until friday", at(3));

    merge_both_ways(&mut laptop, &mut host);

    assert_eq!(setting(&laptop).as_deref(), Some(""));
    assert_eq!(setting(&host).as_deref(), Some(""));
    assert!(!laptop.clone().merge(&host).changed());
}

#[test]
fn two_changes_timed_alike_settle_on_the_same_value_whichever_way_round() {
    let (mut ours, _) = two_copies();
    ours.set_vault_custom_data("keefast_SETTING", "granted", at(8));
    let mut theirs = ours.clone();
    ours.set_vault_custom_data("keefast_SETTING", "b", at(2));
    theirs.set_vault_custom_data("keefast_SETTING", "a", at(3));

    merge_both_ways(&mut ours, &mut theirs);

    assert_eq!(setting(&ours).as_deref(), Some("a"));
    assert_eq!(setting(&theirs).as_deref(), Some("a"));
}

#[test]
fn a_pairing_revoked_with_a_clock_behind_the_one_that_made_it_stays_revoked() {
    let (mut laptop, _) = two_copies();
    laptop.add_pairing("Home", "aG9tZQ==", at(8)).unwrap();
    let mut host = laptop.clone();
    laptop.revoke_pairing("Home", at(2)).unwrap();

    merge_both_ways(&mut laptop, &mut host);

    assert!(!laptop.is_paired_with("Home", "aG9tZQ=="));
    assert!(!host.is_paired_with("Home", "aG9tZQ=="));
}

#[test]
fn a_browser_paired_again_with_a_clock_behind_its_revocation_stays_paired() {
    let (mut ours, _) = two_copies();
    ours.add_pairing("Home", "aG9tZQ==", at(1)).unwrap();
    ours.revoke_pairing("Home", at(8)).unwrap();
    let mut theirs = ours.clone();
    ours.add_pairing("Home", "aG9tZQ==", at(3)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    assert!(ours.is_paired_with("Home", "aG9tZQ=="));
    assert!(theirs.is_paired_with("Home", "aG9tZQ=="));
}

#[test]
fn the_vault_name_and_recycle_bin_set_with_a_clock_behind_win_against_what_they_replaced() {
    let (mut ours, _) = two_copies();
    ours.rename("Fast", at(8));
    ours.set_recycle_bin_enabled(false, at(8));
    let mut theirs = ours.clone();
    ours.rename("Corrected", at(2));
    ours.set_recycle_bin_enabled(true, at(2));

    merge_both_ways(&mut ours, &mut theirs);

    for vault in [&ours, &theirs] {
        assert_eq!(vault.name(), "Corrected");
        assert!(vault.recycle_bin_enabled());
    }
}

/// The counts a Merge notice shows, in its order.
fn counts(summary: &MergeSummary) -> [usize; 8] {
    [
        summary.entries_added,
        summary.entries_updated,
        summary.entries_moved,
        summary.entries_deleted,
        summary.groups_added,
        summary.groups_updated,
        summary.groups_moved,
        summary.groups_deleted,
    ]
}

#[test]
fn a_merge_that_keeps_one_recycle_bin_reports_what_moved_to_it_once() {
    let (mut ours, mut theirs) = two_copies_without_a_recycle_bin();
    ours.delete_entry(entry_id(&ours, "Email"), at(1)).unwrap();
    theirs
        .delete_entry(entry_id(&theirs, "Bank"), at(2))
        .unwrap();
    theirs
        .delete_group(group_id(&theirs, "Old"), at(2))
        .unwrap();
    let (ours_before, theirs_before) = (ours.clone(), theirs.clone());

    let ours_summary = ours.merge(&theirs_before);
    let theirs_summary = theirs.merge(&ours_before);

    // Bank and Old went to the Recycle Bin elsewhere; Email did. The Recycle Bin replaced is
    // neither added nor deleted.
    assert_eq!(counts(&ours_summary), [0, 0, 1, 0, 0, 0, 1, 0]);
    assert_eq!(counts(&theirs_summary), [0, 0, 1, 0, 0, 0, 0, 0]);
}

#[test]
fn a_recycle_bin_moved_into_a_group_the_other_copy_deleted_is_the_one_kept() {
    let (mut ours, mut theirs) = two_copies_without_a_recycle_bin();
    let email = entry_id(&ours, "Email");
    let bank = entry_id(&ours, "Bank");
    let old = group_id(&ours, "Old");
    theirs.delete_entry(bank, at(1)).unwrap();
    ours.delete_entry(email, at(2)).unwrap();
    let bin = ours.recycle_bin().unwrap();
    // A user can move the Recycle Bin, here into the Group the other copy deletes.
    ours.move_group(bin, old, at(3)).unwrap();
    theirs.delete_group(old, at(4)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    for vault in [&ours, &theirs] {
        assert_one_recycle_bin(vault, bin);
        assert_eq!(parent_of(vault, bin), vault.root().id());
        assert_eq!(group_of(vault, email), bin);
        assert_eq!(group_of(vault, bank), bin);
        assert_eq!(parent_of(vault, old), bin);
    }
    assert!(!ours.clone().merge(&theirs).changed());
    assert!(!theirs.clone().merge(&ours).changed());
}

#[test]
fn a_recycle_bin_deleted_for_good_on_one_copy_leaves_the_other_copys() {
    let (mut ours, mut theirs) = two_copies_without_a_recycle_bin();
    let email = entry_id(&ours, "Email");
    ours.delete_entry(email, at(1)).unwrap();
    let bin = ours.recycle_bin().unwrap();
    theirs
        .delete_entry(entry_id(&theirs, "Bank"), at(2))
        .unwrap();
    let theirs_bin = theirs.recycle_bin().unwrap();
    theirs.delete_group(theirs_bin, at(3)).unwrap();

    merge_both_ways(&mut ours, &mut theirs);

    for vault in [&ours, &theirs] {
        assert_one_recycle_bin(vault, bin);
        assert_eq!(group_of(vault, email), bin);
        assert_eq!(entries_titled(vault, "Bank"), 0);
    }
}

/// Two copies of a Vault holding the Groups "A", "B" and "C" at its top, each with an Entry
/// whose earlier password is in its history, and a Recycle Bin holding the Entry "Old".
fn two_copies_with_groups_a_b_and_c() -> (Vault, Vault) {
    let mut vault = Vault::create(
        "Personal",
        &CompositeKey::password(PASSWORD),
        &Encryption::default(),
        at(0),
    )
    .unwrap();
    let root = vault.root().id();
    for name in ["A", "B", "C"] {
        let group = vault.create_group(root, name, at(0)).unwrap();
        let fields = EntryFields {
            title: format!("In {name}"),
            password: SecretString::from(format!("{name} first")),
            ..Default::default()
        };
        let entry = vault.create_entry(group, &fields, at(0)).unwrap();
        let edited = Timestamp::from_unix_seconds(1_900_000_030);
        set_password(&mut vault, entry, &format!("{name} second"), edited);
    }
    let old = EntryFields {
        title: "Old".into(),
        ..Default::default()
    };
    let old = vault.create_entry(root, &old, at(0)).unwrap();
    vault.delete_entry(old, at(0)).unwrap();
    (vault.clone(), vault)
}

/// Where every Group and Entry is, by UUID, with each Entry's current and earlier passwords:
/// what copies that agree on the tree hold alike, in no particular order.
fn tree(vault: &Vault) -> Vec<String> {
    fn walk(group: &Group, lines: &mut Vec<String>) {
        for child in group.groups() {
            lines.push(format!(
                "Group {} in {}",
                child.id().to_hex(),
                group.id().to_hex()
            ));
            walk(child, lines);
        }
        for entry in group.entries() {
            let history: Vec<&str> = entry
                .history()
                .iter()
                .map(|version| version.password().expose_secret())
                .collect();
            lines.push(format!(
                "Entry {} in {}: {} after {history:?}",
                entry.id().to_hex(),
                group.id().to_hex(),
                entry.password().expose_secret(),
            ));
        }
    }
    let mut lines = Vec::new();
    walk(vault.root(), &mut lines);
    lines.sort();
    lines
}

/// The copies after each way two devices can Merge them: one after the other, either first,
/// and both at once from what the other had before.
fn every_merge_order(ours: &Vault, theirs: &Vault) -> Vec<(Vault, Vault)> {
    let (mut a, mut b) = (ours.clone(), theirs.clone());
    a.merge(&b);
    b.merge(&a);
    let ours_first = (a, b);
    let (mut a, mut b) = (ours.clone(), theirs.clone());
    b.merge(&a);
    a.merge(&b);
    let theirs_first = (a, b);
    let (mut a, mut b) = (ours.clone(), theirs.clone());
    a.merge(theirs);
    b.merge(ours);
    vec![ours_first, theirs_first, (a, b)]
}

/// The copies hold the same tree, and a further Merge either way changes nothing.
fn assert_settled(copies: &[&Vault]) {
    for (index, copy) in copies.iter().enumerate().skip(1) {
        assert_eq!(tree(copies[0]), tree(copy), "copies 0 and {index} differ");
    }
    for target in copies {
        for source in copies {
            let again = (*target).clone().merge(source);
            assert!(!again.changed(), "a further Merge changed {again:?}");
        }
    }
}

/// Nothing is lost, duplicated or made up: the Groups and Entries every copy in `before` held
/// are in `after` once, in the tree that hangs from its root Group, with every password any
/// copy had for them in their history, and `after` holds nothing no copy held.
fn assert_nothing_lost(before: &[&Vault], after: &Vault) {
    for group in all_groups(after) {
        assert!(before.iter().any(|copy| copy.group(group).is_some()));
    }
    for entry in all_entries(after) {
        assert!(before.iter().any(|copy| copy.entry(entry).is_some()));
    }
    let lines = tree(after);
    let count = |kind: &str, id: String| {
        lines
            .iter()
            .filter(|line| line.starts_with(&format!("{kind} {id} ")))
            .count()
    };
    let first = before[0];
    for group in all_groups(first).into_iter().skip(1) {
        if before.iter().all(|copy| copy.group(group).is_some()) {
            assert_eq!(
                count("Group", group.to_hex()),
                1,
                "Group {}",
                group.to_hex()
            );
        }
    }
    for entry in all_entries(first) {
        if before.iter().all(|copy| copy.entry(entry).is_some()) {
            assert_eq!(
                count("Entry", entry.to_hex()),
                1,
                "Entry {}",
                entry.to_hex()
            );
            let kept = after.entry(entry).unwrap();
            let kept: Vec<&str> = kept
                .history()
                .iter()
                .chain([kept])
                .map(|version| version.password().expose_secret())
                .collect();
            for copy in before {
                let had = copy.entry(entry).unwrap();
                for version in had.history().iter().chain([had]) {
                    assert!(kept.contains(&version.password().expose_secret()));
                }
            }
        }
    }
}

#[test]
fn two_groups_each_moved_into_the_other_end_nested_as_the_later_move_put_them() {
    // Whichever copy moved last, in every order of Merging.
    for (a_into_b, b_into_a) in [(1, 2), (2, 1)] {
        let (mut ours, mut theirs) = two_copies_with_groups_a_b_and_c();
        let (a, b) = (group_id(&ours, "A"), group_id(&ours, "B"));
        let root = ours.root().id();
        let before = (ours.clone(), theirs.clone());
        ours.move_group(a, b, at(a_into_b)).unwrap();
        theirs.move_group(b, a, at(b_into_a)).unwrap();

        for (ours, theirs) in every_merge_order(&ours, &theirs) {
            let (inner, outer) = if b_into_a > a_into_b { (b, a) } else { (a, b) };
            for vault in [&ours, &theirs] {
                assert_eq!(parent_of(vault, inner), outer);
                assert_eq!(parent_of(vault, outer), root);
                assert_nothing_lost(&[&before.0, &before.1], vault);
            }
            assert_settled(&[&ours, &theirs]);
        }
    }
}

#[test]
fn two_groups_each_moved_into_the_other_at_the_same_time_end_as_the_lower_uuid_was_moved() {
    // The UUIDs are random, so either Group's can be the lower.
    for _ in 0..8 {
        let (mut ours, mut theirs) = two_copies_with_groups_a_b_and_c();
        let (a, b) = (group_id(&ours, "A"), group_id(&ours, "B"));
        let root = ours.root().id();
        let before = (ours.clone(), theirs.clone());
        ours.move_group(a, b, at(1)).unwrap();
        theirs.move_group(b, a, at(1)).unwrap();
        // The move of the Group with the lower UUID is kept, as the Recycle Bin with the
        // lower UUID is when two copies set theirs at the same time.
        let (inner, outer) = if a.to_hex() < b.to_hex() {
            (a, b)
        } else {
            (b, a)
        };

        for (ours, theirs) in every_merge_order(&ours, &theirs) {
            for vault in [&ours, &theirs] {
                assert_eq!(parent_of(vault, inner), outer);
                assert_eq!(parent_of(vault, outer), root);
                assert_nothing_lost(&[&before.0, &before.1], vault);
            }
            assert_settled(&[&ours, &theirs]);
        }
    }
}

#[test]
fn the_recycle_bin_and_a_group_each_moved_into_the_other_end_nested_as_the_later_move_put_them() {
    for (bin_into_a, a_deleted) in [(1, 2), (2, 1)] {
        let (mut ours, mut theirs) = two_copies_with_groups_a_b_and_c();
        let a = group_id(&ours, "A");
        let bin = ours.recycle_bin().unwrap();
        let root = ours.root().id();
        let before = (ours.clone(), theirs.clone());
        ours.move_group(bin, a, at(bin_into_a)).unwrap();
        // Deleting a Group moves it into the Recycle Bin.
        theirs.delete_group(a, at(a_deleted)).unwrap();
        assert_eq!(parent_of(&theirs, a), bin);

        for (ours, theirs) in every_merge_order(&ours, &theirs) {
            let (inner, outer) = if a_deleted > bin_into_a {
                (a, bin)
            } else {
                (bin, a)
            };
            for vault in [&ours, &theirs] {
                assert_eq!(vault.recycle_bin(), Some(bin));
                assert_eq!(parent_of(vault, inner), outer);
                assert_eq!(parent_of(vault, outer), root);
                assert_nothing_lost(&[&before.0, &before.1], vault);
            }
            assert_settled(&[&ours, &theirs]);
        }
    }
}

/// Merges every copy into every other until a round changes nothing.
fn settle(copies: &mut [Vault]) {
    for _ in 0..8 {
        let mut changed = false;
        for i in 0..copies.len() {
            for j in 0..copies.len() {
                if i != j {
                    let source = copies[j].clone();
                    changed |= copies[i].merge(&source).changed();
                }
            }
        }
        if !changed {
            return;
        }
    }
    panic!("Merging round and round never stops changing");
}

#[test]
fn three_groups_moved_in_a_ring_on_three_copies_end_as_the_two_later_moves_put_them() {
    let (start, _) = two_copies_with_groups_a_b_and_c();
    let (a, b, c) = (
        group_id(&start, "A"),
        group_id(&start, "B"),
        group_id(&start, "C"),
    );
    let root = start.root().id();
    let mut copies = [start.clone(), start.clone(), start.clone()];
    copies[0].move_group(a, b, at(1)).unwrap();
    copies[1].move_group(b, c, at(2)).unwrap();
    copies[2].move_group(c, a, at(3)).unwrap();
    // Every order in which the three copies first meet.
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut copies = order.map(|index| copies[index].clone());
        let (first, rest) = copies.split_at_mut(1);
        rest[0].merge(&first[0]);
        let (merged, last) = rest.split_at_mut(1);
        last[0].merge(&merged[0]);

        settle(&mut copies);

        for vault in &copies {
            // A's move, the earliest, is the one undone.
            assert_eq!(parent_of(vault, a), root);
            assert_eq!(parent_of(vault, c), a);
            assert_eq!(parent_of(vault, b), c);
            assert_nothing_lost(&[&start], vault);
        }
        assert_settled(&copies.each_ref());
    }
}

#[test]
fn three_groups_moved_in_a_ring_across_two_copies_end_as_the_two_later_moves_put_them() {
    let (mut ours, mut theirs) = two_copies_with_groups_a_b_and_c();
    let (a, b, c) = (
        group_id(&ours, "A"),
        group_id(&ours, "B"),
        group_id(&ours, "C"),
    );
    let root = ours.root().id();
    ours.move_group(a, b, at(1)).unwrap();
    theirs.move_group(b, c, at(2)).unwrap();
    theirs.move_group(c, a, at(3)).unwrap();

    for (ours, theirs) in every_merge_order(&ours, &theirs) {
        for vault in [&ours, &theirs] {
            assert_eq!(parent_of(vault, a), root);
            assert_eq!(parent_of(vault, c), a);
            assert_eq!(parent_of(vault, b), c);
        }
        assert_settled(&[&ours, &theirs]);
    }
}

/// A seeded xorshift generator: the randomised check needs no dependency, and a failing seed
/// fails the same way every run.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> Option<T> {
        (!items.is_empty()).then(|| items[self.below(items.len())])
    }
}

fn all_groups(vault: &Vault) -> Vec<GroupId> {
    fn walk(group: &Group, found: &mut Vec<GroupId>) {
        for child in group.groups() {
            found.push(child.id());
            walk(child, found);
        }
    }
    let mut found = vec![vault.root().id()];
    walk(vault.root(), &mut found);
    found
}

fn all_entries(vault: &Vault) -> Vec<EntryId> {
    vault.root().all_entries().map(Entry::id).collect()
}

/// A random history of two or three copies of one Vault, mostly moving Groups into each
/// other, with Entries edited, moved and deleted, Groups added and deleted, and copies
/// Merging each other now and then, one edit a minute. Half the Vaults start with a Recycle
/// Bin; in the other half each copy that deletes something makes its own. `empty` is a new
/// Vault to start from, made once: making one derives its key, which takes a while.
fn random_history(empty: &Vault, seed: u64) -> Vec<Vault> {
    let mut random = Random::new(seed);
    let mut vault = empty.clone();
    for index in 0..5 {
        let parent = random.pick(&all_groups(&vault)).unwrap();
        vault
            .create_group(parent, &format!("G{index}"), at(0))
            .unwrap();
    }
    for index in 0..4 {
        let group = random.pick(&all_groups(&vault)).unwrap();
        let fields = EntryFields {
            title: format!("E{index}"),
            password: SecretString::from(format!("E{index} first")),
            ..Default::default()
        };
        vault.create_entry(group, &fields, at(0)).unwrap();
    }
    if random.below(2) == 0 {
        let entry = random.pick(&all_entries(&vault)).unwrap();
        vault.delete_entry(entry, at(0)).unwrap();
    }
    let mut copies = vec![vault.clone(); 2 + random.below(2)];
    for minute in 1..=16 {
        let now = at(minute);
        let copy = random.below(copies.len());
        let groups = all_groups(&copies[copy]);
        let entries = all_entries(&copies[copy]);
        let vault = &mut copies[copy];
        match random.below(10) {
            // Moves into itself are refused, as in the app.
            0..=3 => {
                let (group, to) = (random.pick(&groups[1..]), random.pick(&groups));
                if let (Some(group), Some(to)) = (group, to) {
                    let _ = vault.move_group(group, to, now);
                }
            }
            4 => {
                if let (Some(entry), Some(to)) = (random.pick(&entries), random.pick(&groups)) {
                    vault.move_entry(entry, to, now).unwrap();
                }
            }
            5 => {
                if let Some(entry) = random.pick(&entries) {
                    set_password(vault, entry, &format!("edited at {minute}"), now);
                }
            }
            6 => {
                if let Some(entry) = random.pick(&entries) {
                    vault.delete_entry(entry, now).unwrap();
                }
            }
            7 => {
                if let Some(group) = random.pick(&groups[1..]) {
                    vault.delete_group(group, now).unwrap();
                }
            }
            8 => {
                let parent = random.pick(&groups).unwrap();
                vault
                    .create_group(parent, &format!("New {minute}"), now)
                    .unwrap();
            }
            _ => {
                let source = random.below(copies.len());
                if source != copy {
                    let source = copies[source].clone();
                    copies[copy].merge(&source);
                }
            }
        }
    }
    copies
}

/// Random histories with Group moves, as the crossed Group moves were found by, after which
/// the copies Merge each other until a round changes nothing: they all hold the same tree,
/// with nothing every copy held lost.
fn random_histories_settle_on_one_tree(seeds: std::ops::Range<u64>) {
    let empty = Vault::create(
        "Personal",
        &CompositeKey::password(PASSWORD),
        &Encryption::default(),
        at(0),
    )
    .unwrap();
    for seed in seeds {
        let mut copies = random_history(&empty, seed);
        let before = copies.clone();

        // Returns once a further Merge either way changes nothing.
        settle(&mut copies);

        let result = std::panic::catch_unwind(|| {
            for (index, copy) in copies.iter().enumerate().skip(1) {
                assert_eq!(tree(&copies[0]), tree(copy), "copies 0 and {index} differ");
            }
            let before: Vec<&Vault> = before.iter().collect();
            assert_nothing_lost(&before, &copies[0]);
        });
        if let Err(panic) = result {
            eprintln!("seed {seed}");
            std::panic::resume_unwind(panic);
        }
    }
}

/// Before Groups were placed by their latest move, 14 of these copies ended apart.
#[test]
fn random_histories_with_group_moves_settle_on_one_tree() {
    random_histories_settle_on_one_tree(0..200);
}

/// As many histories as the crossed Group moves were found in. A Merge takes milliseconds in
/// a debug build, so this one runs for a minute or so.
#[test]
#[ignore = "runs for a minute; run with --ignored"]
fn three_thousand_random_histories_with_group_moves_settle_on_one_tree() {
    random_histories_settle_on_one_tree(0..3_000);
}
