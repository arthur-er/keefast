//! Agent settings kept in the Vault's custom data (ADR 0005 update 2026-11-16, ADR 0016): the
//! Agent group, the Default agent policy, Agent pairings with their Pairing scopes and Standing
//! approvals, Agent access decisions, and the marks set on Groups and Entries (Hidden from
//! Agents, Always ask). Each is read back after the Vault is saved and opened again, and survives
//! a Merge with changes made elsewhere.

mod support;

use std::sync::Arc;
use std::time::Duration;

use keefast_agent::{
    AgentCredential, AgentDecision, AgentPairing, AgentSettings, AgentSettingsError,
    AgentSettingsExt, AgentUse, DefaultAgentPolicy, NewAgentPairing, PairingKind, StandingApproval,
    StandingApprovalsExt,
};
use keefast_core::{EntryFields, EntryId, GroupId, Timestamp};
use keefast_workspace::{VaultId, Workspace};
use support::{FakeClock, KEEPASSXC_KDBX4, VaultFile};

const TOKEN: &str = "kfa_the-pairings-token";

/// A Vault file whose Vault has an Agent group, `Agents`, with subgroups `claude` and `shared`.
fn vault_with_agent_group(clock: &Arc<FakeClock>) -> (VaultFile, [GroupId; 3]) {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (mut workspace, vault) = file.open(clock);
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let agents = workspace.create_group(vault, root, "Agents").unwrap();
    let claude = workspace.create_group(vault, agents, "claude").unwrap();
    let shared = workspace.create_group(vault, agents, "shared").unwrap();
    workspace.set_agent_group(vault, agents).unwrap();
    workspace.save_vault(vault).unwrap();
    (file, [agents, claude, shared])
}

fn pairing_named(name: &str, group: GroupId, scope: Vec<GroupId>) -> NewAgentPairing {
    NewAgentPairing {
        name: name.to_owned(),
        group,
        scope,
        can_create: true,
        credential: AgentCredential::token(TOKEN),
        kind: PairingKind::Agent,
    }
}

fn pairing_names(workspace: &Workspace, vault: VaultId) -> Vec<String> {
    let settings = workspace.agent_settings(vault).unwrap();
    settings
        .pairings()
        .iter()
        .map(|p| p.name().to_owned())
        .collect()
}

#[test]
fn the_agent_group_and_default_agent_policy_are_read_back_after_a_save() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (mut workspace, vault) = file.open(&clock);
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let group = workspace.create_group(vault, root, "Agents").unwrap();

    workspace.set_agent_group(vault, group).unwrap();
    workspace
        .set_default_agent_policy(vault, DefaultAgentPolicy::Deny)
        .unwrap();
    workspace.save_vault(vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    assert_eq!(settings.agent_group(), Some(group));
    assert_eq!(settings.default_agent_policy(), DefaultAgentPolicy::Deny);
}

#[test]
fn a_vault_without_agent_settings_has_no_agent_group_and_asks() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));

    let settings: AgentSettings = workspace.agent_settings(vault).unwrap();

    assert_eq!(settings.agent_group(), None);
    assert_eq!(settings.default_agent_policy(), DefaultAgentPolicy::Ask);
}

#[test]
fn an_agent_pairing_is_read_back_after_a_save() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, claude, shared]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);

    let made = workspace
        .add_agent_pairing(vault, pairing_named("claude", claude, vec![shared]))
        .unwrap();
    workspace.save_vault(vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    let [pairing] = settings.pairings() else {
        panic!("expected one pairing, got {:?}", settings.pairings());
    };
    assert_eq!(pairing.id(), made.id());
    assert_eq!(pairing.name(), "claude");
    assert_eq!(pairing.group(), claude);
    assert_eq!(pairing.scope(), [shared]);
    assert!(pairing.can_create());
    assert!(pairing.credential().accepts_token(TOKEN));
    assert!(!pairing.credential().accepts_token("kfa_another-token"));
}

#[test]
fn a_pairings_token_is_kept_in_the_vault_only_as_a_hash() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, claude, _]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);

    workspace
        .add_agent_pairing(vault, pairing_named("claude", claude, vec![]))
        .unwrap();

    let custom_data: Vec<(String, String)> = workspace
        .readable_vault(vault)
        .unwrap()
        .vault()
        .custom_data()
        .collect();
    assert!(
        custom_data
            .iter()
            .all(|(key, value)| !key.contains(TOKEN) && !value.contains(TOKEN))
    );
}

#[test]
fn an_agent_pairing_can_be_found_by_its_token() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [agents, claude, _]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let codex_group = workspace.create_group(vault, agents, "codex").unwrap();
    workspace
        .add_agent_pairing(vault, pairing_named("claude", claude, vec![]))
        .unwrap();
    let mut codex = pairing_named("codex", codex_group, vec![]);
    codex.credential = AgentCredential::token("kfa_codexs-token");
    workspace.add_agent_pairing(vault, codex).unwrap();

    let settings = workspace.agent_settings(vault).unwrap();

    let found = settings.pairing_with_token("kfa_codexs-token").unwrap();
    assert_eq!(found.name(), "codex");
    assert!(settings.pairing_with_token("kfa_nobodys-token").is_none());
}

#[test]
fn a_revoked_pairing_stays_revoked_through_a_merge_with_a_copy_that_still_has_it() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, claude, _]) = vault_with_agent_group(&clock);
    let (mut desktop, vault) = file.open(&clock);
    let pairing = desktop
        .add_agent_pairing(vault, pairing_named("claude", claude, vec![]))
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);

    clock.advance(Duration::from_secs(60));
    desktop.revoke_agent_pairing(vault, pairing.id()).unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    assert!(pairing_names(&reopened, vault).is_empty());
    assert!(pairing_names(&host, host_vault).is_empty());
    let settings = reopened.agent_settings(vault).unwrap();
    assert!(settings.pairing_with_token(TOKEN).is_none());
}

#[test]
fn pairings_made_on_two_copies_of_the_vault_are_both_kept_after_a_merge() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [agents, claude, _]) = vault_with_agent_group(&clock);
    let (mut desktop, vault) = file.open(&clock);
    let (mut host, host_vault) = file.open(&clock);
    let codex = host.create_group(host_vault, agents, "codex").unwrap();

    desktop
        .add_agent_pairing(vault, pairing_named("claude", claude, vec![]))
        .unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.add_agent_pairing(host_vault, pairing_named("codex", codex, vec![]))
        .unwrap();
    host.save_vault(host_vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    assert_eq!(pairing_names(&reopened, vault), ["claude", "codex"]);
}

/// A Vault file with an Agent group whose `claude` subgroup holds an Entry `token`, and an
/// Agent pairing for it.
fn vault_with_paired_entry(clock: &Arc<FakeClock>) -> (VaultFile, AgentPairing, EntryId) {
    let (file, [_, claude, _]) = vault_with_agent_group(clock);
    let (mut workspace, vault) = file.open(clock);
    let pairing = workspace
        .add_agent_pairing(vault, pairing_named("claude", claude, vec![]))
        .unwrap();
    let fields = EntryFields {
        title: "token".to_owned(),
        ..EntryFields::default()
    };
    let entry = workspace.create_entry(vault, claude, &fields).unwrap();
    workspace.save_vault(vault).unwrap();
    (file, pairing, entry)
}

fn gh() -> AgentUse {
    AgentUse::Program("gh".to_owned())
}

#[test]
fn an_agent_access_decision_is_read_back_after_a_save_for_its_pairing_entry_and_program() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, entry) = vault_with_paired_entry(&clock);
    let (mut workspace, vault) = file.open(&clock);

    workspace
        .remember_agent_decision(vault, entry, pairing.id(), &gh(), AgentDecision::Allow)
        .unwrap();
    let api = AgentUse::Host("api.github.com".to_owned());
    workspace
        .remember_agent_decision(vault, entry, pairing.id(), &api, AgentDecision::Deny)
        .unwrap();
    workspace.save_vault(vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    assert_eq!(
        settings.decision(entry, pairing.id(), &gh()),
        Some(AgentDecision::Allow)
    );
    assert_eq!(
        settings.decision(entry, pairing.id(), &api),
        Some(AgentDecision::Deny)
    );
    let curl = AgentUse::Program("curl".to_owned());
    assert_eq!(settings.decision(entry, pairing.id(), &curl), None);
    let decisions: Vec<_> = settings
        .decisions_on(entry)
        .map(|decision| (decision.agent_use.clone(), decision.decision))
        .collect();
    assert_eq!(
        decisions,
        [(api, AgentDecision::Deny), (gh(), AgentDecision::Allow)]
    );
}

