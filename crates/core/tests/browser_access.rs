//! The Entries a Vault offers a site, the Access decisions remembered on them, read from and
//! written to a Vault file the way KeePassXC keeps them, and the Vault's Default access policy.

use keefast_core::{
    AccessDecision, CompositeKey, DefaultAccessPolicy, EditError, EntryFields, EntryId,
    RememberedAccess, Site, Timestamp, Vault,
};
use keepass::{Database, DatabaseKey};

const BROWSER_FIXTURE: &[u8] = include_bytes!("../../../fixtures/keepassxc-browser.kdbx");
const PASSWORD: &str = "fixture-password";

fn open(bytes: &[u8]) -> Vault {
    Vault::open(bytes, &CompositeKey::password(PASSWORD)).expect("Vault file opens")
}

fn reopen(vault: &Vault) -> Vault {
    open(&vault.save().expect("Vault saves"))
}

fn now() -> Timestamp {
    Timestamp::from_unix_seconds(1_791_414_922)
}

fn site(url: &str) -> Site {
    Site::parse(url).unwrap()
}

fn titles_for(vault: &Vault, url: &str) -> Vec<String> {
    vault
        .entries_for_site(&site(url))
        .iter()
        .map(|found| found.entry.title().to_owned())
        .collect()
}

fn entry_titled<'a>(vault: &'a Vault, title: &str) -> &'a keefast_core::Entry {
    vault
        .root()
        .all_entries()
        .find(|entry| entry.title() == title)
        .unwrap_or_else(|| panic!("no Entry {title:?}"))
}

fn hosts(hosts: &[&str]) -> Vec<String> {
    hosts.iter().map(|host| host.to_string()).collect()
}

#[test]
fn a_site_is_offered_matching_entries_except_hidden_and_recycled_ones() {
    let vault = open(BROWSER_FIXTURE);

    // "Hidden" is hidden itself, "In hidden group" by its Group, and "Deleted" is in the
    // Recycle Bin. "Shown again" is in a Group under the hidden one that shows it again.
    assert_eq!(
        titles_for(&vault, "https://login.example.com/"),
        ["Example", "Remembered", "Shown again"]
    );
    assert_eq!(titles_for(&vault, "https://other.test/"), ["Other site"]);
    assert_eq!(titles_for(&vault, "https://unknown.test/"), [] as [&str; 0]);
}

#[test]
fn additional_urls_are_matched_too() {
    let vault = open(BROWSER_FIXTURE);

    assert_eq!(titles_for(&vault, "https://example.org/"), ["Example"]);
    assert_eq!(
        titles_for(&vault, "https://login.example.net/"),
        ["Example"]
    );
    assert_eq!(titles_for(&vault, "https://example.net/"), [] as [&str; 0]);
    let example = entry_titled(&vault, "Example");
    assert_eq!(
        example.additional_urls(),
        ["https://example.org", "https://login.example.net"]
    );
}

#[test]
fn offered_entries_come_with_their_group() {
    let vault = open(BROWSER_FIXTURE);

    let found = vault.entries_for_site(&site("https://example.com/"));

    let groups: Vec<&str> = found.iter().map(|found| found.group.name()).collect();
    assert_eq!(groups, ["Passwords", "Passwords", "Shown again"]);
}

#[test]
fn https_entries_are_not_offered_on_http() {
    let vault = open(BROWSER_FIXTURE);

    assert_eq!(titles_for(&vault, "http://example.com/"), [] as [&str; 0]);
}

#[test]
fn decisions_remembered_by_keepassxc_are_read() {
    let vault = open(BROWSER_FIXTURE);
    let remembered = entry_titled(&vault, "Remembered");

    assert_eq!(
        remembered.access_decision(&hosts(&["example.com"])),
        Some(AccessDecision::Allow)
    );
    assert_eq!(
        remembered.access_decision(&hosts(&["evil.example.com"])),
        Some(AccessDecision::Deny)
    );
    assert_eq!(
        remembered.access_decision(&hosts(&["login.example.com"])),
        None
    );
    let example = entry_titled(&vault, "Example");
    assert_eq!(example.access_decision(&hosts(&["example.com"])), None);
}

