//! Searching and sorting Entries: a query finds Entries by any field the user remembers, small
//! typos and the starts of words included, best matches first; the Entry list sorts by title,
//! username, URL, or when Entries were created or last modified, either way round. The
//! desktop's search takes operators too, ignores accents, and says where it found each word.

use keefast_core::{
    Attachment, CompositeKey, CustomField, Entry, EntryFields, EntryOrder, EntrySearch, EntrySort,
    GroupId, Hits, Searched, Source, Timestamp, Vault,
};
use secrecy::SecretString;

const KEEPASSXC_KDBX4: &[u8] = include_bytes!("../../../fixtures/keepassxc-kdbx4.kdbx");
const KEEPASS2_KDBX4: &[u8] = include_bytes!("../../../fixtures/keepass2-kdbx4.kdbx");
const KEEWEB_KDBX4: &[u8] = include_bytes!("../../../fixtures/keeweb-kdbx4.kdbx");
const PASSWORD: &str = "fixture-password";

fn open(bytes: &[u8]) -> Vault {
    Vault::open(bytes, &CompositeKey::password(PASSWORD)).expect("Vault file opens")
}

fn at(minutes: i64) -> Timestamp {
    Timestamp::from_unix_seconds(1_800_000_000 + minutes * 60)
}

fn entry(title: &str, username: &str, url: &str) -> EntryFields {
    EntryFields {
        title: title.into(),
        username: username.into(),
        password: SecretString::from("hunter2-secret"),
        url: url.into(),
        ..EntryFields::default()
    }
}

fn field(name: &str, value: &str, protected: bool) -> CustomField {
    CustomField {
        name: name.into(),
        value: SecretString::from(value),
        protected,
    }
}

/// A Vault with a fresh Group holding just the given Entries, created a minute apart.
fn vault_with(entries: &[EntryFields]) -> (Vault, GroupId) {
    let mut vault = open(KEEPASSXC_KDBX4);
    let root = vault.root().id();
    let group = vault.create_group(root, "Search", at(0)).unwrap();
    for (minute, fields) in entries.iter().enumerate() {
        vault
            .create_entry(group, fields, at(minute as i64 + 1))
            .unwrap();
    }
    (vault, group)
}

fn found<'a>(vault: &'a Vault, group: GroupId, query: &str, sort: EntrySort) -> Vec<&'a str> {
    let entries = vault.group(group).unwrap().all_entries();
    EntrySearch::new(query)
        .rank(entries, |entry| entry, sort)
        .into_iter()
        .map(Entry::title)
        .collect()
}

fn search<'a>(vault: &'a Vault, group: GroupId, query: &str) -> Vec<&'a str> {
    found(vault, group, query, EntrySort::Title)
}

#[test]
fn an_empty_search_lists_every_entry_sorted_by_title_ignoring_case() {
    let (vault, group) = vault_with(&[
        entry("bank", "", ""),
        entry("Alpha", "", ""),
        entry("Charlie", "", ""),
    ]);

    assert_eq!(search(&vault, group, ""), ["Alpha", "bank", "Charlie"]);
    assert_eq!(search(&vault, group, "   "), ["Alpha", "bank", "Charlie"]);
}

#[test]
fn search_finds_entries_by_title_username_url_and_notes() {
    let (vault, group) = vault_with(&[
        entry("GitHub", "octocat", "https://github.com/login"),
        entry("Bank", "alice", "https://bank.example"),
        EntryFields {
            notes: "Recovery codes are in the safe".into(),
            ..entry("Router", "admin", "http://192.168.1.1")
        },
    ]);

    assert_eq!(search(&vault, group, "github"), ["GitHub"]);
    assert_eq!(search(&vault, group, "ALICE"), ["Bank"]);
    assert_eq!(search(&vault, group, "bank.example"), ["Bank"]);
    assert_eq!(search(&vault, group, "192.168"), ["Router"]);
    assert_eq!(search(&vault, group, "recovery"), ["Router"]);
    assert!(search(&vault, group, "nothing-like-it").is_empty());
}

#[test]
fn every_word_of_the_query_has_to_match_but_not_in_the_same_field() {
    let (vault, group) = vault_with(&[
        entry("Work email", "alice", "https://mail.work.example"),
        entry("Personal email", "alice", "https://mail.home.example"),
        entry("Work chat", "bob", "https://chat.work.example"),
    ]);

    assert_eq!(
        search(&vault, group, "email alice"),
        ["Personal email", "Work email"]
    );
    assert_eq!(search(&vault, group, "work email"), ["Work email"]);
    assert_eq!(search(&vault, group, "chat alice"), Vec::<&str>::new());
}

