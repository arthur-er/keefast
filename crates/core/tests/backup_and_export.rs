//! Copies of a Vault to keep apart from it: a Group copy, encrypted as the Vault is, holds that
//! Group and nothing else; the CSV in Bitwarden's layout and the emergency sheet hold every Entry
//! outside the Recycle Bin, quoted and escaped so that a strict reader reads back what was there.

use keefast_core::{
    Attachment, CompositeKey, CustomField, EditError, Entry, EntryColor, EntryFields, Group,
    GroupId, ImportFormat, Timestamp, Totp, TotpAlgorithm, Vault, is_totp_field, parse_import,
};
use secrecy::{ExposeSecret, SecretString};

const KEEPASSXC_KDBX4: &[u8] = include_bytes!("../../../fixtures/keepassxc-kdbx4.kdbx");
const PASSWORD: &str = "fixture-password";

fn open(bytes: &[u8]) -> Vault {
    Vault::open(bytes, &CompositeKey::password(PASSWORD)).expect("Vault file opens")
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

fn titles(group: &Group) -> Vec<String> {
    let mut titles: Vec<String> = group
        .all_entries()
        .map(|entry| entry.title().to_owned())
        .collect();
    titles.sort();
    titles
}

fn group_names(group: &Group) -> Vec<String> {
    fn walk(group: &Group, out: &mut Vec<String>) {
        for child in group.groups() {
            out.push(child.name().to_owned());
            walk(child, out);
        }
    }
    let mut names = Vec::new();
    walk(group, &mut names);
    names
}

/// The fixture with something in its Recycle Bin and a tag colour, Pairing and other custom
/// data of its own.
fn lived_in_vault() -> Vault {
    let mut vault = open(KEEPASSXC_KDBX4);
    let email = entry_titled(&vault, "Email").id();
    vault.delete_entry(email, at(1)).unwrap();
    vault.set_tag_color("work", Some(EntryColor::Blue), at(2));
    vault.set_vault_custom_data("keefast_AGENT_PAIRING_laptop", "token-hash", at(2));
    vault
}

#[test]
fn a_group_copy_reopens_with_the_vaults_master_key_holding_that_group_and_nothing_else() {
    let vault = lived_in_vault();
    let work = group_named(&vault, "Work");

    let copy = vault.group_copy(work).unwrap();
    let reopened = open(&copy.save().unwrap());

    assert_eq!(reopened.root().id(), vault.root().id());
    assert!(reopened.root().entries().is_empty());
    assert_eq!(group_names(reopened.root()), ["Work", "Servers"]);
    assert_eq!(titles(reopened.root()), ["GitHub", "Prod DB"]);
    assert_eq!(reopened.recycle_bin(), None);
    assert!(reopened.group(vault.recycle_bin().unwrap()).is_none());
    // The open Vault is as it was.
    assert_eq!(
        titles(vault.root()),
        ["Email", "GitHub", "Prod DB", "Root Entry"]
    );
}

#[test]
fn a_group_copy_keeps_its_entries_history_and_attachments_and_drops_the_rest() {
    let vault = lived_in_vault();
    let github = entry_titled(&vault, "GitHub");
    assert!(!github.history().is_empty() && !github.attachments().is_empty());

    let copy = open(
        &vault
            .group_copy(group_named(&vault, "Work"))
            .unwrap()
            .save()
            .unwrap(),
    );

    let copied = entry_titled(&copy, "GitHub");
    assert_eq!(copied.password().expose_secret(), "gh-secret");
    assert_eq!(copied.history().len(), github.history().len());
    assert_eq!(copied.attachments(), github.attachments());
    // Only the Root Entry used the custom icon.
    assert!(copy.custom_icons().is_empty());
    // Tag colours go with the copy; Pairings and other trust given to the whole Vault don't.
    assert_eq!(copy.tag_colors().get("work"), Some(&EntryColor::Blue));
    let keys: Vec<String> = copy.custom_data().map(|(key, _)| key).collect();
    assert!(
        keys.iter().all(|key| key.starts_with("keefast_TAG_COLOR_")),
        "{keys:?}"
    );
    assert!(copy.pairings().is_empty());
}

#[test]
fn a_group_copy_drops_attachments_only_entries_outside_it_had() {
    let mut vault = lived_in_vault();
    let personal = group_named(&vault, "Personal");
    // Bytes that don't compress, so the file's size tells whether they are in it.
    let mut seed = 0x2545_f491_u32;
    let scan: Vec<u8> = (0..200_000)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect();
    let fields = EntryFields {
        title: "Passport scan".into(),
        attachments: vec![Attachment::new("passport.png", scan)],
        ..EntryFields::default()
    };
    vault.create_entry(personal, &fields, at(3)).unwrap();

    let saved = vault
        .group_copy(group_named(&vault, "Servers"))
        .unwrap()
        .save()
        .unwrap();

    assert!(vault.save().unwrap().len() > 200_000);
    assert!(saved.len() < 20_000, "{} bytes", saved.len());
    let reopened = open(&saved);
    assert_eq!(titles(reopened.root()), ["Prod DB"]);
    assert!(
        reopened
            .root()
            .all_entries()
            .all(|entry| entry.attachments().is_empty())
    );
}

#[test]
fn the_root_groups_copy_is_the_whole_vault_without_its_recycle_bin() {
    let vault = lived_in_vault();

    let copy = open(&vault.group_copy(vault.root().id()).unwrap().save().unwrap());

    assert_eq!(titles(copy.root()), ["GitHub", "Prod DB", "Root Entry"]);
    assert_eq!(group_names(copy.root()), ["Work", "Servers", "Personal"]);
    assert_eq!(copy.custom_icons().len(), 1);
}

#[test]
fn the_recycle_bin_has_no_group_copy() {
    let vault = lived_in_vault();
    let bin = vault.recycle_bin().unwrap();
    assert_eq!(vault.group_copy(bin).unwrap_err(), EditError::InRecycleBin);
    let missing = GroupId::from_hex("00112233445566778899aabbccddeeff").unwrap();
    assert_eq!(
        vault.group_copy(missing).unwrap_err(),
        EditError::GroupNotFound
    );
}

#[test]
fn a_group_in_the_recycle_bin_has_no_group_copy() {
    let mut vault = lived_in_vault();
    let servers = group_named(&vault, "Servers");
    vault.delete_group(servers, at(3)).unwrap();
    assert_eq!(vault.is_group_in_recycle_bin(servers), Ok(true));

    assert_eq!(
        vault.group_copy(servers).unwrap_err(),
        EditError::InRecycleBin
    );
}

/// Reads RFC 4180 CSV strictly: records end in CRLF, a quote may only open a field or be
/// doubled inside a quoted one, and every record has as many fields as the header.
fn parse_csv_strictly(text: &str) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut at_field_start = true;
    while let Some(ch) = chars.next() {
        match ch {
            '"' if at_field_start => {
                loop {
                    match chars.next().expect("a quoted field is closed") {
                        '"' if chars.peek() == Some(&'"') => {
                            chars.next();
                            field.push('"');
                        }
                        '"' => break,
                        other => field.push(other),
                    }
                }
                match chars.peek() {
                    Some(',') | Some('\r') | None => {}
                    other => panic!("{other:?} after a closing quote"),
                }
                at_field_start = false;
            }
            '"' => panic!("a quote inside an unquoted field: {field:?}"),
            ',' => {
                record.push(std::mem::take(&mut field));
                at_field_start = true;
            }
            '\r' => {
                assert_eq!(chars.next(), Some('\n'), "a record ends in CRLF");
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
                at_field_start = true;
            }
            '\n' => panic!("a bare line feed outside quotes"),
            other => {
                field.push(other);
                at_field_start = false;
            }
        }
    }
    assert!(
        record.is_empty() && field.is_empty(),
        "the last record ends in CRLF"
    );
    let width = records[0].len();
    assert!(records.iter().all(|record| record.len() == width));
    records
}