#[test]
fn a_form_submitting_elsewhere_needs_both_hosts_allowed_and_either_denied_denies() {
    let vault = open(BROWSER_FIXTURE);
    let remembered = entry_titled(&vault, "Remembered");

    assert_eq!(
        remembered.access_decision(&hosts(&["example.com", "login.example.com"])),
        None
    );
    assert_eq!(
        remembered.access_decision(&hosts(&["example.com", "evil.example.com"])),
        Some(AccessDecision::Deny)
    );
}

#[test]
fn a_remembered_decision_is_stored_on_the_entry_and_survives_a_save() {
    let mut vault = open(BROWSER_FIXTURE);
    let example = entry_titled(&vault, "Example").id();
    let history = entry_titled(&vault, "Example").history().len();

    vault
        .remember_access(
            example,
            &hosts(&["example.com"]),
            AccessDecision::Allow,
            now(),
        )
        .unwrap();
    vault
        .remember_access(
            example,
            &hosts(&["evil.example.com"]),
            AccessDecision::Deny,
            now(),
        )
        .unwrap();

    let vault = reopen(&vault);
    let example = entry_titled(&vault, "Example");
    assert_eq!(
        example.access_decision(&hosts(&["example.com"])),
        Some(AccessDecision::Allow)
    );
    assert_eq!(
        example.access_decision(&hosts(&["evil.example.com"])),
        Some(AccessDecision::Deny)
    );
    assert_eq!(example.last_modified(), Some(now()));
    assert_eq!(
        example.history().len(),
        history,
        "no history for a decision"
    );
}

#[test]
fn a_new_decision_replaces_the_old_one_for_that_host_only() {
    let mut vault = open(BROWSER_FIXTURE);
    let remembered = entry_titled(&vault, "Remembered").id();

    vault
        .remember_access(
            remembered,
            &hosts(&["evil.example.com"]),
            AccessDecision::Allow,
            now(),
        )
        .unwrap();
    vault
        .remember_access(
            remembered,
            &hosts(&["example.com"]),
            AccessDecision::Deny,
            now(),
        )
        .unwrap();

    let remembered = entry_titled(&vault, "Remembered");
    assert_eq!(
        remembered.access_decision(&hosts(&["evil.example.com"])),
        Some(AccessDecision::Allow)
    );
    assert_eq!(
        remembered.access_decision(&hosts(&["example.com"])),
        Some(AccessDecision::Deny)
    );
}

#[test]
fn decisions_are_written_in_keepassxcs_form() {
    let mut vault = open(BROWSER_FIXTURE);
    let example = entry_titled(&vault, "Example").id();
    vault
        .remember_access(
            example,
            &hosts(&["example.com", "login.example.com"]),
            AccessDecision::Allow,
            now(),
        )
        .unwrap();

    // What an independent KDBX reader sees in the Entry's custom data.
    let bytes = vault.save().unwrap();
    let xml = Database::get_xml(&mut &bytes[..], DatabaseKey::new().with_password(PASSWORD))
        .expect("keepass decrypts");
    let xml: String = String::from_utf8(xml)
        .unwrap()
        .chars()
        .filter(|c| !matches!(c, '\n' | '\t'))
        .collect();
    assert!(
        xml.contains(
            "</AutoType><CustomData><Item><Key>KeePassXC-Browser Settings</Key><Value>\
             {\"Allow\":[\"example.com\",\"login.example.com\"],\"Deny\":[],\"Realm\":\"\"}\
             </Value></Item></CustomData><History/>"
        ),
        "{xml}"
    );
}

fn later() -> Timestamp {
    Timestamp::from_unix_seconds(1_791_500_000)
}

fn decisions(vault: &Vault, title: &str) -> Vec<(String, AccessDecision)> {
    entry_titled(vault, title)
        .remembered_access()
        .into_iter()
        .map(|RememberedAccess { host, decision }| (host, decision))
        .collect()
}

#[test]
fn the_decisions_remembered_on_an_entry_are_listed_allowed_first() {
    let mut vault = open(BROWSER_FIXTURE);
    let remembered = entry_titled(&vault, "Remembered").id();
    vault
        .remember_access(
            remembered,
            &hosts(&["other.example.com"]),
            AccessDecision::Allow,
            now(),
        )
        .unwrap();

    assert_eq!(
        decisions(&vault, "Remembered"),
        [
            ("example.com".to_owned(), AccessDecision::Allow),
            ("other.example.com".to_owned(), AccessDecision::Allow),
            ("evil.example.com".to_owned(), AccessDecision::Deny),
        ]
    );
    assert_eq!(decisions(&vault, "Example"), []);
}