#[test]
fn a_decision_for_one_pairing_is_not_another_pairings() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, entry) = vault_with_paired_entry(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let other = workspace
        .add_agent_pairing(vault, pairing_named("codex", pairing.group(), vec![]))
        .unwrap();

    workspace
        .remember_agent_decision(vault, entry, pairing.id(), &gh(), AgentDecision::Allow)
        .unwrap();

    let settings = workspace.agent_settings(vault).unwrap();
    assert_eq!(settings.decision(entry, other.id(), &gh()), None);
}

#[test]
fn decisions_remembered_on_two_copies_of_the_vault_are_both_kept_after_a_merge() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, entry) = vault_with_paired_entry(&clock);
    let (mut desktop, vault) = file.open(&clock);
    let (mut laptop, laptop_vault) = file.open(&clock);
    let api = AgentUse::Host("api.github.com".to_owned());

    desktop
        .remember_agent_decision(vault, entry, pairing.id(), &gh(), AgentDecision::Allow)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    laptop
        .remember_agent_decision(
            laptop_vault,
            entry,
            pairing.id(),
            &api,
            AgentDecision::Allow,
        )
        .unwrap();
    laptop.save_vault(laptop_vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    assert_eq!(
        settings.decision(entry, pairing.id(), &gh()),
        Some(AgentDecision::Allow)
    );
    assert_eq!(
        settings.decision(entry, pairing.id(), &api),
        Some(AgentDecision::Allow)
    );
}

#[test]
fn a_forgotten_decision_stays_forgotten_through_a_merge_with_a_copy_that_still_has_it() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, entry) = vault_with_paired_entry(&clock);
    let (mut desktop, vault) = file.open(&clock);
    desktop
        .remember_agent_decision(vault, entry, pairing.id(), &gh(), AgentDecision::Allow)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);

    clock.advance(Duration::from_secs(60));
    desktop
        .forget_agent_decision(vault, entry, pairing.id(), &gh())
        .unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    assert_eq!(settings.decision(entry, pairing.id(), &gh()), None);
    assert_eq!(settings.decisions_on(entry).count(), 0);
}

#[test]
fn creating_a_pairing_makes_its_subgroup_and_gives_its_token_once() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [agents, _, shared]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);

    let created = workspace
        .create_agent_pairing(vault, "codex", vec![shared], true)
        .unwrap();
    workspace.save_vault(vault).unwrap();

    assert!(created.token.starts_with(keefast_agent::TOKEN_PREFIX));
    let (reopened, vault) = file.open(&clock);
    let open = reopened.readable_vault(vault).unwrap();
    let group = open.vault().group(created.pairing.group()).unwrap();
    assert_eq!(group.name(), "codex");
    let agent_group = open.vault().group(agents).unwrap();
    assert!(agent_group.groups().iter().any(|g| g.id() == group.id()));
    let settings = reopened.agent_settings(vault).unwrap();
    let pairing = settings.pairing_with_token(&created.token).unwrap();
    assert_eq!(pairing.name(), "codex");
    assert_eq!(pairing.scope(), [shared]);
    assert!(pairing.can_create());
    let custom_data: Vec<(String, String)> = open.vault().custom_data().collect();
    assert!(
        custom_data
            .iter()
            .all(|(_, value)| !value.contains(created.token.as_str()))
    );
}

#[test]
fn a_pairing_made_again_after_a_revoke_gets_the_subgroup_its_entries_were_left_in() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, claude, _]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let first = workspace
        .create_agent_pairing(vault, "claude", vec![], false)
        .unwrap();
    workspace
        .revoke_agent_pairing(vault, first.pairing.id())
        .unwrap();

    let again = workspace
        .create_agent_pairing(vault, "claude", vec![], false)
        .unwrap();

    assert_eq!(first.pairing.group(), claude);
    assert_eq!(again.pairing.group(), claude);
    assert_ne!(again.token, first.token);
}

/// A Group directly in the Agent group: its id, its name and the titles of its Entries.
type Subgroup = (GroupId, String, Vec<String>);

/// What a refused pairing must leave as it was: the Vault's custom data, where pairings are
/// kept, and each Group directly in the Agent group with the titles of its Entries.
fn agent_group_and_pairings(
    workspace: &Workspace,
    vault: VaultId,
    agents: GroupId,
) -> (Vec<(String, String)>, Vec<Subgroup>) {
    let open = workspace.readable_vault(vault).unwrap().vault();
    let subgroups = open
        .group(agents)
        .unwrap()
        .groups()
        .iter()
        .map(|group| {
            let titles = group.entries().iter().map(|e| e.title().to_owned());
            (group.id(), group.name().to_owned(), titles.collect())
        })
        .collect();
    (open.custom_data().collect(), subgroups)
}

#[test]
fn a_pairing_named_as_a_live_pairings_renamed_subgroup_is_refused_and_changes_nothing() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [agents, _, _]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let codex = workspace
        .create_agent_pairing(vault, "codex", vec![], true)
        .unwrap();
    let subgroup = codex.pairing.group();
    workspace
        .create_entry(vault, subgroup, &titled("codex's login"))
        .unwrap();
    // Renamed in the app, it stays codex's own subgroup: a pairing holds its own by id.
    workspace.rename_group(vault, subgroup, "twin").unwrap();
    let before = agent_group_and_pairings(&workspace, vault, agents);

    let as_agent = workspace
        .create_agent_pairing(vault, "twin", vec![], true)
        .unwrap_err();
    let as_gateway = workspace
        .create_gateway_pairing(vault, "twin", vec![], true)
        .unwrap_err();

    let held = AgentSettingsError::SubgroupTaken {
        group: "Agents/twin".to_owned(),
        pairing: "codex".to_owned(),
    };
    assert_eq!(as_agent, held);
    assert_eq!(as_gateway, held);
    assert_eq!(
        held.to_string(),
        "the Group “Agents/twin” is the own subgroup of the pairing “codex”: give this pairing \
         another name, or rename that Group first"
    );
    assert_eq!(agent_group_and_pairings(&workspace, vault, agents), before);
    assert_eq!(pairing_names(&workspace, vault), ["codex"]);
    let settings = workspace.agent_settings(vault).unwrap();
    assert_eq!(settings.pairings()[0].group(), subgroup);
}

/// Pairs `holder`, of `kind`, and renames its own subgroup to `twin`, beside a free Group
/// `twin` made directly in the Agent group before it if `free_first`, after it if not. Then
/// pairs an Agent and a Gateway called `twin`, and says what each was answered and whether the
/// Agent group and the pairings were left as they were.
fn pair_beside_two_twins(
    kind: PairingKind,
    free_first: bool,
) -> [Result<GroupId, AgentSettingsError>; 2] {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [agents, _, _]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let free = free_first.then(|| workspace.create_group(vault, agents, "twin").unwrap());
    let holder = workspace
        .create_pairing(vault, kind, "holder", vec![], true)
        .unwrap();
    let held = holder.pairing.group();
    workspace.rename_group(vault, held, "twin").unwrap();
    let free = free.unwrap_or_else(|| workspace.create_group(vault, agents, "twin").unwrap());
    let twins: Vec<GroupId> = agent_group_and_pairings(&workspace, vault, agents)
        .1
        .into_iter()
        .filter(|(_, name, _)| name == "twin")
        .map(|(id, _, _)| id)
        .collect();
    let order = if free_first {
        [free, held]
    } else {
        [held, free]
    };
    assert_eq!(
        twins, order,
        "the Agent group's Groups called twin, in order"
    );
    let before = agent_group_and_pairings(&workspace, vault, agents);

    let answers = [PairingKind::Agent, PairingKind::Gateway].map(|kind| {
        workspace
            .create_pairing(vault, kind, "twin", vec![], true)
            .map(|created| created.pairing.group())
    });

    if answers.iter().all(Result::is_err) {
        assert_eq!(agent_group_and_pairings(&workspace, vault, agents), before);
        assert_eq!(pairing_names(&workspace, vault), ["holder"]);
    }
    answers
}

