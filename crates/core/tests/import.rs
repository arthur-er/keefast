//! Importing what other password managers and browsers export: each format's sample file
//! (`fixtures/import/`) is read, added to a Group of a Vault, and read back after the Vault is
//! saved and reopened, with its titles, usernames, passwords, URLs, notes and TOTP. Rows that
//! can't be read are counted, and hostile files fail cleanly.

use keefast_core::{
    CompositeKey, EditError, Entry, EntryColor, EntryIcon, Group, GroupId, Import, ImportError,
    ImportFormat, Timestamp, Vault, parse_import,
};
use secrecy::ExposeSecret;

const VAULT: &[u8] = include_bytes!("../../../fixtures/keepassxc-kdbx4.kdbx");
const PASSWORD: &str = "fixture-password";
/// The fixtures' TOTP secret, in every format.
const SECRET: &str = "JBSWY3DPEHPK3PXP";

fn sample(name: &str) -> Vec<u8> {
    let path = format!(
        "{}/../../fixtures/import/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn now() -> Timestamp {
    Timestamp::from_unix_seconds(1_800_000_000)
}

fn vault() -> Vault {
    Vault::open(VAULT, &CompositeKey::password(PASSWORD)).unwrap()
}

fn reopen(vault: &Vault) -> Vault {
    Vault::open(&vault.save().unwrap(), &CompositeKey::password(PASSWORD)).unwrap()
}

/// Imports the sample into a new Group "Imported" at the top of a Vault, and returns the Vault
/// saved and reopened, with that Group's id.
fn imported(name: &str, format: ImportFormat) -> (Vault, GroupId) {
    let import = parse_import(&sample(name), format).unwrap();
    let mut vault = vault();
    let root = vault.root().id();
    let added = vault
        .add_import(root, Some("Imported"), &import, now())
        .unwrap();
    assert_eq!(added.entries.len(), import.entries.len());
    let [group] = added.groups[..] else {
        panic!("one new Group: {:?}", added.groups)
    };
    (reopen(&vault), group)
}

fn group<'a>(vault: &'a Vault, id: GroupId, path: &[&str]) -> &'a Group {
    let mut group = vault.group(id).expect("the Group is there");
    for name in path {
        group = group
            .groups()
            .iter()
            .find(|child| child.name() == *name)
            .unwrap_or_else(|| panic!("no Group {name} in {}", group.name()));
    }
    group
}

fn entry<'a>(group: &'a Group, title: &str) -> &'a Entry {
    group
        .entries()
        .iter()
        .find(|entry| entry.title() == title)
        .unwrap_or_else(|| panic!("no Entry {title} in {}", group.name()))
}

fn titles(group: &Group) -> Vec<&str> {
    group.entries().iter().map(Entry::title).collect()
}

fn field<'a>(entry: &'a Entry, name: &str) -> Option<(&'a str, bool)> {
    entry
        .custom_fields()
        .iter()
        .find(|field| field.name == name)
        .map(|field| (field.value.expose_secret(), field.protected))
}

fn totp_secret(entry: &Entry) -> String {
    let totp = entry.totp().expect("has TOTP").expect("TOTP reads");
    totp.secret().expose_secret().to_owned()
}

#[test]
fn chromes_csv_imports_with_quoted_commas_and_quotes() {
    let (vault, imported) = imported("chrome.csv", ImportFormat::BrowserCsv);
    let group = group(&vault, imported, &[]);
    assert_eq!(titles(group), ["GitHub", "example.com"]);

    let github = entry(group, "GitHub");
    assert_eq!(github.username(), "octocat");
    assert_eq!(github.password().expose_secret(), "gh-p@ss w0rd");
    assert_eq!(github.url(), "https://github.com/login");
    assert_eq!(github.notes(), "Work account, the main one");

    let example = entry(group, "example.com");
    assert_eq!(example.password().expose_secret(), "pa,ss\"word");
    assert_eq!(example.notes(), "");
}

#[test]
fn safaris_csv_imports_its_one_time_passwords() {
    let (vault, imported) = imported("safari.csv", ImportFormat::BrowserCsv);
    let group = group(&vault, imported, &[]);
    assert_eq!(titles(group), ["GitHub (octocat)", "example.com (jane)"]);

    let github = entry(group, "GitHub (octocat)");
    assert_eq!(github.username(), "octocat");
    assert_eq!(github.password().expose_secret(), "gh-safari");
    assert_eq!(github.url(), "https://github.com/");
    assert_eq!(github.notes(), "Synced from iCloud Keychain, then exported");
    assert_eq!(totp_secret(github), SECRET);
    assert!(entry(group, "example.com (jane)").totp().is_none());
}

