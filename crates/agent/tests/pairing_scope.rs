//! `PairingScope`, what one pairing reaches in a Vault (ADR 0012, ADR 0015, ADR 0016): the
//! Entries in its own subgroup and in the Groups it was given, anywhere in the Vault and up to
//! the whole Vault, with their subgroups, never the Recycle Bin's; which of them it may write,
//! known by its own subgroup's Group rather than by a name or path; how a Secret reference names
//! one of them and a value by its path from the root Group; and how a Group is named by its
//! path, as `pairing add` names one.

mod support;

use keefast_agent::{
    AgentPairingId, AgentSettingsExt, GroupPathError, Lookup, PairingKind, PairingScope,
    ReferenceError, ScopeError, group_at_path, group_path,
};
use keefast_core::{CustomField, EntryFields, EntryId, GroupId};
use keefast_workspace::{Clipboard, UnsavedLock, VaultId, Workspace};
use secrecy::SecretString;
use support::{FakeClock, KEEPASSXC_KDBX4, VaultFile};

/// A Vault whose Agent group, `Agents`, holds the Agent pairing `bot`'s own subgroup, a second
/// subgroup also named `bot` and `shared`, both of which `bot` reads, and the Gateway pairing
/// `gateway`'s own.
struct Fixture {
    workspace: Workspace,
    vault: VaultId,
    root: GroupId,
    agents: GroupId,
    bot: AgentPairingId,
    own: GroupId,
    sibling: GroupId,
    shared: GroupId,
    gateway: AgentPairingId,
    _file: VaultFile,
}

impl Fixture {
    fn new() -> Self {
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let bot = workspace
            .create_agent_pairing(vault, "bot", vec![], true)
            .unwrap()
            .pairing;
        let sibling = workspace.create_group(vault, agents, "bot").unwrap();
        let shared = workspace.create_group(vault, agents, "shared").unwrap();
        workspace
            .set_agent_pairing_access(vault, bot.id(), vec![sibling, shared], true)
            .unwrap();
        let gateway = workspace
            .create_gateway_pairing(vault, "gateway", vec![], true)
            .unwrap()
            .pairing;
        Self {
            workspace,
            vault,
            root,
            agents,
            bot: bot.id().clone(),
            own: bot.group(),
            sibling,
            shared,
            gateway: gateway.id().clone(),
            _file: file,
        }
    }

    fn add(&mut self, group: GroupId, fields: EntryFields) -> EntryId {
        self.workspace
            .create_entry(self.vault, group, &fields)
            .unwrap()
    }

    fn add_titled(&mut self, group: GroupId, title: &str) -> EntryId {
        self.add(
            group,
            EntryFields {
                title: title.to_owned(),
                password: SecretString::from(format!("{title}-value")),
                ..EntryFields::default()
            },
        )
    }

    fn scope(&self) -> PairingScope<'_> {
        PairingScope::open(&self.workspace, self.vault, &self.bot, PairingKind::Agent).unwrap()
    }

    fn group(&mut self, parent: GroupId, name: &str) -> GroupId {
        self.workspace
            .create_group(self.vault, parent, name)
            .unwrap()
    }

    /// Gives `bot` the Groups `scope` besides its own subgroup, in place of what it had.
    fn give(&mut self, scope: Vec<GroupId>) {
        self.workspace
            .set_agent_pairing_access(self.vault, &self.bot, scope, true)
            .unwrap();
    }

    fn deleted(&mut self, group: GroupId, title: &str) -> EntryId {
        let entry = self.add_titled(group, title);
        self.workspace.delete_entry(self.vault, entry).unwrap();
        entry
    }
}

/// Each Entry the scope reads, as `(path, own)`, sorted.
fn seen(scope: &PairingScope<'_>) -> Vec<(String, bool)> {
    let mut seen: Vec<(String, bool)> = scope
        .entries()
        .iter()
        .map(|readable| (readable.path.clone(), readable.own))
        .collect();
    seen.sort();
    seen
}