fn held_by_holder() -> Result<GroupId, AgentSettingsError> {
    Err(AgentSettingsError::SubgroupTaken {
        group: "Agents/twin".to_owned(),
        pairing: "holder".to_owned(),
    })
}

#[test]
fn a_pairing_is_refused_when_the_second_group_of_its_name_is_a_live_pairings_own_subgroup() {
    for kind in [PairingKind::Agent, PairingKind::Gateway] {
        assert_eq!(
            pair_beside_two_twins(kind, true),
            [held_by_holder(), held_by_holder()],
            "held by a {kind:?} pairing"
        );
    }
}

#[test]
fn a_pairing_is_refused_when_the_first_group_of_its_name_is_a_live_pairings_own_subgroup() {
    for kind in [PairingKind::Agent, PairingKind::Gateway] {
        assert_eq!(
            pair_beside_two_twins(kind, false),
            [held_by_holder(), held_by_holder()],
            "held by a {kind:?} pairing"
        );
    }
}

#[test]
fn a_pairing_named_as_a_revoked_pairings_renamed_subgroup_takes_it_on() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let codex = workspace
        .create_agent_pairing(vault, "codex", vec![], true)
        .unwrap();
    let subgroup = codex.pairing.group();
    workspace.rename_group(vault, subgroup, "twin").unwrap();
    workspace
        .revoke_agent_pairing(vault, codex.pairing.id())
        .unwrap();

    let twin = workspace
        .create_gateway_pairing(vault, "twin", vec![], true)
        .unwrap();

    assert_eq!(twin.pairing.group(), subgroup);
}

#[test]
fn a_pairing_needs_an_agent_group_and_a_name_no_other_pairing_has() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (mut workspace, vault) = file.open(&clock);
    assert_eq!(
        workspace
            .create_agent_pairing(vault, "claude", vec![], false)
            .unwrap_err(),
        AgentSettingsError::NoAgentGroup
    );

    let (file, _) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    workspace
        .create_agent_pairing(vault, "claude", vec![], false)
        .unwrap();
    let refused = |workspace: &mut Workspace, name: &str| {
        workspace
            .create_agent_pairing(vault, name, vec![], false)
            .unwrap_err()
    };
    assert_eq!(
        refused(&mut workspace, " claude "),
        AgentSettingsError::PairingNameTaken("claude".to_owned())
    );
    assert_eq!(
        refused(&mut workspace, "  "),
        AgentSettingsError::PairingNameEmpty
    );
    assert_eq!(
        refused(&mut workspace, "a/b"),
        AgentSettingsError::PairingNameHasSlash
    );
}

#[test]
fn which_groups_a_pairing_reaches_and_whether_it_creates_can_be_changed() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, _, shared]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let created = workspace
        .create_agent_pairing(vault, "claude", vec![], false)
        .unwrap();

    workspace
        .set_agent_pairing_access(vault, created.pairing.id(), vec![shared], true)
        .unwrap();
    workspace.save_vault(vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    let pairing = settings.pairing(created.pairing.id()).unwrap();
    assert_eq!(pairing.scope(), [shared]);
    assert!(pairing.can_create());
    assert!(pairing.credential().accepts_token(&created.token));
}

#[test]
fn an_entrys_allowed_hosts_are_kept_tidy_and_read_back_after_a_save() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _, entry) = vault_with_paired_entry(&clock);
    let (mut workspace, vault) = file.open(&clock);

    let kept = workspace
        .set_agent_allowed_hosts(
            vault,
            entry,
            &[
                " API.GitHub.com. ".to_owned(),
                "https://uploads.github.com/repos".to_owned(),
                "*.githubusercontent.com".to_owned(),
                "api.github.com".to_owned(),
                "[::1]".to_owned(),
            ],
        )
        .unwrap();
    workspace.save_vault(vault).unwrap();

    let expected = [
        "api.github.com",
        "uploads.github.com",
        "*.githubusercontent.com",
        "[::1]",
    ];
    assert_eq!(kept, expected);
    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    assert_eq!(settings.allowed_hosts(entry), expected);
}

#[test]
fn a_host_that_isnt_one_is_refused_and_nothing_changes() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _, entry) = vault_with_paired_entry(&clock);
    let (mut workspace, vault) = file.open(&clock);
    workspace
        .set_agent_allowed_hosts(vault, entry, &["api.github.com".to_owned()])
        .unwrap();

    for bad in ["", "api.github.com:443", "*", "*.com.*", "two words", "a/b"] {
        let refused = workspace.set_agent_allowed_hosts(
            vault,
            entry,
            &["example.com".to_owned(), bad.to_owned()],
        );
        assert!(
            matches!(refused, Err(AgentSettingsError::NotAHost(_))),
            "{bad:?} was {refused:?}"
        );
    }
    let settings = workspace.agent_settings(vault).unwrap();
    assert_eq!(settings.allowed_hosts(entry), ["api.github.com"]);
}

#[test]
fn allowed_hosts_changed_on_another_copy_later_win_a_merge_and_emptied_ones_stay_empty() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _, entry) = vault_with_paired_entry(&clock);
    let (mut desktop, vault) = file.open(&clock);
    desktop
        .set_agent_allowed_hosts(vault, entry, &["api.github.com".to_owned()])
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);

    clock.advance(Duration::from_secs(60));
    desktop.set_agent_allowed_hosts(vault, entry, &[]).unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    assert!(settings.allowed_hosts(entry).is_empty());
}

#[test]
fn agents_may_reveal_is_read_back_after_a_save_and_taking_it_off_later_wins_a_merge() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _, entry) = vault_with_paired_entry(&clock);
    let (mut desktop, vault) = file.open(&clock);
    assert!(
        !desktop
            .agent_settings(vault)
            .unwrap()
            .agents_may_reveal(entry)
    );
    desktop.set_agents_may_reveal(vault, entry, true).unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);
    assert!(
        host.agent_settings(host_vault)
            .unwrap()
            .agents_may_reveal(entry)
    );

    clock.advance(Duration::from_secs(60));
    desktop.set_agents_may_reveal(vault, entry, false).unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    assert!(
        !reopened
            .agent_settings(vault)
            .unwrap()
            .agents_may_reveal(entry)
    );
}

#[test]
fn a_gateway_pairing_keeps_its_kind_through_a_save_and_a_merge() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, _, shared]) = vault_with_agent_group(&clock);
    let (mut desktop, vault) = file.open(&clock);
    let (mut host, host_vault) = file.open(&clock);

    let created = desktop
        .create_gateway_pairing(vault, "agentes", vec![shared], true)
        .unwrap();
    desktop
        .create_agent_pairing(vault, "codex", vec![], false)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        let settings = workspace.agent_settings(vault).unwrap();
        let gateway = settings.pairing_with_token(&created.token).unwrap();
        assert_eq!(gateway.name(), "agentes");
        assert_eq!(gateway.kind(), PairingKind::Gateway);
        assert_eq!(gateway.scope(), [shared]);
        assert!(gateway.can_create());
        let codex = settings
            .pairings()
            .iter()
            .find(|p| p.name() == "codex")
            .unwrap();
        assert_eq!(codex.kind(), PairingKind::Agent);
    }
}

#[test]
fn a_pairing_stored_without_a_kind_reads_as_an_agent_pairing() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, claude, _]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let stored = serde_json::json!({
        "name": "claude",
        "group": claude.to_hex(),
        "token_sha256": "00",
    });

    workspace
        .set_vault_custom_data(
            vault,
            &[(
                "keefast_AGENT_PAIRING_0123456789abcdef".to_owned(),
                stored.to_string(),
            )],
        )
        .unwrap();

    let settings = workspace.agent_settings(vault).unwrap();
    let [pairing] = settings.pairings() else {
        panic!("expected one pairing, got {:?}", settings.pairings());
    };
    assert_eq!(pairing.kind(), PairingKind::Agent);
}