fn column<'a>(records: &'a [Vec<String>], row: &'a [String], name: &str) -> &'a str {
    let index = records[0]
        .iter()
        .position(|header| header == name)
        .unwrap_or_else(|| panic!("no column {name}"));
    &row[index]
}

#[test]
fn the_csv_has_bitwardens_columns_and_every_entry_outside_the_recycle_bin() {
    let vault = lived_in_vault();

    let csv = vault.bitwarden_csv();
    let records = parse_csv_strictly(&csv);

    assert!(csv.starts_with(
        "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,\
         login_password,login_totp\r\n"
    ));
    assert!(
        records[1..]
            .iter()
            .all(|row| column(&records, row, "reprompt") == "0")
    );
    let rows: Vec<(&str, &str, &str, &str, &str)> = records[1..]
        .iter()
        .map(|row| {
            (
                column(&records, row, "folder"),
                column(&records, row, "type"),
                column(&records, row, "name"),
                column(&records, row, "login_username"),
                column(&records, row, "login_password"),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("", "login", "Root Entry", "root@example.com", "root-secret"),
            ("Work", "login", "GitHub", "octocat", "gh-secret"),
            ("Work/Servers", "login", "Prod DB", "postgres", "pg-secret"),
        ]
    );
}

#[test]
fn the_csv_quotes_commas_quotes_and_line_breaks_so_they_read_back_as_written() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let servers = group_named(&vault, "Servers");
    let notes = "Line one, with a comma\nLine \"two\"\r\nLine three";
    let fields = EntryFields {
        title: "Odd, \"quoted\" title".into(),
        username: "user,name".into(),
        password: SecretString::from("p\"a,s\ns"),
        url: "https://example.com/?a=1,2".into(),
        notes: notes.into(),
        custom_fields: vec![
            CustomField {
                name: "PIN".into(),
                value: SecretString::from("1234"),
                protected: true,
            },
            CustomField {
                name: "Recovery email".into(),
                value: SecretString::from("me@example.org"),
                protected: false,
            },
            CustomField {
                name: "KP2A_URL_1".into(),
                value: SecretString::from("https://other.example.com"),
                protected: false,
            },
        ],
        ..EntryFields::default()
    };
    let odd = vault.create_entry(servers, &fields, at(1)).unwrap();
    let totp = Totp::new(
        "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ",
        TotpAlgorithm::Sha1,
        6,
        30,
    )
    .unwrap();
    vault.set_totp(odd, Some(&totp), at(2)).unwrap();

    let csv = vault.bitwarden_csv();
    let records = parse_csv_strictly(&csv);

    let row = records
        .iter()
        .find(|row| column(&records, row, "name") == "Odd, \"quoted\" title")
        .expect("the Entry's record");
    assert_eq!(column(&records, row, "folder"), "Work/Servers");
    assert_eq!(column(&records, row, "notes"), notes);
    assert_eq!(column(&records, row, "login_username"), "user,name");
    assert_eq!(column(&records, row, "login_password"), "p\"a,s\ns");
    assert_eq!(
        column(&records, row, "fields"),
        "PIN: 1234\nRecovery email: me@example.org"
    );
    // The URIs are one CSV row of their own, as Bitwarden reads the column.
    let uris = parse_csv_strictly(&format!("{}\r\n", column(&records, row, "login_uri")));
    assert_eq!(
        uris[0],
        ["https://example.com/?a=1,2", "https://other.example.com"]
    );
    let otp = Totp::from_uri(column(&records, row, "login_totp")).unwrap();
    assert_eq!(otp.secret().expose_secret(), totp.secret().expose_secret());
}