#[test]
fn only_entries_directly_in_the_own_subgroups_group_are_own_whatever_their_paths() {
    let mut fixture = Fixture::new();
    let mine = fixture.add_titled(fixture.own, "mine");
    let theirs = fixture.add_titled(fixture.sibling, "theirs");
    fixture.add_titled(fixture.own, "a/b");
    fixture.add_titled(fixture.shared, "shared");
    let below = fixture
        .workspace
        .create_group(fixture.vault, fixture.own, "below")
        .unwrap();
    fixture.add_titled(below, "deeper");

    let scope = fixture.scope();

    assert_eq!(
        seen(&scope),
        [
            ("Agents/bot/a/b".to_owned(), true),
            ("Agents/bot/below/deeper".to_owned(), false),
            ("Agents/bot/mine".to_owned(), true),
            ("Agents/bot/theirs".to_owned(), false),
            ("Agents/shared/shared".to_owned(), false),
        ]
    );
    assert_eq!(scope.own_path(), Some("Agents/bot/"));
    assert!(scope.entry(mine).unwrap().own);
    assert!(!scope.entry(theirs).unwrap().own);
    assert!(!scope.find("Agents/bot/theirs").unwrap().own);
}

#[test]
fn a_new_title_is_one_step_directly_below_the_own_subgroups_path() {
    let fixture = Fixture::new();
    let scope = fixture.scope();

    assert_eq!(scope.new_title("Agents/bot/new"), Some("new"));
    for path in [
        "Agents/bot/a/b",
        "Agents/bot/",
        "Agents/bot/  ",
        "Agents/shared/new",
        "new",
        "bot/new",
        "Agents/bots/new",
    ] {
        assert_eq!(scope.new_title(path), None, "{path}");
    }
}

#[test]
fn entries_outside_the_pairings_scope_are_unknown_to_it() {
    let mut fixture = Fixture::new();
    let bank = fixture.add_titled(fixture.root, "bank");
    let loose = fixture.add_titled(fixture.agents, "loose");
    let gateway_group = fixture
        .workspace
        .agent_settings(fixture.vault)
        .unwrap()
        .pairing(&fixture.gateway)
        .unwrap()
        .group();
    let gateways = fixture.add_titled(gateway_group, "gateways");

    let scope = fixture.scope();

    assert!(seen(&scope).is_empty(), "{:?}", seen(&scope));
    for id in [bank, loose, gateways] {
        assert!(scope.entry(id).is_none());
        assert_eq!(scope.find(&id.to_hex()).unwrap_err(), Lookup::Unknown);
    }
}

#[test]
fn a_path_two_entries_share_is_ambiguous_but_their_uuids_are_not() {
    let mut fixture = Fixture::new();
    let mine = fixture.add_titled(fixture.own, "token");
    fixture.add_titled(fixture.sibling, "token");
    let scope = fixture.scope();

    assert_eq!(
        scope.find("Agents/bot/token").unwrap_err(),
        Lookup::Ambiguous
    );
    assert_eq!(
        scope.resolve("Agents/bot/token#password").unwrap_err(),
        ReferenceError::Ambiguous("Agents/bot/token#password".to_owned())
    );
    assert_eq!(scope.find(&mine.to_hex()).unwrap().entry.id(), mine);
    assert_eq!(
        scope.find("Agents/bot/nothing").unwrap_err(),
        Lookup::Unknown
    );
}