#[test]
fn search_finds_entries_by_custom_field_names_and_unprotected_values() {
    let (vault, group) = vault_with(&[
        EntryFields {
            custom_fields: vec![field("Account number", "NL91 ABNA 0417", false)],
            ..entry("Bank", "", "")
        },
        EntryFields {
            custom_fields: vec![field("Security answer", "rosebud", true)],
            ..entry("Forum", "", "")
        },
    ]);

    assert_eq!(search(&vault, group, "account"), ["Bank"]);
    assert_eq!(search(&vault, group, "abna"), ["Bank"]);
    assert_eq!(search(&vault, group, "security answer"), ["Forum"]);
}

#[test]
fn search_never_looks_into_passwords_protected_fields_or_totp_secrets() {
    let (vault, group) = vault_with(&[EntryFields {
        custom_fields: vec![
            field("Security answer", "rosebud", true),
            field("otp", "otpauth://totp/Site?secret=JBSWY3DPEHPK3PXP", false),
        ],
        ..entry("Forum", "", "")
    }]);

    assert!(search(&vault, group, "hunter2").is_empty());
    assert!(search(&vault, group, "rosebud").is_empty());
    assert!(search(&vault, group, "JBSWY3DPEHPK3PXP").is_empty());
    // The field's name is no secret.
    assert_eq!(search(&vault, group, "otp"), ["Forum"]);
}

#[test]
fn search_finds_entries_by_tag() {
    for (bytes, tags) in [
        (KEEWEB_KDBX4, &["dev", "work"][..]),
        (KEEPASS2_KDBX4, &["dev"][..]),
    ] {
        let vault = open(bytes);
        let github = vault
            .root()
            .all_entries()
            .find(|entry| entry.title() == "GitHub")
            .unwrap();
        assert_eq!(github.tags(), tags);

        let titles: Vec<&str> = EntrySearch::new("dev")
            .rank(vault.root().all_entries(), |entry| entry, EntrySort::Title)
            .into_iter()
            .map(Entry::title)
            .collect();
        assert_eq!(titles, ["GitHub"]);
    }
}

#[test]
fn small_typos_still_find_the_entry() {
    let (vault, group) = vault_with(&[
        entry("GitHub", "octocat", "https://github.com/login"),
        entry("Bank", "alice", "https://bank.example"),
        entry("Dropbox", "alice@example.org", "https://www.dropbox.com"),
    ]);

    // A swapped pair, a missing letter, a wrong letter, an extra letter.
    assert_eq!(search(&vault, group, "gihtub"), ["GitHub"]);
    assert_eq!(search(&vault, group, "gthub"), ["GitHub"]);
    assert_eq!(search(&vault, group, "dropbix"), ["Dropbox"]);
    assert_eq!(search(&vault, group, "octoccat"), ["GitHub"]);
    // Half-typed, with a typo.
    assert_eq!(search(&vault, group, "dorpb"), ["Dropbox"]);
}

#[test]
fn the_starts_of_words_find_the_entry() {
    let (vault, group) = vault_with(&[
        entry("GitHub", "octocat", "https://github.com/login"),
        entry("Work email", "alice", "https://mail.work.example"),
        entry("Bank", "billing@rezende.dev", ""),
    ]);

    // camelCase humps start words too.
    assert_eq!(search(&vault, group, "gh"), ["GitHub"]);
    assert_eq!(search(&vault, group, "wem"), ["Work email"]);
    // Letters scattered inside words don't.
    assert!(search(&vault, group, "bdv").is_empty());
}

#[test]
fn short_words_and_big_differences_are_not_typos() {
    let (vault, group) = vault_with(&[entry("Bank", "", ""), entry("GitHub", "", "")]);

    // Too short to guess at: "bak" could be anything.
    assert!(search(&vault, group, "bak").is_empty());
    assert!(search(&vault, group, "gitlab").is_empty());
}

#[test]
fn better_matches_come_first() {
    let (vault, group) = vault_with(&[
        // Only in the notes.
        EntryFields {
            notes: "Same password as mail".into(),
            ..entry("Bank", "", "")
        },
        // In the middle of the title.
        entry("Gmail", "", ""),
        // A typo away from the title: a guess, after every real match.
        entry("Maul", "", ""),
        // A word of the title starts with it.
        entry("Work mail", "", ""),
        // The title starts with it.
        entry("Mailbox", "", ""),
        // The whole title.
        entry("Mail", "", ""),
        // The username starts with it.
        entry("Server", "mailadmin", ""),
    ]);

    assert_eq!(
        search(&vault, group, "mail"),
        [
            "Mail",
            "Mailbox",
            "Work mail",
            "Gmail",
            "Server",
            "Bank",
            "Maul"
        ]
    );
}