#[test]
fn firefoxs_csv_names_each_credential_after_its_site() {
    let (vault, imported) = imported("firefox.csv", ImportFormat::BrowserCsv);
    let group = group(&vault, imported, &[]);
    assert_eq!(titles(group), ["mozilla.org", "accounts.example.net"]);

    let mozilla = entry(group, "mozilla.org");
    assert_eq!(mozilla.username(), "fox");
    assert_eq!(mozilla.password().expose_secret(), "firefox-pass");
    assert_eq!(mozilla.url(), "https://www.mozilla.org");
    assert_eq!(
        entry(group, "accounts.example.net")
            .password()
            .expose_secret(),
        "only-a-password"
    );
}

#[test]
fn bitwardens_json_imports_folders_fields_cards_and_totp() {
    let import = parse_import(&sample("bitwarden.json"), ImportFormat::BitwardenJson).unwrap();
    assert_eq!(import.skipped, 1, "the item that isn't an object");
    let (vault, imported) = imported("bitwarden.json", ImportFormat::BitwardenJson);

    let mail = entry(group(&vault, imported, &["Work", "Email"]), "Work mail");
    assert_eq!(mail.username(), "jane@example.com");
    assert_eq!(mail.password().expose_secret(), "s3cret,\"pass\"");
    assert_eq!(mail.url(), "https://mail.example.com");
    assert_eq!(mail.additional_urls(), ["https://webmail.example.com"]);
    assert_eq!(
        mail.notes(),
        "Notes with a comma, a \"quote\"\nand a second line"
    );
    assert_eq!(totp_secret(mail), SECRET);
    assert_eq!(field(mail, "Employee ID"), Some(("E-1001", false)));
    assert_eq!(field(mail, "Recovery code"), Some(("rc-9f8e7d", true)));
    assert_eq!(field(mail, "Linked"), None);
    assert_eq!(mail.tags(), ["Favorite"]);

    let wifi = entry(group(&vault, imported, &[]), "Wi-Fi at home");
    assert_eq!(wifi.notes(), "SSID: home\nKey: hunter2");

    let card = entry(group(&vault, imported, &["Work"]), "Company card");
    assert_eq!(field(card, "Cardholder name"), Some(("Jane Doe", false)));
    assert_eq!(field(card, "Number"), Some(("4111111111111111", true)));
    assert_eq!(field(card, "Code"), Some(("123", true)));
}

#[test]
fn bitwardens_csv_imports_folders_notes_fields_and_totp() {
    let (vault, imported) = imported("bitwarden.csv", ImportFormat::BitwardenCsv);

    let mail = entry(group(&vault, imported, &["Work", "Email"]), "Work mail");
    assert_eq!(mail.username(), "jane@example.com");
    assert_eq!(mail.password().expose_secret(), "s3cret,\"pass\"");
    assert_eq!(mail.url(), "https://mail.example.com");
    assert_eq!(mail.additional_urls(), ["https://webmail.example.com"]);
    assert_eq!(
        mail.notes(),
        "Notes with a comma, a \"quote\"\nand a second line"
    );
    assert_eq!(totp_secret(mail), SECRET);
    assert_eq!(mail.tags(), ["Favorite"]);

    // A bare Base32 secret is TOTP too.
    let forum = entry(group(&vault, imported, &[]), "Forum");
    assert_eq!(totp_secret(forum), SECRET);
    assert_eq!(field(forum, "PIN"), Some(("1234", false)));
    assert_eq!(field(forum, "Security question"), Some(("Blue", false)));

    // A folder with a comma in its name is one Group, and a note keeps no login.
    let wifi = entry(group(&vault, imported, &["Personal, old"]), "Wi-Fi at home");
    assert_eq!(wifi.notes(), "SSID: home\nKey: hunter2");
    assert_eq!(wifi.password().expose_secret(), "");
}

#[test]
fn onepasswords_csv_imports_tags_totp_and_notes() {
    let (vault, imported) = imported("1password.csv", ImportFormat::OnePasswordCsv);
    let group = group(&vault, imported, &[]);

    let dropbox = entry(group, "Dropbox");
    assert_eq!(dropbox.username(), "jane@example.com");
    assert_eq!(dropbox.password().expose_secret(), "dr0pb0x!");
    assert_eq!(dropbox.url(), "https://www.dropbox.com/login");
    assert_eq!(dropbox.notes(), "Two-factor on\nBackup codes in the safe");
    assert_eq!(totp_secret(dropbox), SECRET);
    assert_eq!(dropbox.tags(), ["cloud", "files", "Favorite"]);

    let bank = entry(group, "Bank");
    assert_eq!(bank.password().expose_secret(), "b4nk, \"secure\"");
    assert_eq!(bank.tags(), ["Archived"]);
}