#[test]
fn resolve_reads_a_field_by_uuid_or_path_and_says_why_it_cant() {
    let mut fixture = Fixture::new();
    let github = fixture.add(
        fixture.own,
        EntryFields {
            title: "GitHub".to_owned(),
            username: "octocat".to_owned(),
            password: SecretString::from("ghp_value".to_owned()),
            custom_fields: vec![CustomField {
                name: "token".to_owned(),
                value: SecretString::from("token-value".to_owned()),
                protected: true,
            }],
            ..EntryFields::default()
        },
    );
    let scope = fixture.scope();

    let (entry, value) = scope.resolve("Agents/bot/GitHub#password").unwrap();
    assert_eq!((entry.id(), value.as_str()), (github, "ghp_value"));
    let (_, value) = scope
        .resolve(&format!("{}#token", github.to_hex()))
        .unwrap();
    assert_eq!(value.as_str(), "token-value");
    let (_, value) = scope.resolve("Agents/bot/GitHub#username").unwrap();
    assert_eq!(value.as_str(), "octocat");

    let refused = |reference: &str| scope.resolve(reference).unwrap_err();
    assert_eq!(
        refused("Agents/bot/GitHub"),
        ReferenceError::NoField("Agents/bot/GitHub".to_owned())
    );
    for empty_or_missing in [
        "Agents/bot/GitHub#url",
        "Agents/bot/GitHub#nope",
        "Agents/bot/GitHub#",
    ] {
        assert_eq!(
            refused(empty_or_missing),
            ReferenceError::UnknownField(empty_or_missing.to_owned())
        );
    }
    // A path relative to the Agent group, as references were before ADR 0016, names nothing.
    for unknown in ["Agents/bot/Gitlab#password", "bot/GitHub#password"] {
        assert_eq!(
            refused(unknown),
            ReferenceError::Unknown(unknown.to_owned())
        );
    }
}

#[test]
fn the_recycle_bin_is_never_in_scope_even_given_to_read() {
    let mut fixture = Fixture::new();
    let root = fixture
        .workspace
        .readable_vault(fixture.vault)
        .unwrap()
        .vault()
        .root()
        .id();
    // With the Agent group at the root, the Recycle Bin is one of its subgroups.
    fixture
        .workspace
        .set_agent_group(fixture.vault, root)
        .unwrap();
    let deleted = fixture.add_titled(fixture.shared, "deleted");
    fixture.add_titled(fixture.shared, "kept");
    fixture
        .workspace
        .delete_entry(fixture.vault, deleted)
        .unwrap();
    let bin = fixture
        .workspace
        .readable_vault(fixture.vault)
        .unwrap()
        .vault()
        .recycle_bin()
        .expect("deleting made a Recycle Bin");
    fixture
        .workspace
        .set_agent_pairing_access(fixture.vault, &fixture.bot, vec![fixture.shared, bin], true)
        .unwrap();

    let scope = fixture.scope();

    assert_eq!(seen(&scope), [("Agents/shared/kept".to_owned(), false)]);
    assert!(scope.entry(deleted).is_none());
}

#[test]
fn an_own_subgroup_gone_from_the_agent_group_or_into_the_recycle_bin_has_no_path() {
    let mut fixture = Fixture::new();
    fixture.add_titled(fixture.own, "mine");
    let root = fixture
        .workspace
        .readable_vault(fixture.vault)
        .unwrap()
        .vault()
        .root()
        .id();
    fixture
        .workspace
        .move_group(fixture.vault, fixture.own, root)
        .unwrap();
    {
        let scope = fixture.scope();
        assert_eq!(scope.own_path(), None);
        assert_eq!(scope.new_title("bot/new"), None);
        assert!(scope.entries().iter().all(|readable| !readable.own));
    }

    fixture
        .workspace
        .move_group(fixture.vault, fixture.own, fixture.agents)
        .unwrap();
    assert_eq!(fixture.scope().own_path(), Some("Agents/bot/"));
    fixture
        .workspace
        .delete_group(fixture.vault, fixture.own)
        .unwrap();
    fixture
        .workspace
        .set_agent_group(fixture.vault, root)
        .unwrap();

    let scope = fixture.scope();
    assert_eq!(scope.own_path(), None);
    assert!(scope.entries().iter().all(|readable| !readable.own));
}

#[test]
fn a_locked_vault_has_no_scope() {
    let mut fixture = Fixture::new();
    let vault = fixture.vault;
    let _ = fixture.workspace.lock_vault(vault, &mut NoClipboard);
    let _ = fixture.workspace.answer_lock(vault, UnsavedLock::Discard);

    let opened = PairingScope::open(&fixture.workspace, vault, &fixture.bot, PairingKind::Agent);

    assert_eq!(opened.err(), Some(ScopeError::Locked));
}