#[test]
fn equally_good_matches_follow_the_sort() {
    let (vault, group) = vault_with(&[
        entry("Mail B", "", ""),
        entry("Mail A", "", ""),
        entry("Mail C", "", ""),
    ]);

    assert_eq!(
        search(&vault, group, "mail"),
        ["Mail A", "Mail B", "Mail C"]
    );
    assert_eq!(
        found(&vault, group, "mail", EntrySort::Created),
        ["Mail C", "Mail A", "Mail B"]
    );
}

#[test]
fn entries_sort_by_username_or_url_with_empty_ones_last() {
    let (vault, group) = vault_with(&[
        entry("One", "carol", "https://b.example"),
        entry("Two", "", "https://a.example"),
        entry("Three", "Alice", ""),
        entry("Four", "bob", "https://C.example"),
    ]);

    assert_eq!(
        found(&vault, group, "", EntrySort::Username),
        ["Three", "Four", "One", "Two"]
    );
    assert_eq!(
        found(&vault, group, "", EntrySort::Url),
        ["Two", "One", "Four", "Three"]
    );
}

#[test]
fn entries_sort_by_when_they_were_created_or_last_modified_newest_first() {
    let (mut vault, group) = vault_with(&[
        entry("Oldest", "", ""),
        entry("Middle", "", ""),
        entry("Newest", "", ""),
    ]);
    let oldest = vault
        .group(group)
        .unwrap()
        .entries()
        .iter()
        .find(|entry| entry.title() == "Oldest")
        .unwrap()
        .id();
    vault
        .update_entry(oldest, &entry("Oldest", "edited", ""), at(60))
        .unwrap();

    assert_eq!(
        found(&vault, group, "", EntrySort::Created),
        ["Newest", "Middle", "Oldest"]
    );
    assert_eq!(
        found(&vault, group, "", EntrySort::Modified),
        ["Oldest", "Newest", "Middle"]
    );
    let edited = vault.entry(oldest).unwrap();
    assert_eq!(edited.created(), Some(at(1)));
    assert_eq!(edited.last_modified(), Some(at(60)));
}

#[test]
fn entries_from_kdbx_3_files_have_their_creation_time() {
    let vault = open(include_bytes!("../../../fixtures/keepass2-kdbx3.kdbx"));
    assert!(
        vault
            .root()
            .all_entries()
            .all(|entry| entry.created().is_some())
    );
}

/// The Entries of `group` the desktop's search finds, at minute 100, by title.
fn search_with_operators<'a>(vault: &'a Vault, group: GroupId, query: &str) -> Vec<&'a str> {
    let entries = vault.group(group).unwrap().all_entries();
    EntrySearch::with_operators(query, at(100))
        .rank(entries, |entry| entry, EntrySort::Title)
        .into_iter()
        .map(Entry::title)
        .collect()
}

fn titled<'a>(vault: &'a Vault, group: GroupId, title: &str) -> &'a Entry {
    vault
        .group(group)
        .unwrap()
        .all_entries()
        .find(|entry| entry.title() == title)
        .unwrap()
}

#[test]
fn entries_sort_the_other_way_round_with_empty_values_still_last() {
    let (vault, group) = vault_with(&[
        entry("Alpha", "", ""),
        entry("Charlie", "", ""),
        entry("", "", ""),
        entry("bank", "", ""),
    ]);
    let entries = || vault.group(group).unwrap().all_entries();
    let order = |by, reversed| EntryOrder { by, reversed };

    let titles: Vec<&str> = EntrySearch::default()
        .rank(entries(), |entry| entry, order(EntrySort::Title, true))
        .into_iter()
        .map(Entry::title)
        .collect();
    assert_eq!(titles, ["Charlie", "bank", "Alpha", ""]);

    // Created is newest first; reversed, oldest first.
    let created: Vec<&str> = EntrySearch::default()
        .rank(entries(), |entry| entry, order(EntrySort::Created, true))
        .into_iter()
        .map(Entry::title)
        .collect();
    assert_eq!(created, ["Alpha", "Charlie", "", "bank"]);
}