#[test]
fn a_custom_field_an_import_would_misread_goes_to_the_notes_instead() {
    let mut vault = open(KEEPASSXC_KDBX4);
    let servers = group_named(&vault, "Servers");
    let field = |name: &str, value: &str| CustomField {
        name: name.into(),
        value: SecretString::from(value),
        protected: false,
    };
    let fields = EntryFields {
        title: "Fields".into(),
        notes: "Own notes".into(),
        custom_fields: vec![
            field("PIN", "1234"),
            field("Recovery codes", "one\ntwo"),
            field("Hint", "key: value"),
            field("Question: first pet", "Rex"),
            field("Empty", ""),
        ],
        ..EntryFields::default()
    };
    vault.create_entry(servers, &fields, at(1)).unwrap();

    let csv = vault.bitwarden_csv();
    let records = parse_csv_strictly(&csv);

    let row = records
        .iter()
        .find(|row| column(&records, row, "name") == "Fields")
        .unwrap();
    assert_eq!(column(&records, row, "fields"), "PIN: 1234\nEmpty: ");
    assert_eq!(
        column(&records, row, "notes"),
        "Own notes\n\nRecovery codes: one\ntwo\nHint: key: value\nQuestion: first pet: Rex"
    );
    // Each line of `fields` splits into what was written at its last ": ", as Bitwarden reads
    // it, and at its first, as keefast's import does.
    for line in column(&records, row, "fields").split('\n') {
        let (name, value) = line.rsplit_once(": ").unwrap();
        assert_eq!(line.split_once(": "), Some((name, value)));
        assert!(
            fields
                .custom_fields
                .iter()
                .any(|f| f.name == name && f.value.expose_secret() == value)
        );
    }
}