#[test]
fn a_pairing_gone_or_of_the_other_kind_is_not_paired() {
    let mut fixture = Fixture::new();
    let open = |fixture: &Fixture, pairing: &AgentPairingId, kind| {
        PairingScope::open(&fixture.workspace, fixture.vault, pairing, kind).err()
    };

    assert_eq!(
        open(&fixture, &fixture.bot, PairingKind::Gateway),
        Some(ScopeError::NotPaired)
    );
    assert_eq!(
        open(&fixture, &fixture.gateway, PairingKind::Agent),
        Some(ScopeError::NotPaired)
    );
    assert_eq!(open(&fixture, &fixture.gateway, PairingKind::Gateway), None);

    let bot = fixture.bot.clone();
    fixture
        .workspace
        .revoke_agent_pairing(fixture.vault, &bot)
        .unwrap();
    assert_eq!(
        open(&fixture, &fixture.bot, PairingKind::Agent),
        Some(ScopeError::NotPaired)
    );
    let vault = fixture
        .workspace
        .readable_vault(fixture.vault)
        .unwrap()
        .vault();
    assert!(PairingScope::of(vault, &fixture.bot, PairingKind::Agent).is_none());
}

#[test]
fn a_group_given_outside_the_agent_group_reaches_its_entries_and_its_subgroups_entries() {
    let mut fixture = Fixture::new();
    let dev = fixture.group(fixture.root, "Dev");
    let github = fixture.group(dev, "GitHub");
    let personal = fixture.group(fixture.root, "Personal");
    fixture.add_titled(dev, "staging");
    let token = fixture.add_titled(github, "token");
    let bank = fixture.add_titled(personal, "bank");
    fixture.give(vec![dev]);

    let scope = fixture.scope();

    assert_eq!(
        seen(&scope),
        [
            ("Dev/GitHub/token".to_owned(), false),
            ("Dev/staging".to_owned(), false),
        ]
    );
    assert_eq!(scope.find("Dev/GitHub/token").unwrap().entry.id(), token);
    let (entry, value) = scope.resolve("Dev/GitHub/token#password").unwrap();
    assert_eq!((entry.id(), value.as_str()), (token, "token-value"));
    assert_eq!(scope.find(&bank.to_hex()).unwrap_err(), Lookup::Unknown);
    // Writing still goes only to its own subgroup.
    assert_eq!(scope.new_title("Dev/new"), None);
    assert_eq!(scope.new_title("Agents/bot/new"), Some("new"));
}

#[test]
fn the_whole_vault_reaches_every_entry_but_the_recycle_bins() {
    let mut fixture = Fixture::new();
    let dev = fixture.group(fixture.root, "Dev");
    let bank = fixture.add_titled(fixture.root, "bank");
    let deploy = fixture.add_titled(dev, "deploy");
    let loose = fixture.add_titled(fixture.agents, "loose");
    let gateway_group = fixture
        .workspace
        .agent_settings(fixture.vault)
        .unwrap()
        .pairing(&fixture.gateway)
        .unwrap()
        .group();
    let gateways = fixture.add_titled(gateway_group, "gateways");
    let deleted = fixture.deleted(dev, "old");
    let root = fixture.root;
    fixture.give(vec![root]);

    let scope = fixture.scope();

    let vault = fixture
        .workspace
        .readable_vault(fixture.vault)
        .unwrap()
        .vault();
    let bin = vault.group(vault.recycle_bin().unwrap()).unwrap();
    let in_bin: Vec<EntryId> = bin.all_entries().map(|entry| entry.id()).collect();
    let mut expected: Vec<String> = vault
        .root()
        .all_entries()
        .map(|entry| entry.id())
        .filter(|id| !in_bin.contains(id))
        .map(|id| id.to_hex())
        .collect();
    let mut reached: Vec<String> = scope
        .entries()
        .iter()
        .map(|readable| readable.entry.id().to_hex())
        .collect();
    reached.sort();
    expected.sort();
    assert_eq!(reached, expected);
    assert!(in_bin.contains(&deleted));
    for id in [bank, deploy, loose, gateways] {
        assert!(scope.entry(id).is_some());
    }
    assert!(scope.entry(deleted).is_none());
    assert_eq!(scope.find("bank").unwrap().entry.id(), bank);
    assert_eq!(scope.find("Dev/deploy").unwrap().entry.id(), deploy);
    assert_eq!(scope.find("Agents/loose").unwrap().entry.id(), loose);
    assert_eq!(scope.own_path(), Some("Agents/bot/"));
}