#[test]
fn accents_and_case_are_ignored() {
    let (vault, group) = vault_with(&[entry("Crédit Agricole", "", ""), entry("Bank", "", "")]);

    assert_eq!(search(&vault, group, "credit"), ["Crédit Agricole"]);
    assert_eq!(search(&vault, group, "CRÉDIT"), ["Crédit Agricole"]);
}

#[test]
fn other_urls_count_as_much_as_the_url() {
    let (vault, group) = vault_with(&[
        EntryFields {
            notes: "Same as on shop.example".into(),
            ..entry("Notes mention it", "", "")
        },
        EntryFields {
            custom_fields: vec![field("KP2A_URL_1", "https://shop.example", false)],
            ..entry("Also for it", "", "https://store.example")
        },
        EntryFields {
            custom_fields: vec![field("KP2A_URL", "https://hidden.example", true)],
            ..entry("Protected other URL", "", "")
        },
    ]);

    assert_eq!(
        search(&vault, group, "shop.example"),
        ["Also for it", "Notes mention it"]
    );
    assert_eq!(
        search_with_operators(&vault, group, "url:shop"),
        ["Also for it"]
    );
    // A protected other URL is no more searchable than any protected field.
    assert!(search(&vault, group, "hidden.example").is_empty());
    assert!(search_with_operators(&vault, group, "url:hidden").is_empty());
}

#[test]
fn operators_look_a_word_up_in_one_field_only() {
    let (vault, group) = vault_with(&[
        EntryFields {
            tags: vec!["work".into()],
            ..entry("Mail", "alice", "https://mail.example")
        },
        EntryFields {
            notes: "work account".into(),
            ..entry("Chat", "work-bot", "https://chat.example")
        },
        entry("Work portal", "bob", "https://alice.example"),
    ]);

    assert_eq!(search_with_operators(&vault, group, "tag:work"), ["Mail"]);
    assert_eq!(search_with_operators(&vault, group, "TAG:Work"), ["Mail"]);
    assert_eq!(search_with_operators(&vault, group, "user:work"), ["Chat"]);
    assert_eq!(
        search_with_operators(&vault, group, "url:alice"),
        ["Work portal"]
    );
    assert_eq!(search_with_operators(&vault, group, "user:alice"), ["Mail"]);
    // An operator and a word together.
    assert_eq!(
        search_with_operators(&vault, group, "tag:work mail"),
        ["Mail"]
    );
    // Typed without its value yet, an operator narrows nothing.
    assert_eq!(search_with_operators(&vault, group, "tag:").len(), 3);
    // An unknown one is a word: "https:" is in the URLs.
    assert_eq!(
        search_with_operators(&vault, group, "https://chat").len(),
        1
    );
    // The Companion extension's search has no operators.
    assert!(search(&vault, group, "tag:work").is_empty());
}

#[test]
fn has_and_is_pick_entries_by_what_they_have() {
    let (vault, group) = vault_with(&[
        EntryFields {
            custom_fields: vec![field(
                "otp",
                "otpauth://totp/Site?secret=JBSWY3DPEHPK3PXP",
                false,
            )],
            ..entry("With TOTP", "", "")
        },
        EntryFields {
            attachments: vec![Attachment::new("recovery-codes.txt", b"1234".to_vec())],
            ..entry("With a file", "", "")
        },
        EntryFields {
            expires: Some(at(50)),
            ..entry("Expired", "", "")
        },
        EntryFields {
            expires: Some(at(500)),
            ..entry("Expires later", "", "")
        },
    ]);

    assert_eq!(
        search_with_operators(&vault, group, "has:totp"),
        ["With TOTP"]
    );
    assert_eq!(
        search_with_operators(&vault, group, "has:file"),
        ["With a file"]
    );
    assert_eq!(
        search_with_operators(&vault, group, "is:expired"),
        ["Expired"]
    );
    assert_eq!(
        search_with_operators(&vault, group, "-is:expired -has:totp -has:file"),
        ["Expires later"]
    );
}

#[test]
fn a_minus_leaves_out_the_entries_a_word_is_in_as_typed() {
    let (vault, group) = vault_with(&[
        entry("Work email", "alice", ""),
        entry("Personal email", "alice", ""),
        entry("Word processor", "", ""),
    ]);

    assert_eq!(
        search_with_operators(&vault, group, "email -work"),
        ["Personal email"]
    );
    // Only as typed: "work" a typo away from "Word" doesn't leave that one out.
    assert_eq!(
        search_with_operators(&vault, group, "-work"),
        ["Personal email", "Word processor"]
    );
    assert_eq!(
        search_with_operators(&vault, group, "-user:alice"),
        ["Word processor"]
    );
}