#[test]
fn forgetting_a_host_asks_again_for_it_and_keeps_the_rest() {
    let mut vault = open(BROWSER_FIXTURE);
    let remembered = entry_titled(&vault, "Remembered").id();
    let history = entry_titled(&vault, "Remembered").history().len();

    vault
        .forget_access(remembered, Some("evil.example.com"), later())
        .unwrap();

    let vault = reopen(&vault);
    let entry = entry_titled(&vault, "Remembered");
    assert_eq!(entry.access_decision(&hosts(&["evil.example.com"])), None);
    assert_eq!(
        entry.access_decision(&hosts(&["example.com"])),
        Some(AccessDecision::Allow)
    );
    assert_eq!(entry.last_modified(), Some(later()));
    assert_eq!(entry.history().len(), history, "no history for a decision");
}

#[test]
fn forgetting_every_host_clears_the_entrys_decisions_but_not_keepassxcs_other_settings() {
    let mut vault = open(BROWSER_FIXTURE);
    let remembered = entry_titled(&vault, "Remembered").id();

    vault.forget_access(remembered, None, later()).unwrap();

    assert_eq!(decisions(&vault, "Remembered"), []);
    let bytes = vault.save().unwrap();
    let xml = Database::get_xml(&mut &bytes[..], DatabaseKey::new().with_password(PASSWORD))
        .expect("keepass decrypts");
    let xml: String = String::from_utf8(xml)
        .unwrap()
        .chars()
        .filter(|c| !matches!(c, '\n' | '\t'))
        .collect();
    assert!(
        xml.contains(
            "<Key>KeePassXC-Browser Settings</Key><Value>\
             {\"Allow\":[],\"Deny\":[],\"Realm\":\"\"}</Value>"
        ),
        "{xml}"
    );
}

#[test]
fn forgetting_needs_an_entry_of_the_vault() {
    let mut vault = open(BROWSER_FIXTURE);
    let missing = EntryId::from_hex("00112233445566778899aabbccddeeff").unwrap();

    assert_eq!(
        vault.forget_access(missing, None, later()),
        Err(EditError::EntryNotFound)
    );
}

#[test]
fn the_default_access_policy_is_to_ask() {
    let vault = open(BROWSER_FIXTURE);

    assert_eq!(vault.default_access_policy(), DefaultAccessPolicy::Ask);
    assert_eq!(DefaultAccessPolicy::Ask.decision(), None);
}

#[test]
fn the_default_access_policy_is_stored_in_the_vaults_custom_data() {
    for policy in [
        DefaultAccessPolicy::AlwaysAllow,
        DefaultAccessPolicy::AlwaysDeny,
        DefaultAccessPolicy::Ask,
    ] {
        let mut vault = open(BROWSER_FIXTURE);

        vault.set_default_access_policy(policy, now());

        assert_eq!(reopen(&vault).default_access_policy(), policy);
    }
    let mut vault = open(BROWSER_FIXTURE);
    vault.set_default_access_policy(DefaultAccessPolicy::AlwaysDeny, now());
    vault.set_default_access_policy(DefaultAccessPolicy::AlwaysAllow, now());
    let bytes = vault.save().unwrap();
    let xml = Database::get_xml(&mut &bytes[..], DatabaseKey::new().with_password(PASSWORD))
        .expect("keepass decrypts");
    let xml = String::from_utf8(xml).unwrap();
    assert_eq!(xml.matches("keefast_DEFAULT_ACCESS_POLICY").count(), 1);
    assert!(xml.contains("<Value>allow</Value>"), "{xml}");
}