#[test]
fn a_path_shared_with_an_entry_outside_the_scope_is_not_ambiguous() {
    let mut fixture = Fixture::new();
    let dev = fixture.group(fixture.root, "Dev");
    let other_dev = fixture.group(fixture.root, "Dev");
    let mine = fixture.add_titled(dev, "token");
    fixture.add_titled(other_dev, "token");
    fixture.give(vec![dev]);

    assert_eq!(fixture.scope().find("Dev/token").unwrap().entry.id(), mine);

    fixture.give(vec![dev, other_dev]);
    assert_eq!(
        fixture.scope().find("Dev/token").unwrap_err(),
        Lookup::Ambiguous
    );
}

#[test]
fn a_group_and_a_group_inside_it_both_given_reach_each_entry_once() {
    let mut fixture = Fixture::new();
    let dev = fixture.group(fixture.root, "Dev");
    let github = fixture.group(dev, "GitHub");
    fixture.add_titled(github, "token");
    let root = fixture.root;
    fixture.give(vec![github, dev, root]);

    let scope = fixture.scope();

    assert_eq!(
        scope.find("Dev/GitHub/token").unwrap().path,
        "Dev/GitHub/token"
    );
}

#[test]
fn a_group_is_named_by_its_path_from_the_root_group() {
    let mut fixture = Fixture::new();
    let dev = fixture.group(fixture.root, "Dev");
    let github = fixture.group(dev, "GitHub");
    fixture.group(fixture.root, "Twice");
    fixture.group(fixture.root, "Twice");
    let old = fixture.group(fixture.root, "Old");
    fixture.workspace.delete_group(fixture.vault, old).unwrap();
    let vault = fixture
        .workspace
        .readable_vault(fixture.vault)
        .unwrap()
        .vault();

    assert_eq!(group_at_path(vault, "Dev/GitHub"), Ok(github));
    assert_eq!(group_at_path(vault, " Dev / GitHub/ "), Ok(github));
    assert_eq!(group_at_path(vault, "/"), Ok(fixture.root));
    assert_eq!(group_path(vault, github).as_deref(), Some("Dev/GitHub"));
    assert_eq!(group_path(vault, fixture.root).as_deref(), Some(""));
    // Only `/` names the whole Vault: a path left empty, as an unset variable, names nothing.
    for blank in ["", "  ", "//"] {
        assert_eq!(group_at_path(vault, blank), Err(GroupPathError::Blank));
    }
    assert_eq!(
        group_at_path(vault, "Dev/GitLab"),
        Err(GroupPathError::Unknown("Dev/GitLab".to_owned()))
    );
    assert_eq!(
        group_at_path(vault, "Twice"),
        Err(GroupPathError::Ambiguous("Twice".to_owned()))
    );
    let bin = vault.recycle_bin().unwrap();
    let bin_path = group_path(vault, bin).unwrap();
    assert!(matches!(
        group_at_path(vault, &bin_path),
        Err(GroupPathError::InRecycleBin(_))
    ));
    assert!(matches!(
        group_at_path(vault, &format!("{bin_path}/Old")),
        Err(GroupPathError::InRecycleBin(_))
    ));
}

struct NoClipboard;

impl Clipboard for NoClipboard {
    fn read_text(&self) -> Option<String> {
        None
    }

    fn write_text(&mut self, _text: &str, _sensitive: bool) {}

    fn clear(&mut self) {}
}