/// Every Entry outside the Recycle Bin, with the names of the Groups it is in below `group`.
fn entries_by_path<'a>(vault: &'a Vault, group: &'a Group) -> Vec<(Vec<String>, &'a Entry)> {
    fn walk<'a>(
        vault: &Vault,
        group: &'a Group,
        path: &mut Vec<String>,
        out: &mut Vec<(Vec<String>, &'a Entry)>,
    ) {
        out.extend(group.entries().iter().map(|entry| (path.clone(), entry)));
        for child in group.groups() {
            if Some(child.id()) != vault.recycle_bin() {
                path.push(child.name().to_owned());
                walk(vault, child, path, out);
                path.pop();
            }
        }
    }
    let mut out = Vec::new();
    walk(vault, group, &mut Vec::new(), &mut out);
    out
}

/// An Entry's custom fields but those its other URLs and TOTP settings are kept in, as names
/// and values.
fn other_fields(entry: &Entry) -> Vec<(String, String)> {
    entry
        .custom_fields()
        .iter()
        .filter(|field| !field.name.starts_with("KP2A_URL") && !is_totp_field(&field.name))
        .map(|field| (field.name.clone(), field.value.expose_secret().to_owned()))
        .collect()
}

#[test]
fn the_csv_reads_back_through_keefasts_bitwarden_import_as_it_was_written() {
    let mut vault = lived_in_vault();
    let home = vault
        .create_group(vault.root().id(), "Home, family", at(1))
        .unwrap();
    let bank = vault.create_group(home, "Bank", at(1)).unwrap();
    let field = |name: &str, value: &str, protected: bool| CustomField {
        name: name.into(),
        value: SecretString::from(value),
        protected,
    };
    let notes = "Line one, with a comma\nLine \"two\"\r\nLine three";
    let fields = EntryFields {
        title: "Checking, \"main\"".into(),
        username: "user,name".into(),
        password: SecretString::from("p\"a,s\ns"),
        url: "https://bank.example.com/login".into(),
        notes: notes.into(),
        custom_fields: vec![
            field("PIN", "1234", true),
            field("Recovery email", "me@example.org", false),
            field("KP2A_URL_1", "https://app.bank.example.com", false),
            field("Recovery codes", "one\ntwo", true),
            field("Hint: old", "x", false),
            field("Answer", "a: b", false),
        ],
        ..EntryFields::default()
    };
    let checking = vault.create_entry(bank, &fields, at(2)).unwrap();
    let totp = Totp::new(
        "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ",
        TotpAlgorithm::Sha1,
        6,
        30,
    )
    .unwrap();
    vault.set_totp(checking, Some(&totp), at(3)).unwrap();

    let csv = vault.bitwarden_csv();
    let import = parse_import(csv.as_bytes(), ImportFormat::BitwardenCsv).unwrap();
    assert_eq!(import.skipped, 0);
    let mut into = open(KEEPASSXC_KDBX4);
    let imported = into
        .add_import(into.root().id(), Some("Imported"), &import, at(4))
        .unwrap();
    let imported = into.group(imported.groups[0]).unwrap();

    let written = entries_by_path(&vault, vault.root());
    let read = entries_by_path(&into, imported);
    assert_eq!(read.len(), written.len());
    for (path, entry) in &written {
        let (_, back) = read
            .iter()
            .find(|(read_path, back)| read_path == path && back.title() == entry.title())
            .unwrap_or_else(|| panic!("{} isn't in {path:?}", entry.title()));
        assert_eq!(back.username(), entry.username());
        assert_eq!(
            back.password().expose_secret(),
            entry.password().expose_secret()
        );
        assert_eq!(back.url(), entry.url());
        assert_eq!(back.additional_urls(), entry.additional_urls());
        let secret = |entry: &Entry| {
            entry
                .totp()
                .map(|totp| totp.unwrap().secret().expose_secret().to_owned())
        };
        assert_eq!(secret(back), secret(entry), "{}", entry.title());
        if entry.id() != checking {
            assert_eq!(back.notes(), entry.notes());
            assert_eq!(other_fields(back), other_fields(entry));
        }
    }

    // Groups come back by their paths, a nested one and one with a comma in its name among them.
    let (path, back) = read
        .iter()
        .find(|(_, back)| back.title() == "Checking, \"main\"")
        .unwrap();
    assert_eq!(path, &["Home, family", "Bank"]);
    assert!(
        read.iter()
            .any(|(path, back)| { path == &["Work", "Servers"] && back.title() == "Prod DB" })
    );
    assert_eq!(back.additional_urls(), ["https://app.bank.example.com"]);
    // Single-line custom fields come back as fields; the others in the notes, after a blank line.
    assert_eq!(
        other_fields(back),
        [
            ("PIN".to_owned(), "1234".to_owned()),
            ("Recovery email".to_owned(), "me@example.org".to_owned()),
        ]
    );
    assert_eq!(
        back.notes(),
        format!("{notes}\n\nRecovery codes: one\ntwo\nHint: old: x\nAnswer: a: b")
    );
}

#[test]
fn the_emergency_sheet_lists_every_entry_escaped_and_says_it_is_unencrypted() {
    let mut vault = lived_in_vault();
    let work = group_named(&vault, "Work");
    let fields = EntryFields {
        title: "<script>alert(1)</script>".into(),
        password: SecretString::from("a<b&c"),
        ..EntryFields::default()
    };
    vault.create_entry(work, &fields, at(3)).unwrap();

    let sheet = vault.emergency_sheet(at(4));

    assert!(sheet.starts_with("<!DOCTYPE html>"));
    assert!(sheet.contains("unencrypted"));
    for shown in [
        "Root Entry",
        "root-secret",
        "gh-secret",
        "pg-secret",
        "Work/Servers",
    ] {
        assert!(sheet.contains(shown), "{shown} is on the sheet");
    }
    // In the Recycle Bin.
    assert!(!sheet.contains("mail-secret"));
    assert!(!sheet.contains("<script>"));
    assert!(sheet.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(sheet.contains("a&lt;b&amp;c"));
}