#[test]
fn quotes_keep_a_phrase_together() {
    let (vault, group) = vault_with(&[
        EntryFields {
            tags: vec!["two words".into()],
            ..entry("Tagged", "", "")
        },
        entry("words two", "", ""),
    ]);

    assert_eq!(
        search_with_operators(&vault, group, "tag:\"two words\""),
        ["Tagged"]
    );
    assert_eq!(
        search_with_operators(&vault, group, "\"words two\""),
        ["words two"]
    );
}

#[test]
fn the_group_name_and_attachment_names_are_searched_too() {
    let (vault, group) = vault_with(&[
        EntryFields {
            attachments: vec![Attachment::new("passport-scan.png", b"x".to_vec())],
            ..entry("Travel", "", "")
        },
        entry("Bank", "", ""),
    ]);
    let entries = || vault.group(group).unwrap().all_entries();
    let in_group = |entry| Searched {
        entry,
        group: Some("Finances"),
    };
    let found = |query: &str| -> Vec<&str> {
        EntrySearch::with_operators(query, at(100))
            .rank_searched(entries(), |entry| in_group(entry), EntrySort::Title)
            .into_iter()
            .map(Entry::title)
            .collect()
    };

    assert_eq!(found("finances"), ["Bank", "Travel"]);
    assert_eq!(found("group:finan bank"), ["Bank"]);
    assert_eq!(found("passport"), ["Travel"]);
    // The Companion extension's search looks at neither.
    assert!(search(&vault, group, "passport").is_empty());
}

#[test]
fn operators_never_make_protected_values_searchable() {
    let (vault, group) = vault_with(&[EntryFields {
        custom_fields: vec![
            field("Security answer", "rosebud", true),
            field("otp", "otpauth://totp/Site?secret=JBSWY3DPEHPK3PXP", false),
        ],
        ..entry("Forum", "", "")
    }]);

    for query in [
        "hunter2",
        "rosebud",
        "-rosebud -hunter2 JBSWY3DP",
        "url:hunter2",
        "user:rosebud",
        "tag:rosebud",
        "group:rosebud",
    ] {
        assert!(
            search_with_operators(&vault, group, query).is_empty(),
            "{query} found the Entry"
        );
    }
    // Leaving out by a protected value leaves nothing out either: it isn't searched.
    assert_eq!(search_with_operators(&vault, group, "-rosebud"), ["Forum"]);
    assert_eq!(search_with_operators(&vault, group, "-hunter2"), ["Forum"]);
}

#[test]
fn hits_highlight_typos_and_word_starts_and_say_where_else_words_were_found() {
    let (vault, group) = vault_with(&[EntryFields {
        notes: "Recovery codes in the safe".into(),
        tags: vec!["finance".into()],
        custom_fields: vec![
            field("Account number", "NL91 ABNA 0417", false),
            field("PIN", "4321", true),
        ],
        ..entry("GitHub", "octocat", "https://github.com/login")
    }]);
    let github = titled(&vault, group, "GitHub");
    let hits = |query: &str| EntrySearch::with_operators(query, at(100)).hits(github);

    // A typo, and the starts of words, highlight the characters they matched.
    assert_eq!(hits("gihtub").title, [0, 1, 2, 3, 4, 5]);
    assert_eq!(hits("gh octo").title, [0, 3]);
    assert_eq!(hits("gh octo").username, [0, 1, 2, 3]);
    assert!(hits("gh octo").elsewhere.is_empty());
    // Where words were found that the row doesn't show: named, never what they hold.
    assert_eq!(
        hits("recovery fin abna login").elsewhere,
        [
            Source::Notes,
            Source::Tag("finance"),
            Source::CustomField("Account number"),
            Source::Url,
        ]
    );
    // A protected field is found by its name alone.
    assert_eq!(hits("pin").elsewhere, [Source::CustomField("PIN")]);
    assert_eq!(hits("4321"), Hits::default());
    // A word kept to another field highlights nothing in the title.
    assert!(hits("url:github").title.is_empty());
    assert_eq!(hits("url:github").elsewhere, [Source::Url]);
    // Nor does a word left out.
    assert!(hits("-github").title.is_empty());
}

#[test]
fn commands_match_no_query_with_operators() {
    let search = EntrySearch::with_operators("tag:work", at(0));
    assert_eq!(search.match_name("Work settings"), None);
    assert!(search.highlights("Work").is_empty());
    let words = EntrySearch::with_operators("copy pass", at(0));
    assert!(words.match_name("Copy password").is_some());
}