#[test]
fn a_gateway_pairing_shares_the_names_of_agent_pairings() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    workspace
        .create_agent_pairing(vault, "agentes", vec![], false)
        .unwrap();

    let refused = workspace
        .create_gateway_pairing(vault, "agentes", vec![], false)
        .unwrap_err();

    assert_eq!(
        refused,
        AgentSettingsError::PairingNameTaken("agentes".to_owned())
    );
}

/// The titles of the Entries the pairing `id` reaches in `workspace`'s Vault, sorted.
fn reached(
    workspace: &Workspace,
    vault: VaultId,
    id: &keefast_agent::AgentPairingId,
) -> Vec<String> {
    let open = workspace.readable_vault(vault).unwrap();
    let scope = keefast_agent::PairingScope::of(open.vault(), id, PairingKind::Agent).unwrap();
    let mut titles: Vec<String> = scope
        .entries()
        .iter()
        .map(|readable| readable.entry.title().to_owned())
        .collect();
    titles.sort();
    titles
}

fn titled(title: &str) -> EntryFields {
    EntryFields {
        title: title.to_owned(),
        ..EntryFields::default()
    }
}

#[test]
fn a_pairing_saved_with_a_subgroup_list_opens_with_the_same_reach() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, claude, shared]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    workspace
        .create_entry(vault, claude, &titled("own"))
        .unwrap();
    workspace
        .create_entry(vault, shared, &titled("shared"))
        .unwrap();
    // As keefast stored pairings before a Pairing scope had an item of its own.
    let stored = serde_json::json!({
        "name": "claude",
        "group": claude.to_hex(),
        "readable": [shared.to_hex()],
        "create": true,
        "token_sha256": "00",
    });
    workspace
        .set_vault_custom_data(
            vault,
            &[(
                "keefast_AGENT_PAIRING_0123456789abcdef".to_owned(),
                stored.to_string(),
            )],
        )
        .unwrap();
    workspace.save_vault(vault).unwrap();

    let (mut reopened, vault) = file.open(&clock);
    let id = reopened.agent_settings(vault).unwrap().pairings()[0]
        .id()
        .clone();
    assert_eq!(
        reopened.agent_settings(vault).unwrap().pairings()[0].scope(),
        [shared]
    );
    assert_eq!(reached(&reopened, vault, &id), ["own", "shared"]);

    // Changing only its create right keeps the reach it was stored with.
    reopened
        .set_agent_pairing_access(vault, &id, vec![shared], false)
        .unwrap();
    assert_eq!(reached(&reopened, vault, &id), ["own", "shared"]);
}

#[test]
fn a_scope_of_groups_anywhere_and_the_whole_vault_is_read_back_after_a_save() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let dev = workspace.create_group(vault, root, "Dev").unwrap();
    let agent = workspace
        .create_agent_pairing(vault, "claude", vec![dev, dev], false)
        .unwrap();
    let gateway = workspace
        .create_gateway_pairing(vault, "agentes", vec![root], false)
        .unwrap();
    workspace.save_vault(vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    assert_eq!(settings.pairing(agent.pairing.id()).unwrap().scope(), [dev]);
    assert_eq!(
        settings.pairing(gateway.pairing.id()).unwrap().scope(),
        [root]
    );
}

#[test]
fn a_scope_changed_on_either_copy_survives_a_merge_with_a_change_made_on_the_other() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, _, shared]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let dev = workspace.create_group(vault, root, "Dev").unwrap();
    let created = workspace
        .create_agent_pairing(vault, "claude", vec![shared], false)
        .unwrap();
    workspace.save_vault(vault).unwrap();
    drop(workspace);
    let id = created.pairing.id().clone();

    // The scope changed on the desktop first, the create right on the host later: both stay.
    let (mut desktop, desktop_vault) = file.open(&clock);
    let (mut host, host_vault) = file.open(&clock);
    clock.advance(Duration::from_secs(60));
    desktop
        .set_agent_pairing_access(desktop_vault, &id, vec![dev], false)
        .unwrap();
    desktop.save_vault(desktop_vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_agent_pairing_access(host_vault, &id, vec![shared], true)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        let settings = workspace.agent_settings(vault).unwrap();
        let pairing = settings.pairing(&id).unwrap();
        assert_eq!(pairing.scope(), [dev]);
        assert!(pairing.can_create());
    }

    // Then the whole Vault on the host, and its create right taken back on the desktop.
    let (mut desktop, desktop_vault) = file.open(&clock);
    let (mut host, host_vault) = file.open(&clock);
    clock.advance(Duration::from_secs(60));
    host.set_agent_pairing_access(host_vault, &id, vec![root], true)
        .unwrap();
    host.save_vault(host_vault).unwrap();
    clock.advance(Duration::from_secs(60));
    desktop
        .set_agent_pairing_access(desktop_vault, &id, vec![dev], false)
        .unwrap();
    desktop.save_vault(desktop_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (desktop, desktop_vault)] {
        let settings = workspace.agent_settings(vault).unwrap();
        let pairing = settings.pairing(&id).unwrap();
        assert_eq!(pairing.scope(), [root]);
        assert!(!pairing.can_create());
    }
}

#[test]
fn an_emptied_scope_stays_empty_through_a_merge_and_doesnt_fall_back_to_a_subgroup_list() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, claude, shared]) = vault_with_agent_group(&clock);
    let (mut desktop, vault) = file.open(&clock);
    desktop
        .create_entry(vault, shared, &titled("shared"))
        .unwrap();
    let stored = serde_json::json!({
        "name": "claude",
        "group": claude.to_hex(),
        "readable": [shared.to_hex()],
        "token_sha256": "00",
    });
    desktop
        .set_vault_custom_data(
            vault,
            &[(
                "keefast_AGENT_PAIRING_0123456789abcdef".to_owned(),
                stored.to_string(),
            )],
        )
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let id = desktop.agent_settings(vault).unwrap().pairings()[0]
        .id()
        .clone();
    let (mut host, host_vault) = file.open(&clock);

    clock.advance(Duration::from_secs(60));
    desktop
        .set_agent_pairing_access(vault, &id, vec![], false)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        let settings = workspace.agent_settings(vault).unwrap();
        assert!(settings.pairing(&id).unwrap().scope().is_empty());
        assert!(reached(&workspace, vault, &id).is_empty());
    }
}

/// Stores `readable` as the subgroup list of a pairing `claude` with its own subgroup `claude`,
/// as keefast stored pairings before a Pairing scope had an item of its own; its id.
fn store_subgroup_list(
    workspace: &mut Workspace,
    vault: VaultId,
    claude: GroupId,
    readable: &[GroupId],
) -> keefast_agent::AgentPairingId {
    let hexes: Vec<String> = readable.iter().map(|group| group.to_hex()).collect();
    let stored = serde_json::json!({
        "name": "claude",
        "group": claude.to_hex(),
        "readable": hexes,
        "create": true,
        "token_sha256": "00",
    });
    workspace
        .set_vault_custom_data(
            vault,
            &[(
                "keefast_AGENT_PAIRING_0123456789abcdef".to_owned(),
                stored.to_string(),
            )],
        )
        .unwrap();
    workspace.agent_settings(vault).unwrap().pairings()[0]
        .id()
        .clone()
}