#[test]
fn onepasswords_1pux_imports_each_vault_as_a_group() {
    let import = parse_import(&sample("1password.1pux"), ImportFormat::OnePux).unwrap();
    assert_eq!(import.skipped, 1, "the item that isn't an object");
    let (vault, imported) = imported("1password.1pux", ImportFormat::OnePux);

    let personal = group(&vault, imported, &["Personal"]);
    let dropbox = entry(personal, "Dropbox");
    assert_eq!(dropbox.username(), "jane@example.com");
    assert_eq!(dropbox.password().expose_secret(), "dr0pb0x!");
    assert_eq!(dropbox.url(), "https://www.dropbox.com/login");
    assert_eq!(dropbox.additional_urls(), ["https://dropbox.com"]);
    assert_eq!(dropbox.notes(), "Two-factor on\nBackup codes in the safe");
    assert_eq!(totp_secret(dropbox), SECRET);
    assert_eq!(field(dropbox, "recovery key"), Some(("rk-1234", true)));
    assert_eq!(
        field(dropbox, "account_email"),
        Some(("backup@example.com", false))
    );
    assert_eq!(dropbox.tags(), ["cloud", "Favorite"]);

    let router = entry(personal, "Router");
    assert_eq!(router.password().expose_secret(), "just-a-password");

    let office = entry(group(&vault, imported, &["Work"]), "Office");
    assert_eq!(office.notes(), "Door code: 4321");
    assert_eq!(office.tags(), ["Archived"]);
}

#[test]
fn keepass_xml_imports_groups_and_entries_but_not_the_recycle_bin_or_history() {
    let (vault, imported) = imported("keepass.xml", ImportFormat::KeePassXml);
    let top = group(&vault, imported, &[]);
    assert_eq!(titles(top), ["GitHub"]);
    assert!(
        top.groups()
            .iter()
            .all(|group| group.name() != "Recycle Bin")
    );

    let github = entry(top, "GitHub");
    assert_eq!(github.username(), "octocat");
    assert_eq!(github.password().expose_secret(), "gh-<p@ss>");
    assert_eq!(github.url(), "https://github.com");
    assert_eq!(github.notes(), "Line one\nLine two");
    assert_eq!(github.additional_urls(), ["https://gist.github.com"]);
    assert_eq!(totp_secret(github), SECRET);
    assert_eq!(field(github, "Recovery"), Some(("rec-0001", true)));
    assert_eq!(github.tags(), ["dev", "code"]);
    assert_eq!(
        github.expires().map(Timestamp::to_iso_8601).as_deref(),
        Some("2030-01-02T03:04:05Z")
    );
    assert_eq!(github.color(), Some(EntryColor::Red));
    assert_eq!(github.icon(), EntryIcon::Standard(1));
    assert!(github.history().is_empty());

    let mail = entry(group(&vault, imported, &["Email"]), "Mail");
    assert_eq!(mail.password().expose_secret(), "m@il");
    assert_eq!(mail.expires(), None);
    // Its custom icon's image isn't imported, so it shows its standard icon.
    assert_eq!(mail.icon(), EntryIcon::Standard(19));
}

#[test]
fn unreadable_rows_are_counted_and_the_rest_imported() {
    let csv = "name,url,username,password,note\n\
               Good,https://good.example,a,p1,\n\
               Too many,https://x.example,a,p2,,extra\n\
               Too few,https://y.example\n\
               \n\
               Also good,https://also.example,b,p3,\n\
               Unclosed,\"https://z.example,c,p4,\n\
               Taken by the quote above,https://lost.example,d,p5,\n";
    let import = parse_import(csv.as_bytes(), ImportFormat::BrowserCsv).unwrap();
    let titles: Vec<&str> = import
        .entries
        .iter()
        .map(|entry| entry.fields.title.as_str())
        .collect();
    assert_eq!(titles, ["Good", "Also good"]);
    // Two rows too wide or narrow, and two lines a quote that never closes took.
    assert_eq!(import.skipped, 4);
}

