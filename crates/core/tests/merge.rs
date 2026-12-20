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
    let base64 = |bytes: &[u8]| base64(bytes);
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
    kdbx3(&xml)
}

fn base64(bytes: &[u8]) -> String {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    STANDARD.encode(bytes)
}

/// A KDBX 3.1 Vault file holding `xml`, opened with [`PASSWORD`]: for documents keefast itself
/// never writes.
fn kdbx3(xml: &str) -> Vec<u8> {
    use aes::Aes256;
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

/// A time `seconds` after [`at`]'s first minute, for histories that need seconds.
fn second(seconds: i64) -> Timestamp {
    Timestamp::from_unix_seconds(1_900_000_000 + seconds)
}

#[test]
fn an_entry_moved_in_the_same_second_into_a_group_the_other_copy_deleted_ends_in_the_same_place() {
    let (mut one, _) = two_copies_with_groups_a_b_and_c();
    let a = group_id(&one, "A");
    let bin = one.recycle_bin().unwrap();
    let root = one.root().id();
    let fields = EntryFields {
        title: "Email".into(),
        ..Default::default()
    };
    let email = one.create_entry(root, &fields, at(0)).unwrap();
    let mut two = one.clone();
    one.delete_group(a, at(11)).unwrap();
    one.delete_entry(email, at(13)).unwrap();
    // The same second: the Entry goes where it is in a Recycle Bin, which is A's on neither
    // copy's own tree but the Recycle Bin's on one's.
    two.move_entry(email, a, at(13)).unwrap();

    for (one, two) in every_merge_order(&one, &two) {
        for vault in [&one, &two] {
            assert_eq!(parent_of(vault, a), bin);
            assert_eq!(group_of(vault, email), bin);
        }
        assert_settled(&[&one, &two]);
    }
}

#[test]
fn a_merge_that_folds_a_recycle_bin_out_of_a_ring_of_moves_leaves_nothing_for_the_same_merge_again()
{
    // g1/g2 and g3/{g4, g5}, with e6 in g4 and e7 in g3, and no Recycle Bin.
    let mut start = Vault::create(
        "Personal",
        &CompositeKey::password(PASSWORD),
        &Encryption::default(),
        at(0),
    )
    .unwrap();
    let root = start.root().id();
    let g1 = start.create_group(root, "g1", second(0)).unwrap();
    let g2 = start.create_group(g1, "g2", second(0)).unwrap();
    let g3 = start.create_group(root, "g3", second(0)).unwrap();
    let g4 = start.create_group(g3, "g4", second(0)).unwrap();
    let g5 = start.create_group(g3, "g5", second(0)).unwrap();
    let entry = |vault: &mut Vault, group, title: &str| {
        let fields = EntryFields {
            title: title.into(),
            ..Default::default()
        };
        vault.create_entry(group, &fields, second(0)).unwrap()
    };
    let e6 = entry(&mut start, g4, "e6");
    let e7 = entry(&mut start, g3, "e7");
    let (mut zero, mut one) = (start.clone(), start);
    let g8 = zero.create_group(g5, "g8", second(420)).unwrap();
    one.merge(&zero);
    // Each copy makes its own Recycle Bin; one's is set last, so it is the one kept.
    zero.delete_entry(e7, second(900)).unwrap();
    one.delete_entry(e6, second(1200)).unwrap();
    let kept = one.recycle_bin().unwrap();
    // A ring: zero's Recycle Bin into g2, g2 into g8, g8 into zero's Recycle Bin.
    let zero_bin = zero.recycle_bin().unwrap();
    zero.move_group(zero_bin, g2, second(1442)).unwrap();
    one.move_group(g2, g8, second(1441)).unwrap();
    zero.move_group(g8, zero_bin, second(1442)).unwrap();

    let (mut zero_merged, mut one_merged) = (zero.clone(), one.clone());
    zero_merged.merge(&one);
    let again = zero_merged.clone().merge(&one);

    assert!(!again.changed(), "the same Merge again changed {again:?}");
    // With zero's Recycle Bin folded into one's, nothing is left of the ring, and g2 goes
    // where one moved it last.
    assert_eq!(zero_merged.recycle_bin(), Some(kept));
    assert_eq!(parent_of(&zero_merged, g8), kept);
    assert_eq!(parent_of(&zero_merged, g2), g8);

    // The other way round, g2's move into g8 is the target's own. The first settling undoes
    // it, the earliest move of the ring, and gives g2 zero's time; after the fold nothing
    // holds that move any more, so g2 stays where zero has it.
    let again = {
        one_merged.merge(&zero);
        one_merged.clone().merge(&zero)
    };
    assert!(!again.changed(), "the same Merge again changed {again:?}");
    assert_eq!(one_merged.recycle_bin(), Some(kept));
    assert_eq!(parent_of(&one_merged, g8), kept);
    assert_eq!(parent_of(&one_merged, g2), g1);

    // At the next Merge each way, both settle on the first tree.
    let (zero_before, one_before) = (zero_merged.clone(), one_merged.clone());
    zero_merged.merge(&one_before);
    one_merged.merge(&zero_before);
    assert_eq!(parent_of(&one_merged, g2), g8);
    assert_settled(&[&zero_merged, &one_merged]);
}

/// Copies of a Vault holding the named Groups, each `name:parent` with `ROOT` for the root
/// Group, made in one second, and the Groups by name.
fn copies_with_groups(
    copies: usize,
    groups: &[&str],
) -> (Vec<Vault>, std::collections::HashMap<String, GroupId>) {
    let mut vault = Vault::create(
        "Personal",
        &CompositeKey::password(PASSWORD),
        &Encryption::default(),
        second(0),
    )
    .unwrap();
    let mut ids = std::collections::HashMap::new();
    ids.insert("ROOT".to_string(), vault.root().id());
    for spec in groups {
        let (name, parent) = spec.split_once(':').unwrap();
        let id = vault.create_group(ids[parent], name, second(0)).unwrap();
        ids.insert(name.to_string(), id);
    }
    (vec![vault; copies], ids)
}

#[test]
fn a_move_undone_by_one_merge_wins_once_a_later_move_leaves_no_ring() {
    // Copy 0 moves g1 into g4 and copy 1, earlier, g4 into g1. Copy 0 Merges copy 1 first
    // and keeps the later move, g1's, putting g4 back where copy 0 has it, timed as there.
    // Copy 2 then moves g1 back to the top, later than both. Once that reaches everyone, no
    // ring is left: g4's move, which copy 1 still holds with its own time, is later than the
    // time copy 0 gave g4, so every copy ends with g4 in g1.
    let (mut copies, ids) = copies_with_groups(3, &["g1:ROOT", "g2:ROOT", "g3:g2", "g4:g3"]);
    let (g1, g3, g4, root) = (ids["g1"], ids["g3"], ids["g4"], ids["ROOT"]);
    copies[0].move_group(g1, g4, second(1202)).unwrap();
    copies[1].move_group(g4, g1, second(1200)).unwrap();
    copies[2].move_group(g1, root, second(1260)).unwrap();
    let copy_one = copies[1].clone();
    copies[0].merge(&copy_one);
    assert_eq!(parent_of(&copies[0], g4), g3);
    let copy_zero = copies[0].clone();
    copies[2].merge(&copy_zero);

    settle(&mut copies);

    for vault in &copies {
        assert_eq!(parent_of(vault, g1), root);
        assert_eq!(parent_of(vault, g4), g1);
    }
    assert_settled(&copies.iter().collect::<Vec<_>>());
}

#[test]
fn a_group_moved_to_the_same_group_on_two_copies_is_timed_by_the_later_move() {
    // Both move A into B, the second copy later; a third moved A into C between the two. The
    // later move into B wins over the third's, so the time kept for A in B is the later one.
    let (copies, ids) = copies_with_groups(3, &["A:ROOT", "B:ROOT", "C:ROOT"]);
    let (a, b, c) = (ids["A"], ids["B"], ids["C"]);
    let [mut one, mut two, mut three] = <[Vault; 3]>::try_from(copies).unwrap();
    one.move_group(a, b, second(100)).unwrap();
    two.move_group(a, b, second(300)).unwrap();
    three.move_group(a, c, second(200)).unwrap();

    // One Merges two first, then three Merges what one has.
    one.merge(&two);
    three.merge(&one);
    assert_eq!(parent_of(&three, a), b);
    // And the other way round.
    two.merge(&one);
    let mut three_again = three.clone();
    three_again.merge(&two);
    assert_eq!(parent_of(&three_again, a), b);
}

#[test]
fn a_group_deleted_on_one_copy_and_moved_on_the_other_in_the_same_second_ends_in_the_recycle_bin() {
    let (mut ours, mut theirs) = two_copies_with_groups_a_b_and_c();
    let (a, b) = (group_id(&ours, "A"), group_id(&ours, "B"));
    let bin = ours.recycle_bin().unwrap();
    ours.delete_group(a, at(1)).unwrap();
    theirs.move_group(a, b, at(1)).unwrap();

    for (ours, theirs) in every_merge_order(&ours, &theirs) {
        for vault in [&ours, &theirs] {
            assert_eq!(parent_of(vault, a), bin);
        }
        assert_settled(&[&ours, &theirs]);
    }
}

#[test]
fn a_group_moved_into_one_the_target_holds_inside_it_goes_there_in_one_merge_when_no_ring_is_left()
{
    // Ours nests G/X/P. Theirs moves G into P, and X back to the top after that. Kept
    // together there is no ring: X at the top, P in X, G in P. A Merge that moves each Group
    // in turn finds P inside G when it comes to G, and used to skip G's move until the next
    // Merge.
    let (copies, ids) = copies_with_groups(2, &["G:ROOT", "X:ROOT", "P:ROOT"]);
    let (g, x, p, root) = (ids["G"], ids["X"], ids["P"], ids["ROOT"]);
    let [mut ours, mut theirs] = <[Vault; 2]>::try_from(copies).unwrap();
    ours.move_group(x, g, second(100)).unwrap();
    ours.move_group(p, x, second(200)).unwrap();
    theirs.move_group(g, p, second(300)).unwrap();
    theirs.move_group(x, root, second(400)).unwrap();

    let mut merged = ours.clone();
    merged.merge(&theirs);

    assert_eq!(parent_of(&merged, x), root);
    assert_eq!(parent_of(&merged, p), x);
    assert_eq!(parent_of(&merged, g), p);
    assert!(!merged.clone().merge(&theirs).changed());
}

#[test]
fn a_group_deleted_into_a_recycle_bin_the_merge_folds_goes_into_the_one_kept_once_no_ring_is_left()
{
    let (copies, ids) = copies_with_groups(1, &["A:ROOT", "B:ROOT"]);
    let (a, b) = (ids["A"], ids["B"]);
    let mut zero = copies[0].clone();
    let root = zero.root().id();
    let mut entry = |title: &str| {
        let fields = EntryFields {
            title: title.into(),
            ..Default::default()
        };
        zero.create_entry(root, &fields, second(0)).unwrap()
    };
    let (e1, e2) = (entry("e1"), entry("e2"));
    let mut one = zero.clone();
    // Zero deletes A into its Recycle Bin and moves that into B; one moves B into A. One sets
    // its Recycle Bin last, so it is the one kept.
    zero.delete_entry(e1, second(600)).unwrap();
    let folded = zero.recycle_bin().unwrap();
    zero.delete_group(a, second(660)).unwrap();
    zero.move_group(folded, b, second(780)).unwrap();
    one.delete_entry(e2, second(720)).unwrap();
    let kept = one.recycle_bin().unwrap();
    one.move_group(b, a, second(900)).unwrap();

    // One Merging zero: the ring A, zero's Recycle Bin, B undoes A's move, the earliest, on
    // the first settling. Folding zero's Recycle Bin into one's ends the ring, and A goes into
    // the one kept, as zero holds it in the one folded.
    let mut one_merged = one.clone();
    one_merged.merge(&zero);
    assert_eq!(one_merged.recycle_bin(), Some(kept));
    assert!(!has_group(&one_merged, folded));
    assert_eq!(parent_of(&one_merged, a), kept);
    assert_eq!(parent_of(&one_merged, b), a);
    assert!(!one_merged.clone().merge(&zero).changed());

    // Zero Merging one: A's move was the target's own, and the first settling gave A one's
    // time; after the fold nothing holds that move any more, so A stays at the top. The next
    // Merge each way settles both on the tree one Merging zero made.
    let mut zero_merged = zero.clone();
    zero_merged.merge(&one);
    assert_eq!(zero_merged.recycle_bin(), Some(kept));
    assert_eq!(parent_of(&zero_merged, a), root);
    assert_eq!(parent_of(&zero_merged, b), a);
    let (before_one, before_zero) = (one_merged.clone(), zero_merged.clone());
    one_merged.merge(&before_zero);
    zero_merged.merge(&before_one);
    for vault in [&one_merged, &zero_merged] {
        assert_eq!(parent_of(vault, a), kept);
        assert_eq!(parent_of(vault, b), a);
    }
    assert_settled(&[&one_merged, &zero_merged]);
}

#[test]
fn a_merge_that_deletes_again_what_the_other_copy_still_holds_keeps_the_deletion_records_in_order()
{
    let (mut ours, theirs) = two_copies_without_a_recycle_bin();
    ours.set_recycle_bin_enabled(false, at(1));
    // Deleted for good, the Group first: the records list it before the Entry.
    ours.delete_group(group_id(&ours, "Old"), at(2)).unwrap();
    ours.delete_entry(entry_id(&ours, "Email"), at(3)).unwrap();

    // The other copy still holds both: the Merge brings them back and deletes them again,
    // which leaves the Vault as it was.
    let summary = ours.merge(&theirs);

    assert!(!summary.changed(), "{summary:?}");
}

/// The Groups directly under `parent`, in the order the Vault file holds them, which is the
/// order the sidebar shows.
fn subgroups(vault: &Vault, parent: GroupId) -> Vec<GroupId> {
    vault
        .group(parent)
        .expect("the Group is in the Vault")
        .groups()
        .iter()
        .map(|group| group.id())
        .collect()
}

#[test]
fn groups_moved_into_one_group_keep_the_order_the_other_copy_moved_them_in() {
    // Both orders of the moves, with X's UUID below Y's, so that the order the UUIDs fall in
    // can't pass for the moves'.
    for first_x in [true, false] {
        let start = vault_file_with_groups(&["P:ROOT", "X:ROOT", "Y:ROOT"], &[]);
        let [p, x, y] = ["P", "X", "Y"].map(|name| named(&start, name));
        let (mut ours, mut theirs) = (start.clone(), start);
        let (one, two) = if first_x { (x, y) } else { (y, x) };
        theirs.move_group(one, p, second(100)).unwrap();
        theirs.move_group(two, p, second(200)).unwrap();
        assert_eq!(subgroups(&theirs, p), [one, two]);

        ours.merge(&theirs);
        assert_eq!(subgroups(&ours, p), [one, two], "X moved first: {first_x}");

        merge_both_ways(&mut ours, &mut theirs);
        assert_eq!(subgroups(&ours, p), subgroups(&theirs, p));
        assert_settled(&[&ours, &theirs]);
    }
}

#[test]
fn groups_new_and_moved_into_one_group_end_after_the_ones_it_had_in_the_other_copys_order() {
    // At the top: A, and B holding C. The other copy moves C to the top and makes a Group
    // there, an ordinary one or its Recycle Bin, one before the other. C's UUID is below that
    // of any Group made here, so one way or the other the order the UUIDs fall in differs
    // from the source's.
    for case in [
        "moved, then new",
        "moved, then Recycle Bin",
        "new, then moved",
    ] {
        let mut ours = vault_file_with_groups(&["A:ROOT", "B:ROOT", "C:B"], &[]);
        let [a, b, c] = ["A", "B", "C"].map(|name| named(&ours, name));
        let root = ours.root().id();
        let fields = EntryFields {
            title: "Old".into(),
            ..Default::default()
        };
        let old = ours.create_entry(root, &fields, second(0)).unwrap();
        let mut theirs = ours.clone();
        let new = match case {
            "moved, then new" => {
                theirs.move_group(c, root, second(100)).unwrap();
                theirs.create_group(root, "N", second(200)).unwrap()
            }
            "moved, then Recycle Bin" => {
                theirs.move_group(c, root, second(100)).unwrap();
                theirs.delete_entry(old, second(200)).unwrap();
                theirs.recycle_bin().unwrap()
            }
            _ => {
                let new = theirs.create_group(root, "N", second(100)).unwrap();
                theirs.move_group(c, root, second(200)).unwrap();
                new
            }
        };
        let order = subgroups(&theirs, root);
        let expected = if case == "new, then moved" {
            [a, b, new, c]
        } else {
            [a, b, c, new]
        };
        assert_eq!(order, expected, "{case}");

        ours.merge(&theirs);
        assert_eq!(subgroups(&ours, root), order, "{case}");

        merge_both_ways(&mut ours, &mut theirs);
        assert_eq!(subgroups(&ours, root), subgroups(&theirs, root), "{case}");
        assert_settled(&[&ours, &theirs]);
    }
}

/// A Vault file holding the named Groups, each `name:parent` with `ROOT` for the root Group,
/// in that order, with the UUIDs 1, 2, 3… in that order too, below any random UUID; those
/// named in `without_location_changed` have no `LocationChanged`, as some other KeePass
/// applications write them.
fn vault_file_with_groups(groups: &[&str], without_location_changed: &[&str]) -> Vault {
    fn group(name: &str, uuid: u128, all: &[(&str, &str)], bare: &[&str]) -> String {
        let moved = if bare.contains(&name) {
            ""
        } else {
            "<LocationChanged>2020-01-01T00:00:00Z</LocationChanged>"
        };
        let children: String = all
            .iter()
            .enumerate()
            .filter(|(_, (_, parent))| *parent == name)
            .map(|(index, (child, _))| group(child, index as u128 + 1, all, bare))
            .collect();
        format!(
            "<Group><UUID>{}</UUID><Name>{name}</Name><Times>\
             <LastModificationTime>2020-01-01T00:00:00Z</LastModificationTime>{moved}\
             </Times>{children}</Group>",
            base64(&uuid.to_be_bytes())
        )
    }
    let all: Vec<(&str, &str)> = groups
        .iter()
        .map(|spec| spec.split_once(':').expect("name:parent"))
        .collect();
    let xml = format!(
        r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>
<KeePassFile><Meta><Generator>KeePass</Generator><RecycleBinEnabled>True</RecycleBinEnabled></Meta><Root>{}</Root></KeePassFile>"#,
        group("ROOT", u128::MAX, &all, without_location_changed)
    );
    open(&kdbx3(&xml))
}

/// The one Group named `name`.
fn named(vault: &Vault, name: &str) -> GroupId {
    let found = groups_named(vault, name);
    assert_eq!(found.len(), 1, "one Group named {name}");
    found[0]
}

#[test]
fn a_move_undone_of_a_group_without_location_changed_leaves_it_untimed_so_copies_settle() {
    let start = vault_file_with_groups(
        &["g1:ROOT", "g2:ROOT", "g3:g1", "g4:g3", "g5:g1", "g6:g5"],
        &["g2"],
    );
    let root = start.root().id();
    let [g1, g2, g3, g4, g5, g6] = ["g1", "g2", "g3", "g4", "g5", "g6"].map(|n| named(&start, n));
    let mut copies = vec![start.clone(), start.clone(), start];
    copies[1].move_group(g3, g2, second(60)).unwrap();
    copies[0].delete_group(g1, second(540)).unwrap();
    copies[0].move_group(g2, g6, second(660)).unwrap();
    copies[2].move_group(g5, root, second(840)).unwrap();
    let zero = copies[0].clone();
    copies[2].merge(&zero);
    copies[1].move_group(g1, g4, second(1080)).unwrap();

    // Copy 1's moves of g1 into g4 and g3 into g2, with zero's of g2 into g6, make a ring,
    // which a Merge undoes on copy 1 by putting g2 back where copy 1 holds it, with no time.
    // Timed by the move it undid, g2 was then at the top on some copies and in g6 on others
    // at the same time, for good.
    settle(&mut copies);

    assert_settled(&copies.iter().collect::<Vec<_>>());
    assert_eq!(parent_of(&copies[0], g2), g6);
}

#[test]
fn a_group_merged_into_one_leaves_the_groups_that_one_already_held_in_their_order() {
    let start = vault_file_with_groups(&["P:ROOT", "Q:P", "R:P"], &[]);
    let [p, q, r] = ["P", "Q", "R"].map(|name| named(&start, name));
    let root = start.root().id();
    let (mut ours, mut theirs) = (start.clone(), start);
    // Ours holds R before Q, theirs Q before R, and theirs adds N and M to P.
    ours.move_group(q, root, second(10)).unwrap();
    ours.move_group(q, p, second(20)).unwrap();
    assert_eq!(subgroups(&ours, p), [r, q]);
    let n = theirs.create_group(p, "N", second(30)).unwrap();
    let m = theirs.create_group(p, "M", second(40)).unwrap();
    assert_eq!(subgroups(&theirs, p), [q, r, n, m]);

    ours.merge(&theirs);

    assert_eq!(subgroups(&ours, p), [r, q, n, m]);
}

#[test]
fn groups_put_in_the_recycle_bin_kept_after_a_fold_keep_the_order_the_other_copy_has() {
    // As in a_group_deleted_into_a_recycle_bin_the_merge_folds_…: zero deletes A, then D, into
    // its Recycle Bin and moves that into B; one moves B into A, and its Recycle Bin is kept.
    // One Merging zero puts D in the Recycle Bin on the first settling, and A on the second,
    // after the fold.
    let mut zero = vault_file_with_groups(&["A:ROOT", "B:ROOT", "D:ROOT"], &[]);
    let [a, b, d] = ["A", "B", "D"].map(|name| named(&zero, name));
    let root = zero.root().id();
    let mut entry = |title: &str| {
        let fields = EntryFields {
            title: title.into(),
            ..Default::default()
        };
        zero.create_entry(root, &fields, second(0)).unwrap()
    };
    let (e1, e2) = (entry("e1"), entry("e2"));
    let mut one = zero.clone();
    zero.delete_entry(e1, second(600)).unwrap();
    let folded = zero.recycle_bin().unwrap();
    zero.delete_group(a, second(660)).unwrap();
    zero.delete_group(d, second(670)).unwrap();
    zero.move_group(folded, b, second(780)).unwrap();
    assert_eq!(subgroups(&zero, folded), [a, d]);
    one.delete_entry(e2, second(720)).unwrap();
    let kept = one.recycle_bin().unwrap();
    one.move_group(b, a, second(900)).unwrap();

    one.merge(&zero);

    assert_eq!(one.recycle_bin(), Some(kept));
    assert_eq!(subgroups(&one, kept), [a, d]);
}

/// The copies after each way two devices can Merge them, with `ours` and `theirs` swapped
/// too: each copy's own place for an item first in turn, so a rule that favours the target or
/// the source can't pass.
fn every_merge_order_either_way(ours: &Vault, theirs: &Vault) -> Vec<(Vault, Vault)> {
    let mut orders = every_merge_order(ours, theirs);
    orders.extend(every_merge_order(theirs, ours));
    orders
}

/// An Entry "E" in P, and a Group G, at the top of a Vault holding the Groups X and Y with the
/// UUIDs 1 and 2, below any random UUID, and the Groups named.
fn vault_with_x_and_y() -> (Vault, [GroupId; 4], EntryId) {
    let mut vault = vault_file_with_groups(&["X:ROOT", "Y:ROOT", "P:ROOT", "G:ROOT"], &[]);
    let groups = ["X", "Y", "P", "G"].map(|name| named(&vault, name));
    let fields = EntryFields {
        title: "E".into(),
        ..Default::default()
    };
    let entry = vault.create_entry(groups[2], &fields, second(0)).unwrap();
    (vault, groups, entry)
}

#[test]
fn an_entry_moved_in_the_same_second_to_different_groups_on_two_copies_ends_in_the_one_with_the_lower_uuid()
 {
    let (start, [x, y, ..], e) = vault_with_x_and_y();
    let (mut ours, mut theirs) = (start.clone(), start.clone());
    ours.move_entry(e, x, second(100)).unwrap();
    theirs.move_entry(e, y, second(100)).unwrap();

    for (ours, theirs) in every_merge_order_either_way(&ours, &theirs) {
        for vault in [&ours, &theirs] {
            assert_eq!(group_of(vault, e), x);
            assert_nothing_lost(&[&start], vault);
        }
        assert_settled(&[&ours, &theirs]);
    }
}

#[test]
fn a_group_moved_in_the_same_second_to_different_groups_on_two_copies_ends_in_the_one_with_the_lower_uuid()
 {
    let (start, [x, y, _, g], _) = vault_with_x_and_y();
    let (mut ours, mut theirs) = (start.clone(), start.clone());
    ours.move_group(g, x, second(100)).unwrap();
    theirs.move_group(g, y, second(100)).unwrap();

    for (ours, theirs) in every_merge_order_either_way(&ours, &theirs) {
        for vault in [&ours, &theirs] {
            assert_eq!(parent_of(vault, g), x);
            assert_nothing_lost(&[&start], vault);
        }
        assert_settled(&[&ours, &theirs]);
    }
}

#[test]
fn an_entry_and_a_group_moved_in_the_same_second_to_different_groups_in_the_recycle_bin_end_in_the_one_with_the_lower_uuid()
 {
    let (mut start, [x, y, _, g], e) = vault_with_x_and_y();
    start.delete_group(x, second(10)).unwrap();
    start.delete_group(y, second(10)).unwrap();
    let bin = start.recycle_bin().unwrap();
    assert_eq!((parent_of(&start, x), parent_of(&start, y)), (bin, bin));
    let (mut ours, mut theirs) = (start.clone(), start.clone());
    ours.move_entry(e, x, second(100)).unwrap();
    ours.move_group(g, x, second(100)).unwrap();
    theirs.move_entry(e, y, second(100)).unwrap();
    theirs.move_group(g, y, second(100)).unwrap();

    for (ours, theirs) in every_merge_order_either_way(&ours, &theirs) {
        for vault in [&ours, &theirs] {
            assert_eq!(group_of(vault, e), x);
            assert_eq!(parent_of(vault, g), x);
            assert_nothing_lost(&[&start], vault);
        }
        assert_settled(&[&ours, &theirs]);
    }
}

#[test]
fn an_entry_and_a_group_deleted_in_the_same_second_another_copy_moved_them_end_in_the_recycle_bin_whatever_its_uuid()
 {
    // X's UUID is below any random one, so below the Recycle Bin's: the Recycle Bin wins all
    // the same.
    let (start, [x, _, _, g], e) = vault_with_x_and_y();
    let (mut ours, mut theirs) = (start.clone(), start.clone());
    ours.move_entry(e, x, second(100)).unwrap();
    ours.move_group(g, x, second(100)).unwrap();
    theirs.delete_entry(e, second(100)).unwrap();
    theirs.delete_group(g, second(100)).unwrap();
    let bin = theirs.recycle_bin().unwrap();

    for (ours, theirs) in every_merge_order_either_way(&ours, &theirs) {
        for vault in [&ours, &theirs] {
            assert_eq!(group_of(vault, e), bin);
            assert_eq!(parent_of(vault, g), bin);
        }
        assert_settled(&[&ours, &theirs]);
    }
}

#[test]
fn copies_an_older_keefast_left_each_holding_two_groups_nested_its_own_way_at_one_time_settle_on_one_tree()
 {
    // An older keefast Merged two copies that had each moved A and B into the other, and gave
    // both Groups the later time of the two on both copies, each keeping its own nesting. A's
    // UUID is 1 and B's 2, both moved at the same time, and the root Group's UUID is the
    // highest: A in B is the place with the lower UUID for A, and B in A for B, which makes a
    // ring; A, the lower UUID, is taken first.
    let ours = vault_file_with_groups(&["A:ROOT", "B:A"], &[]);
    let theirs = vault_file_with_groups(&["A:B", "B:ROOT"], &[]);
    let [a, b] = ["A", "B"].map(|name| named(&ours, name));
    assert_eq!([a, b], ["A", "B"].map(|name| named(&theirs, name)));
    let root = ours.root().id();

    for (one, two) in every_merge_order_either_way(&ours, &theirs) {
        for vault in [&one, &two] {
            assert_eq!(parent_of(vault, a), b);
            assert_eq!(parent_of(vault, b), root);
            assert_nothing_lost(&[&ours, &theirs], vault);
        }
        assert_settled(&[&one, &two]);
    }
}

#[test]
fn a_group_in_two_recycle_bins_at_one_time_ends_in_the_same_place_either_way_round_when_one_is_folded()
 {
    // T deletes Q, making its Recycle Bin, and moves G into Q in the same second; S deletes G,
    // making its own. Both places are in a Recycle Bin, so G goes into the Group with the lower
    // UUID: Q against S's Recycle Bin, though T's, kept, takes in what S's held. The UUIDs are
    // random, so the order this needs, T's Recycle Bin below Q below S's, is waited for.
    let empty = Vault::create(
        "Personal",
        &CompositeKey::password(PASSWORD),
        &Encryption::default(),
        second(0),
    )
    .unwrap();
    let mut seen = false;
    for _ in 0..500 {
        let mut start = empty.clone();
        let root = start.root().id();
        let q = start.create_group(root, "Q", second(0)).unwrap();
        let g = start.create_group(root, "G", second(0)).unwrap();
        let (mut t, mut s) = (start.clone(), start.clone());
        t.delete_group(q, second(100)).unwrap();
        t.move_group(g, q, second(100)).unwrap();
        s.delete_group(g, second(100)).unwrap();
        let (t_bin, s_bin) = (t.recycle_bin().unwrap(), s.recycle_bin().unwrap());
        let order = [t_bin, q, s_bin].map(|id| id.to_hex());
        let wanted = order[0] < order[1] && order[1] < order[2];
        seen |= wanted;

        let (mut t_merged, mut s_merged) = (t.clone(), s.clone());
        t_merged.merge(&s);
        s_merged.merge(&t);
        assert_eq!(tree(&t_merged), tree(&s_merged));
        if wanted {
            assert_eq!(t_merged.recycle_bin(), Some(t_bin));
            assert_eq!(parent_of(&t_merged, g), q);
        }
        assert_settled(&[&t_merged, &s_merged]);
        if seen {
            return;
        }
    }
    panic!("T's Recycle Bin, Q and S's never fell in that order");
}