/// The subgroup list in the pairing `id`'s JSON, which an older keefast reads as its scope.
fn stored_subgroup_list(
    workspace: &Workspace,
    vault: VaultId,
    id: &keefast_agent::AgentPairingId,
) -> Vec<GroupId> {
    let key = format!("keefast_AGENT_PAIRING_{}", id.as_str());
    let (_, json) = workspace
        .readable_vault(vault)
        .unwrap()
        .vault()
        .custom_data()
        .find(|(item, _)| *item == key)
        .unwrap();
    let stored: serde_json::Value = serde_json::from_str(&json).unwrap();
    stored["readable"]
        .as_array()
        .map(|hexes| {
            hexes
                .iter()
                .filter_map(|hex| GroupId::from_hex(hex.as_str()?))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_subgroup_list_reaches_only_the_groups_still_in_the_agent_group() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [agents, claude, shared]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    workspace
        .create_entry(vault, claude, &titled("own"))
        .unwrap();
    workspace
        .create_entry(vault, shared, &titled("shared"))
        .unwrap();
    let id = store_subgroup_list(&mut workspace, vault, claude, &[shared]);
    assert_eq!(reached(&workspace, vault, &id), ["own", "shared"]);

    // Moved out of the Agent group, `shared` is cut off, as it always was.
    workspace.move_group(vault, shared, root).unwrap();
    assert_eq!(reached(&workspace, vault, &id), ["own"]);
    assert!(
        workspace
            .agent_settings(vault)
            .unwrap()
            .pairing(&id)
            .unwrap()
            .scope()
            .is_empty()
    );

    // Back in it, it is reached again.
    workspace.move_group(vault, shared, agents).unwrap();
    assert_eq!(reached(&workspace, vault, &id), ["own", "shared"]);

    // With another Group as the Agent group, neither is.
    let other = workspace.create_group(vault, root, "Other").unwrap();
    workspace.set_agent_group(vault, other).unwrap();
    assert!(reached(&workspace, vault, &id).is_empty());
}

#[test]
fn narrowing_a_subgroup_list_takes_the_removed_groups_out_of_it_for_an_older_keefast() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [agents, claude, shared]) = vault_with_agent_group(&clock);
    let (mut desktop, vault) = file.open(&clock);
    let team = desktop.create_group(vault, agents, "team").unwrap();
    let root = desktop.readable_vault(vault).unwrap().vault().root().id();
    let dev = desktop.create_group(vault, root, "Dev").unwrap();
    let id = store_subgroup_list(&mut desktop, vault, claude, &[shared, team]);
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);

    clock.advance(Duration::from_secs(60));
    desktop
        .set_agent_pairing_access(vault, &id, vec![team], true)
        .unwrap();
    assert_eq!(stored_subgroup_list(&desktop, vault, &id), [team]);
    // Widening it adds nothing to the list: an older keefast never reaches past it.
    desktop
        .set_agent_pairing_access(vault, &id, vec![team, dev, shared], true)
        .unwrap();
    assert_eq!(stored_subgroup_list(&desktop, vault, &id), [team]);
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        assert_eq!(stored_subgroup_list(&workspace, vault, &id), [team]);
        assert_eq!(
            workspace
                .agent_settings(vault)
                .unwrap()
                .pairing(&id)
                .unwrap()
                .scope(),
            [team, dev, shared]
        );
    }
}

/// A Vault file with an Agent pairing, `claude`, whose Pairing scope is the Whole Vault, and
/// Groups `Dev` and `Ops` at the root: the pairing's id and those Groups.
fn vault_with_whole_vault_pairing(
    clock: &Arc<FakeClock>,
) -> (VaultFile, keefast_agent::AgentPairingId, GroupId, GroupId) {
    let (file, _) = vault_with_agent_group(clock);
    let (mut workspace, vault) = file.open(clock);
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let dev = workspace.create_group(vault, root, "Dev").unwrap();
    let ops = workspace.create_group(vault, root, "Ops").unwrap();
    let created = workspace
        .create_agent_pairing(vault, "claude", vec![root], false)
        .unwrap();
    workspace.save_vault(vault).unwrap();
    (file, created.pairing.id().clone(), dev, ops)
}

fn approval(group: GroupId, ends_at: Option<i64>, shells: bool) -> StandingApproval {
    StandingApproval {
        group,
        ends_at: ends_at.map(Timestamp::from_unix_seconds),
        shells,
    }
}

fn approvals_of(
    workspace: &Workspace,
    vault: VaultId,
    pairing: &keefast_agent::AgentPairingId,
) -> Vec<StandingApproval> {
    let settings = workspace.agent_settings(vault).unwrap();
    let mut approvals: Vec<StandingApproval> = settings
        .standing_approvals(pairing)
        .filter_map(|item| item.approval().cloned())
        .collect();
    approvals.sort_by_key(|approval| approval.group.to_hex());
    approvals
}

fn sorted(mut approvals: Vec<StandingApproval>) -> Vec<StandingApproval> {
    approvals.sort_by_key(|approval| approval.group.to_hex());
    approvals
}

#[test]
fn standing_approvals_are_read_back_after_a_save_with_their_end_dates_and_shells_boxes() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, dev, ops) = vault_with_whole_vault_pairing(&clock);
    let (mut workspace, vault) = file.open(&clock);

    workspace
        .set_standing_approval(vault, &pairing, approval(dev, Some(1_900_086_400), false))
        .unwrap();
    workspace
        .set_standing_approval(vault, &pairing, approval(ops, None, true))
        .unwrap();
    workspace.save_vault(vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    assert_eq!(
        approvals_of(&reopened, vault, &pairing),
        sorted(vec![
            approval(dev, Some(1_900_086_400), false),
            approval(ops, None, true),
        ])
    );
}

#[test]
fn standing_approvals_given_to_two_groups_on_two_copies_are_both_kept_after_a_merge() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, dev, ops) = vault_with_whole_vault_pairing(&clock);
    let (mut desktop, vault) = file.open(&clock);
    let (mut laptop, laptop_vault) = file.open(&clock);

    desktop
        .set_standing_approval(vault, &pairing, approval(dev, None, false))
        .unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    laptop
        .set_standing_approval(
            laptop_vault,
            &pairing,
            approval(ops, Some(1_900_086_400), true),
        )
        .unwrap();
    laptop.save_vault(laptop_vault).unwrap();

    let both = sorted(vec![
        approval(dev, None, false),
        approval(ops, Some(1_900_086_400), true),
    ]);
    for (workspace, vault) in [file.open(&clock), (laptop, laptop_vault)] {
        assert_eq!(approvals_of(&workspace, vault, &pairing), both);
    }
}

#[test]
fn a_standing_approval_removed_on_one_copy_and_another_edited_on_the_other_keep_both_changes() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, dev, ops) = vault_with_whole_vault_pairing(&clock);
    let (mut workspace, vault) = file.open(&clock);
    workspace
        .set_standing_approval(vault, &pairing, approval(dev, None, false))
        .unwrap();
    workspace
        .set_standing_approval(vault, &pairing, approval(ops, None, false))
        .unwrap();
    workspace.save_vault(vault).unwrap();
    drop(workspace);

    // Removed on the desktop first, edited on the host later, and the other way round.
    for desktop_first in [true, false] {
        let (mut desktop, desktop_vault) = file.open(&clock);
        let (mut host, host_vault) = file.open(&clock);
        let mut remove_on_desktop = || {
            desktop
                .remove_standing_approval(desktop_vault, &pairing, dev)
                .unwrap();
            desktop.save_vault(desktop_vault).unwrap();
        };
        let mut edit_on_host = || {
            host.set_standing_approval(
                host_vault,
                &pairing,
                approval(ops, Some(1_900_086_400), true),
            )
            .unwrap();
            host.save_vault(host_vault).unwrap();
        };
        clock.advance(Duration::from_secs(60));
        if desktop_first {
            remove_on_desktop();
            clock.advance(Duration::from_secs(60));
            edit_on_host();
        } else {
            edit_on_host();
            clock.advance(Duration::from_secs(60));
            remove_on_desktop();
        }

        let (reopened, vault) = file.open(&clock);
        assert_eq!(
            approvals_of(&reopened, vault, &pairing),
            [approval(ops, Some(1_900_086_400), true)]
        );
        // Given back for the next round.
        let (mut workspace, vault) = file.open(&clock);
        clock.advance(Duration::from_secs(60));
        workspace
            .set_standing_approval(vault, &pairing, approval(dev, None, false))
            .unwrap();
        workspace
            .set_standing_approval(vault, &pairing, approval(ops, None, false))
            .unwrap();
        workspace.save_vault(vault).unwrap();
    }
}