#[test]
fn a_file_in_another_format_than_the_one_chosen_is_refused() {
    let wrong = |name, format| match parse_import(&sample(name), format) {
        Err(ImportError::WrongFormat(_)) => {}
        other => panic!("{name} as {format:?}: {other:?}"),
    };
    wrong("bitwarden.csv", ImportFormat::BrowserCsv);
    wrong("chrome.csv", ImportFormat::BitwardenJson);
    wrong("chrome.csv", ImportFormat::BitwardenCsv);
    wrong("bitwarden.json", ImportFormat::OnePux);
    wrong("bitwarden.json", ImportFormat::KeePassXml);
    wrong("chrome.csv", ImportFormat::OnePasswordCsv);
    assert_eq!(
        parse_import(&[0xff, 0xfe, 0x00], ImportFormat::BrowserCsv).unwrap_err(),
        ImportError::NotText
    );
}

#[test]
fn an_encrypted_bitwarden_export_is_refused() {
    let json = br#"{"encrypted": true, "passwordProtected": true, "data": "2.abc"}"#;
    assert_eq!(
        parse_import(json, ImportFormat::BitwardenJson).unwrap_err(),
        ImportError::Encrypted
    );
}

#[test]
fn hostile_files_fail_cleanly() {
    let deep = format!(
        "<KeePassFile><Root>{}{}</Root></KeePassFile>",
        "<Group>".repeat(100_000),
        "</Group>".repeat(100_000)
    );
    assert_eq!(
        parse_import(deep.as_bytes(), ImportFormat::KeePassXml).unwrap_err(),
        ImportError::TooDeep
    );

    let nested_json = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(matches!(
        parse_import(nested_json.as_bytes(), ImportFormat::BitwardenJson),
        Err(ImportError::WrongFormat(_))
    ));

    let huge = vec![b'a'; keefast_core::MAX_IMPORT_BYTES as usize + 1];
    assert_eq!(
        parse_import(&huge, ImportFormat::BrowserCsv).unwrap_err(),
        ImportError::TooLarge
    );

    let mut many = String::from("url,password\n");
    for n in 0..=keefast_core::MAX_IMPORT_ENTRIES {
        many.push_str(&format!("https://{n}.example,p\n"));
    }
    assert_eq!(
        parse_import(many.as_bytes(), ImportFormat::BrowserCsv).unwrap_err(),
        ImportError::TooManyEntries
    );
}

#[test]
fn an_import_finds_groups_by_name_and_never_the_recycle_bin() {
    let mut vault = vault();
    let root = vault.root().id();
    let work = vault.create_group(root, "Projects", now()).unwrap();
    let csv = "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n\
               Projects,,login,In Projects,,,0,,,p1,\n\
               Projects/New,,login,In New,,,0,,,p2,\n\
               Recycle Bin,,login,Not binned,,,0,,,p3,\n\
               ,,login,At the top,,,0,,,p4,\n";
    let import = parse_import(csv.as_bytes(), ImportFormat::BitwardenCsv).unwrap();
    let groups: Vec<String> = import.groups().iter().map(|path| path.join("/")).collect();
    assert_eq!(groups, ["Projects", "Projects/New", "Recycle Bin"]);
    let bin = vault.recycle_bin();

    let added = vault.add_import(root, None, &import, now()).unwrap();

    let vault = reopen(&vault);
    assert_eq!(titles(group(&vault, work, &[])), ["In Projects"]);
    assert_eq!(titles(group(&vault, work, &["New"])), ["In New"]);
    let made_bin = added
        .groups
        .iter()
        .map(|id| vault.group(*id).unwrap())
        .find(|group| group.name() == "Recycle Bin")
        .expect("a Group of its own, not the Recycle Bin");
    assert_ne!(Some(made_bin.id()), bin);
    assert_eq!(titles(made_bin), ["Not binned"]);
    assert!(titles(vault.root()).contains(&"At the top"));
    // The Groups made in Groups the Vault had, to undo the import with.
    let made: Vec<&str> = added
        .groups
        .iter()
        .map(|id| vault.group(*id).unwrap().name())
        .collect();
    assert_eq!(made, ["Recycle Bin", "New"]);
}

#[test]
fn nothing_is_imported_into_the_recycle_bin() {
    let mut vault = vault();
    let root = vault.root().id();
    let entry = vault
        .create_entry(root, &keefast_core::EntryFields::default(), now())
        .unwrap();
    vault.delete_entry(entry, now()).unwrap();
    let bin = vault.recycle_bin().expect("the Vault has a Recycle Bin");
    let import: Import = parse_import(&sample("chrome.csv"), ImportFormat::BrowserCsv).unwrap();
    assert_eq!(
        vault.add_import(bin, None, &import, now()),
        Err(EditError::InRecycleBin)
    );
}