#[test]
fn the_default_access_policy_stands_in_for_a_missing_decision_only() {
    assert_eq!(
        DefaultAccessPolicy::AlwaysAllow.decision(),
        Some(AccessDecision::Allow)
    );
    assert_eq!(
        DefaultAccessPolicy::AlwaysDeny.decision(),
        Some(AccessDecision::Deny)
    );
    let mut vault = open(BROWSER_FIXTURE);
    vault.set_default_access_policy(DefaultAccessPolicy::AlwaysAllow, now());
    let remembered = entry_titled(&vault, "Remembered");

    // A remembered Deny beats always allow, and a remembered Allow beats always deny.
    assert_eq!(
        vault.access_decision(remembered, &hosts(&["evil.example.com"])),
        Some(AccessDecision::Deny)
    );
    assert_eq!(
        vault.access_decision(remembered, &hosts(&["login.example.com"])),
        Some(AccessDecision::Allow)
    );
    vault.set_default_access_policy(DefaultAccessPolicy::AlwaysDeny, now());
    let remembered = entry_titled(&vault, "Remembered");
    assert_eq!(
        vault.access_decision(remembered, &hosts(&["example.com"])),
        Some(AccessDecision::Allow)
    );
    assert_eq!(
        vault.access_decision(remembered, &hosts(&["login.example.com"])),
        Some(AccessDecision::Deny)
    );
}

#[test]
fn an_entry_can_be_hidden_from_browsers_and_offered_again() {
    let mut vault = open(BROWSER_FIXTURE);
    let example = entry_titled(&vault, "Example").id();

    vault.set_hidden_from_browser(example, true, now()).unwrap();
    let vault = reopen(&vault);
    assert!(entry_titled(&vault, "Example").is_hidden_from_browser());
    assert_eq!(
        titles_for(&vault, "https://login.example.com/"),
        ["Remembered", "Shown again"]
    );

    let mut vault = vault;
    vault
        .set_hidden_from_browser(example, false, now())
        .unwrap();
    let vault = reopen(&vault);
    assert!(!entry_titled(&vault, "Example").is_hidden_from_browser());
    assert_eq!(
        titles_for(&vault, "https://login.example.com/"),
        ["Example", "Remembered", "Shown again"]
    );
}

#[test]
fn an_entry_hidden_by_keepassxc_can_be_offered_again() {
    let mut vault = open(BROWSER_FIXTURE);
    let hidden = entry_titled(&vault, "Hidden").id();
    assert!(entry_titled(&vault, "Hidden").is_hidden_from_browser());

    vault.set_hidden_from_browser(hidden, false, now()).unwrap();

    assert!(!entry_titled(&reopen(&vault), "Hidden").is_hidden_from_browser());
}

fn group_hiding<'a>(vault: &'a Vault, title: &str) -> Option<&'a str> {
    vault
        .group_hiding_from_browsers(entry_titled(vault, title).id())
        .map(|group| group.name())
}

#[test]
fn an_entry_in_a_group_that_hides_its_entries_is_hidden_by_that_group() {
    let vault = open(BROWSER_FIXTURE);

    assert_eq!(
        group_hiding(&vault, "In hidden group"),
        Some("Hidden group")
    );
    // Its subgroup shows its Entries again, and the others are in no hiding Group, "Hidden"
    // hidden by its own mark.
    assert_eq!(group_hiding(&vault, "Shown again"), None);
    assert_eq!(group_hiding(&vault, "Example"), None);
    assert_eq!(group_hiding(&vault, "Hidden"), None);
}

#[test]
fn an_entry_deeper_in_a_hiding_group_is_hidden_by_the_nearest_group_that_hides_it() {
    let mut vault = open(BROWSER_FIXTURE);
    let hidden_group = vault
        .root()
        .groups()
        .iter()
        .find(|group| group.name() == "Hidden group")
        .expect("the fixture has a Hidden group")
        .id();
    let inner = vault.create_group(hidden_group, "Inner", now()).unwrap();
    let fields = EntryFields {
        title: "Deep".to_owned(),
        ..EntryFields::default()
    };
    let deep = vault.create_entry(inner, &fields, now()).unwrap();

    let vault = reopen(&vault);
    assert_eq!(group_hiding(&vault, "Deep"), Some("Hidden group"));
    // As the Companion extension sees it: never offered.
    assert!(
        !vault
            .entries_for_browsers()
            .iter()
            .any(|found| found.entry.id() == deep)
    );
}

#[test]
fn no_group_hides_an_entry_the_vault_doesnt_have() {
    let vault = open(BROWSER_FIXTURE);

    assert!(
        vault
            .group_hiding_from_browsers(
                EntryId::from_hex("0123456789abcdef0123456789abcdef").unwrap()
            )
            .is_none()
    );
}