#[test]
fn a_removed_standing_approval_stays_removed_through_a_merge_with_a_copy_that_still_has_it() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, dev, _) = vault_with_whole_vault_pairing(&clock);
    let (mut desktop, vault) = file.open(&clock);
    desktop
        .set_standing_approval(vault, &pairing, approval(dev, None, true))
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);

    clock.advance(Duration::from_secs(60));
    desktop
        .remove_standing_approval(vault, &pairing, dev)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        assert!(approvals_of(&workspace, vault, &pairing).is_empty());
    }
}

#[test]
fn a_standing_approval_removed_right_after_a_desktop_with_a_fast_clock_gave_it_stays_removed() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let fast = FakeClock::at_unix_seconds(1_900_000_000 + 3600);
    let (file, pairing, dev, _) = vault_with_whole_vault_pairing(&clock);
    let (mut desktop, vault) = file.open(&fast);
    desktop
        .set_standing_approval(vault, &pairing, approval(dev, None, true))
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);

    // A laptop whose clock is an hour behind the desktop's removes it a minute later.
    clock.advance(Duration::from_secs(60));
    let (mut laptop, laptop_vault) = file.open(&clock);
    laptop
        .remove_standing_approval(laptop_vault, &pairing, dev)
        .unwrap();
    laptop.save_vault(laptop_vault).unwrap();
    // The host, which still has it, Merges the file when it next saves.
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        assert!(approvals_of(&workspace, vault, &pairing).is_empty());
    }
}

#[test]
fn a_pairing_revoked_right_after_a_desktop_with_a_fast_clock_approved_it_keeps_no_standing_approval()
 {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let fast = FakeClock::at_unix_seconds(1_900_000_000 + 3600);
    let (file, pairing, dev, _) = vault_with_whole_vault_pairing(&clock);
    let (mut desktop, vault) = file.open(&fast);
    desktop
        .set_standing_approval(vault, &pairing, approval(dev, None, true))
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);

    clock.advance(Duration::from_secs(60));
    let (mut laptop, laptop_vault) = file.open(&clock);
    laptop.revoke_agent_pairing(laptop_vault, &pairing).unwrap();
    laptop.save_vault(laptop_vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        assert!(approvals_of(&workspace, vault, &pairing).is_empty());
        let settings = workspace.agent_settings(vault).unwrap();
        assert!(settings.pairing(&pairing).is_none());
    }
}

#[test]
fn a_pairing_made_again_after_a_revoke_takes_on_none_of_the_revoked_ones_standing_approvals() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, claude, _]) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let first = workspace
        .create_agent_pairing(vault, "claude", vec![], false)
        .unwrap();
    workspace
        .set_standing_approval(vault, first.pairing.id(), approval(claude, None, true))
        .unwrap();

    workspace
        .revoke_agent_pairing(vault, first.pairing.id())
        .unwrap();
    let again = workspace
        .create_agent_pairing(vault, "claude", vec![], false)
        .unwrap();
    workspace.save_vault(vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    assert_eq!(again.pairing.group(), claude);
    assert!(approvals_of(&reopened, vault, again.pairing.id()).is_empty());
    assert!(approvals_of(&reopened, vault, first.pairing.id()).is_empty());
}

/// The value of the item `pairing`'s Standing approval on `group` is kept in.
fn standing_item(
    workspace: &Workspace,
    vault: VaultId,
    pairing: &keefast_agent::AgentPairingId,
    group: GroupId,
) -> Option<String> {
    let key = format!(
        "keefast_AGENT_STANDING_{}_{}",
        pairing.as_str(),
        group.to_hex()
    );
    workspace
        .readable_vault(vault)
        .unwrap()
        .vault()
        .custom_data()
        .find(|(item, _)| *item == key)
        .map(|(_, value)| value)
}

#[test]
fn a_standing_approval_is_written_with_its_end_and_its_shells_box_spelled_out() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, dev, ops) = vault_with_whole_vault_pairing(&clock);
    let (mut workspace, vault) = file.open(&clock);

    workspace
        .set_standing_approval(vault, &pairing, approval(dev, None, false))
        .unwrap();
    workspace
        .set_standing_approval(vault, &pairing, approval(ops, Some(1_900_086_400), true))
        .unwrap();

    assert_eq!(
        standing_item(&workspace, vault, &pairing, dev).as_deref(),
        Some(r#"{"ends_at":null,"shells":false}"#)
    );
    assert_eq!(
        standing_item(&workspace, vault, &pairing, ops).as_deref(),
        Some(r#"{"ends_at":1900086400,"shells":true}"#)
    );
}

#[test]
fn a_change_rewrites_a_standing_approval_whole_dropping_what_this_version_cant_read() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, dev, _) = vault_with_whole_vault_pairing(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let key = format!(
        "keefast_AGENT_STANDING_{}_{}",
        pairing.as_str(),
        dev.to_hex()
    );
    workspace
        .set_vault_custom_data(
            vault,
            &[(
                key,
                r#"{"ends_at":null,"shells":false,"programs":["gh"]}"#.to_owned(),
            )],
        )
        .unwrap();

    workspace
        .set_standing_approval(vault, &pairing, approval(dev, None, true))
        .unwrap();

    assert_eq!(
        standing_item(&workspace, vault, &pairing, dev).as_deref(),
        Some(r#"{"ends_at":null,"shells":true}"#)
    );
    assert_eq!(
        approvals_of(&workspace, vault, &pairing),
        [approval(dev, None, true)]
    );
}

#[test]
fn a_standing_approval_goes_only_to_an_agent_pairing_still_paired() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _) = vault_with_agent_group(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let gateway = workspace
        .create_gateway_pairing(vault, "agentes", vec![root], false)
        .unwrap();
    let revoked = workspace
        .create_agent_pairing(vault, "claude", vec![root], false)
        .unwrap();
    workspace
        .revoke_agent_pairing(vault, revoked.pairing.id())
        .unwrap();

    for pairing in [gateway.pairing.id(), revoked.pairing.id()] {
        assert_eq!(
            workspace.set_standing_approval(vault, pairing, approval(root, None, false)),
            Err(AgentSettingsError::PairingNotFound)
        );
    }
}

#[test]
fn hidden_from_agents_on_a_group_and_an_entry_is_read_back_after_a_save() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _, entry) = vault_with_paired_entry(&clock);
    let (mut desktop, vault) = file.open(&clock);
    let root = desktop.readable_vault(vault).unwrap().vault().root().id();
    let private = desktop.create_group(vault, root, "Private").unwrap();
    let settings = desktop.agent_settings(vault).unwrap();
    assert!(!settings.group_marked_hidden(private));
    assert!(!settings.entry_marked_hidden(entry));

    desktop
        .set_group_hidden_from_agents(vault, private, true)
        .unwrap();
    desktop
        .set_entry_hidden_from_agents(vault, entry, true)
        .unwrap();
    desktop.save_vault(vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    assert!(settings.group_marked_hidden(private));
    assert!(settings.entry_marked_hidden(entry));
}

#[test]
fn hidden_from_agents_set_on_either_copy_survives_a_merge_with_a_change_made_on_the_other() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, [_, _, shared], entry) = {
        let (file, groups) = vault_with_agent_group(&clock);
        let (mut workspace, vault) = file.open(&clock);
        let entry = workspace
            .create_entry(vault, groups[1], &EntryFields::default())
            .unwrap();
        workspace.save_vault(vault).unwrap();
        (file, groups, entry)
    };

    // The Entry marked on the desktop, the Group on the host later: both stay.
    let (mut desktop, desktop_vault) = file.open(&clock);
    let (mut host, host_vault) = file.open(&clock);
    clock.advance(Duration::from_secs(60));
    desktop
        .set_entry_hidden_from_agents(desktop_vault, entry, true)
        .unwrap();
    desktop.save_vault(desktop_vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_group_hidden_from_agents(host_vault, shared, true)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        let settings = workspace.agent_settings(vault).unwrap();
        assert!(settings.entry_marked_hidden(entry));
        assert!(settings.group_marked_hidden(shared));
    }

    // Then the other way round: the Group cleared on the desktop, the Entry on the host.
    let (mut desktop, desktop_vault) = file.open(&clock);
    let (mut host, host_vault) = file.open(&clock);
    clock.advance(Duration::from_secs(60));
    desktop
        .set_group_hidden_from_agents(desktop_vault, shared, false)
        .unwrap();
    desktop.save_vault(desktop_vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_entry_hidden_from_agents(host_vault, entry, false)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        let settings = workspace.agent_settings(vault).unwrap();
        assert!(!settings.entry_marked_hidden(entry));
        assert!(!settings.group_marked_hidden(shared));
    }
}