#[test]
fn an_entry_or_a_group_hidden_from_agents_is_out_of_scope_until_its_mark_is_cleared() {
    let mut fixture = Fixture::new();
    let dev = fixture.group(fixture.root, "Dev");
    let github = fixture.group(dev, "GitHub");
    let ci = fixture.group(github, "CI");
    fixture.give(vec![fixture.root]);
    fixture.add_titled(dev, "npm");
    let token = fixture.add_titled(github, "token");
    fixture.add_titled(ci, "deploy key");
    fixture.add_titled(fixture.own, "mine");

    let workspace = &mut fixture.workspace;
    workspace
        .set_entry_hidden_from_agents(fixture.vault, token, true)
        .unwrap();
    workspace
        .set_group_hidden_from_agents(fixture.vault, ci, true)
        .unwrap();
    let hidden = seen(&fixture.scope());
    let workspace = &mut fixture.workspace;
    workspace
        .set_entry_hidden_from_agents(fixture.vault, token, false)
        .unwrap();
    workspace
        .set_group_hidden_from_agents(fixture.vault, ci, false)
        .unwrap();
    let cleared = seen(&fixture.scope());

    let paths = |seen: &[(String, bool)]| -> Vec<String> {
        seen.iter()
            .map(|(path, _)| path.clone())
            .filter(|path| path.starts_with("Dev/") || path.starts_with("Agents/"))
            .collect()
    };
    assert_eq!(paths(&hidden), ["Agents/bot/mine", "Dev/npm"]);
    assert_eq!(
        paths(&cleared),
        [
            "Agents/bot/mine",
            "Dev/GitHub/CI/deploy key",
            "Dev/GitHub/token",
            "Dev/npm"
        ]
    );
}

#[test]
fn a_hidden_entry_is_unknown_by_uuid_and_by_path_and_makes_no_path_ambiguous() {
    let mut fixture = Fixture::new();
    let visible = fixture.add_titled(fixture.shared, "token");
    let twin = fixture.add_titled(fixture.shared, "token");
    fixture
        .workspace
        .set_entry_hidden_from_agents(fixture.vault, twin, true)
        .unwrap();
    let scope = fixture.scope();

    assert!(scope.entry(twin).is_none());
    assert_eq!(scope.find(&twin.to_hex()).err(), Some(Lookup::Unknown));
    assert_eq!(
        scope
            .find("Agents/shared/token")
            .map(|found| found.entry.id()),
        Ok(visible)
    );
    assert_eq!(
        scope.resolve(&format!("{}#password", twin.to_hex())).err(),
        Some(ReferenceError::Unknown(format!(
            "{}#password",
            twin.to_hex()
        )))
    );
}

#[test]
fn a_pairing_whose_own_subgroup_is_hidden_has_nowhere_to_create() {
    let mut fixture = Fixture::new();
    let agents = fixture.agents;
    for hidden in [fixture.own, agents] {
        fixture
            .workspace
            .set_group_hidden_from_agents(fixture.vault, hidden, true)
            .unwrap();
        let scope = fixture.scope();
        assert_eq!(scope.own_path(), None);
        assert_eq!(scope.new_title("Agents/bot/token"), None);
        drop(scope);
        fixture
            .workspace
            .set_group_hidden_from_agents(fixture.vault, hidden, false)
            .unwrap();
    }
    assert_eq!(fixture.scope().own_path(), Some("Agents/bot/"));
}

#[test]
fn a_group_hidden_from_agents_cant_be_named_for_a_pairing_scope() {
    let mut fixture = Fixture::new();
    let private = fixture.group(fixture.root, "Private");
    let mail = fixture.group(private, "Mail");
    fixture
        .workspace
        .set_group_hidden_from_agents(fixture.vault, private, true)
        .unwrap();
    let vault = fixture
        .workspace
        .readable_vault(fixture.vault)
        .unwrap()
        .vault();

    assert_eq!(
        group_at_path(vault, "Private"),
        Err(GroupPathError::HiddenFromAgents("Private".to_owned()))
    );
    assert_eq!(
        group_at_path(vault, "Private/Mail"),
        Err(GroupPathError::HiddenFromAgents("Private/Mail".to_owned()))
    );
    assert_eq!(group_path(vault, mail).as_deref(), Some("Private/Mail"));
}