#[test]
fn a_cleared_hidden_from_agents_mark_stays_cleared_through_a_merge_with_a_copy_that_still_has_it() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _, entry) = vault_with_paired_entry(&clock);
    let (mut desktop, vault) = file.open(&clock);
    desktop
        .set_entry_hidden_from_agents(vault, entry, true)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);
    assert!(
        host.agent_settings(host_vault)
            .unwrap()
            .entry_marked_hidden(entry)
    );

    clock.advance(Duration::from_secs(60));
    desktop
        .set_entry_hidden_from_agents(vault, entry, false)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        let settings = workspace.agent_settings(vault).unwrap();
        assert!(!settings.entry_marked_hidden(entry));
        assert_eq!(settings.default_agent_policy(), DefaultAgentPolicy::Deny);
    }
}

/// Hiding an Entry, clearing the mark and hiding it again all within one second, as a user
/// toggling the switch does, Merge in the order they were made: each is timed after the one it
/// replaces, so a copy that saw only the first never wins against the later ones.
#[test]
fn hidden_from_agents_set_and_cleared_within_one_second_merges_in_the_order_it_was_made() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _, entry) = vault_with_paired_entry(&clock);
    let (mut desktop, vault) = file.open(&clock);
    desktop
        .set_entry_hidden_from_agents(vault, entry, true)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);

    desktop
        .set_entry_hidden_from_agents(vault, entry, false)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();
    let cleared = host
        .agent_settings(host_vault)
        .unwrap()
        .entry_marked_hidden(entry);

    desktop
        .set_entry_hidden_from_agents(vault, entry, true)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Ask)
        .unwrap();
    host.save_vault(host_vault).unwrap();
    let hidden_again = host
        .agent_settings(host_vault)
        .unwrap()
        .entry_marked_hidden(entry);

    assert!(!cleared);
    assert!(hidden_again);
}

#[test]
fn always_ask_is_read_back_after_a_save_and_a_mark_made_on_either_copy_survives_a_merge() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, entry) = vault_with_paired_entry(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let other = workspace
        .create_entry(
            vault,
            pairing.group(),
            &EntryFields {
                title: "other".to_owned(),
                ..EntryFields::default()
            },
        )
        .unwrap();
    workspace.save_vault(vault).unwrap();
    let (mut desktop, vault) = file.open(&clock);
    let (mut host, host_vault) = file.open(&clock);
    assert!(!desktop.agent_settings(vault).unwrap().always_ask(entry));

    // Each copy marks one Entry. The host's save merges in the desktop's mark, and the
    // desktop's next save, over the host's, merges in the host's.
    clock.advance(Duration::from_secs(60));
    desktop.set_always_ask(vault, entry, true).unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_always_ask(host_vault, other, true).unwrap();
    host.save_vault(host_vault).unwrap();
    clock.advance(Duration::from_secs(60));
    desktop
        .set_default_agent_policy(vault, DefaultAgentPolicy::Deny)
        .unwrap();
    desktop.save_vault(vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    assert!(settings.always_ask(entry));
    assert!(settings.always_ask(other));
}

#[test]
fn always_ask_taken_off_stays_off_through_a_merge_with_a_copy_that_still_has_it() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _, entry) = vault_with_paired_entry(&clock);
    let (mut desktop, vault) = file.open(&clock);
    desktop.set_always_ask(vault, entry, true).unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);
    assert!(host.agent_settings(host_vault).unwrap().always_ask(entry));

    clock.advance(Duration::from_secs(60));
    desktop.set_always_ask(vault, entry, false).unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        let settings = workspace.agent_settings(vault).unwrap();
        assert!(!settings.always_ask(entry));
        assert_eq!(settings.default_agent_policy(), DefaultAgentPolicy::Deny);
    }
}

/// Marking an Entry Always ask, taking the mark off and marking it again all within one second,
/// as a user toggling the switch does, Merge in the order they were made: each is timed after
/// the one it replaces, so a copy that saw only the first never wins against the later ones.
#[test]
fn always_ask_set_cleared_and_set_again_within_one_second_merges_in_the_order_it_was_made() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, _, entry) = vault_with_paired_entry(&clock);
    let (mut desktop, vault) = file.open(&clock);
    desktop.set_always_ask(vault, entry, true).unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);

    desktop.set_always_ask(vault, entry, false).unwrap();
    desktop.save_vault(vault).unwrap();
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();
    let cleared = host.agent_settings(host_vault).unwrap().always_ask(entry);

    desktop.set_always_ask(vault, entry, true).unwrap();
    desktop.save_vault(vault).unwrap();
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Ask)
        .unwrap();
    host.save_vault(host_vault).unwrap();
    let asked_again = host.agent_settings(host_vault).unwrap().always_ask(entry);

    assert!(!cleared);
    assert!(asked_again);
}

fn writes_in_scope(
    workspace: &Workspace,
    vault: VaultId,
    pairing: &keefast_agent::AgentPairingId,
) -> bool {
    let settings = workspace.agent_settings(vault).unwrap();
    settings.pairing(pairing).unwrap().may_write_in_scope()
}

#[test]
fn may_write_in_its_scope_is_off_by_default_and_read_back_after_a_save() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, _) = vault_with_paired_entry(&clock);
    let (mut workspace, vault) = file.open(&clock);
    assert!(!writes_in_scope(&workspace, vault, pairing.id()));

    workspace
        .set_may_write_in_scope(vault, pairing.id(), true)
        .unwrap();
    workspace.save_vault(vault).unwrap();
    let (mut reopened, vault) = file.open(&clock);
    assert!(writes_in_scope(&reopened, vault, pairing.id()));

    reopened
        .set_may_write_in_scope(vault, pairing.id(), false)
        .unwrap();
    reopened.save_vault(vault).unwrap();
    let (reopened, vault) = file.open(&clock);
    assert!(!writes_in_scope(&reopened, vault, pairing.id()));
}

#[test]
fn may_write_in_its_scope_is_read_as_off_unless_it_is_exactly_true() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, _) = vault_with_paired_entry(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let key = format!("keefast_AGENT_WRITE_IN_SCOPE_{}", pairing.id().as_str());

    for value in ["True", "1", "yes", " true", "true ", "{}", ""] {
        workspace
            .set_vault_custom_data(vault, &[(key.clone(), value.to_owned())])
            .unwrap();
        assert!(
            !writes_in_scope(&workspace, vault, pairing.id()),
            "{value:?}"
        );
    }
    workspace
        .set_vault_custom_data(vault, &[(key, "true".to_owned())])
        .unwrap();
    assert!(writes_in_scope(&workspace, vault, pairing.id()));
}

#[test]
fn may_write_in_its_scope_set_on_either_copy_survives_a_merge_with_a_change_made_on_the_other() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, entry) = vault_with_paired_entry(&clock);
    let id = pairing.id().clone();

    // The switch turned on on the desktop, the create right taken back on the host later: both
    // stay, and the switch reads as off, as it does without the create right.
    let (mut desktop, desktop_vault) = file.open(&clock);
    let (mut host, host_vault) = file.open(&clock);
    clock.advance(Duration::from_secs(60));
    desktop
        .set_may_write_in_scope(desktop_vault, &id, true)
        .unwrap();
    desktop.save_vault(desktop_vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_agent_pairing_access(host_vault, &id, vec![], false)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        let settings = workspace.agent_settings(vault).unwrap();
        let pairing = settings.pairing(&id).unwrap();
        assert!(!pairing.may_write_in_scope());
        assert!(!pairing.can_create());
    }

    // Then the switch turned off on the desktop, while the host changes an Entry: both stay.
    let (mut desktop, desktop_vault) = file.open(&clock);
    let (mut host, host_vault) = file.open(&clock);
    clock.advance(Duration::from_secs(60));
    desktop
        .set_may_write_in_scope(desktop_vault, &id, false)
        .unwrap();
    desktop.save_vault(desktop_vault).unwrap();
    clock.advance(Duration::from_secs(60));
    let mut fields = EntryFields::from(host.entry(host_vault, entry).unwrap());
    fields.username = "written-on-the-host".to_owned();
    host.update_entry(host_vault, entry, &fields).unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        assert!(!writes_in_scope(&workspace, vault, &id));
        assert_eq!(
            workspace.entry(vault, entry).unwrap().username(),
            "written-on-the-host"
        );
    }
}

#[test]
fn may_write_in_its_scope_turned_off_stays_off_through_a_merge_with_a_copy_that_still_has_it_on() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, _) = vault_with_paired_entry(&clock);
    let id = pairing.id().clone();
    let (mut desktop, vault) = file.open(&clock);
    desktop.set_may_write_in_scope(vault, &id, true).unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);
    assert!(writes_in_scope(&host, host_vault, &id));

    clock.advance(Duration::from_secs(60));
    desktop.set_may_write_in_scope(vault, &id, false).unwrap();
    desktop.save_vault(vault).unwrap();
    clock.advance(Duration::from_secs(60));
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();

    for (workspace, vault) in [file.open(&clock), (host, host_vault)] {
        assert!(!writes_in_scope(&workspace, vault, &id));
    }
}

/// Turning the switch on, off and on again all within one second, as a user toggling it does,
/// Merges in the order it was made: each is timed after the one it replaces, so a copy that saw
/// only the first never wins against the later ones.
#[test]
fn may_write_in_its_scope_set_cleared_and_set_again_within_one_second_merges_in_the_order_it_was_made()
 {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, _) = vault_with_paired_entry(&clock);
    let id = pairing.id().clone();
    let (mut desktop, vault) = file.open(&clock);
    desktop.set_may_write_in_scope(vault, &id, true).unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut host, host_vault) = file.open(&clock);

    desktop.set_may_write_in_scope(vault, &id, false).unwrap();
    desktop.save_vault(vault).unwrap();
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    host.save_vault(host_vault).unwrap();
    let cleared = writes_in_scope(&host, host_vault, &id);

    desktop.set_may_write_in_scope(vault, &id, true).unwrap();
    desktop.save_vault(vault).unwrap();
    host.set_default_agent_policy(host_vault, DefaultAgentPolicy::Ask)
        .unwrap();
    host.save_vault(host_vault).unwrap();
    let set_again = writes_in_scope(&host, host_vault, &id);

    assert!(!cleared);
    assert!(set_again);
}

/// One copy takes the create right away, which turns the switch off; another turns the switch
/// on later. Merged, the switch reads as off without the right, and giving the right back writes
/// it off at that moment, so the user turns it on knowingly, never a Merge.
#[test]
fn giving_the_create_right_back_never_brings_back_a_switch_a_merge_turned_on() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, _) = vault_with_paired_entry(&clock);
    let id = pairing.id().clone();
    let scope = pairing.scope().to_vec();
    let (mut desktop, vault) = file.open(&clock);
    let (mut host, host_vault) = file.open(&clock);

    clock.advance(Duration::from_secs(60));
    host.set_agent_pairing_access(host_vault, &id, scope.clone(), false)
        .unwrap();
    host.save_vault(host_vault).unwrap();
    clock.advance(Duration::from_secs(60));
    desktop.set_may_write_in_scope(vault, &id, true).unwrap();
    desktop.save_vault(vault).unwrap();

    let (mut merged, vault) = file.open(&clock);
    let settings = merged.agent_settings(vault).unwrap();
    assert!(!settings.pairing(&id).unwrap().can_create());
    assert!(!writes_in_scope(&merged, vault, &id));
    // Turning it on without the right is refused, whatever the item says.
    assert_eq!(
        merged.set_may_write_in_scope(vault, &id, true),
        Err(AgentSettingsError::NoCreateRight)
    );

    clock.advance(Duration::from_secs(60));
    merged
        .set_agent_pairing_access(vault, &id, scope, true)
        .unwrap();
    assert!(!writes_in_scope(&merged, vault, &id));
    merged.save_vault(vault).unwrap();
    // A copy that saw only the switch turned on brings it back no more.
    let (reopened, vault) = file.open(&clock);
    assert!(!writes_in_scope(&reopened, vault, &id));
    assert!(
        reopened
            .agent_settings(vault)
            .unwrap()
            .pairing(&id)
            .unwrap()
            .can_create()
    );
}

#[test]
fn giving_the_create_right_back_writes_the_switch_off_even_where_it_was_off_already() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, _) = vault_with_paired_entry(&clock);
    let id = pairing.id().clone();
    let scope = pairing.scope().to_vec();
    // The switch was turned on, then off, and every copy has seen it.
    {
        let (mut workspace, vault) = file.open(&clock);
        workspace.set_may_write_in_scope(vault, &id, true).unwrap();
        clock.advance(Duration::from_secs(1));
        workspace.set_may_write_in_scope(vault, &id, false).unwrap();
        workspace.save_vault(vault).unwrap();
    }
    let (mut laptop, laptop_vault) = file.open(&clock);
    let (mut desktop, vault) = file.open(&clock);

    clock.advance(Duration::from_secs(60));
    laptop
        .set_agent_pairing_access(laptop_vault, &id, scope.clone(), false)
        .unwrap();
    // The desktop, not having seen that, turns the switch on.
    clock.advance(Duration::from_secs(60));
    desktop.set_may_write_in_scope(vault, &id, true).unwrap();
    desktop.save_vault(vault).unwrap();
    // The laptop gives the right back, its switch item still reading off from before.
    clock.advance(Duration::from_secs(60));
    laptop
        .set_agent_pairing_access(laptop_vault, &id, scope, true)
        .unwrap();
    laptop.save_vault(laptop_vault).unwrap();

    let (reopened, vault) = file.open(&clock);
    let settings = reopened.agent_settings(vault).unwrap();
    assert!(settings.pairing(&id).unwrap().can_create());
    assert!(!writes_in_scope(&reopened, vault, &id));
    assert!(!writes_in_scope(&laptop, laptop_vault, &id));
}

#[test]
fn may_write_in_its_scope_needs_the_create_right_and_goes_off_with_it() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (file, pairing, _) = vault_with_paired_entry(&clock);
    let (mut workspace, vault) = file.open(&clock);
    let scope = pairing.scope().to_vec();
    workspace
        .set_agent_pairing_access(vault, pairing.id(), scope.clone(), false)
        .unwrap();

    assert_eq!(
        workspace.set_may_write_in_scope(vault, pairing.id(), true),
        Err(AgentSettingsError::NoCreateRight)
    );
    assert!(!writes_in_scope(&workspace, vault, pairing.id()));
    // Turning it off always works.
    workspace
        .set_may_write_in_scope(vault, pairing.id(), false)
        .unwrap();

    workspace
        .set_agent_pairing_access(vault, pairing.id(), scope.clone(), true)
        .unwrap();
    workspace
        .set_may_write_in_scope(vault, pairing.id(), true)
        .unwrap();
    assert!(writes_in_scope(&workspace, vault, pairing.id()));
    // Taking the create right away turns the switch off with it, so giving it back doesn't
    // widen the pairing's writes unasked.
    workspace
        .set_agent_pairing_access(vault, pairing.id(), scope.clone(), false)
        .unwrap();
    assert!(!writes_in_scope(&workspace, vault, pairing.id()));
    workspace
        .set_agent_pairing_access(vault, pairing.id(), scope, true)
        .unwrap();
    assert!(!writes_in_scope(&workspace, vault, pairing.id()));
}
